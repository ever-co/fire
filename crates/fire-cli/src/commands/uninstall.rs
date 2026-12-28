// SPDX-License-Identifier: Apache-2.0
//! `fire uninstall` (spec F17, D-F17-47): takes back what Fire did, then says what is left to
//! remove. The installers' `--uninstall` and `-Uninstall`, and the desktop uninstaller, run it
//! first.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fire_state::{LockStatus, Os, ProcessEnv, StateLock};
use fire_types::InstallScope;
use fire_update::install::{self, Family};
use fire_update::service::ServiceManager;
use serde::Serialize;

use crate::cli::{Command, GlobalArgs};
use crate::exit::{CliError, ExitCode};
use crate::machine::AccountAfter;
use crate::output::Report;

/// The flags of `fire uninstall`.
// Each flag of the command line is one switch here.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct UninstallArgs {
    pub(crate) purge: bool,
    pub(crate) purge_models: bool,
    pub(crate) remove_program: bool,
    pub(crate) yes: bool,
}

/// What `fire uninstall --json` prints.
// One switch per step of D-F17-47 that happened or did not.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Default, Serialize)]
struct UninstallReport {
    /// The state root.
    root: String,
    /// Whether the service was stopped.
    service_stopped: bool,
    /// Whether its registration was removed.
    service_unregistered: bool,
    /// The engines' account removed at system scope (spec F19, D-F19-61). Absent: there was
    /// none.
    #[serde(skip_serializing_if = "Option::is_none")]
    engine_account_removed: Option<String>,
    /// The account of the engines' name that was there before Fire's install, kept (spec F19,
    /// D-F19-73). What it was given in the state root is given back all the same.
    #[serde(skip_serializing_if = "Option::is_none")]
    engine_account_kept: Option<String>,
    /// The controller the machine was detached from first (spec F19, D-F19-28). Absent: it was
    /// not attached.
    #[serde(skip_serializing_if = "Option::is_none")]
    detached_from: Option<String>,
    /// Whether `fire undo --all` ran (false: there was no state root).
    undone: bool,
    /// What `fire undo --all` printed, when it ran.
    #[serde(skip_serializing_if = "Option::is_none")]
    undo: Option<serde_json::Value>,
    /// The helper, when one is placed: removing it needs an administrator.
    #[serde(skip_serializing_if = "Option::is_none")]
    helper: Option<HelperLeft>,
    /// Whether the state root was removed (`--purge`).
    purged: bool,
    /// Whether the model files were removed with it (`--purge-models`).
    purged_models: bool,
    /// The program files removed (`--remove-program`, Linux and macOS).
    removed: Vec<String>,
    /// What is left to remove, and how.
    left: Vec<String>,
}

/// The helper, as uninstall leaves it.
#[derive(Debug, Serialize)]
struct HelperLeft {
    /// Where it is.
    path: String,
    /// How many effects its ledger says may still be on the machine.
    open: usize,
    /// Whether it may be removed: its ledger holds nothing open.
    may_remove: bool,
}

/// Whether the helper at `place` may go, from what its ledger says, and the sentence that says
/// it. A ledger that cannot be read keeps the helper: what it still holds is not known (spec F04,
/// D-F04-188).
fn helper_left(
    place: &Path,
    ledger: std::io::Result<Vec<fire_types::helper::LedgerLine>>,
) -> (HelperLeft, String) {
    let path = place.display().to_string();
    let (open, said) = match ledger {
        Ok(lines) if lines.is_empty() => (
            0,
            format!(
                "{path}: the installer removes it (install.sh --uninstall, through sudo; \
                 install.ps1 -Uninstall)"
            ),
        ),
        Ok(lines) => (
            lines.len(),
            format!(
                "{path}: kept, because its ledger holds {} change(s) still on this machine",
                lines.len()
            ),
        ),
        Err(error) => {
            let said = format!(
                "{path}: kept, because its ledger could not be read ({error}); an administrator \
                 sees what it holds with `fire-helper --open`"
            );
            return (
                HelperLeft {
                    path,
                    open: 0,
                    may_remove: false,
                },
                said,
            );
        }
    };
    let left = HelperLeft {
        path,
        open,
        may_remove: open == 0,
    };
    (left, said)
}

