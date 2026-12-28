// SPDX-License-Identifier: Apache-2.0
//! The run store (spec F01, D-F01-17): one folder per run under `runs/`.
//!
//! - `run.json` — rewritten atomically on every state change.
//! - `plan.json` — the current plan; earlier ones are kept as `plan.<n>.json`.
//! - `journal.jsonl` — append-only, `seq` rises by one per record.
//! - `undo.jsonl` — append-only, one record per effect.

use std::fs;
use std::marker::PhantomData;
use std::path::PathBuf;

use fire_types::{Approval, JournalRecord, Plan, RunId, RunRecord, UndoRecord};
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::atomic::{self, AtomicOptions};
use crate::jsonl::{self, JsonlFile};
use crate::layout::files;
use crate::{Recovery, RelPath, Result, Scrub, StateDir, StateError, StateLock};

const RUN_FILE: &str = "run.json";
const PLAN_FILE: &str = "plan.json";
const JOURNAL_FILE: &str = "journal.jsonl";
const UNDO_FILE: &str = "undo.jsonl";

/// The folder of a run that holds each step's captured output, one file per step
/// (`<n>-<step id>.log`). Created by the feature that first writes one (spec F04, §3.2).
pub const LOGS_DIR: &str = "logs";

/// The folder of a run that holds the content a `write_file` step replaced, one file per undo
/// record, named by the record's `seq`. An undo record's `before.backup_path` points into it,
/// relative to the state root. Created by the feature that first writes one (spec F04,
/// D-F04-34). It is one of the run's records: an undo never removes it.
pub const BACKUP_DIR: &str = "backup";

/// The free-text fields of each record: these also lose the home folder and the host name.
/// Ids, enumerations and knowledge-base slugs are never touched by the identity pass, so a host
/// that happens to be called like a state or an intent cannot corrupt a record.
const RUN_FREE_TEXT: &[&str] = &["constraints", "brain"];
const JOURNAL_FREE_TEXT: &[&str] = &["outputs", "brain", "message"];
/// In a plan the only free text is each slot's reason.
const PLAN_SLOT_FREE_TEXT: &str = "why";

/// The runs of a state root.
#[derive(Debug, Clone)]
pub struct RunStore<'dir> {
    dir: &'dir StateDir,
}

impl<'dir> RunStore<'dir> {
    /// The run store of `dir`.
    pub fn new(dir: &'dir StateDir) -> Self {
        Self { dir }
    }

    /// Creates the folder of a new run and writes its `run.json`.
    pub fn create(&self, lock: &StateLock, run: &RunRecord) -> Result<RunHandle<'dir>> {
        let handle = self.handle(run.run_id)?;
        if self.dir.exists(&handle.rel) {
            return Err(StateError::Corrupt {
                path: self.dir.path(&handle.rel),
                line: None,
                reason: "a run with this id already exists".to_owned(),
            });
        }
        self.dir.ensure_dir(lock, &handle.rel)?;
        handle.save(lock, run)?;
        Ok(handle)
    }

    /// Opens an existing run.
    pub fn open(&self, run_id: RunId) -> Result<RunHandle<'dir>> {
        let handle = self.handle(run_id)?;
        if self.dir.exists(&handle.rel.join(RUN_FILE)?) {
            Ok(handle)
        } else {
            Err(StateError::NotFound {
                what: format!("run {run_id}"),
            })
        }
    }

    /// The ids of all runs, oldest first.
    pub fn list(&self) -> Result<Vec<RunId>> {
        let folder = self.dir.path(&RelPath::new(files::RUNS)?);
        let entries = match fs::read_dir(&folder) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(StateError::io("list", &folder, e)),
        };
        let mut ids: Vec<RunId> = entries
            .filter_map(std::result::Result::ok)
            .filter_map(|entry| entry.file_name().to_string_lossy().parse().ok())
            .collect();
        ids.sort_unstable();
        Ok(ids)
    }

    fn handle(&self, run_id: RunId) -> Result<RunHandle<'dir>> {
        Ok(RunHandle {
            dir: self.dir,
            run_id,
            rel: RelPath::new(files::RUNS)?.join(&run_id.to_string())?,
        })
    }
}

/// One run's folder.
#[derive(Debug, Clone)]
pub struct RunHandle<'dir> {
    dir: &'dir StateDir,
    run_id: RunId,
    rel: RelPath,
}

