// SPDX-License-Identifier: Apache-2.0
//! The inverses, and the order runs are undone in (spec F04, D-F04-24 … D-F04-26).
//!
//! Each inverse is one of F01's undo actions, and each tolerates an effect that never
//! happened and being applied twice: the undo record is written before the effect, so a stop
//! between the two leaves a record with nothing to undo.
//!
//! No inverse can name `runs/`, `kb/`, the settings, a token, the keys, the ownership manifest
//! or the lock. An undo cannot remove the journal that describes it, nor anything that is the
//! user's rather than a run's — and that is kept here by lists of where an inverse may reach,
//! not by a list of where it may not.

use std::fs;
use std::path::PathBuf;

use fire_state::atomic::{AtomicOptions, write_atomic};
use fire_state::layout::files::RUNS;
use fire_state::runs::BACKUP_DIR;
use fire_state::{
    Applied, OwnershipManifest, RelPath, RunStore, StateDir, StateLock, UndoEffects, standing,
};
use fire_store::{Store, stored_path};
use fire_types::{
    ActionCode, BuiltinAction, OwnedKind, OwnershipChange, OwnershipRecord, PathKind, RunId,
    UndoAction, UndoRecord,
};

use crate::exec::unpack::{hash_file, temp_of};
use crate::finding::{Finding, word};

/// Where `remove_path` may reach: what a recipe makes, and the store's and the supervisor's
/// own folders.
const REMOVABLE: [&str; 5] = ["engines", "envs", "models", "services", "downloads"];

/// Where `restore_file` may reach: the folders a recipe writes a file in.
const RESTORABLE: [&str; 3] = ["engines", "envs", "models"];

/// The documents a run replaces whole, which `restore_file` may put back as well.
const REPLACED: [&str; 3] = [
    fire_state::layout::files::ACTIVE,
    fire_state::layout::files::CALIBRATION,
    fire_state::layout::files::TUNED,
];

/// The folder of the supervisor's instances, and the name of an instance's record in its
/// folder: the third document a run may replace whole, when a tuning keeps a configuration of
/// the instance (spec F10, D-F10-61).
const SERVICES: &str = "services";
const SERVICE_RECORD: &str = "service.json";

/// Whether `relative` is the record of one instance: `services/<service_id>/service.json`.
fn is_service_record(relative: &str) -> bool {
    let parts: Vec<&str> = relative.split('/').collect();
    matches!(
        parts.as_slice(),
        [SERVICES, id, SERVICE_RECORD] if id.parse::<fire_types::ServiceId>().is_ok()
    )
}

/// What an undo does with a model it finds verified in the store.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Models {
    /// Keep it: the default. A model is the one thing a run fetches that is of use without
    /// the rest, and its undo record stays open for a later undo that removes it.
    Keep,
    /// Remove it: the undo was asked to remove models.
    Remove,
}

/// Where the content a `write_file` replaced is copied: `runs/<run_id>/backup/<undo seq>`,
/// relative to the state root.
pub(crate) fn backup_of(run: RunId, seq: u64) -> String {
    format!("{RUNS}/{run}/{BACKUP_DIR}/{seq}")
}

/// The path under the state root that `relative` names, when it is one an inverse may reach.
pub(crate) fn inside(dir: &StateDir, relative: &str, roots: &[&str]) -> Result<PathBuf, String> {
    let refused = |why: &str| format!("{}: {why}", word(&ActionCode::UndoFailed));
    if relative.contains('\\') {
        return Err(refused("the path is not written with forward slashes"));
    }
    let path =
        RelPath::new(relative).map_err(|_| refused("the path is not one under the state root"))?;
    let mut parts = relative
        .split('/')
        .filter(|part| !part.is_empty() && *part != ".");
    let first = parts.next().unwrap_or_default();
    if !roots.contains(&first) {
        return Err(refused("the path is not in a folder an undo may reach"));
    }
    // A root is never what an inverse removes or restores, only something under one: a
    // record that named a root alone would take with it what every run ever put there.
    if parts.next().is_none() {
        return Err(refused(
            "the path is a root itself, and an undo reaches only what is under one",
        ));
    }
    Ok(path.under(dir.root()))
}