/// `fire uninstall [--purge] [--purge-models] [--remove-program] [--yes]`.
// The six steps of D-F17-47 in their order, read in one place.
#[allow(clippy::too_many_lines)]
pub(crate) fn run(global: &GlobalArgs, args: &UninstallArgs) -> Result<Report, CliError> {
    if (args.purge || args.purge_models) && !args.yes {
        return Err(CliError::usage(
            "--purge removes the state root — settings, journals, keys, and with --purge-models \
             the model files — and cannot be undone; say so with --yes",
        ));
    }
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(InstallScope::from),
        Os::current(),
        &ProcessEnv,
    )?;
    // At system scope D-F17-47's order with the system service, as an administrator (spec F17,
    // D-F17-71), refused before anything changes.
    let machine = crate::machine::Machine::current();
    if resolved.scope == InstallScope::System {
        machine.require_administrator("an uninstall at system scope")?;
    }
    let root = resolved.root.clone();
    let mut report = UninstallReport {
        root: root.display().to_string(),
        ..UninstallReport::default()
    };

    // 1. The service is stopped, so the lock is free and no server of the root is left
    //    (D-F17-83). A run in progress holds the lock under another purpose: that is a
    //    conflict, and nothing is done.
    if let Ok(LockStatus::Held(Some(holder))) = StateLock::status(&root)
        && holder.purpose != "serve"
    {
        return Err(CliError {
            code: ExitCode::StateLocked,
            message: format!(
                "process {} holds the state root ({}); nothing was uninstalled. Let it finish, \
                 or stop it, and run fire uninstall again",
                holder.pid, holder.purpose
            ),
            holder_pid: Some(holder.pid),
            reason: None,
        });
    }
    let manager = machine.service_manager(&root, resolved.scope);
    let available = manager.available().is_ok();
    let registered = available && manager.status().is_ok_and(|status| status.registered);
    let port = crate::served::asked_port(&root);
    report.service_stopped = service_stopped_first(
        manager.as_ref(),
        registered,
        || {
            matches!(StateLock::status(&root), Ok(LockStatus::Held(_)))
                || crate::served::serves(&root, port)
        },
        STOP_WAIT,
    )?;

    // Before anything is taken back, the machine is detached from its controller, as `fire
    // detach` does it (spec F19, D-F19-26, D-F19-28).
    let initialised = fire_state::inspect(&root)?.initialised;
    if initialised {
        report.detached_from = detached_first(&root)?;
    }

    // 2. What Fire's setups did, taken back. A failure stops here and says what is left.
    if initialised {
        let undo = crate::commands::undo::dispatch(
            global,
            &Command::Undo {
                run: None,
                models: false,
                all: true,
                os_standin: None,
                profile: None,
                headless: true,
            },
        )
        .map_err(|mut error| {
            error.message = format!(
                "fire undo --all stopped: {}; nothing else was uninstalled",
                error.message
            );
            error
        })?;
        report.undone = true;
        report.undo = Some(undo.json);
    }

    // 3. The service's registration.
    if registered && manager.unregister().is_ok() {
        report.service_unregistered = true;
    }
    // 3a. The engines' account, once what it was given under the root is given back (spec F19,
    //     D-F19-61, D-F19-63) — removed only when an install of this root made it, as the
    //     install record says (D-F19-73); one that was there before is kept and said. One the
    //     system keeps is said, and the uninstall goes on.
    if resolved.scope == InstallScope::System {
        let made = initialised && engine_account_made(&root)?;
        match machine.remove_engine_account(&root, made) {
            Ok(AccountAfter::Removed(name)) => {
                report.engine_account_removed = Some(name.to_owned());
                if !args.purge {
                    forget_engine_account(&root)?;
                }
            }
            Ok(AccountAfter::Kept(name)) => report.engine_account_kept = Some(name.to_owned()),
            Ok(AccountAfter::Absent) => {}
            Err(left) => report.left.push(left),
        }
    }

    // 4. The helper: whether it may go. Removing it needs an administrator, which is the
    //    installer's (`--uninstall`, through `sudo`) or the package manager's.
    if let Some(place) = helper_place() {
        let ledger =
            fire_helper::helper_folder().and_then(|folder| fire_helper::Ledger::at(folder).open());
        let (left, said) = helper_left(&place, ledger);
        report.helper = Some(left);
        report.left.push(said);
    }

    // 5. The state root, with --purge; its models and downloads only with --purge-models.
    if args.purge && initialised {
        purge(&root, args.purge_models)?;
        report.purged = true;
        report.purged_models = args.purge_models;
    } else if initialised {
        report.left.push(format!(
            "{}: your state root, kept (fire uninstall --purge --yes removes it)",
            root.display()
        ));
    }

    // 6. The program files.
    let program = std::env::current_exe().unwrap_or_default();
    let found = install::find(&program, Family::this(), None).ok();
    match found.and_then(|found| found.manifest.zip(found.path)) {
        Some((manifest, path)) if args.remove_program && !cfg!(windows) => {
            for file in &manifest.files {
                let target = Path::new(&manifest.dir).join(&file.path);
                if std::fs::remove_file(&target).is_ok() {
                    report.removed.push(target.display().to_string());
                }
            }
            if std::fs::remove_file(&path).is_ok() {
                report.removed.push(path.display().to_string());
            }
        }
        Some((manifest, _)) => report.left.push(format!(
            "{}: the program files; {}",
            manifest.dir,
            if cfg!(windows) {
                "the uninstaller, or install.ps1 -Uninstall, removes them once this command has ended"
            } else {
                "fire uninstall --remove-program, or install.sh --uninstall, removes them"
            }
        )),
        None => report
            .left
            .push("this program: it was not installed by an installer; remove it by hand".to_owned()),
    }

    let mut text = if report.undone {
        String::from("Fire's setups are taken back")
    } else {
        String::from("there was no state root, so there was nothing to take back")
    };
    if let Some(name) = &report.detached_from {
        text = format!("detached from {name}; {text}");
    }
    if report.service_unregistered {
        text.push_str("; the service is removed");
    }
    if let Some(name) = &report.engine_account_removed {
        let _ = write!(text, "; the engines' account {name} is removed");
    }
    if let Some(name) = &report.engine_account_kept {
        let _ = write!(
            text,
            "; the account {name}, which was there before Fire's install, is kept"
        );
    }
    if report.purged {
        let _ = write!(
            text,
            "; the state root is removed{}",
            if report.purged_models {
                ", model files included"
            } else {
                " but for its model files"
            }
        );
    }
    for line in &report.left {
        let _ = write!(text, "\nleft: {line}");
    }
    Ok(Report::new(&report, text))
}

