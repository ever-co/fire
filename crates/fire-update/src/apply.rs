// SPDX-License-Identifier: Apache-2.0
//! Applying a release (spec F17, D-F17-38 … D-F17-42): verified again, staged, run once, the
//! root's documents kept when the layout rises, swapped, recorded. With a registered service the
//! new release then goes on probation (D-F17-41); without one the preflight was the whole check.

use std::path::{Path, PathBuf};

use fire_state::{RelPath, StateDir, StateLock};
use fire_types::{
    ArtifactKind, InstallManifest, InstallMethod, InstalledFile, ReleaseManifest, ReleaseTrust,
    ServiceId, Timestamp, UpdateHistoryLine, UpdateOutcome, WatchState,
};

use crate::error::{Reason, Result, UpdateError};
use crate::install::{Family, Found};
use crate::preflight::{self, Expect, ProgramRunner};
use crate::records;
use crate::register::placed_name;
use crate::release::{self, Standing, SystemFacts, Trusting, Verified};
use crate::source::ReleaseSource;
use crate::swap::{self, Files, Replacement, SwapRequest};

/// The root's top-level documents a layout rise keeps for a rollback (D-F17-42).
pub const ROOT_DOCUMENTS: [&str; 6] = [
    "fire.json",
    "config.json",
    "active.json",
    "keys.json",
    "ownership.jsonl",
    "secrets.json",
];

/// What applying is asked.
#[derive(Debug, Clone, Copy)]
pub struct ApplyRequest<'a> {
    /// The channel followed.
    pub channel: fire_types::Channel,
    /// The keys, and `--unsigned`.
    pub trusting: Trusting<'a>,
    /// The version running.
    pub running_version: &'a str,
    /// The target this program was built for.
    pub target: &'a str,
    /// The root's layout now.
    pub root_layout: u32,
    /// This system's facts.
    pub facts: &'a SystemFacts,
    /// A release that raises the layout may be applied.
    pub allow_layout: bool,
    /// A release that is not newer may be applied.
    pub downgrade: bool,
    /// The sequence the person was shown, when the request names one.
    pub sequence: Option<u64>,
    /// The system whose rules apply.
    pub family: Family,
    /// Whether a per-user service is registered: the new release then goes on probation.
    pub service: bool,
    /// `updates.health_timeout_seconds`.
    pub health_timeout_seconds: u32,
    /// The services that were `ready` before the swap, each of which must be ready again before the
    /// watchdog commits (D-F17-41, D-F17-81): the server's, which serves them. None from the command line.
    pub ready: &'a [ServiceId],
}

/// How an apply ended.
#[derive(Debug, Clone, PartialEq)]
pub enum Applied {
    /// The running release is the newest.
    UpToDate,
    /// Swapped and committed: no service watches it, the preflight was the check. A server
    /// started by hand must be restarted.
    Committed {
        /// The version that ran before.
        from: String,
        /// The version installed.
        to: String,
    },
    /// Swapped; the watchdog decides (D-F17-41).
    Probation(WatchState),
}