/// The inverses, as F01's replay calls them.
pub struct Inverse<'a> {
    dir: &'a StateDir,
    lock: &'a StateLock,
    store: Store<'a>,
    models: Models,
    /// The way to `fire-helper`, for a record of class S3 or S4. `None`: such a record is
    /// not undone, and says why.
    elevation: Option<&'a dyn crate::effects::Elevation>,
    /// What clears a resume hook (spec F04, D-F04-84).
    waiting: Option<&'a dyn crate::effects::Waiting>,
    /// What puts back a setting of the person's own profile (spec F04, D-F04-110).
    personal: Option<&'a dyn crate::effects::Personal>,
    /// What carries out a variant's own `rollback` steps (spec F04, D-F04-132).
    rollback: Option<&'a dyn crate::effects::RollBack>,
    /// The way to a container runtime (spec F04, D-F04-131).
    containers: Option<&'a dyn crate::effects::Containers>,
}

impl std::fmt::Debug for Inverse<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Inverse")
            .field("models", &self.models)
            .finish_non_exhaustive()
    }
}

impl<'a> Inverse<'a> {
    /// The inverses over one state root, for a caller that holds its lock. `models` says what
    /// is done with a verified model.
    pub fn new(dir: &'a StateDir, lock: &'a StateLock, models: Models) -> Self {
        Self {
            dir,
            lock,
            store: Store::new(dir, lock),
            models,
            elevation: None,
            waiting: None,
            personal: None,
            rollback: None,
            containers: None,
        }
    }

    /// The same inverses, removing an image or a container through `containers`, the
    /// runtime's own program (spec F04, D-F04-131).
    #[must_use]
    pub fn with_containers(mut self, containers: &'a dyn crate::effects::Containers) -> Self {
        self.containers = Some(containers);
        self
    }

    /// The runtime a record of an image or a container was made with, as its `before` says,
    /// and the way to it.
    fn runtime_of(
        &self,
        record: &UndoRecord,
    ) -> Result<
        (
            &'a dyn crate::effects::Containers,
            fire_types::ContainerRuntime,
        ),
        String,
    > {
        let containers = self.containers.ok_or_else(|| {
            failed("an image or a container, which this undo was given no way to a runtime for")
        })?;
        let runtime = before_text(record, "runtime")
            .and_then(super::container::runtime_of)
            .ok_or_else(|| failed("the record does not say which runtime it was made with"))?;
        Ok((containers, runtime))
    }

    /// Removes an image a run pulled, by the reference it was pulled by (D-F04-131).
    fn remove_image(&self, record: &UndoRecord) -> Result<Applied, String> {
        let (containers, runtime) = self.runtime_of(record)?;
        let reference = before_text(record, "reference")
            .ok_or_else(|| failed("the record does not say which image it pulled"))?;
        containers
            .remove_image(runtime, reference)
            .map_err(|why| failed(&why))?;
        self.disowned(record, OwnedKind::Image, reference)?;
        Ok(Applied::Undone)
    }

    /// Removes a container a step kept (D-F04-131).
    fn remove_container(&self, record: &UndoRecord, name: &str) -> Result<Applied, String> {
        let (containers, runtime) = self.runtime_of(record)?;
        containers
            .remove(runtime, name)
            .map_err(|why| failed(&why))?;
        self.disowned(record, OwnedKind::Container, name)?;
        Ok(Applied::Undone)
    }

    /// The same inverses, carrying out a variant's own `rollback` steps through `rollback`
    /// when an undo reaches their record (spec F04, D-F04-132).
    #[must_use]
    pub fn with_rollback(mut self, rollback: &'a dyn crate::effects::RollBack) -> Self {
        self.rollback = Some(rollback);
        self
    }

    /// The same inverses, putting back a setting of the person's own profile through
    /// `personal`, as the person (spec F04, D-F04-110).
    #[must_use]
    pub fn with_personal(mut self, personal: &'a dyn crate::effects::Personal) -> Self {
        self.personal = Some(personal);
        self
    }

    /// The same inverses, clearing a resume hook through `waiting` (spec F04, D-F04-84).
    #[must_use]
    pub fn with_waiting(mut self, waiting: &'a dyn crate::effects::Waiting) -> Self {
        self.waiting = Some(waiting);
        self
    }

    /// The same inverses, undoing what changed the machine for every user through the
    /// helper (spec F04, D-F04-75).
    #[must_use]
    pub fn with_elevation(mut self, elevation: &'a dyn crate::effects::Elevation) -> Self {
        self.elevation = Some(elevation);
        self
    }

    /// Says in the ownership manifest that something is gone, or was put back.
    fn disowned(&self, record: &UndoRecord, kind: OwnedKind, target: &str) -> Result<(), String> {
        OwnershipManifest::new(self.dir)
            .append(
                self.lock,
                &OwnershipRecord::new(Some(record.run_id), kind, target, OwnershipChange::Removed),
            )
            .map_err(|error| failed(&error.to_string()))
    }