/// Whether an install of the root at `root` made the engines' account, as its install record
/// says (spec F19, D-F19-73). A record that says nothing — one written before the record kept
/// it — made none.
fn engine_account_made(root: &Path) -> Result<bool, CliError> {
    let rel = fire_state::RelPath::new(fire_state::layout::files::INSTALL)?;
    let record: Option<fire_types::InstallRecord> =
        fire_state::StateDir::new(root).read_json(&rel)?;
    Ok(record
        .and_then(|record| record.engine_account)
        .is_some_and(|account| account.made && account.name == fire_engines::account::name()))
}

/// Takes the removed account out of a kept root's install record, under the lock this command
/// takes and gives back (spec F19, D-F19-73).
fn forget_engine_account(root: &Path) -> Result<(), CliError> {
    let dir = fire_state::StateDir::new(root);
    let rel = fire_state::RelPath::new(fire_state::layout::files::INSTALL)?;
    let lock = crate::writer::acquire(root, "uninstall", crate::build_info::VERSION)?;
    if let Some(mut record) = dir.read_json::<fire_types::InstallRecord>(&rel)? {
        record.engine_account = None;
        dir.write_json(&lock, &rel, &record, fire_state::Scrub::Secrets)?;
    }
    Ok(())
}

/// Detaches the machine from its controller before anything else of an uninstall (spec F19,
/// D-F19-28): the act of `fire detach` (D-F19-26) — the controller's keys revoked, the extra
/// address closed, the last line of the log written — under the lock this command takes and
/// gives back. `None`: it was not attached, and nothing is written.
fn detached_first(root: &Path) -> Result<Option<String>, CliError> {
    let dir = fire_state::StateDir::new(root);
    if crate::commands::attach::current(&dir)?.is_none() {
        return Ok(None);
    }
    let lock = crate::writer::acquire(root, "uninstall", crate::build_info::VERSION)?;
    let detached =
        crate::commands::attach::detach(&dir, &lock, fire_types::attachment::ActedBy::Admin)?;
    Ok(detached.map(|attachment| attachment.controller.name))
}