impl RunHandle<'_> {
    /// The run's id.
    pub fn run_id(&self) -> RunId {
        self.run_id
    }

    /// The run's folder, relative to the state root.
    pub fn rel(&self) -> &RelPath {
        &self.rel
    }

    /// Reads `run.json`.
    pub fn load(&self) -> Result<RunRecord> {
        self.dir
            .read_json(&self.rel.join(RUN_FILE)?)?
            .ok_or_else(|| StateError::NotFound {
                what: format!("run {}", self.run_id),
            })
    }

    /// Replaces `run.json` atomically.
    pub fn save(&self, lock: &StateLock, run: &RunRecord) -> Result<()> {
        let rel = self.rel.join(RUN_FILE)?;
        self.dir.write_json_fields(lock, &rel, run, RUN_FREE_TEXT)
    }

    /// The current plan, if the run has one.
    pub fn plan(&self) -> Result<Option<Plan>> {
        self.dir.read_json(&self.rel.join(PLAN_FILE)?)
    }

    /// An earlier plan: revision `n`, counted from 1.
    pub fn plan_revision(&self, n: u32) -> Result<Option<Plan>> {
        self.dir.read_json(&self.revision_rel(n)?)
    }

    /// Replaces the plan. The plan it replaces is first copied to `plan.<n>.json`, so there is
    /// never a moment without a plan file. Returns how many earlier plans are now kept.
    pub fn replace_plan(&self, lock: &StateLock, plan: &Plan) -> Result<u32> {
        self.dir.check_lock(lock)?;
        let current_rel = self.rel.join(PLAN_FILE)?;
        let current = self.dir.path(&current_rel);
        let mut kept = 0;
        while self.dir.exists(&self.revision_rel(kept + 1)?) {
            kept += 1;
        }
        if current.exists() {
            let bytes = fs::read(&current).map_err(|e| StateError::io("read", &current, e))?;
            let revision = self.dir.path(&self.revision_rel(kept + 1)?);
            atomic::write_atomic(&revision, &bytes, AtomicOptions::default())?;
            kept += 1;
        }
        self.write_plan(lock, plan)?;
        Ok(kept)
    }

    /// Writes `plan` as the run's plan file, atomically.
    fn write_plan(&self, lock: &StateLock, plan: &Plan) -> Result<()> {
        let current_rel = self.rel.join(PLAN_FILE)?;
        let current = self.dir.path(&current_rel);
        let mut json = self.dir.redacted_fields(plan, &[], &current)?;
        if let Some(slots) = json.get_mut("slots").and_then(Value::as_array_mut) {
            for slot in slots {
                if let Some(reason) = slot.get_mut(PLAN_SLOT_FREE_TEXT) {
                    self.dir
                        .redactor()
                        .redact_json(reason, Scrub::SecretsAndIdentity);
                }
            }
        }
        self.dir.write_value(lock, &current_rel, &json)
    }

    /// Writes who approved the run's plan, and when — **once** (spec F09, D-F09-51).
    ///
    /// It is the plan on disk that is approved, as it is: nothing else of it changes, and no
    /// earlier plan is kept beside it, because an approval is not another plan. A plan that
    /// is approved already keeps the approval it has; the answer says which of the two
    /// happened, and a run with no plan says that.
    pub fn approve_plan(&self, lock: &StateLock, approval: &Approval) -> Result<Approved> {
        self.dir.check_lock(lock)?;
        let Some(mut plan) = self.plan()? else {
            return Ok(Approved::NoPlan);
        };
        if plan.approval.is_some() {
            return Ok(Approved::Already(Box::new(plan)));
        }
        plan.approval = Some(approval.clone());
        self.write_plan(lock, &plan)?;
        Ok(Approved::Written(Box::new(plan)))
    }

    /// Opens the journal for appending, repairing an interrupted last write.
    pub fn journal<'lock>(&self, lock: &'lock StateLock) -> Result<Journal<'lock>> {
        let seq_of = |record: &JournalRecord| record.seq;
        let log = self.open_log(lock, JOURNAL_FILE, JOURNAL_FREE_TEXT, seq_of)?;
        Ok(Journal { log })
    }

    /// Reads the journal without the lock; an interrupted last write is skipped.
    pub fn read_journal(&self) -> Result<(Vec<JournalRecord>, Recovery)> {
        self.read_log(JOURNAL_FILE, |record: &JournalRecord| record.seq)
    }

    /// Opens the undo log for appending, repairing an interrupted last write.
    pub fn undo_log<'lock>(&self, lock: &'lock StateLock) -> Result<UndoLog<'lock>> {
        let seq_of = |record: &UndoRecord| record.seq;
        let log = self.open_log(lock, UNDO_FILE, &[], seq_of)?;
        Ok(UndoLog { log })
    }

    /// Reads the undo log without the lock; an interrupted last write is skipped.
    pub fn read_undo(&self) -> Result<(Vec<UndoRecord>, Recovery)> {
        self.read_log(UNDO_FILE, |record: &UndoRecord| record.seq)
    }

    fn revision_rel(&self, n: u32) -> Result<RelPath> {
        self.rel.join(&format!("plan.{n}.json"))
    }

    fn open_log<'lock, T: DeserializeOwned>(
        &self,
        lock: &'lock StateLock,
        name: &str,
        free_text: &'static [&'static str],
        seq_of: fn(&T) -> u64,
    ) -> Result<SeqLog<'lock>> {
        self.dir.check_lock(lock)?;
        let path = self.dir.path(&self.rel.join(name)?);
        let (file, values, recovery) = JsonlFile::open(&path)?;
        let records = typed(&path, values)?;
        check_sequence(&path, &records, seq_of)?;
        Ok(SeqLog {
            file,
            path,
            last_seq: records.len() as u64,
            recovery,
            dir: self.dir.clone(),
            free_text,
            lock: PhantomData,
        })
    }

    fn read_log<T: DeserializeOwned>(
        &self,
        name: &str,
        seq_of: fn(&T) -> u64,
    ) -> Result<(Vec<T>, Recovery)> {
        let path = self.dir.path(&self.rel.join(name)?);
        let (values, recovery) = jsonl::read(&path)?;
        let records = typed(&path, values)?;
        check_sequence(&path, &records, seq_of)?;
        Ok((records, recovery))
    }
}