/// Applies the newest release of the channel from `source` to the install `found`.
#[allow(clippy::too_many_arguments)]
pub fn apply(
    source: &dyn ReleaseSource,
    dir: &StateDir,
    lock: &StateLock,
    found: &Found,
    request: &ApplyRequest<'_>,
    runner: &dyn ProgramRunner,
    files: &dyn Files,
) -> Result<Applied> {
    let manifest = updatable(found)?;
    let floor = records::floors(dir)?.floor(request.channel);
    let pointer = match source.pointer(request.channel)? {
        Some(bytes) => Some(release::read_pointer(&bytes, request.channel)?),
        None => None,
    };
    let tag = pointer.as_ref().map_or("", |p| p.tag.as_str()).to_owned();
    let bytes = source.fetch(&tag, "release.json", release::DOCUMENT_MAX_BYTES)?;
    let verified =
        release::read_release(&bytes, pointer.as_ref(), request.channel, request.trusting)?;
    let document = &verified.document;
    if let Some(asked) = request.sequence
        && asked != document.sequence
    {
        return Err(UpdateError::refused(
            Reason::ReleasePointerMismatch,
            format!(
                "release {asked} was asked for and the channel's newest is {}; check again",
                document.sequence
            ),
        ));
    }
    if release::against_floor(document, floor, Some(manifest.sequence))? == Standing::UpToDate
        && !request.downgrade
    {
        return Ok(Applied::UpToDate);
    }
    if verified.trust == ReleaseTrust::Verified {
        records::raise_floor(dir, lock, request.channel, document.sequence)?;
    }
    release::against_running(document, request.running_version, request.downgrade)?;
    release::minimum_os(document, request.facts)?;
    if document.layout() > request.root_layout && !request.allow_layout {
        return Err(UpdateError::refused(
            Reason::LayoutNotAllowed,
            format!(
                "release {} changes the state root's layout ({} to {}); it is applied only when \
                 you ask for it (`fire update --allow-layout`), and can be rolled back",
                document.version,
                request.root_layout,
                document.layout()
            ),
        ));
    }
    let kinds = kinds(manifest.method, request.family);
    let listed = release::files_for(document, request.target, &kinds)?;

    // What the update before this one left: the aside programs (Windows) and its previous
    // release, kept until this one commits.
    remove_aside(Path::new(&manifest.dir));
    let result = carry_out(
        source, dir, lock, manifest, request, &verified, &tag, &listed, runner, files,
    );
    let _ = crate::stage::clear(dir, document.sequence);
    if matches!(result, Ok(Applied::Committed { .. })) {
        prune_previous(dir, request.running_version);
    }
    let outcome = match &result {
        Ok(Applied::Committed { .. }) => Some((UpdateOutcome::Committed, None)),
        Err(UpdateError::Refused {
            reason: Reason::PreflightFailed,
            ..
        }) => Some((
            UpdateOutcome::PreflightFailed,
            Some(Reason::PreflightFailed),
        )),
        Err(UpdateError::Refused { reason, .. }) => Some((UpdateOutcome::Refused, Some(*reason))),
        // Up to date or on probation: the watchdog writes the line; a state error is no attempt.
        Ok(_) | Err(UpdateError::State(_)) => None,
    };
    if let Some((outcome, reason)) = outcome {
        records::append_history(
            dir,
            lock,
            &history_line(
                manifest,
                document,
                verified.trust,
                outcome,
                reason,
                request.running_version,
            ),
        )?;
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn carry_out(
    source: &dyn ReleaseSource,
    dir: &StateDir,
    lock: &StateLock,
    manifest: &InstallManifest,
    request: &ApplyRequest<'_>,
    verified: &Verified<ReleaseManifest>,
    tag: &str,
    listed: &[fire_types::ReleaseArtifact],
    runner: &dyn ProgramRunner,
    files: &dyn Files,
) -> Result<Applied> {
    let document = &verified.document;
    let staged = crate::stage::stage(source, dir, lock, tag, document.sequence, listed)?;
    let cli = listed
        .iter()
        .find(|a| a.kind == ArtifactKind::Cli)
        .map(|a| staged.join(&a.file))
        .unwrap_or_default();
    preflight::preflight(
        runner,
        &cli,
        dir.root(),
        &Expect {
            version: document.version.clone(),
            commit: document.commit.clone(),
            target: request.target.to_owned(),
        },
    )?;

    let previous = dir.ensure_dir(
        lock,
        &RelPath::new(&format!(
            "{}/{}",
            records::PREVIOUS,
            request.running_version
        ))?,
    )?;
    let root_kept = document.layout() > request.root_layout;
    if root_kept {
        keep_root(dir.root(), &previous.join("root"))?;
    }
    let program = Path::new(&manifest.dir).join(
        manifest
            .files
            .iter()
            .find(|f| f.kind == ArtifactKind::Cli)
            .map_or("fire", |f| f.path.as_str()),
    );
    let replacements: Vec<Replacement> = listed
        .iter()
        .map(|artifact| Replacement {
            name: placed_name(artifact.kind, &program, request.family),
            staged: staged.join(&artifact.file),
        })
        .collect();
    swap::swap(
        files,
        &SwapRequest {
            folder: Path::new(&manifest.dir),
            replacements: &replacements,
            previous: &previous,
            sequence: document.sequence,
            running_version: request.running_version,
            family: request.family,
        },
    )?;

    // The manifest names the new release and its digests.
    let mut updated = manifest.clone();
    updated.version.clone_from(&document.version);
    updated.sequence = document.sequence;
    updated.channel = document.channel;
    updated.trust = verified.trust;
    updated.installed_at = Timestamp::now();
    updated.files = listed
        .iter()
        .map(|artifact| InstalledFile {
            kind: artifact.kind,
            path: placed_name(artifact.kind, &program, request.family),
            sha256: artifact.sha256.clone(),
        })
        .collect();
    // The manifest of the release that ran before, for a rollback to put back (D-F17-41).
    crate::register::write_json(&previous.join(crate::install::MANIFEST), manifest)?;
    write_manifest_beside(&updated, dir, request.family)?;

    if request.service {
        let now = Timestamp::now();
        let deadline = Timestamp::from_unix_millis(
            i64::try_from(now.unix_millis()).unwrap_or(0)
                + i64::from(request.health_timeout_seconds) * 1000,
        )
        .unwrap_or(now);
        let watch = WatchState {
            schema_version: fire_types::SCHEMA_VERSION,
            sequence: document.sequence,
            channel: document.channel,
            from: request.running_version.to_owned(),
            to: document.version.clone(),
            trust: verified.trust,
            started: now,
            deadline,
            ready: request.ready.to_vec(),
            root_kept,
        };
        records::set_watch(dir, lock, Some(&watch))?;
        return Ok(Applied::Probation(watch));
    }
    Ok(Applied::Committed {
        from: request.running_version.to_owned(),
        to: document.version.clone(),
    })
}

/// Removes the programs a Windows swap renamed aside (`.<name>.<version>.old`): the next start
/// after a commit, when none of them runs any more (D-F17-40). One that is still in use stays
/// for the next time.
pub fn remove_aside(folder: &Path) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.filter_map(std::result::Result::ok) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') && Path::new(&name).extension().is_some_and(|e| e == "old") {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// Keeps one previous release: the one this update replaced (Q-F17-10).
fn prune_previous(dir: &StateDir, keep: &str) {
    let Ok(rel) = RelPath::new(records::PREVIOUS) else {
        return;
    };
    let Ok(entries) = std::fs::read_dir(dir.path(&rel)) else {
        return;
    };
    for entry in entries.filter_map(std::result::Result::ok) {
        // A release that cannot go now goes at the next update's pruning.
        if entry.file_name().to_string_lossy() != keep {
            let _ = fire_state::atomic::remove_folder(&entry.path());
        }
    }
}

/// The install, when its method lets Fire update it and its folder is the person's to write.
fn updatable(found: &Found) -> Result<&InstallManifest> {
    let Some(manifest) = &found.manifest else {
        return Err(UpdateError::refused(
            Reason::InstallNotUpdatable,
            "this Fire was not installed by an installer (no install manifest): it does not \
             update itself; install it with the one-line installer",
        ));
    };
    if !matches!(
        manifest.method,
        InstallMethod::Script | InstallMethod::Desktop
    ) {
        return Err(UpdateError::refused(
            Reason::InstallNotUpdatable,
            format!(
                "this Fire was installed by a {}: update it the same way",
                if manifest.method == InstallMethod::Package {
                    "package manager"
                } else {
                    "hand"
                }
            ),
        ));
    }
    if !found.summary().writable {
        return Err(UpdateError::refused(
            Reason::InstallNotWritable,
            format!(
                "{} cannot be written with your rights; Fire does not ask for an administrator \
                 to update itself: run the installer again",
                manifest.dir
            ),
        ));
    }
    Ok(manifest)
}

/// The programs a method replaces on a system (D-F17-40, D-F17-44): on Windows `fire.exe`, the
/// helper beside it and the launcher; on Linux and macOS `fire` alone — the helper sits at the
/// system's place, and an update never touches it.
pub fn kinds(method: InstallMethod, family: Family) -> Vec<ArtifactKind> {
    let mut kinds = vec![ArtifactKind::Cli];
    if family == Family::Windows {
        kinds.push(ArtifactKind::Helper);
        kinds.push(ArtifactKind::Launcher);
        if method == InstallMethod::Desktop {
            kinds.push(ArtifactKind::Desktop);
        }
    }
    kinds
}

/// Copies the root's top-level documents to `into` (D-F17-42); `secrets.json` keeps its
/// owner-only mode.
pub fn keep_root(root: &Path, into: &Path) -> Result<()> {
    std::fs::create_dir_all(into).map_err(|e| fire_state::StateError::io("create", into, e))?;
    for name in ROOT_DOCUMENTS {
        let from = root.join(name);
        if from.is_file() {
            let to = into.join(name);
            std::fs::copy(&from, &to).map_err(|e| fire_state::StateError::io("copy", &from, e))?;
        }
    }
    Ok(())
}

/// Puts the documents kept by [`keep_root`] back, byte for byte.
pub fn restore_root(kept: &Path, root: &Path) -> Result<()> {
    for name in ROOT_DOCUMENTS {
        let from = kept.join(name);
        if from.is_file() {
            let to = root.join(name);
            std::fs::copy(&from, &to).map_err(|e| fire_state::StateError::io("copy", &from, e))?;
        }
    }
    Ok(())
}

fn write_manifest_beside(manifest: &InstallManifest, dir: &StateDir, family: Family) -> Result<()> {
    let program: PathBuf = Path::new(&manifest.dir).join(
        manifest
            .files
            .iter()
            .find(|f| f.kind == ArtifactKind::Cli)
            .map_or("fire", |f| f.path.as_str()),
    );
    let path = crate::install::beside(&program, family)
        .filter(|path| path.is_file())
        .map_or_else(
            || RelPath::new(records::INSTALL).map(|rel| dir.path(&rel)),
            Ok,
        )?;
    crate::register::write_json(&path, manifest)
}

/// Puts the release that ran before back (D-F17-41, step 5): its programs from
/// `update/previous/<from>/` into the install's folder, its install manifest, and the root's
/// documents when they were kept. The caller holds the lock and has stopped the service.
pub fn roll_back(
    dir: &StateDir,
    watch: &WatchState,
    family: Family,
    files: &dyn Files,
) -> std::result::Result<(), String> {
    let previous = RelPath::new(&format!("{}/{}", records::PREVIOUS, watch.from))
        .map(|rel| dir.path(&rel))
        .map_err(|error| error.to_string())?;
    let manifest: InstallManifest = std::fs::read(previous.join(crate::install::MANIFEST))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| format!("{} keeps no install manifest", previous.display()))?;
    let replacements: Vec<Replacement> = manifest
        .files
        .iter()
        .filter(|file| previous.join(&file.path).is_file())
        .map(|file| Replacement {
            name: file.path.clone(),
            staged: previous.join(&file.path),
        })
        .collect();
    if replacements.is_empty() {
        return Err(format!("{} keeps no program", previous.display()));
    }
    // What failed is kept beside, for a look, until the next update clears `update/`.
    let failed = previous.parent().map_or_else(
        || previous.join("failed"),
        |p| p.join(format!("failed-{}", watch.to)),
    );
    swap::restore(
        files,
        &SwapRequest {
            folder: Path::new(&manifest.dir),
            replacements: &replacements,
            previous: &failed,
            sequence: watch.sequence,
            running_version: &watch.to,
            family,
        },
    )
    .map_err(|error| error.to_string())?;
    write_manifest_beside(&manifest, dir, family).map_err(|error| error.to_string())?;
    if watch.root_kept {
        restore_root(&previous.join("root"), dir.root()).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn history_line(
    manifest: &InstallManifest,
    release: &ReleaseManifest,
    trust: ReleaseTrust,
    outcome: UpdateOutcome,
    reason: Option<Reason>,
    running: &str,
) -> UpdateHistoryLine {
    UpdateHistoryLine {
        at: Timestamp::now(),
        from: running.to_owned(),
        to: release.version.clone(),
        sequence: release.sequence,
        channel: release.channel,
        trust,
        method: manifest.method,
        outcome,
        reason: reason.map(|reason| reason.as_str().to_owned()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{KeyRole, Keyring};
    use crate::preflight::Outcome;
    use crate::release::tests::{TARGET, key, release, sign_release};
    use crate::source::FolderSource;
    use crate::swap::RealFiles;
    use fire_types::{Channel, InstallScope};
    use std::time::Duration;

    const CONFIG: &[u8] = b"{\"listen\":\"127.0.0.1:3473\"}\n";

    /// A preflight that answers as the staged program would, with the exit code it is told.
    struct Preflight(Option<i32>);

    impl ProgramRunner for Preflight {
        fn run(&self, _program: &Path, args: &[String], _deadline: Duration) -> Outcome {
            let version = &args[5];
            Outcome::Exited {
                code: self.0,
                stdout: format!(
                    r#"{{"version":"{version}","commit":"000000000000","target":"{TARGET}","ready":true}}"#
                ),
            }
        }
    }

    struct Setup {
        _tmp: tempfile::TempDir,
        dir: StateDir,
        lock: StateLock,
        found: Found,
        program: PathBuf,
        release_dir: PathBuf,
    }

    /// An install of release 10 by the script, and a folder holding release 12.
    fn setup(layout: Option<u32>) -> Setup {
        let tmp = tempfile::tempdir().unwrap();
        let family = Family::this();
        let bin = tmp.path().join("inst").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let program = bin.join(if family == Family::Windows {
            "fire.exe"
        } else {
            "fire"
        });
        std::fs::write(&program, b"release 10").unwrap();
        let manifest = InstallManifest {
            schema_version: 1,
            method: InstallMethod::Script,
            scope: InstallScope::User,
            channel: fire_types::Channel::Edge,
            version: "0.7.0-edge.10".to_owned(),
            sequence: 10,
            trust: ReleaseTrust::Verified,
            installed_at: Timestamp::now(),
            dir: bin.to_string_lossy().into_owned(),
            files: vec![InstalledFile {
                kind: ArtifactKind::Cli,
                path: program.file_name().unwrap().to_string_lossy().into_owned(),
                sha256: crate::release::sha256_hex(b"release 10"),
            }],
            helper: None,
            service: None,
            extra: std::collections::BTreeMap::new(),
        };
        let manifest_path = crate::install::beside(&program, family).unwrap();
        crate::register::write_json(&manifest_path, &manifest).unwrap();
        let found = crate::install::find(&program, family, None).unwrap();

        let release_dir = tmp.path().join("release");
        std::fs::create_dir_all(&release_dir).unwrap();
        let mut doc = release(Channel::Edge, 12, "0.7.0-edge.12");
        doc.artifacts[0].file = format!("fire-{TARGET}");
        doc.artifacts[0].bytes = 10;
        doc.artifacts[0].sha256 = crate::release::sha256_hex(b"release 12");
        doc.layout_version = layout;
        sign_release(&mut doc, 1);
        std::fs::write(release_dir.join(format!("fire-{TARGET}")), b"release 12").unwrap();
        std::fs::write(
            release_dir.join("release.json"),
            serde_json::to_vec_pretty(&doc).unwrap(),
        )
        .unwrap();

        let root = tmp.path().join("state");
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("config.json"), CONFIG).unwrap();
        let lock = StateLock::acquire(&root, "test", "0").unwrap();
        Setup {
            dir: StateDir::new(&root),
            lock,
            found,
            program,
            release_dir,
            _tmp: tmp,
        }
    }

    fn request<'a>(keys: &'a Keyring, facts: &'a SystemFacts) -> ApplyRequest<'a> {
        ApplyRequest {
            channel: Channel::Edge,
            trusting: Trusting {
                keys,
                allow_unsigned: false,
            },
            running_version: "0.7.0-edge.10",
            target: TARGET,
            root_layout: 1,
            facts,
            allow_layout: false,
            downgrade: false,
            sequence: None,
            family: Family::this(),
            service: false,
            health_timeout_seconds: 300,
            ready: &[],
        }
    }

    fn development() -> Keyring {
        Keyring::of(vec![key(1, KeyRole::Dev)], true)
    }

    #[test]
    fn a_release_that_passes_its_preflight_is_swapped_and_recorded() {
        let s = setup(None);
        let keys = development();
        let facts = SystemFacts::default();
        let source = FolderSource::new(&s.release_dir);
        let applied = apply(
            &source,
            &s.dir,
            &s.lock,
            &s.found,
            &request(&keys, &facts),
            &Preflight(Some(0)),
            &RealFiles,
        )
        .unwrap();
        assert_eq!(
            applied,
            Applied::Committed {
                from: "0.7.0-edge.10".to_owned(),
                to: "0.7.0-edge.12".to_owned()
            }
        );
        assert_eq!(std::fs::read(&s.program).unwrap(), b"release 12");
        let found = crate::install::find(&s.program, Family::this(), None).unwrap();
        let manifest = found.manifest.unwrap();
        assert_eq!(
            (manifest.sequence, manifest.trust),
            (12, ReleaseTrust::Development)
        );
        let history = records::history(&s.dir).unwrap();
        assert_eq!(history.last().unwrap().outcome, UpdateOutcome::Committed);
        // The previous release is kept, and the staged files are gone.
        let previous = s
            .dir
            .root()
            .join("update")
            .join("previous")
            .join("0.7.0-edge.10")
            .join(s.program.file_name().unwrap());
        assert_eq!(std::fs::read(previous).unwrap(), b"release 10");
        assert!(!crate::stage::staged_dir(&s.dir, 12).unwrap().exists());
    }

    #[test]
    fn a_release_whose_preflight_fails_changes_nothing_in_the_install_folder() {
        let s = setup(None);
        let keys = development();
        let facts = SystemFacts::default();
        let source = FolderSource::new(&s.release_dir);
        let error = apply(
            &source,
            &s.dir,
            &s.lock,
            &s.found,
            &request(&keys, &facts),
            &Preflight(Some(1)),
            &RealFiles,
        )
        .unwrap_err();
        assert_eq!(error.reason(), Some(Reason::PreflightFailed));
        assert_eq!(std::fs::read(&s.program).unwrap(), b"release 10");
        let history = records::history(&s.dir).unwrap();
        assert_eq!(
            history.last().unwrap().outcome,
            UpdateOutcome::PreflightFailed
        );
        assert!(records::refused(&history).contains(&(Channel::Edge, 12)));
    }

    #[test]
    fn a_raised_layout_needs_asking_and_its_documents_come_back_byte_for_byte() {
        let s = setup(Some(2));
        let keys = development();
        let facts = SystemFacts::default();
        let source = FolderSource::new(&s.release_dir);
        let asked = request(&keys, &facts);
        let error = apply(
            &source,
            &s.dir,
            &s.lock,
            &s.found,
            &asked,
            &Preflight(Some(0)),
            &RealFiles,
        )
        .unwrap_err();
        assert_eq!(error.reason(), Some(Reason::LayoutNotAllowed));
        assert_eq!(std::fs::read(&s.program).unwrap(), b"release 10");

        let allowed = ApplyRequest {
            allow_layout: true,
            ..asked
        };
        apply(
            &source,
            &s.dir,
            &s.lock,
            &s.found,
            &allowed,
            &Preflight(Some(0)),
            &RealFiles,
        )
        .unwrap();
        let kept = s
            .dir
            .root()
            .join("update")
            .join("previous")
            .join("0.7.0-edge.10")
            .join("root");
        assert_eq!(std::fs::read(kept.join("config.json")).unwrap(), CONFIG);
        // A migration changed the document; a rollback puts it back byte for byte.
        std::fs::write(s.dir.root().join("config.json"), b"{}").unwrap();
        restore_root(&kept, s.dir.root()).unwrap();
        assert_eq!(
            std::fs::read(s.dir.root().join("config.json")).unwrap(),
            CONFIG
        );
    }

    #[test]
    fn with_a_service_the_release_goes_on_probation_and_a_rollback_puts_the_previous_back() {
        let s = setup(Some(2));
        let keys = development();
        let facts = SystemFacts::default();
        let source = FolderSource::new(&s.release_dir);
        let ready: Vec<ServiceId> = vec!["svc_01JD3W5N8Q0000000000000000".parse().unwrap()];
        let asked = ApplyRequest {
            service: true,
            allow_layout: true,
            ready: &ready,
            ..request(&keys, &facts)
        };
        let applied = apply(
            &source,
            &s.dir,
            &s.lock,
            &s.found,
            &asked,
            &Preflight(Some(0)),
            &RealFiles,
        )
        .unwrap();
        let Applied::Probation(watch) = applied else {
            panic!("{applied:?}")
        };
        assert_eq!(records::watch(&s.dir).unwrap(), Some(watch.clone()));
        assert!(watch.root_kept);
        // What was ready before the swap must be ready again before a commit (D-F17-81).
        assert_eq!(watch.ready, ready);
        assert_eq!(std::fs::read(&s.program).unwrap(), b"release 12");
        // No history line yet: the watchdog writes how the probation ended.
        assert_eq!(records::history(&s.dir).unwrap(), []);

        std::fs::write(s.dir.root().join("config.json"), b"{}").unwrap();
        roll_back(&s.dir, &watch, Family::this(), &RealFiles).unwrap();
        assert_eq!(std::fs::read(&s.program).unwrap(), b"release 10");
        let found = crate::install::find(&s.program, Family::this(), None).unwrap();
        assert_eq!(found.manifest.unwrap().sequence, 10);
        assert_eq!(
            std::fs::read(s.dir.root().join("config.json")).unwrap(),
            CONFIG
        );
    }

    #[test]
    fn a_package_or_an_install_without_a_manifest_is_not_updated() {
        let s = setup(None);
        let mut package = s.found.clone();
        if let Some(manifest) = package.manifest.as_mut() {
            manifest.method = InstallMethod::Package;
        }
        let keys = development();
        let facts = SystemFacts::default();
        let source = FolderSource::new(&s.release_dir);
        for found in [
            package,
            Found {
                manifest: None,
                path: None,
            },
        ] {
            let error = apply(
                &source,
                &s.dir,
                &s.lock,
                &found,
                &request(&keys, &facts),
                &Preflight(Some(0)),
                &RealFiles,
            )
            .unwrap_err();
            assert_eq!(error.reason(), Some(Reason::InstallNotUpdatable));
        }
    }
}
