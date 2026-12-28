// SPDX-License-Identifier: Apache-2.0
//! Fire's own update as the server carries it (spec F17, D-F17-36 … D-F17-46): the document of
//! `GET /fire/v1/update`, an apply with its probation, the watchdog's commit, and `fire update
//! watch`, the watchdog itself.

use std::path::{Path, PathBuf};
use std::time::Duration;

use fire_state::{RelPath, StateDir, StateLock};
use fire_types::{
    Config, HelperSummary, InstallRecord, ServiceState, Timestamp, UpdateHistoryLine,
    UpdateOutcome, UpdateProgress, UpdateStatus, WatchState,
};
use fire_update::apply::{self, Applied, ApplyRequest};
use fire_update::install::{self, Family};
use fire_update::release::Trusting;
use fire_update::service::{ServiceManager, ServiceProgram};
use fire_update::source::{DEFAULT_BASE, FolderSource, HostSource, ReleaseSource};
use fire_update::watch::{self, Ended, Health, PutBack, ServerProbe, Timing};
use fire_update::{Reason, UpdateError, records};
use serde_json::json;

use crate::build_info;
use crate::cli::GlobalArgs;
use crate::commands::update::{facts, refused};
use crate::exit::{CliError, ExitCode};
use crate::output::Report;

/// What the server knows of an update besides the state root.
#[derive(Debug, Clone, Default)]
pub(crate) struct Carried {
    /// The update in hand, when there is one.
    pub(crate) in_progress: Option<UpdateProgress>,
    /// When the server checks next.
    pub(crate) next_check: Option<Timestamp>,
}

fn rel(path: &str) -> Result<RelPath, CliError> {
    Ok(RelPath::new(path)?)
}

fn program() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// The settings and the install record of `root`.
fn settings(dir: &StateDir) -> Result<(InstallRecord, Config), CliError> {
    let record: InstallRecord = dir
        .read_json(&rel(fire_state::layout::files::INSTALL)?)?
        .ok_or_else(|| fire_state::StateError::NotInitialised {
            root: dir.root().to_path_buf(),
        })?;
    // The update mode in force: an attachment that holds updates makes them managed (spec
    // F19, D-F19-18), and the routes refuse every token then.
    let config = crate::commands::attach::config_in_force(dir)?;
    Ok((record, config))
}

/// The update document of `root` (D-F17-46): the one `fire update --check --json` prints.
pub(crate) fn document(root: &Path, carried: &Carried) -> Result<UpdateStatus, CliError> {
    let dir = StateDir::new(root);
    let (record, config) = settings(&dir)?;
    let found = install::find(&program(), Family::this(), Some(&dir)).map_err(refused)?;
    fire_update::status::status(
        &dir,
        &fire_update::status::StatusInputs {
            mode: config.updates.mode,
            channel: record.channel,
            checks: config.updates.check,
            version: build_info::VERSION,
            install: &found,
            helper: HelperSummary::default(),
            in_progress: carried.in_progress.clone(),
            next_check: carried.next_check,
        },
    )
    .map_err(refused)
}

/// Whether updates are applied by a controller here: the routes then refuse (`UPDATES_MANAGED`).
pub(crate) fn managed(root: &Path) -> bool {
    settings(&StateDir::new(root))
        .is_ok_and(|(_, config)| config.updates.mode == fire_types::UpdateMode::Managed)
}

