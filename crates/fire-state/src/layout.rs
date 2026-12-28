// SPDX-License-Identifier: Apache-2.0
//! The layout of the state root and its version (spec F01, D-F01-12).
//!
//! ```text
//! <state root>/
//!   fire.json          install record
//!   config.json        settings
//!   admin.token        control-plane token, owner-only
//!   lock, lock.json    the single-writer lock and who holds it
//!   ownership.jsonl    everything Fire created or changed
//!   runs/<run_id>/     run.json, plan.json, journal.jsonl, undo.jsonl, logs/, backup/
//!   services/<id>/     service.json, pid.json or container.json, logs/ (spec F10)
//!   jobs/<job_id>/     job.json, output: a job the model endpoint keeps (spec F11, D-F11-47)
//!   tmp/               scratch space
//! ```
//!
//! Every other folder of the layout is created by the feature that first needs it.

use std::fs;
use std::path::Path;

use fire_types::{
    Channel, Config, InstallRecord, InstallScope, MachineId, OwnedKind, OwnershipChange,
    OwnershipRecord, SCHEMA_VERSION, Timestamp,
};

use crate::{OwnershipManifest, RelPath, Result, Scrub, StateDir, StateError, StateLock, token};

/// The version of the layout this binary writes.
pub const LAYOUT_VERSION: u32 = 1;

/// The names of the files and folders directly under the state root.
pub mod files {
    /// The install record.
    pub const INSTALL: &str = "fire.json";
    /// Settings.
    pub const CONFIG: &str = "config.json";
    /// The control-plane token.
    pub const ADMIN_TOKEN: &str = "admin.token";
    /// The headless secret store.
    pub const SECRETS: &str = "secrets.json";
    /// The attachment to a controller (spec F19, D-F19-2). Absent: not attached.
    pub const ATTACHMENT: &str = "attachment.json";
    /// One line per act of attaching, changing, rotating and detaching (spec F19, D-F19-9).
    pub const ATTACHMENTS_LOG: &str = "attachments.jsonl";
    /// The file the single-writer lock is held on.
    pub const LOCK: &str = "lock";
    /// Who holds the lock.
    pub const LOCK_HOLDER: &str = "lock.json";
    /// The ownership manifest.
    pub const OWNERSHIP: &str = "ownership.jsonl";
    /// What is set up: which instance serves which model (spec F11, §3.1). Written by a
    /// run's publish step, read by `fire serve`.
    pub const ACTIVE: &str = "active.json";
    /// What was measured on this machine, in the form the estimator reads (spec F06,
    /// D-F06-37): a document a run replaces whole, with `restore_file` as its inverse.
    pub const CALIBRATION: &str = "machine/calibration.json";
    /// What the tunings of this machine kept, by key (spec F06, D-F06-110): a document a run
    /// replaces whole, with `restore_file` as its inverse.
    pub const TUNED: &str = "machine/tuned.json";
    /// What a benchmark measured: a record file, one row per line, that only grows (spec
    /// F01, D-F01-31; spec F06, D-F06-29).
    pub const BENCH_RESULTS: &str = "bench/results.jsonl";
    /// One folder per run.
    pub const RUNS: &str = "runs";
    /// One folder per job the model endpoint keeps for a model that answers later (spec F11,
    /// D-F11-47): `jobs/<job_id>/job.json` and its `output`, readable by their owner only.
    /// Created by the router when it makes the first job; removed by `fire uninstall`, never by
    /// `fire undo` (a job is not an effect of a run).
    pub const JOBS: &str = "jobs";
    /// A job's record, in its folder (`fire_types::JobRecord`).
    pub const JOB_RECORD: &str = "job.json";
    /// A job's output, in its folder.
    pub const JOB_OUTPUT: &str = "output";
    /// What a run's tuning tried and kept, in the run's folder (spec F06, D-F06-32): replaced
    /// whole after every configuration.
    pub const TUNING: &str = "tuning.json";
    /// Scratch space.
    pub const TMP: &str = "tmp";
    /// Local telemetry (spec F18, §3.2): record files of the lock holder, never sent.
    pub const TELEMETRY: &str = "telemetry";
    /// One `Sample` per tick, by UTC day: `telemetry/samples/<yyyy-mm-dd>.jsonl`.
    pub const TELEMETRY_SAMPLES: &str = "telemetry/samples";
    /// One `Minute` per minute, by UTC day: `telemetry/minutes/<yyyy-mm-dd>.jsonl`.
    pub const TELEMETRY_MINUTES: &str = "telemetry/minutes";
    /// `TelemetryEvent` lines, by UTC day: `telemetry/events/<yyyy-mm-dd>.jsonl`.
    pub const TELEMETRY_EVENTS: &str = "telemetry/events";
    /// One `Receipt` per exchange with the stats ingest (spec F18, D-F18-14).
    pub const SHARE_RECEIPTS: &str = "telemetry/shared/receipts.jsonl";
    /// The sender's state: its last attempt, its back-off, the records exchanged for good.
    pub const SHARE_STATE: &str = "telemetry/shared/state.json";
}