/// How long step 1 waits for a server that is ending.
const STOP_WAIT: Duration = Duration::from_secs(30);

/// Step 1 of D-F17-47, as D-F17-83 completes it: the registered service is stopped, and the
/// uninstall goes on only once nothing serves the root. `serves` says whether a process still
/// holds the root or a server of it still answers — one that has not written holds no lock —
/// and one that is ending is waited for, up to `wait`. Whether the service was stopped; a
/// server that is left refuses the uninstall before anything is taken back.
fn service_stopped_first(
    manager: &dyn ServiceManager,
    registered: bool,
    serves: impl Fn() -> bool,
    wait: Duration,
) -> Result<bool, CliError> {
    let stopped = registered && manager.stop().is_ok();
    let deadline = Instant::now() + wait;
    while serves() {
        if Instant::now() >= deadline {
            return Err(CliError {
                code: ExitCode::StateLocked,
                message: "a Fire server still serves the state root; stop it (`fire service \
                          stop`, `fire stop`, or end `fire serve`) and run fire uninstall again; \
                          nothing was uninstalled"
                    .to_owned(),
                holder_pid: None,
                reason: None,
            });
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    Ok(stopped)
}

/// Removes the state root, but `models/` and `downloads/` unless `models` (D-F17-47).
fn purge(root: &Path, models: bool) -> Result<(), CliError> {
    let entries =
        std::fs::read_dir(root).map_err(|error| fire_state::StateError::io("read", root, error))?;
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !models && matches!(name.as_str(), "models" | "downloads") {
            continue;
        }
        let path = entry.path();
        let removed = if path.is_dir() {
            fire_state::atomic::remove_folder(&path)
        } else {
            std::fs::remove_file(&path)
        };
        removed.map_err(|error| fire_state::StateError::io("remove", &path, error))?;
    }
    if models {
        let _ = std::fs::remove_dir(root);
    }
    Ok(())
}

/// Where the helper is placed, when it is.
fn helper_place() -> Option<PathBuf> {
    fire_helper::placed::system_place()
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .map(|program| program.with_file_name(fire_helper::placed::PROGRAM))
        })
        .filter(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec F04, A-F04-91 (D-F04-188): a helper whose ledger cannot be read is kept, and the
    /// report says why; an empty ledger lets it go, an open one keeps it.
    #[test]
    fn a_helper_whose_ledger_cannot_be_read_is_kept() {
        let place = Path::new("fire-helper");
        let unread = std::io::Error::new(std::io::ErrorKind::PermissionDenied, "denied");
        let (left, said) = helper_left(place, Err(unread));
        assert!(!left.may_remove);
        assert!(said.contains("could not be read"), "{said}");
        let (left, _) = helper_left(place, Ok(Vec::new()));
        assert!(left.may_remove);
    }

    #[test]
    fn purge_keeps_the_models_unless_asked_and_purge_needs_yes() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("state");
        for folder in ["models", "downloads", "runs"] {
            std::fs::create_dir_all(root.join(folder)).unwrap();
        }
        std::fs::write(root.join("models").join("m.gguf"), b"m").unwrap();
        std::fs::write(root.join("config.json"), b"{}").unwrap();
        purge(&root, false).unwrap();
        assert!(root.join("models").join("m.gguf").exists());
        assert!(root.join("downloads").exists());
        assert!(!root.join("runs").exists() && !root.join("config.json").exists());
        purge(&root, true).unwrap();
        assert!(!root.exists());

        let global = GlobalArgs {
            state_dir: Some(tmp.path().join("other")),
            scope: None,
            json: true,
        };
        let Err(error) = run(
            &global,
            &UninstallArgs {
                purge: true,
                purge_models: false,
                remove_program: false,
                yes: false,
            },
        ) else {
            panic!("--purge without --yes was carried out");
        };
        assert_eq!(error.code, ExitCode::Usage);
    }
}