    fn remove_artifact(
        &mut self,
        record: &UndoRecord,
        artifact: &fire_types::KbRef,
    ) -> Result<Applied, String> {
        let stored = stored_path(self.dir, artifact);
        let of_a_model = record
            .step
            .as_ref()
            .and_then(|step| BuiltinAction::from_ref(&step.recipe))
            == Some(BuiltinAction::StoreModel);
        // A verified model is kept unless its removal was asked for. An unfinished download
        // of one is not a model: it is removed with everything else.
        if of_a_model && stored.is_some() && self.models == Models::Keep {
            return Ok(Applied::Kept);
        }
        let removed = self
            .store
            .remove(artifact, record)
            .map_err(|error| failed(&error.detail))?;
        if let Some(path) = stored.filter(|path| removed.contains(path)) {
            self.disowned(record, OwnedKind::File, &path)?;
        }
        for path in &removed {
            self.prune(path);
        }
        Ok(Applied::Undone)
    }

    /// Removes the folder the store laid out of a build (D-F04-175), with its reference, by
    /// the folder's own record: never a stored file, each of which is kept, or removed, by its
    /// own. A folder that is not there was removed already.
    fn remove_model_folder(
        &mut self,
        record: &UndoRecord,
        folder: &fire_types::kb::Sha256Hex,
    ) -> Result<Applied, String> {
        let removed = self
            .store
            .remove_folder(record)
            .map_err(|error| failed(&error.detail))?;
        let place = fire_store::folder_place(folder);
        if removed.contains(&place) {
            self.disowned(record, OwnedKind::Dir, &place)?;
        }
        for path in &removed {
            self.prune(path);
        }
        Ok(Applied::Undone)
    }

    /// Removes the folders above `relative` that are empty now, from the nearest up, and
    /// stops at the first that is not — or at a root folder (`engines`, `store`, …), which
    /// stays: an effect made the folders below it on the way, and its undo leaves none of
    /// them behind (D-F04-68).
    fn prune(&self, relative: &str) {
        let parts: Vec<&str> = relative
            .split('/')
            .filter(|part| !part.is_empty())
            .collect();
        for depth in (2..parts.len()).rev() {
            let Ok(folder) = RelPath::new(&parts[..depth].join("/")) else {
                return;
            };
            match fs::remove_dir(folder.under(self.dir.root())) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                // Not empty, or not ours to remove: what is above it is not empty either.
                Err(_) => return,
            }
        }
    }

    fn remove_path(
        &mut self,
        record: &UndoRecord,
        relative: &str,
        kind: PathKind,
    ) -> Result<Applied, String> {
        let path = inside(self.dir, relative, &REMOVABLE)?;
        let gone = |error: &std::io::Error| error.kind() == std::io::ErrorKind::NotFound;
        let (removed, owned) = match kind {
            PathKind::File => (fs::remove_file(&path), OwnedKind::File),
            PathKind::Dir => {
                // The folder an unpack works in until it is complete goes with its
                // destination: an unpack that was stopped half-way leaves that and nothing else.
                let temp = inside(self.dir, &temp_of(relative), &REMOVABLE)?;
                if let Err(error) = fire_state::atomic::remove_folder(&temp) {
                    return Err(failed(&error.kind().to_string()));
                }
                // A folder that is not there is still told apart from one removed now: only
                // what this undo removed is disowned.
                let removed = fs::symlink_metadata(&path)
                    .and_then(|_| fire_state::atomic::remove_folder(&path));
                (removed, OwnedKind::Dir)
            }
        };
        match removed {
            Ok(()) => self.disowned(record, owned, relative)?,
            Err(error) if gone(&error) => {}
            Err(error) => return Err(failed(&error.kind().to_string())),
        }
        self.prune(relative);
        Ok(Applied::Undone)
    }

    /// Removes a link Fire made, and never what it names (D-F04-130): only a symbolic link
    /// (Linux, macOS), or on Windows a file that is the stored file under a second name.
    /// Anything else at the path is refused and left.
    fn remove_link(
        &mut self,
        record: &UndoRecord,
        relative: &str,
        artifact: Option<&fire_types::KbRef>,
    ) -> Result<Applied, String> {
        let path = inside(self.dir, relative, &REMOVABLE)?;
        let stored = artifact
            .and_then(|artifact| stored_path(self.dir, artifact))
            .map(|stored| self.dir.root().join(stored));
        match super::link::removable(&path, stored.as_deref()) {
            Ok(false) => {}
            Ok(true) => {
                fs::remove_file(&path).map_err(|error| failed(&error.kind().to_string()))?;
                self.disowned(record, OwnedKind::Link, relative)?;
            }
            Err(why) => return Err(failed(&why)),
        }
        self.prune(relative);
        Ok(Applied::Undone)
    }

    fn restore_file(&mut self, record: &UndoRecord, relative: &str) -> Result<Applied, String> {
        let service_record = is_service_record(relative);
        let path = if REPLACED.contains(&relative) || service_record {
            RelPath::new(relative)
                .map_err(|_| failed("the path is not one under the state root"))?
                .under(self.dir.root())
        } else {
            inside(self.dir, relative, &RESTORABLE)?
        };
        // An instance that is no longer registered has no record to put back: its folder went
        // with it, and a record written into no folder would be a file no run owns.
        if service_record && !path.parent().is_some_and(std::path::Path::is_dir) {
            return Ok(Applied::Undone);
        }
        let before = record
            .before
            .as_ref()
            .ok_or_else(|| failed("the record does not say what was there before"))?;
        match before.existed {
            None => {
                return Err(failed(
                    "the record does not say whether a file was there before",
                ));
            }
            Some(false) => match fs::remove_file(&path) {
                Ok(()) => self.prune(relative),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(Applied::Undone);
                }
                Err(error) => return Err(failed(&error.kind().to_string())),
            },
            Some(true) => {
                // The copy is the one this record's own run made under this record's own
                // number, and it must still be the bytes the record says it is.
                let copy = backup_of(record.run_id, record.seq);
                if before.backup_path.as_deref() != Some(copy.as_str()) {
                    return Err(failed("the record names a copy that is not its own"));
                }
                let copy = RelPath::new(&copy)
                    .map_err(|_| failed("the copy's path is not one under the state root"))?
                    .under(self.dir.root());
                let digest = hash_file(&copy).map_err(|error| failed(&error.kind().to_string()))?;
                if before.sha256.as_deref() != Some(digest.as_str()) {
                    return Err(failed(
                        "the copy of what was there is not the recorded content",
                    ));
                }
                let bytes = fs::read(&copy).map_err(|error| failed(&error.kind().to_string()))?;
                if fs::read(&path).is_ok_and(|now| now == bytes) {
                    return Ok(Applied::Undone);
                }
                // The folder it was in may be gone too: what was there is put back all the
                // same, under a root this inverse may write to.
                if let Some(folder) = path.parent() {
                    fs::create_dir_all(folder)
                        .map_err(|error| failed(&error.kind().to_string()))?;
                }
                write_atomic(&path, &bytes, AtomicOptions::default())
                    .map_err(|_| failed("the file could not be put back"))?;
            }
        }
        self.disowned(record, OwnedKind::File, relative)?;
        Ok(Applied::Undone)
    }
}