/// What a state root looks like, read without the lock.
#[derive(Debug, Clone, PartialEq)]
pub struct Inspection {
    /// The folder exists.
    pub exists: bool,
    /// The install record is present and readable.
    pub initialised: bool,
    /// The layout version from the install record.
    pub layout_version: Option<u32>,
    /// The install record.
    pub install: Option<InstallRecord>,
}

/// What a new state root is created with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InitOptions {
    /// Install scope.
    pub scope: InstallScope,
    /// Version of Fire that creates the root.
    pub version: String,
    /// Release channel.
    pub channel: Channel,
}

/// What [`init`] did.
#[derive(Debug, Clone, PartialEq)]
pub struct InitOutcome {
    /// `false` when the root was already initialised and nothing changed.
    pub created: bool,
    /// The install record of the root.
    pub install: InstallRecord,
}

/// Looks at the state root at `root`. Never writes.
pub fn inspect(root: &Path) -> Result<Inspection> {
    let exists = root.is_dir();
    let install: Option<InstallRecord> = if exists {
        StateDir::new(root).read_json(&rel(files::INSTALL)?)?
    } else {
        None
    };
    Ok(Inspection {
        exists,
        initialised: install.is_some(),
        layout_version: install.as_ref().map(|install| install.layout_version),
        install,
    })
}

/// Creates the state root at `root`, or completes one that a crash left half-made.
///
/// Initialising a root that is already initialised changes nothing and succeeds. The install
/// record is written last, so its presence means the root is complete.
pub fn init(root: &Path, options: &InitOptions) -> Result<InitOutcome> {
    init_guarded(root, options, None)
}

/// [`init`], with what keeps a system root to its owner (spec F01, D-F01-32).
///
/// At system scope the root is given its owner-only access before anything is written in it,
/// and checked when it is complete; a root that grants anyone else a right is
/// [`StateError::AccessTooWide`]. On Linux and macOS `guard` may be `None`: the folder's mode
/// is the rule ([`crate::OwnerOnlyModes`]). On Windows it is the access list `fire-helper`
/// writes, and without one system scope stays unsupported.
///
/// At user scope a `guard` gives the root its access only when this call creates the root's
/// folder, before anything is written in it, and nothing is checked: a folder that existed
/// keeps the access it has (spec F01, D-F01-36).
pub fn init_guarded(
    root: &Path,
    options: &InitOptions,
    guard: Option<&dyn crate::AccessGuard>,
) -> Result<InitOutcome> {
    if options.scope != InstallScope::System {
        let fresh = !root.exists();
        create_root(root)?;
        if let (true, Some(guard)) = (fresh, guard) {
            guard.make(root)?;
        }
        return init_root(root, options);
    }
    #[cfg(unix)]
    let modes = crate::OwnerOnlyModes;
    #[cfg(unix)]
    let guard: Option<&dyn crate::AccessGuard> = guard.or(Some(&modes));
    let Some(guard) = guard else {
        return Err(StateError::Unsupported {
            what: "system scope on Windows",
            reason: "files in the system-wide folder are readable by every local user until the \
                     owner-only access list is given to the folder (spec F01, D-F01-32)",
        });
    };
    create_root(root)?;
    guard.make(root)?;
    let outcome = init_root(root, options)?;
    guard.check(root)?;
    Ok(outcome)
}