/// An append-only log whose records carry `seq` = 1, 2, 3 …
#[derive(Debug)]
struct SeqLog<'lock> {
    file: JsonlFile,
    path: PathBuf,
    last_seq: u64,
    recovery: Recovery,
    dir: StateDir,
    free_text: &'static [&'static str],
    lock: PhantomData<&'lock StateLock>,
}

impl SeqLog<'_> {
    fn append<T: serde::Serialize>(&mut self, record: &T) -> Result<()> {
        let value = self
            .dir
            .redacted_fields(record, self.free_text, &self.path)?;
        self.file.append(&value)?;
        self.last_seq += 1;
        Ok(())
    }
}

/// A run's journal, open for appending.
#[derive(Debug)]
pub struct Journal<'lock> {
    log: SeqLog<'lock>,
}

impl Journal<'_> {
    /// Appends a record and flushes it to the disk. Its `seq` is assigned here; the record as
    /// it was numbered is returned.
    pub fn append(&mut self, mut record: JournalRecord) -> Result<JournalRecord> {
        record.seq = self.log.last_seq + 1;
        self.log.append(&record)?;
        Ok(record)
    }

    /// The `seq` of the last record; `0` for an empty journal.
    pub fn last_seq(&self) -> u64 {
        self.log.last_seq
    }

    /// What opening the journal found and repaired.
    pub fn recovery(&self) -> Recovery {
        self.log.recovery
    }
}

/// A run's undo log, open for appending.
#[derive(Debug)]
pub struct UndoLog<'lock> {
    log: SeqLog<'lock>,
}

impl UndoLog<'_> {
    /// Appends a record and flushes it to the disk. Its `seq` is assigned here; the record as
    /// it was numbered is returned. Call this before the effect is applied.
    pub fn append(&mut self, mut record: UndoRecord) -> Result<UndoRecord> {
        record.seq = self.log.last_seq + 1;
        self.log.append(&record)?;
        Ok(record)
    }

    /// The `seq` of the last record; `0` for an empty log.
    pub fn last_seq(&self) -> u64 {
        self.log.last_seq
    }

    /// What opening the log found and repaired.
    pub fn recovery(&self) -> Recovery {
        self.log.recovery
    }
}

fn typed<T: DeserializeOwned>(path: &std::path::Path, values: Vec<Value>) -> Result<Vec<T>> {
    values
        .into_iter()
        .zip(1_u64..)
        .map(|(value, line)| {
            serde_json::from_value(value).map_err(|e| StateError::Corrupt {
                path: path.to_path_buf(),
                line: Some(line),
                reason: e.to_string(),
            })
        })
        .collect()
}