/// Applies the release of the sequence the person was shown, under the server's lock
/// (D-F17-38 … D-F17-41). With a registered service the release goes on probation and the
/// previous release's `fire update watch` is started outside it; the caller then ends this
/// server, and the watchdog restarts the service. `from` and `update_keys` are the server's
/// `--update-source` and `--update-keys` (D-F17-76): the release is read from that folder and
/// checked against those keys, as `fire update --from` reads it; otherwise from the release host
/// with the keys compiled in.
pub(crate) fn apply_served(
    root: &Path,
    lock: &StateLock,
    (sequence, allow_layout, downgrade): (u64, bool, bool),
    from: Option<&Path>,
    update_keys: Option<&Path>,
    ready: &[fire_types::ServiceId],
) -> Result<Applied, CliError> {
    let dir = StateDir::new(root);
    let (record, config) = settings(&dir)?;
    if config.updates.mode == fire_types::UpdateMode::Managed {
        return Err(refused(UpdateError::refused(
            Reason::UpdatesManaged,
            "updates are applied by a controller on this machine",
        )));
    }
    let program = program();
    let found = install::find(&program, Family::this(), Some(&dir)).map_err(refused)?;
    let manager = service_of(root, &found);
    let service = found.manifest.as_ref().is_some_and(|m| m.service.is_some())
        && manager.status().is_ok_and(|status| status.registered);
    let keys = fire_update::check::keyring(update_keys).map_err(refused)?;
    let facts = facts(&dir);
    let source: Box<dyn ReleaseSource> = match from {
        Some(dir) => Box::new(FolderSource::new(dir)),
        None => Box::new(HostSource::new(DEFAULT_BASE)),
    };
    let applied = apply::apply(
        source.as_ref(),
        &dir,
        lock,
        &found,
        &ApplyRequest {
            channel: record.channel,
            trusting: Trusting {
                keys: &keys,
                allow_unsigned: false,
            },
            running_version: build_info::VERSION,
            target: build_info::TARGET,
            root_layout: record.layout_version,
            facts: &facts,
            allow_layout,
            downgrade,
            sequence: Some(sequence),
            family: Family::this(),
            service,
            health_timeout_seconds: config.updates.health_timeout_seconds,
            ready,
        },
        &fire_update::preflight::SystemRunner,
        &fire_update::swap::RealFiles,
    )
    .map_err(refused)?;
    if let Applied::Probation(watch) = &applied {
        start_watchdog(manager.as_ref(), root, watch)?;
    }
    Ok(applied)
}

/// Starts the previous release's `fire update watch` outside the service (D-F17-41): its
/// `fire-launch.exe` on Windows, so no window opens.
fn start_watchdog(
    manager: &dyn ServiceManager,
    root: &Path,
    watch: &WatchState,
) -> Result<(), CliError> {
    let previous =
        StateDir::new(root).path(&rel(&format!("{}/{}", records::PREVIOUS, watch.from))?);
    let cli = if cfg!(windows) { "fire.exe" } else { "fire" };
    let launcher = previous.join("fire-launch.exe");
    let program = if cfg!(windows) && launcher.is_file() {
        launcher
    } else {
        previous.join(cli)
    };
    let args = vec![
        "update".to_owned(),
        "watch".to_owned(),
        "--sequence".to_owned(),
        watch.sequence.to_string(),
        "--state-dir".to_owned(),
        root.to_string_lossy().into_owned(),
    ];
    manager
        .start_watchdog(&ServiceProgram { program, args }, watch.sequence)
        .map_err(refused)
}

/// The watchdog's commit (D-F17-41, step 4): refused for any sequence but the one on probation.
/// The release is recorded `committed`, the probation ends, the previous release is pruned.
pub(crate) fn commit(root: &Path, lock: &StateLock, sequence: u64) -> Result<(), CliError> {
    let dir = StateDir::new(root);
    let Some(watch) = records::watch(&dir).map_err(refused)? else {
        return Err(not_on_probation(sequence));
    };
    if watch.sequence != sequence || watch.to != build_info::VERSION {
        return Err(not_on_probation(sequence));
    }
    let found = install::find(&program(), Family::this(), Some(&dir)).map_err(refused)?;
    records::append_history(
        &dir,
        lock,
        &UpdateHistoryLine {
            at: Timestamp::now(),
            from: watch.from.clone(),
            to: watch.to.clone(),
            sequence,
            channel: watch.channel,
            trust: watch.trust,
            method: found.method(),
            outcome: UpdateOutcome::Committed,
            reason: None,
        },
    )
    .map_err(refused)?;
    records::set_watch(&dir, lock, None).map_err(refused)?;
    Ok(())
}

fn not_on_probation(sequence: u64) -> CliError {
    CliError {
        code: ExitCode::Conflict,
        message: format!("release {sequence} is not the one on probation"),
        holder_pid: None,
        reason: Some("UPDATE_NOT_ON_PROBATION"),
    }
}