/// The root's folders and documents, whatever its scope.
fn init_root(root: &Path, options: &InitOptions) -> Result<InitOutcome> {
    create_root(root)?;
    let lock = StateLock::acquire(root, "init", &options.version)?;

    if let Some(install) = inspect(root)?.install {
        if install.layout_version > LAYOUT_VERSION {
            return Err(StateError::NewerLayout {
                found: install.layout_version,
                supported: LAYOUT_VERSION,
            });
        }
        return Ok(InitOutcome {
            created: false,
            install,
        });
    }

    let dir = StateDir::new(root);
    let manifest = OwnershipManifest::new(&dir);
    let own = |kind: OwnedKind, target: &str| {
        let record = OwnershipRecord::new(None, kind, target, OwnershipChange::Created);
        manifest.append(&lock, &record)
    };

    for folder in [files::RUNS, files::TMP] {
        let folder_rel = rel(folder)?;
        if !dir.exists(&folder_rel) {
            dir.ensure_dir(&lock, &folder_rel)?;
            own(OwnedKind::Dir, folder)?;
        }
    }
    let config_rel = rel(files::CONFIG)?;
    if !dir.exists(&config_rel) {
        let config = Config::for_scope(options.scope);
        dir.write_json(&lock, &config_rel, &config, Scrub::Secrets)?;
        own(OwnedKind::File, files::CONFIG)?;
    }
    if token::create(&dir, &lock)? {
        own(OwnedKind::File, files::ADMIN_TOKEN)?;
    }

    let install = InstallRecord {
        schema_version: SCHEMA_VERSION,
        layout_version: LAYOUT_VERSION,
        scope: options.scope,
        version: options.version.clone(),
        channel: options.channel,
        machine_id: MachineId::generate(),
        created: Timestamp::now(),
        machine_key: None,
        engine_account: None,
        extra: std::collections::BTreeMap::new(),
    };
    own(OwnedKind::File, files::INSTALL)?;
    dir.write_json(&lock, &rel(files::INSTALL)?, &install, Scrub::Secrets)?;
    Ok(InitOutcome {
        created: true,
        install,
    })
}

/// Refuses to write to a root whose layout is newer than this binary, or that is not there.
pub fn check_writable(root: &Path) -> Result<InstallRecord> {
    let install = inspect(root)?
        .install
        .ok_or_else(|| StateError::NotInitialised {
            root: root.to_path_buf(),
        })?;
    if install.layout_version > LAYOUT_VERSION {
        return Err(StateError::NewerLayout {
            found: install.layout_version,
            supported: LAYOUT_VERSION,
        });
    }
    Ok(install)
}

/// Creates the root folder. On Linux and macOS a root that Fire creates is readable only by its
/// owner; a folder that already exists is left as it is.
fn create_root(root: &Path) -> Result<()> {
    if root.is_dir() {
        return Ok(());
    }
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(root)
        .map_err(|e| StateError::io("create", root, e))
}