#[cfg(test)]
mod stopping {
    use super::*;
    use fire_update::service::{RecordingServiceManager, ServiceCall, ServiceProgram};

    /// A registered service that runs.
    fn running() -> RecordingServiceManager {
        let manager = RecordingServiceManager::new();
        manager
            .register(&ServiceProgram::serve(
                PathBuf::from("/x/fire"),
                false,
                None,
            ))
            .unwrap();
        manager.start().unwrap();
        manager
    }

    /// Spec F17, D-F17-83 (A-F17-39): a server of the root that still answers after the
    /// service's stop — it holds no lock until it has written — refuses the uninstall, and the
    /// registration is kept.
    #[test]
    fn a_server_left_after_the_services_stop_refuses_the_uninstall() {
        let manager = running();
        let Err(error) = service_stopped_first(&manager, true, || true, Duration::ZERO) else {
            panic!("the uninstall went on beside a server");
        };
        assert_eq!(error.code, ExitCode::StateLocked);
        assert!(
            error.message.contains("nothing was uninstalled"),
            "{}",
            error.message
        );
        assert_eq!(manager.calls().last(), Some(&ServiceCall::Stop));
        assert!(manager.status().unwrap().registered);
    }

    /// A server that is ending is waited for; with no registration nothing is stopped, and a
    /// server someone started still refuses.
    #[test]
    fn the_uninstall_goes_on_once_nothing_serves_the_root() {
        let manager = running();
        let looks = std::cell::Cell::new(0);
        let stopped = service_stopped_first(
            &manager,
            true,
            || {
                looks.set(looks.get() + 1);
                looks.get() < 3
            },
            Duration::from_secs(30),
        )
        .unwrap();
        assert!(stopped);
        assert_eq!(looks.get(), 3);

        let none = RecordingServiceManager::new();
        assert!(!service_stopped_first(&none, false, || false, Duration::ZERO).unwrap());
        assert_eq!(none.calls(), []);
        assert!(service_stopped_first(&none, false, || true, Duration::ZERO).is_err());
    }
}

#[cfg(test)]
mod detaching {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// Spec F19, D-F19-28: an uninstall detaches first; a root that is not attached is left as it
    /// is.
    #[test]
    fn an_uninstall_detaches_the_machine_first() {
        let temp = tempfile::tempdir().unwrap();
        let options = fire_state::InitOptions {
            scope: InstallScope::User,
            version: "0.0.0".to_owned(),
            channel: fire_types::Channel::Edge,
        };
        fire_state::layout::init_guarded(temp.path(), &options, None).unwrap();
        assert_eq!(detached_first(temp.path()).unwrap(), None);
        let dir = fire_state::StateDir::new(temp.path());
        {
            let lock = crate::writer::acquire(temp.path(), "test", "0.0.0").unwrap();
            let request = fire_types::AttachmentRequest {
                controller: fire_types::attachment::Controller {
                    name: "a controller".to_owned(),
                },
                labels: fire_types::attachment::Labels::new(),
                policy: fire_types::ControllerPolicy::default(),
                telemetry_to_controller: None,
                listen_extra: None,
            };
            crate::commands::attach::attach(
                &dir,
                &lock,
                &request,
                fire_types::attachment::ActedBy::Admin,
            )
            .unwrap();
        }
        assert_eq!(
            detached_first(temp.path()).unwrap().as_deref(),
            Some("a controller")
        );
        assert!(crate::commands::attach::current(&dir).unwrap().is_none());
        let lines = fire_state::attachment::lines(&dir).unwrap();
        assert_eq!(
            lines.last().unwrap().op,
            fire_types::attachment::AttachmentOp::Detach
        );
    }
}