/// One word of what a record's `before` holds, by name.
fn before_text<'r>(record: &'r UndoRecord, name: &str) -> Option<&'r str> {
    record.before.as_ref()?.value.as_ref()?.get(name)?.as_str()
}

pub(crate) fn failed(why: &str) -> String {
    format!("{}: {why}", word(&ActionCode::UndoFailed))
}

impl UndoEffects for Inverse<'_> {
    fn apply(&mut self, record: &UndoRecord) -> Result<Applied, String> {
        if self.lock.root() != self.dir.root() {
            return Err(failed("the lock that was lent is another state root's"));
        }
        // A variant's own `rollback` steps are actions of the run's approved list, carried out
        // as a run carries an action — an S3 one through the helper — and never the record's
        // word for what to do (D-F04-132). The record's class is its variant's; each step is
        // held to its own.
        if let UndoAction::Rollback { .. } = &record.action {
            let rollback = self.rollback.ok_or_else(|| {
                failed(
                    "a variant's own rollback steps, which this undo was given no way to carry out",
                )
            })?;
            rollback.roll_back(record).map_err(|why| failed(&why))?;
            return Ok(Applied::Undone);
        }
        // What changed the machine for every user is undone by the helper, from its own
        // ledger (D-F04-75): never by this process, and never from the record's word.
        if let UndoAction::RemoveHook { run_id } = &record.action {
            let waiting = self.waiting.ok_or_else(|| {
                failed("a resume hook, which this undo was given no way to clear")
            })?;
            waiting.clear_hook(*run_id).map_err(|why| failed(&why))?;
            return Ok(Applied::Undone);
        }
        // Lingering turned on as the person is turned off as the person (D-F04-142): no helper
        // was asked for it, so its ledger holds nothing to undo.
        if let UndoAction::RestoreSetting { setting, key } = &record.action
            && setting == "linger"
            && before_text(record, "through") == Some("person")
        {
            let personal = self.personal.ok_or_else(|| {
                failed("lingering set as the person, which this undo was given no way to")
            })?;
            personal
                .restore(setting, key, record.before.as_ref())
                .map_err(|why| failed(&why))?;
            return Ok(Applied::Undone);
        }
        // A setting of the person's own profile is put back by Fire, as the person.
        if let UndoAction::RestoreSetting { setting, key } = &record.action
            && record.safety < fire_types::SafetyClass::S3
        {
            let personal = self.personal.ok_or_else(|| {
                failed("a setting of the person's own profile, which this undo was given no way to")
            })?;
            personal
                .restore(setting, key, record.before.as_ref())
                .map_err(|why| failed(&why))?;
            return Ok(Applied::Undone);
        }
        if record.safety >= fire_types::SafetyClass::S3 && !record.action.is_irreversible() {
            super::elevated::inverse(
                self.dir,
                self.lock,
                self.elevation,
                record.run_id,
                record.journal_seq,
            )
            .map_err(|why| failed(&why))?;
            return Ok(Applied::Undone);
        }
        match &record.action {
            UndoAction::RemoveArtifact { artifact } => self.remove_artifact(record, artifact),
            UndoAction::RemoveModelFolder { folder, .. } => {
                self.remove_model_folder(record, folder)
            }
            UndoAction::RemovePath { path, kind } => self.remove_path(record, path, *kind),
            UndoAction::RestoreFile { path } => self.restore_file(record, path),
            UndoAction::RemoveLink { path, artifact } => {
                self.remove_link(record, path, artifact.as_ref())
            }
            UndoAction::RemoveImage { .. } => self.remove_image(record),
            UndoAction::RemoveContainer { name } => self.remove_container(record, name),
            UndoAction::Service { operation, service } => {
                // No run is being carried here, so nothing runs that this process started: a
                // supervisor is opened for this one inverse and shut again. A stop and an
                // unregister read no release.
                let mut engines = super::service::Engines::detached(self.dir, self.lock);
                let done = engines.inverse(*operation, *service);
                engines.shutdown();
                done?;
                if *operation == fire_types::recipe::ServiceOp::Unregister {
                    self.disowned(record, OwnedKind::Dir, &format!("services/{service}"))?;
                }
                Ok(Applied::Undone)
            }
            _ => Err(failed("an inverse this build does not carry out")),
        }
    }
}