fn rel(name: &str) -> Result<RelPath> {
    RelPath::new(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    fn options(scope: InstallScope) -> InitOptions {
        InitOptions {
            scope,
            version: "0.1.0".to_owned(),
            channel: Channel::Edge,
        }
    }

    fn entries(root: &Path) -> BTreeSet<String> {
        fs::read_dir(root)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect()
    }

    #[test]
    fn init_creates_exactly_the_layout_of_the_spec() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("nested").join("root");
        let outcome = init(&root, &options(InstallScope::User)).unwrap();
        assert!(outcome.created);
        assert_eq!(outcome.install.layout_version, LAYOUT_VERSION);
        assert_eq!(outcome.install.scope, InstallScope::User);

        // `lock` stays (it is the lock file); `lock.json` goes when the lock is released.
        let expected: BTreeSet<String> = [
            files::INSTALL,
            files::CONFIG,
            files::ADMIN_TOKEN,
            files::LOCK,
            files::OWNERSHIP,
            files::RUNS,
            files::TMP,
        ]
        .into_iter()
        .map(str::to_owned)
        .collect();
        assert_eq!(entries(&root), expected);
        assert!(root.join(files::RUNS).is_dir());
        assert!(root.join(files::TMP).is_dir());

        let owned = OwnershipManifest::new(&StateDir::new(&root))
            .current()
            .unwrap();
        let targets: BTreeSet<_> = owned.iter().map(|record| record.target.as_str()).collect();
        assert_eq!(
            targets,
            BTreeSet::from(["runs", "tmp", "config.json", "admin.token", "fire.json"])
        );
    }

    #[test]
    fn inspect_describes_a_missing_an_empty_and_an_initialised_root() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("root");
        let missing = inspect(&root).unwrap();
        assert!(!missing.exists && !missing.initialised);
        assert_eq!(missing.layout_version, None);

        fs::create_dir(&root).unwrap();
        let empty = inspect(&root).unwrap();
        assert!(empty.exists && !empty.initialised);

        init(&root, &options(InstallScope::User)).unwrap();
        let ready = inspect(&root).unwrap();
        assert!(ready.exists && ready.initialised);
        assert_eq!(ready.layout_version, Some(LAYOUT_VERSION));
    }

    #[test]
    fn a_second_init_changes_no_file() {
        let root = tempfile::tempdir().unwrap();
        let first = init(root.path(), &options(InstallScope::User)).unwrap();
        let snapshot = |name: &str| fs::read(root.path().join(name)).unwrap();
        let before = [
            snapshot(files::INSTALL),
            snapshot(files::CONFIG),
            snapshot(files::ADMIN_TOKEN),
            snapshot(files::OWNERSHIP),
        ];

        let mut again = options(InstallScope::User);
        again.version = "9.9.9".to_owned();
        let second = init(root.path(), &again).unwrap();
        assert!(!second.created);
        assert_eq!(second.install, first.install);
        let after = [
            snapshot(files::INSTALL),
            snapshot(files::CONFIG),
            snapshot(files::ADMIN_TOKEN),
            snapshot(files::OWNERSHIP),
        ];
        assert_eq!(before, after);
    }

    #[test]
    fn a_half_made_root_is_completed() {
        let root = tempfile::tempdir().unwrap();
        // A crash after the settings were written and before the install record.
        fs::create_dir(root.path().join(files::RUNS)).unwrap();
        fs::write(
            root.path().join(files::CONFIG),
            b"{\"listen\":\"127.0.0.1:4000\"}",
        )
        .unwrap();

        let outcome = init(root.path(), &options(InstallScope::User)).unwrap();
        assert!(outcome.created);
        let config: Config = StateDir::new(root.path())
            .read_json(&rel(files::CONFIG).unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(config.listen, "127.0.0.1:4000");
        assert!(root.path().join(files::ADMIN_TOKEN).is_file());
    }

    #[test]
    fn a_newer_layout_is_refused_for_writing() {
        let root = tempfile::tempdir().unwrap();
        init(root.path(), &options(InstallScope::User)).unwrap();
        let path = root.path().join(files::INSTALL);
        let text = fs::read_to_string(&path)
            .unwrap()
            .replace("\"layout_version\": 1", "\"layout_version\": 2");
        fs::write(&path, text).unwrap();

        assert_eq!(inspect(root.path()).unwrap().layout_version, Some(2));
        assert!(matches!(
            init(root.path(), &options(InstallScope::User)),
            Err(StateError::NewerLayout {
                found: 2,
                supported: LAYOUT_VERSION
            })
        ));
        assert!(matches!(
            check_writable(root.path()),
            Err(StateError::NewerLayout { .. })
        ));
    }

    #[test]
    fn check_writable_needs_an_initialised_root() {
        let root = tempfile::tempdir().unwrap();
        assert!(matches!(
            check_writable(root.path()),
            Err(StateError::NotInitialised { .. })
        ));
        init(root.path(), &options(InstallScope::User)).unwrap();
        assert_eq!(
            check_writable(root.path()).unwrap().layout_version,
            LAYOUT_VERSION
        );
    }

    #[test]
    fn a_system_root_is_made_owner_only_and_checked_through_its_guard() {
        let root = tempfile::tempdir().unwrap();
        let guard = crate::FakeGuard::default();
        let made = init_guarded(root.path(), &options(InstallScope::System), Some(&guard));
        assert_eq!(made.unwrap().install.scope, InstallScope::System);
        let calls: Vec<&str> = guard.calls.borrow().iter().map(|(call, _)| *call).collect();
        assert_eq!(calls, ["make", "check"]);
        // A root that grants anyone else a right is refused.
        let wide = crate::FakeGuard {
            too_wide: true,
            ..crate::FakeGuard::default()
        };
        assert!(matches!(
            init_guarded(root.path(), &options(InstallScope::System), Some(&wide)),
            Err(StateError::AccessTooWide { .. })
        ));
        // A user root whose folder existed is not given to a guard at all (D-F01-36).
        let user = tempfile::tempdir().unwrap();
        let untouched = crate::FakeGuard::default();
        init_guarded(user.path(), &options(InstallScope::User), Some(&untouched)).unwrap();
        assert!(untouched.calls.borrow().is_empty());
    }

    /// D-F01-36: a user root whose folder this call creates is given its access before
    /// anything is written in it, and is never checked; initialising it again asks nothing.
    #[test]
    fn a_user_root_this_call_creates_is_given_its_access_and_not_checked() {
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("new").join("root");
        let guard = crate::FakeGuard {
            // Were it checked, it would be refused.
            too_wide: true,
            ..crate::FakeGuard::default()
        };
        let made = init_guarded(&root, &options(InstallScope::User), Some(&guard)).unwrap();
        assert!(made.created);
        assert_eq!(*guard.calls.borrow(), [("make", root.clone())]);

        let again = crate::FakeGuard::default();
        init_guarded(&root, &options(InstallScope::User), Some(&again)).unwrap();
        assert!(again.calls.borrow().is_empty());
    }

    #[test]
    fn a_system_scope_root_gets_the_automatic_policy_where_it_is_supported() {
        let root = tempfile::tempdir().unwrap();
        let result = init(root.path(), &options(InstallScope::System));
        if cfg!(windows) {
            assert!(matches!(result, Err(StateError::Unsupported { .. })));
            assert_eq!(entries(root.path()).len(), 0);
        } else {
            assert_eq!(result.unwrap().install.scope, InstallScope::System);
            let config: Config = StateDir::new(root.path())
                .read_json(&rel(files::CONFIG).unwrap())
                .unwrap()
                .unwrap();
            assert_eq!(config.policy.risky_steps, fire_types::RiskySteps::Auto);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_root_that_fire_creates_is_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let parent = tempfile::tempdir().unwrap();
        let root = parent.path().join("root");
        init(&root, &options(InstallScope::User)).unwrap();
        let mode = fs::metadata(&root).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o700);
    }
}