fn check_sequence<T>(path: &std::path::Path, records: &[T], seq_of: fn(&T) -> u64) -> Result<()> {
    for (record, expected) in records.iter().zip(1_u64..) {
        let found = seq_of(record);
        if found != expected {
            return Err(StateError::Corrupt {
                path: path.to_path_buf(),
                line: Some(expected),
                reason: format!("expected seq {expected}, found {found}"),
            });
        }
    }
    Ok(())
}

/// What [`RunHandle::approve_plan`] did.
#[derive(Debug, Clone, PartialEq)]
pub enum Approved {
    /// The approval was written. The plan, as it is on disk now.
    Written(Box<Plan>),
    /// The plan was approved before: nothing was written, and this is the plan with the
    /// approval it has.
    Already(Box<Plan>),
    /// The run has no plan to approve.
    NoPlan,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Redactor, RedactorConfig};
    use fire_types::{
        Intent, JournalKind, MachineId, PathKind, PlanId, RunKind, RunState, SafetyClass,
        UndoAction,
    };
    use serde_json::json;
    use std::path::Path;

    fn state(root: &Path) -> StateDir {
        StateDir::with_redactor(
            root,
            Redactor::new(RedactorConfig {
                home: Some("/home/sam".to_owned()),
                host: Some("sams-laptop".to_owned()),
                ..RedactorConfig::default()
            }),
        )
    }

    fn new_run() -> RunRecord {
        RunRecord::new(MachineId::generate(), RunKind::Setup, RunState::Welcome)
    }

    fn plan_for(run: &RunRecord, profile_hash: &str) -> Plan {
        serde_json::from_value(json!({
            "plan_id": PlanId::generate(),
            "run_id": run.run_id,
            "machine_id": run.machine_id,
            "kb_release": 1,
            "profile_hash": profile_hash,
            "intent": Intent::Balanced,
        }))
        .unwrap()
    }

    fn undo_record(run: &RunRecord, journal_seq: u64) -> UndoRecord {
        UndoRecord {
            seq: 0,
            at: fire_types::Timestamp::now(),
            run_id: run.run_id,
            journal_seq,
            step: None,
            safety: SafetyClass::S1,
            action: UndoAction::RemovePath {
                path: "engines/example/b1".to_owned(),
                kind: PathKind::Dir,
            },
            before: None,
        }
    }

    #[test]
    fn a_run_is_created_saved_loaded_and_listed() {
        let root = tempfile::tempdir().unwrap();
        let dir = state(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let store = RunStore::new(&dir);
        assert_eq!(store.list().unwrap().len(), 0);

        let mut run = new_run();
        let handle = store.create(&lock, &run).unwrap();
        assert_eq!(handle.rel().as_str(), format!("runs/{}", run.run_id));
        assert_eq!(handle.load().unwrap(), run);

        run.state = RunState::Probe;
        run.status = fire_types::RunStatus::InProgress;
        handle.save(&lock, &run).unwrap();
        assert_eq!(
            store.open(run.run_id).unwrap().load().unwrap().state,
            RunState::Probe
        );

        let second = new_run();
        store.create(&lock, &second).unwrap();
        let mut expected = vec![run.run_id, second.run_id];
        expected.sort_unstable();
        assert_eq!(store.list().unwrap(), expected);

        assert!(store.create(&lock, &run).is_err());
        assert!(matches!(
            store.open(RunId::generate()),
            Err(StateError::NotFound { .. })
        ));
    }

    #[test]
    fn journal_seq_counts_from_one_across_close_and_reopen() {
        let root = tempfile::tempdir().unwrap();
        let dir = state(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = new_run();
        let handle = RunStore::new(&dir).create(&lock, &run).unwrap();
        let note = || JournalRecord::new(run.run_id, RunState::Execute, JournalKind::Note);

        {
            let mut journal = handle.journal(&lock).unwrap();
            assert_eq!(journal.last_seq(), 0);
            assert_eq!(journal.append(note()).unwrap().seq, 1);
            assert_eq!(journal.append(note()).unwrap().seq, 2);
        }
        {
            let mut journal = handle.journal(&lock).unwrap();
            assert_eq!(journal.last_seq(), 2);
            assert_eq!(journal.recovery().dropped_bytes, 0);
            assert_eq!(journal.append(note()).unwrap().seq, 3);
        }
        let (records, _) = handle.read_journal().unwrap();
        assert_eq!(records.iter().map(|r| r.seq).collect::<Vec<_>>(), [1, 2, 3]);
    }

    #[test]
    fn a_journal_with_a_gap_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let dir = state(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = new_run();
        let handle = RunStore::new(&dir).create(&lock, &run).unwrap();
        let mut first = JournalRecord::new(run.run_id, RunState::Plan, JournalKind::Note);
        first.seq = 1;
        let mut third = first.clone();
        third.seq = 3;
        let text = format!(
            "{}\n{}\n",
            serde_json::to_string(&first).unwrap(),
            serde_json::to_string(&third).unwrap()
        );
        fs::write(dir.path(&handle.rel().join(JOURNAL_FILE).unwrap()), text).unwrap();

        assert!(matches!(
            handle.read_journal(),
            Err(StateError::Corrupt { line: Some(2), .. })
        ));
        assert!(matches!(
            handle.journal(&lock),
            Err(StateError::Corrupt { line: Some(2), .. })
        ));
    }

    #[test]
    fn a_plan_is_approved_once_and_nothing_else_of_it_changes() {
        let root = tempfile::tempdir().unwrap();
        let dir = state(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = new_run();
        let handle = RunStore::new(&dir).create(&lock, &run).unwrap();
        let approval = |at: &str| -> Approval {
            serde_json::from_value(json!({ "by": "user", "at": at })).unwrap()
        };
        let first = approval("2026-11-14T10:00:00.000Z");

        // A run with no plan has nothing to approve.
        assert_eq!(
            handle.approve_plan(&lock, &first).unwrap(),
            Approved::NoPlan
        );

        let plan = plan_for(&run, "first");
        handle.replace_plan(&lock, &plan).unwrap();
        assert_eq!(handle.plan().unwrap().unwrap().approval, None);
        let Approved::Written(written) = handle.approve_plan(&lock, &first).unwrap() else {
            panic!("the approval was not written");
        };
        assert_eq!(written.approval, Some(first.clone()));
        // The plan on disk is the plan that was there, with the approval and nothing else
        // changed; and no earlier plan was kept beside it, because this is not another plan.
        let on_disk = handle.plan().unwrap().unwrap();
        assert_eq!(on_disk, *written);
        let mut unapproved = on_disk.clone();
        unapproved.approval = None;
        assert_eq!(unapproved, plan);
        assert_eq!(handle.plan_revision(1).unwrap(), None);

        // A second approval changes nothing: the first one stands.
        let second = approval("2026-11-15T10:00:00.000Z");
        let Approved::Already(kept) = handle.approve_plan(&lock, &second).unwrap() else {
            panic!("a plan was approved twice");
        };
        assert_eq!(kept.approval, Some(first));
        assert_eq!(handle.plan().unwrap().unwrap(), *kept);
    }

    #[test]
    fn a_torn_journal_line_is_repaired_and_the_count_continues() {
        let root = tempfile::tempdir().unwrap();
        let dir = state(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = new_run();
        let handle = RunStore::new(&dir).create(&lock, &run).unwrap();
        let note = || JournalRecord::new(run.run_id, RunState::Execute, JournalKind::Note);
        handle.journal(&lock).unwrap().append(note()).unwrap();

        let path = dir.path(&handle.rel().join(JOURNAL_FILE).unwrap());
        let mut bytes = fs::read(&path).unwrap();
        bytes.extend_from_slice(b"{\"seq\":2,\"at\":\"2026-");
        fs::write(&path, bytes).unwrap();

        let mut journal = handle.journal(&lock).unwrap();
        assert_eq!(journal.recovery().dropped_bytes, 20);
        assert_eq!(journal.append(note()).unwrap().seq, 2);
        assert_eq!(handle.read_journal().unwrap().0.len(), 2);
    }

    #[test]
    fn a_plan_loses_identity_only_in_its_reasons() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::with_redactor(
            root.path(),
            Redactor::new(RedactorConfig {
                host: Some("user".to_owned()),
                ..RedactorConfig::default()
            }),
        );
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = new_run();
        let handle = RunStore::new(&dir).create(&lock, &run).unwrap();
        let mut plan = plan_for(&run, "hash");
        plan.slots.push(
            serde_json::from_value(json!({
                "slot": "text",
                "engine": "engine.example",
                "variant": "any",
                "model": "model.example",
                "artifact": "example.q4",
                "estimate": { "level": "prior" },
                "chosen_by": "user",
                "why": "picked by the person at user"
            }))
            .unwrap(),
        );
        handle.replace_plan(&lock, &plan).unwrap();
        let stored = handle.plan().unwrap().unwrap();
        assert_eq!(stored.slots[0].chosen_by, fire_types::ChosenBy::User);
        assert_eq!(stored.slots[0].why, "picked by the person at <host>");
    }

    #[test]
    fn journals_lose_identity_and_undo_records_keep_real_paths() {
        let root = tempfile::tempdir().unwrap();
        let dir = state(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = new_run();
        let handle = RunStore::new(&dir).create(&lock, &run).unwrap();

        let mut record = JournalRecord::new(run.run_id, RunState::Execute, JournalKind::Result);
        record.message = Some("wrote /home/sam/.config/x on sams-laptop".to_owned());
        record
            .outputs
            .insert("hub_token".to_owned(), json!("anything"));
        let written = handle.journal(&lock).unwrap().append(record).unwrap();
        assert_eq!(written.seq, 1);
        let (journal, _) = handle.read_journal().unwrap();
        assert_eq!(
            journal[0].message.as_deref(),
            Some("wrote ~/.config/x on <host>")
        );
        assert_eq!(journal[0].outputs["hub_token"], json!("[redacted]"));

        let mut undo = undo_record(&run, 1);
        undo.action = UndoAction::RestoreFile {
            path: "/home/sam/.config/x".to_owned(),
        };
        handle.undo_log(&lock).unwrap().append(undo).unwrap();
        let (undo, _) = handle.read_undo().unwrap();
        assert_eq!(
            undo[0].action,
            UndoAction::RestoreFile {
                path: "/home/sam/.config/x".to_owned()
            }
        );
    }

    #[test]
    fn a_host_named_like_a_state_cannot_corrupt_a_record() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::with_redactor(
            root.path(),
            Redactor::new(RedactorConfig {
                host: Some("setup".to_owned()),
                ..RedactorConfig::default()
            }),
        );
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let mut run = new_run();
        run.constraints
            .insert("note".to_owned(), json!("first setup on setup"));
        let handle = RunStore::new(&dir).create(&lock, &run).unwrap();
        let loaded = handle.load().unwrap();
        assert_eq!(loaded.kind, RunKind::Setup);
        assert_eq!(loaded.constraints["note"], json!("first <host> on <host>"));
    }

    #[test]
    fn undo_records_are_numbered_like_the_journal() {
        let root = tempfile::tempdir().unwrap();
        let dir = state(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = new_run();
        let handle = RunStore::new(&dir).create(&lock, &run).unwrap();
        let mut log = handle.undo_log(&lock).unwrap();
        assert_eq!(log.append(undo_record(&run, 4)).unwrap().seq, 1);
        assert_eq!(log.append(undo_record(&run, 9)).unwrap().seq, 2);
        drop(log);
        assert_eq!(handle.undo_log(&lock).unwrap().last_seq(), 2);
        let (records, recovery) = handle.read_undo().unwrap();
        assert_eq!(records[1].journal_seq, 9);
        assert_eq!(recovery.records, 2);
    }

    #[test]
    fn replacing_a_plan_keeps_every_earlier_one() {
        let root = tempfile::tempdir().unwrap();
        let dir = state(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = new_run();
        let handle = RunStore::new(&dir).create(&lock, &run).unwrap();
        assert_eq!(handle.plan().unwrap(), None);

        assert_eq!(
            handle
                .replace_plan(&lock, &plan_for(&run, "first"))
                .unwrap(),
            0
        );
        assert_eq!(
            handle
                .replace_plan(&lock, &plan_for(&run, "second"))
                .unwrap(),
            1
        );
        assert_eq!(
            handle
                .replace_plan(&lock, &plan_for(&run, "third"))
                .unwrap(),
            2
        );

        assert_eq!(handle.plan().unwrap().unwrap().profile_hash, "third");
        assert_eq!(
            handle.plan_revision(1).unwrap().unwrap().profile_hash,
            "first"
        );
        assert_eq!(
            handle.plan_revision(2).unwrap().unwrap().profile_hash,
            "second"
        );
        assert_eq!(handle.plan_revision(3).unwrap(), None);
    }
}