/// The runs with something to undo, newest first: a run whose undo log holds an effect that
/// is still there, and — when the models are asked for — one that holds a kept record. It
/// is read from the undo logs and never from a run's state.
pub fn undoable(dir: &StateDir, models: Models) -> Result<Vec<RunId>, Finding> {
    let runs = RunStore::new(dir);
    let unreadable = |error: &dyn std::fmt::Display| {
        Finding::new(ActionCode::UndoFailed, "runs", error.to_string())
    };
    let mut found = Vec::new();
    for run in runs
        .list()
        .map_err(|error| unreadable(&error))?
        .into_iter()
        .rev()
    {
        let handle = runs.open(run).map_err(|error| unreadable(&error))?;
        let stands = standing(&handle).map_err(|error| unreadable(&error))?;
        if stands.has_open_effects() || (models == Models::Remove && !stands.kept.is_empty()) {
            found.push(run);
        }
    }
    Ok(found)
}

/// Whether the run `run` may be undone now: runs are undone newest first (D-F04-25).
///
/// Refused with `UNDO_OUT_OF_ORDER` while a later run still has **open** effects — undo
/// records that were neither undone nor kept — because a later run may rest on what this one
/// installed: it found it in place and recorded nothing. The refusal names the later run. A
/// kept model is not an open effect. The same check stands before an undo that removes
/// models.
pub fn undo_order(dir: &StateDir, run: RunId) -> Result<(), Finding> {
    let runs = RunStore::new(dir);
    let unreadable = |error: &dyn std::fmt::Display| {
        Finding::new(ActionCode::UndoFailed, "runs", error.to_string())
    };
    for later in runs.list().map_err(|error| unreadable(&error))? {
        if later <= run {
            continue;
        }
        let handle = runs.open(later).map_err(|error| unreadable(&error))?;
        if standing(&handle)
            .map_err(|error| unreadable(&error))?
            .has_open_effects()
        {
            return Err(Finding::new(
                ActionCode::UndoOutOfOrder,
                "run",
                format!("the later run `{later}` still has effects"),
            ));
        }
    }
    Ok(())
}