/// The service of the install `found`: the system service of a system install (spec F17,
/// D-F17-72), else the per-user one.
fn service_of(root: &Path, found: &install::Found) -> Box<dyn ServiceManager> {
    let scope = found
        .manifest
        .as_ref()
        .map_or(fire_types::InstallScope::User, |manifest| manifest.scope);
    crate::machine::Machine::current().service_manager(root, scope)
}

/// `fire update watch --sequence <n>`: the watchdog of a probation (D-F17-41), run as the
/// previous release's program outside the service. Hidden from the help.
pub(crate) fn watch(global: &GlobalArgs, sequence: u64) -> Result<Report, CliError> {
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        fire_state::Os::current(),
        &fire_state::ProcessEnv,
    )?;
    let (root, root_scope) = (resolved.root, resolved.scope);
    let dir = StateDir::new(&root);
    let Some(state) = records::watch(&dir).map_err(refused)? else {
        return Err(not_on_probation(sequence));
    };
    if state.sequence != sequence {
        return Err(not_on_probation(sequence));
    }
    let (_, config) = settings(&dir)?;
    // The server that started this watchdog ends first: the service is started again only once
    // it has, or the start would find it still running and the end would look like a crash.
    wait_until_ended(&root, &state.from);
    let found = match watched_install(&root, &state.from, root_scope) {
        Ok(found) => found,
        Err(refusal) => {
            // Nothing is started, stopped or put back on a manager that may not be the
            // install's: the probation ends as a rollback that could not be made, and says why.
            record_end(
                &root,
                &state,
                UpdateOutcome::RollbackFailed,
                Reason::RollbackFailed,
            )?;
            return Err(refusal);
        }
    };
    let manager = service_of(&root, &found);
    let probe = Probe::new(root.clone());
    let put_back = LockedPutBack {
        root: root.clone(),
        state: state.clone(),
        restore: restore_programs,
    };
    crate::output::print_note(&format!(
        "watch: release {} (sequence {sequence}) is on probation after {}; the service is started",
        state.to, state.from
    ));
    let ended = watch::watch(
        &state,
        manager.as_ref(),
        &probe,
        &put_back,
        Timing {
            poll: Duration::from_secs(2),
            timeout: Duration::from_secs(u64::from(config.updates.health_timeout_seconds)),
        },
    );
    let _ = manager.end_watchdog(sequence);
    finish(&root, &state, &ended)
}

/// The watchdog's end (D-F17-41, D-F17-78). A commit was written by the server, and a rollback
/// when the previous release was put back, under that lock: the release serves now and holds the
/// root. Only a rollback that failed is written here, and nothing that serves holds the lock then.
fn finish(root: &Path, state: &WatchState, ended: &Ended) -> Result<Report, CliError> {
    let (reason, why) = match ended {
        Ended::Committed => {
            return Ok(Report::new(
                &json!({ "outcome": "committed", "sequence": state.sequence, "version": state.to }),
                format!("release {} serves and is kept", state.to),
            ));
        }
        Ended::RolledBack { why } => (Reason::UpdateRolledBack, why),
        Ended::RollbackFailed { why } => {
            record_end(
                root,
                state,
                UpdateOutcome::RollbackFailed,
                Reason::RollbackFailed,
            )?;
            (Reason::RollbackFailed, why)
        }
    };
    Err(refused(UpdateError::refused(
        reason,
        format!("release {} was not kept: {why}", state.to),
    )))
}

/// The install manifest of the release that ran before, kept in `update/previous/<from>/` at the
/// swap (D-F17-41), and where it was read.
fn kept_manifest(root: &Path, from: &str) -> Option<KeptManifest> {
    let path = StateDir::new(root).path(
        &rel(&format!(
            "{}/{from}/{}",
            records::PREVIOUS,
            install::MANIFEST
        ))
        .ok()?,
    );
    let manifest =
        serde_json::from_slice::<fire_types::InstallManifest>(&std::fs::read(&path).ok()?).ok()?;
    Some(KeptManifest { manifest, path })
}

/// A manifest read from the previous release's folder.
struct KeptManifest {
    manifest: fire_types::InstallManifest,
    path: PathBuf,
}

/// The install the watchdog serves (D-F17-41, D-F17-77): the manifest kept with the release that
/// ran before. The watchdog is that release's program, run from `update/previous/<from>/`, where
/// on Unix no manifest is beside it — a program's is looked for under `<prefix>/share/ever-fire/`
/// beside its `bin` — so finding it by its own path found none at system scope, took the per-user
/// service manager, and could neither start the new release nor put the old one back. When
/// nothing was kept, the install is found as a command finds its own; and when that finds no
/// manifest either, a root of the whole machine is refused rather than served by the per-user
/// manager a missing manifest would mean.
fn watched_install(
    root: &Path,
    from: &str,
    root_scope: fire_types::InstallScope,
) -> Result<install::Found, CliError> {
    if let Some(kept) = kept_manifest(root, from) {
        return Ok(install::Found {
            manifest: Some(kept.manifest),
            path: Some(kept.path),
        });
    }
    let found =
        install::find(&program(), Family::this(), Some(&StateDir::new(root))).map_err(refused)?;
    if found.manifest.is_none() && root_scope == fire_types::InstallScope::System {
        return Err(refused(UpdateError::refused(
            Reason::RollbackFailed,
            format!(
                "no install manifest was kept with release {from} and none is found: the watchdog \
                 of a system install does not guess a service manager, so it starts, stops and \
                 puts back nothing (spec F17, D-F17-77)"
            ),
        )));
    }
    Ok(found)
}

/// Writes how a probation ended that the server did not commit, under the lock, which it takes
/// (thirty seconds at most): for an end written while no release of the root serves.
fn record_end(
    root: &Path,
    state: &WatchState,
    outcome: UpdateOutcome,
    reason: Reason,
) -> Result<(), CliError> {
    let lock = take_lock(root)?;
    write_end(root, &lock, state, outcome, reason)
}

/// Writes how a probation ended under `lock`: the history line, and the end of the probation —
/// every end the watchdog writes, a rollback made or not, ends it (D-F17-78).
fn write_end(
    root: &Path,
    lock: &StateLock,
    state: &WatchState,
    outcome: UpdateOutcome,
    reason: Reason,
) -> Result<(), CliError> {
    let dir = StateDir::new(root);
    let method = kept_manifest(root, &state.from)
        .map_or(fire_types::InstallMethod::Unmanaged, |kept| {
            kept.manifest.method
        });
    records::append_history(
        &dir,
        lock,
        &UpdateHistoryLine {
            at: Timestamp::now(),
            from: state.from.clone(),
            to: state.to.clone(),
            sequence: state.sequence,
            channel: state.channel,
            trust: state.trust,
            method,
            outcome,
            reason: Some(reason.as_str().to_owned()),
        },
    )
    .map_err(refused)?;
    records::set_watch(&dir, lock, None).map_err(refused)?;
    Ok(())
}

/// Waits, a minute at most, until no server of `version` holds the root.
fn wait_until_ended(root: &Path, version: &str) {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    while std::time::Instant::now() < deadline
        && matches!(
            StateLock::status(root),
            Ok(fire_state::LockStatus::Held(Some(ref holder)))
                if holder.purpose == "serve" && holder.version == version
        )
    {
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The lock, once the server that held it has ended (30 seconds at most).
fn take_lock(root: &Path) -> Result<StateLock, CliError> {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        match StateLock::acquire(root, "update watch", build_info::VERSION) {
            Ok(lock) => return Ok(lock),
            Err(error) if std::time::Instant::now() >= deadline => return Err(error.into()),
            Err(_) => std::thread::sleep(Duration::from_millis(250)),
        }
    }
}

/// The server of the root, as the watchdog reads it. Each change in what it answers is printed,
/// so that the watchdog's own output says what it saw while it waited (D-F17-78).
struct Probe {
    root: PathBuf,
    said: std::cell::RefCell<String>,
}

impl Probe {
    fn new(root: PathBuf) -> Self {
        Self {
            root,
            said: std::cell::RefCell::new(String::new()),
        }
    }

    /// Prints `what` when it is not what was printed last.
    fn say(&self, what: String) {
        if *self.said.borrow() != what {
            crate::output::print_note(&format!("watch: {what}"));
            *self.said.borrow_mut() = what;
        }
    }

    /// The root's server (D-F17-79): on the port of the server that holds the root or, while
    /// none does — a server that has not written holds no lock (spec F12, D-F12-60) — on the
    /// port the settings name, which the service serves on; proven with the admin token.
    fn served(&self) -> Option<crate::served::Served> {
        let port =
            crate::served::watched_port(&self.root, crate::commands::service::port(&self.root));
        crate::served::at_port(&self.root, port, "update")
    }

    fn health(&self) -> Option<Health> {
        let served = self.served()?;
        let status = served.get("/fire/v1/status").ok()?;
        let services = served.get("/fire/v1/services").ok();
        let ready = services
            .as_ref()
            .and_then(|document| document["services"].as_array())
            .map(|list| {
                list.iter()
                    .filter(|service| {
                        service["state"]
                            == serde_json::to_value(ServiceState::Ready).unwrap_or_default()
                    })
                    .filter_map(|service| service["service_id"].as_str()?.parse().ok())
                    .collect()
            })
            .unwrap_or_default();
        Some(Health {
            version: status["version"].as_str().unwrap_or("").to_owned(),
            error: status["state"] == "error",
            ready,
        })
    }
}

impl ServerProbe for Probe {
    fn status(&self) -> Option<Health> {
        let health = self.health();
        self.say(health.as_ref().map_or_else(
            || "no server of the root proves itself where it is looked for".to_owned(),
            |health| {
                format!(
                    "the server answers as {}{}, with {} service(s) ready",
                    health.version,
                    if health.error {
                        ", in the state error"
                    } else {
                        ""
                    },
                    health.ready.len()
                )
            },
        ));
        health
    }

    fn commit(&self, sequence: u64) -> bool {
        self.served().is_some_and(|served| {
            served
                .post(
                    "/fire/v1/update/commit",
                    Some(&json!({ "sequence": sequence })),
                    false,
                )
                .is_ok_and(|(status, _)| status == 200)
        })
    }
}

/// Puts the previous release back under the lock, once the service stopped (D-F17-41, step 5),
/// and writes the end of the probation under that same lock (D-F17-78): once the previous
/// release serves, the lock is its own.
struct LockedPutBack {
    root: PathBuf,
    state: WatchState,
    /// Puts the previous programs (and the root's documents, when kept) back.
    restore: fn(&StateDir, &WatchState) -> Result<(), String>,
}

/// The previous release's programs put back in place of the ones on probation (D-F17-40
/// reversed, D-F17-42).
fn restore_programs(dir: &StateDir, state: &WatchState) -> Result<(), String> {
    apply::roll_back(dir, state, Family::this(), &fire_update::swap::RealFiles)
}

impl PutBack for LockedPutBack {
    fn put_back(&self) -> Result<(), String> {
        let lock = take_lock(&self.root).map_err(|error| error.message)?;
        let dir = StateDir::new(&self.root);
        (self.restore)(&dir, &self.state)?;
        write_end(
            &self.root,
            &lock,
            &self.state,
            UpdateOutcome::RolledBack,
            Reason::UpdateRolledBack,
        )
        .map_err(|error| {
            format!(
                "the previous programs are back, and the end could not be written: {}",
                error.message
            )
        })?;
        drop(lock);
        crate::output::print_note(&format!(
            "watch: release {} is back, and {} is recorded rolled back; it is started and checked",
            self.state.from, self.state.to
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The install manifest a script install at system scope keeps with its previous release.
    fn kept(root: &Path, from: &str, scope: &str) -> PathBuf {
        let folder = root.join("update").join("previous").join(from);
        std::fs::create_dir_all(&folder).unwrap();
        let path = folder.join(install::MANIFEST);
        let manifest = json!({
            "method": "script",
            "scope": scope,
            "channel": "edge",
            "version": from,
            "sequence": 1,
            "trust": "unsigned",
            "installed_at": "2026-11-21T00:00:00.000Z",
            "dir": "/usr/local/bin",
            "files": [],
        });
        std::fs::write(&path, serde_json::to_vec(&manifest).unwrap()).unwrap();
        path
    }

    /// D-F17-41, D-F17-77: the watchdog runs from `update/previous/<from>/`, where on Unix no
    /// manifest is beside its program; it serves the install kept there, so its service manager
    /// is the system's for a system install, and the history line names the install's method.
    #[test]
    fn the_watchdog_serves_the_install_kept_with_the_previous_release() {
        let root = tempfile::tempdir().unwrap();
        let path = kept(root.path(), "0.2.0-edge.1", "system");
        let found = watched_install(
            root.path(),
            "0.2.0-edge.1",
            fire_types::InstallScope::System,
        )
        .unwrap();
        let manifest = found.manifest.expect("the kept manifest");
        assert_eq!(manifest.scope, fire_types::InstallScope::System);
        assert_eq!(manifest.method, fire_types::InstallMethod::Script);
        assert_eq!(found.path.as_deref(), Some(path.as_path()));
    }

    /// The fix does not turn the other way: a kept manifest of a person's own install still gives
    /// that install's scope, whatever root the watchdog was started on.
    #[test]
    fn a_kept_manifest_of_a_persons_install_is_served_at_its_own_scope() {
        let root = tempfile::tempdir().unwrap();
        kept(root.path(), "0.2.0-edge.1", "user");
        for root_scope in [
            fire_types::InstallScope::User,
            fire_types::InstallScope::System,
        ] {
            let found = watched_install(root.path(), "0.2.0-edge.1", root_scope).unwrap();
            assert_eq!(
                found.manifest.expect("the kept manifest").scope,
                fire_types::InstallScope::User
            );
        }
    }

    /// D-F17-77: with no manifest kept and none found, the watchdog of a system root refuses to
    /// choose a service manager; on a person's root it serves the per-user one, as before.
    #[test]
    fn with_no_manifest_a_system_root_is_refused_and_a_persons_is_served_as_before() {
        let root = tempfile::tempdir().unwrap();
        let refused = watched_install(
            root.path(),
            "0.2.0-edge.9",
            fire_types::InstallScope::System,
        )
        .expect_err("a system root with no manifest");
        assert_eq!(refused.reason, Some("ROLLBACK_FAILED"));
        assert!(
            refused.message.contains("does not guess a service manager"),
            "{}",
            refused.message
        );
        let found =
            watched_install(root.path(), "0.2.0-edge.9", fire_types::InstallScope::User).unwrap();
        assert!(found.manifest.is_none());
    }

    /// A probation of release 1336 after 1335, as the server writes it before it stops.
    fn on_probation(root: &Path) -> WatchState {
        let state: WatchState = serde_json::from_value(json!({
            "schema_version": fire_types::SCHEMA_VERSION,
            "sequence": 1336,
            "channel": "edge",
            "from": "0.2.0-edge.1335",
            "to": "0.2.0-edge.1336",
            "trust": "development",
            "started": "2026-11-21T21:29:28.000Z",
            "deadline": "2026-11-21T21:34:28.000Z",
            "ready": [],
            "root_kept": false,
        }))
        .unwrap();
        let lock = StateLock::acquire(root, "serve", &state.to).unwrap();
        records::set_watch(&StateDir::new(root), &lock, Some(&state)).unwrap();
        state
    }

    /// A swap of the programs that puts them back.
    #[allow(clippy::unnecessary_wraps)] // The signature of `LockedPutBack::restore`, which can fail.
    fn restored(_: &StateDir, _: &WatchState) -> Result<(), String> {
        Ok(())
    }

    /// A swap of the programs that cannot.
    fn gone(_: &StateDir, _: &WatchState) -> Result<(), String> {
        Err("the previous programs are gone".to_owned())
    }

    /// The put-back of the watchdog, with the programs' swap standing in.
    fn put_back(root: &Path, state: &WatchState, ok: bool) -> LockedPutBack {
        LockedPutBack {
            root: root.to_path_buf(),
            state: state.clone(),
            restore: if ok { restored } else { gone },
        }
    }

    /// The outcomes of the history, oldest first.
    fn outcomes(root: &Path) -> Vec<(u64, UpdateOutcome)> {
        records::history(&StateDir::new(root))
            .unwrap()
            .iter()
            .map(|line| (line.sequence, line.outcome))
            .collect()
    }

    /// D-F17-78 (A-F17-34): the end of a rollback is written under the lock the put-back took,
    /// before the previous release starts; once that release serves it holds the root, and the
    /// watchdog's end writes nothing more and waits for no lock.
    #[test]
    fn a_rollback_is_written_under_the_put_backs_lock_before_the_previous_release_serves() {
        let root = tempfile::tempdir().unwrap();
        let state = on_probation(root.path());
        kept(root.path(), &state.from, "system");
        put_back(root.path(), &state, true).put_back().unwrap();
        let dir = StateDir::new(root.path());
        assert_eq!(outcomes(root.path()), [(1336, UpdateOutcome::RolledBack)]);
        let newest = records::history(&dir).unwrap().pop().unwrap();
        assert_eq!(newest.reason.as_deref(), Some("UPDATE_ROLLED_BACK"));
        assert_eq!(newest.method, fire_types::InstallMethod::Script);
        assert_eq!(
            records::watch(&dir).unwrap(),
            None,
            "the probation has ended"
        );

        let serving =
            StateLock::acquire_listening(root.path(), "serve", &state.from, 3473).unwrap();
        let ended = Ended::RolledBack {
            why: "0.2.0-edge.1336 did not serve what was ready within 300 seconds".to_owned(),
        };
        let Err(refusal) = finish(root.path(), &state, &ended) else {
            panic!("a rollback is not a commit");
        };
        assert_eq!(refusal.reason, Some("UPDATE_ROLLED_BACK"));
        assert_eq!(outcomes(root.path()), [(1336, UpdateOutcome::RolledBack)]);
        drop(serving);
    }

    /// D-F17-78: when the previous release does not serve either, nothing holds the lock, and
    /// `rollback_failed` is written after `rolled_back`: the newest line says what is true.
    #[test]
    fn a_previous_release_that_does_not_serve_either_is_written_after_the_rollback() {
        let root = tempfile::tempdir().unwrap();
        let state = on_probation(root.path());
        put_back(root.path(), &state, true).put_back().unwrap();
        let ended = Ended::RollbackFailed {
            why: "the previous release does not serve either".to_owned(),
        };
        let Err(refusal) = finish(root.path(), &state, &ended) else {
            panic!("a failed rollback is not a commit");
        };
        assert_eq!(refusal.reason, Some("ROLLBACK_FAILED"));
        assert_eq!(
            outcomes(root.path()),
            [
                (1336, UpdateOutcome::RolledBack),
                (1336, UpdateOutcome::RollbackFailed)
            ]
        );
    }

    /// D-F17-77, D-F17-78: a watchdog that refuses — a system root with no install manifest —
    /// writes `rollback_failed` and ends the probation, so that no sequence stays watched that
    /// nothing watches any more.
    #[test]
    fn a_rollback_that_could_not_be_made_ends_the_probation() {
        let root = tempfile::tempdir().unwrap();
        let state = on_probation(root.path());
        let ended = Ended::RollbackFailed {
            why: "no install manifest was kept".to_owned(),
        };
        let Err(refusal) = finish(root.path(), &state, &ended) else {
            panic!("a failed rollback is not a commit");
        };
        assert_eq!(refusal.reason, Some("ROLLBACK_FAILED"));
        assert_eq!(
            outcomes(root.path()),
            [(1336, UpdateOutcome::RollbackFailed)]
        );
        assert_eq!(
            records::watch(&StateDir::new(root.path())).unwrap(),
            None,
            "the probation has ended"
        );
    }

    /// D-F17-78: a put-back that fails writes no `rolled_back`, and the probation stays for the
    /// watchdog's `rollback_failed`.
    #[test]
    fn a_put_back_that_fails_writes_no_rollback() {
        let root = tempfile::tempdir().unwrap();
        let state = on_probation(root.path());
        let why = put_back(root.path(), &state, false)
            .put_back()
            .expect_err("nothing was put back");
        assert!(why.contains("gone"), "{why}");
        assert_eq!(outcomes(root.path()), Vec::<(u64, UpdateOutcome)>::new());
        assert_eq!(
            records::watch(&StateDir::new(root.path())).unwrap(),
            Some(state)
        );
    }
}
