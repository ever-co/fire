// SPDX-License-Identifier: Apache-2.0
//! The run's files: the only thing this crate writes (spec F09, D-F09-4 and D-F09-22).
//!
//! Three files, all of them F01's and all inside the run's own folder: `run.json`,
//! `journal.jsonl` and `plan.json`. Everything goes through F01's run store, which takes the held
//! single-writer lock and passes the redactor, so this module never names a path and never opens
//! a file itself. It is also the only module of the crate that is allowed to hold the state
//! root's handle at all, which `tests/discipline.rs` checks.

use fire_state::{Journal, RunHandle, RunStore, Scrub, StateDir, StateLock};
use fire_types::{
    JournalKind, JournalRecord, MachineId, Plan, RunId, RunKind, RunRecord, Timestamp,
    Transition as StateMove,
};

use crate::error::AgentError;
use crate::event::{CallRecord, Event};
use crate::events::{Publish, of_record};
use crate::stage::Stage;

/// Where the machine writes what it did. One implementation writes a run's journal; the other
/// keeps the records in memory, for a caller that wants the ladder without a state root.
pub trait Log {
    /// Records one event of the stage the run stands in.
    fn event(&mut self, stage: Stage, event: &Event) -> Result<(), AgentError>;
    /// Records one brain call of the stage the run stands in.
    fn call(&mut self, stage: Stage, record: &CallRecord) -> Result<(), AgentError>;
}

/// One event as a journal record. `seq` is assigned when it is appended.
pub fn event_record(run_id: RunId, stage: Stage, event: &Event) -> JournalRecord {
    let mut record = JournalRecord::new(run_id, stage.run_state(), JournalKind::Note);
    record.outputs = event.to_outputs();
    record.message = Some(event.sentence().to_owned());
    record
}

/// One brain call as a journal record.
pub fn call_record(run_id: RunId, stage: Stage, call: &CallRecord) -> JournalRecord {
    let mut record = JournalRecord::new(run_id, stage.run_state(), JournalKind::Brain);
    record.brain = Some(call.to_object());
    record.duration_ms = call.usage.as_ref().map(|usage| usage.latency_ms);
    record
}

/// One move of the machine as a journal record, written in the stage that is being left.
pub fn transition_record(run_id: RunId, from: Stage, to: Stage) -> JournalRecord {
    let mut record = JournalRecord::new(run_id, from.run_state(), JournalKind::Transition);
    record.transition = Some(StateMove {
        from: from.run_state(),
        to: to.run_state(),
    });
    record
}

/// A log kept in memory.
#[derive(Debug, Default)]
pub struct MemoryLog {
    run_id: Option<RunId>,
    records: Vec<JournalRecord>,
}

impl MemoryLog {
    /// An empty log.
    pub fn new() -> Self {
        Self::default()
    }

    /// What was recorded, in order.
    pub fn records(&self) -> &[JournalRecord] {
        &self.records
    }

    /// The events that were recorded, in order, without the brain calls.
    pub fn events(&self) -> Vec<Event> {
        self.records
            .iter()
            .filter(|record| record.kind == JournalKind::Note)
            .filter_map(|record| Event::from_outputs(&record.outputs).ok())
            .collect()
    }

    fn push(&mut self, mut record: JournalRecord) {
        record.seq = self.records.len() as u64 + 1;
        self.records.push(record);
    }

    fn run_id(&mut self) -> RunId {
        *self.run_id.get_or_insert_with(RunId::generate)
    }
}

impl Log for MemoryLog {
    fn event(&mut self, stage: Stage, event: &Event) -> Result<(), AgentError> {
        let record = event_record(self.run_id(), stage, event);
        self.push(record);
        Ok(())
    }

    fn call(&mut self, stage: Stage, record: &CallRecord) -> Result<(), AgentError> {
        let record = call_record(self.run_id(), stage, record);
        self.push(record);
        Ok(())
    }
}

/// The files of one run, open for writing under the held lock.
#[derive(Debug)]
pub struct RunFiles<'a> {
    dir: &'a StateDir,
    handle: RunHandle<'a>,
    lock: &'a StateLock,
    journal: Journal<'a>,
    run: RunRecord,
    /// Where the run's events go, when somebody is listening.
    events: Option<Listener<'a>>,
}

/// Whoever is listening to the run's events. Kept behind a name so that the files can still
/// be printed for a failing test without asking every listener to be printable.
struct Listener<'a>(Box<dyn Publish + 'a>);

impl std::fmt::Debug for Listener<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Listener")
    }
}

/// The review's file in a run's folder (D-F09-37).
pub const REVIEW_FILE: &str = "review.json";

impl<'a> RunFiles<'a> {
    /// Creates a new run of this kind for this machine, standing at the first stage.
    pub fn begin(
        dir: &'a StateDir,
        lock: &'a StateLock,
        machine_id: MachineId,
        kind: RunKind,
    ) -> Result<Self, AgentError> {
        Self::create(
            dir,
            lock,
            RunRecord::new(machine_id, kind, Stage::Welcome.run_state()),
        )
    }

    /// Creates the run's folder and its `run.json`.
    pub fn create(
        dir: &'a StateDir,
        lock: &'a StateLock,
        run: RunRecord,
    ) -> Result<Self, AgentError> {
        let handle = RunStore::new(dir).create(lock, &run)?;
        let journal = handle.journal(lock)?;
        Ok(Self {
            dir,
            handle,
            lock,
            journal,
            run,
            events: None,
        })
    }

    /// Opens an existing run and reads its journal.
    ///
    /// An interrupted last line of the journal is repaired by F01 on the way in, which is what
    /// makes a run that was killed mid-write readable at all.
    pub fn open(
        dir: &'a StateDir,
        lock: &'a StateLock,
        run_id: RunId,
    ) -> Result<(Self, Vec<JournalRecord>), AgentError> {
        let handle = RunStore::new(dir).open(run_id)?;
        let run = handle.load()?;
        // Opened for appending first, so a torn last line is repaired before it is read.
        let journal = handle.journal(lock)?;
        let (records, _) = handle.read_journal()?;
        Ok((
            Self {
                dir,
                handle,
                lock,
                journal,
                run,
                events: None,
            },
            records,
        ))
    }

    /// The same files, publishing every event of the run from here on (D-F09-38).
    ///
    /// An event is published after the journal line it reads is on disk, so a listener is never
    /// told of something a reader of the files cannot find.
    #[must_use]
    pub fn publishing(mut self, events: Box<dyn Publish + 'a>) -> Self {
        self.events = Some(Listener(events));
        self
    }

    fn published(&mut self, record: &JournalRecord) {
        if let Some(events) = self.events.as_mut()
            && let Some(event) = of_record(record)
        {
            events.0.publish(&event);
        }
    }

    /// Writes the review into the run's folder, atomically, replacing an earlier one, and
    /// returns the document exactly as it was written.
    ///
    /// The review is derived: the journal, the plan, the release and the profile give it again.
    /// It is kept as a file so that a reader that takes no lock — the server — shows the very
    /// document the command printed, and not a second rendering of the same plan.
    ///
    /// The document is handed back, and not read back, on purpose: a number written as text and
    /// parsed again can come out different in its last digit, and then the command and the file
    /// would disagree about the plan they both show.
    pub fn write_review<T: serde::Serialize>(
        &self,
        review: &T,
    ) -> Result<serde_json::Value, AgentError> {
        let mut document = serde_json::to_value(review).map_err(|error| AgentError::Ranking {
            reason: format!("the review cannot be written as a document: {error}"),
        })?;
        // What F01 would remove on the way to disk is removed here first, so that what is
        // handed back is what the file holds.
        self.dir
            .redactor()
            .redact_json(&mut document, Scrub::SecretsAndIdentity);
        self.dir.write_json(
            self.lock,
            &self.review_rel()?,
            &document,
            Scrub::SecretsAndIdentity,
        )?;
        Ok(document)
    }

    /// Lays a policy's refusal into the run's review (spec F19, D-F19-85). `review` is the
    /// document as it was written, the one [`Self::write_review`] handed back and never one read
    /// back from the file, for the reason that method gives; it gains `policy_refusal`, and every
    /// other member stays as it was. Returns the document as it is now written.
    pub fn write_policy_refusal(
        &self,
        review: &serde_json::Value,
        refusal: &crate::policy::PolicyRefusal,
    ) -> Result<serde_json::Value, AgentError> {
        let mut document = review.clone();
        let refusal = serde_json::to_value(refusal).map_err(|error| AgentError::Ranking {
            reason: format!("the policy's refusal cannot be written as a document: {error}"),
        })?;
        document
            .as_object_mut()
            .ok_or_else(|| AgentError::Ranking {
                reason: "the review is not a document of members".to_owned(),
            })?
            .insert("policy_refusal".to_owned(), refusal);
        self.write_review(&document)
    }

    /// Where the review is, relative to the state root.
    pub fn review_rel(&self) -> Result<fire_state::RelPath, AgentError> {
        Ok(self.handle.rel().join(REVIEW_FILE)?)
    }

    /// The run record as it was last written.
    pub const fn run(&self) -> &RunRecord {
        &self.run
    }

    /// The run's id.
    pub const fn run_id(&self) -> RunId {
        self.run.run_id
    }

    /// The stage `run.json` names.
    pub fn stage(&self) -> Result<Stage, AgentError> {
        stage_of(&self.run)
    }

    /// Moves the run to `to`: the journal first, then `run.json` (D-F09-5).
    ///
    /// A move that is not in the table is refused before anything is written.
    pub fn transition(&mut self, to: Stage) -> Result<(), AgentError> {
        let from = self.stage()?;
        if !from.may_move_to(to) {
            return Err(AgentError::IllegalTransition { from, to });
        }
        let line = self
            .journal
            .append(transition_record(self.run.run_id, from, to))?;
        self.settle(to)?;
        // After `run.json`, so that a listener told of the state finds it in the record too.
        self.published(&line);
        Ok(())
    }

    /// Rewrites `run.json` so that it names `stage`, without a journal line. Used when the
    /// journal is already one move ahead of the record (D-F09-23).
    pub fn settle(&mut self, stage: Stage) -> Result<(), AgentError> {
        let now = Timestamp::now();
        self.run.state = stage.run_state();
        self.run.status = stage.status();
        self.run.updated = now;
        if self.run.started.is_none() && stage != Stage::Welcome {
            self.run.started = Some(now);
        }
        if stage.is_final() {
            self.run.finished = Some(now);
        }
        self.handle.save(self.lock, &self.run)?;
        Ok(())
    }

    /// Changes the run record's own fields and rewrites `run.json`.
    pub fn update(&mut self, change: impl FnOnce(&mut RunRecord)) -> Result<(), AgentError> {
        change(&mut self.run);
        self.run.updated = Timestamp::now();
        self.handle.save(self.lock, &self.run)?;
        Ok(())
    }

    /// Writes the plan. An earlier plan of this run is kept beside it; the number kept is
    /// returned.
    pub fn write_plan(&mut self, plan: &Plan) -> Result<u32, AgentError> {
        let kept = self.handle.replace_plan(self.lock, plan)?;
        self.update(|run| run.plan_revision = kept + 1)?;
        Ok(kept)
    }

    /// The plan on disk, when the run has one.
    pub fn plan(&self) -> Result<Option<Plan>, AgentError> {
        Ok(self.handle.plan()?)
    }

    /// Writes the approval into the run's plan — once (D-F09-51) — and, when it was written
    /// now, the `approved` line that says so, which a view following the run reads as the
    /// event `approved` (spec F09, D-F09-111). It is the one way an approval is written: by
    /// `fire setup`, and by the server's `Host` (F12, D-F12-63).
    pub fn approve(
        &mut self,
        approval: &fire_types::Approval,
    ) -> Result<fire_state::Approved, AgentError> {
        let approved = self.handle.approve_plan(self.lock, approval)?;
        if matches!(approved, fire_state::Approved::Written(_)) {
            let stage = self.stage()?;
            Log::event(
                self,
                stage,
                &Event::Approved {
                    max_class: approval.granted(),
                    consent: approval.consent.clone(),
                },
            )?;
        }
        Ok(approved)
    }

    /// Closes a run a newer plan took the place of (spec F12, D-F12-92): the `superseded` line
    /// naming the newer run, then the move to `CANCELLED`. A run that has ended is left as it is.
    pub fn supersede(&mut self, by: fire_types::RunId) -> Result<(), AgentError> {
        let stage = self.stage()?;
        if stage.is_final() {
            return Ok(());
        }
        Log::event(self, stage, &Event::Superseded { by })?;
        self.transition(Stage::Cancelled)
    }
}

impl Log for RunFiles<'_> {
    fn event(&mut self, stage: Stage, event: &Event) -> Result<(), AgentError> {
        let line = self
            .journal
            .append(event_record(self.run.run_id, stage, event))?;
        self.published(&line);
        Ok(())
    }

    fn call(&mut self, stage: Stage, record: &CallRecord) -> Result<(), AgentError> {
        self.journal
            .append(call_record(self.run.run_id, stage, record))?;
        Ok(())
    }
}

/// The stage a run record names, or the refusal for a state this build has no stage for.
pub fn stage_of(run: &RunRecord) -> Result<Stage, AgentError> {
    Stage::from_run_state(run.state).ok_or_else(|| AgentError::UnsupportedState {
        state: serde_json::to_value(run.state)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::{Channel, InstallScope, MachineId, RunKind, RunState, RunStatus};

    fn root() -> (tempfile::TempDir, StateDir) {
        let folder = tempfile::tempdir().unwrap();
        fire_state::init(
            folder.path(),
            &fire_state::InitOptions {
                scope: InstallScope::User,
                version: "0.0.0".to_owned(),
                channel: Channel::Edge,
            },
        )
        .unwrap();
        let dir = StateDir::new(folder.path());
        (folder, dir)
    }

    fn new_run() -> RunRecord {
        RunRecord::new(MachineId::generate(), RunKind::Setup, RunState::Welcome)
    }

    #[test]
    fn a_move_writes_the_journal_and_then_the_record() {
        let (folder, dir) = root();
        let lock = StateLock::acquire(folder.path(), "test", "0").unwrap();
        let mut files = RunFiles::create(&dir, &lock, new_run()).unwrap();
        files.transition(Stage::KbSync).unwrap();
        files
            .event(Stage::KbSync, &Event::ReleaseRecorded { kb_release: 7 })
            .unwrap();

        let run_id = files.run_id();
        drop(files);
        let (files, records) = RunFiles::open(&dir, &lock, run_id).unwrap();
        assert_eq!(files.stage().unwrap(), Stage::KbSync);
        assert_eq!(files.run().status, RunStatus::InProgress);
        assert!(files.run().started.is_some());
        assert_eq!(records.len(), 2);
        assert_eq!(records[0].kind, JournalKind::Transition);
        assert_eq!(records[0].state, RunState::Welcome);
        assert_eq!(
            records[0].transition,
            Some(StateMove {
                from: RunState::Welcome,
                to: RunState::KbSync
            })
        );
        assert_eq!(
            Event::from_outputs(&records[1].outputs).unwrap(),
            Event::ReleaseRecorded { kb_release: 7 }
        );
        assert!(records[1].message.is_some());
    }

    /// What a listener is told is what a reader of the journal works out, line for line.
    #[test]
    fn what_is_published_is_the_reading_of_what_was_written() {
        struct Heard(std::sync::Arc<std::sync::Mutex<Vec<fire_types::RunEvent>>>);
        impl Publish for Heard {
            fn publish(&mut self, event: &fire_types::RunEvent) {
                self.0.lock().unwrap().push(event.clone());
            }
        }

        let (folder, dir) = root();
        let lock = StateLock::acquire(folder.path(), "test", "0").unwrap();
        let heard = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let mut files = RunFiles::create(&dir, &lock, new_run())
            .unwrap()
            .publishing(Box::new(Heard(heard.clone())));
        files.transition(Stage::KbSync).unwrap();
        // A line that is no event for a view: nothing is published for it.
        files
            .event(Stage::KbSync, &Event::ReleaseRecorded { kb_release: 7 })
            .unwrap();
        files
            .event(
                Stage::KbSync,
                &Event::ReviewWritten {
                    plan_revision: 1,
                    complete: false,
                },
            )
            .unwrap();
        files
            .write_review(&serde_json::json!({ "outcome": "plan_incomplete" }))
            .unwrap();
        let written: serde_json::Value = dir
            .read_json(&files.review_rel().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(written["outcome"], "plan_incomplete");

        let run_id = files.run_id();
        drop(files);
        let (_, records) = RunFiles::open(&dir, &lock, run_id).unwrap();
        let heard = heard.lock().unwrap().clone();
        assert_eq!(heard, crate::events::of_journal(&records));
        assert_eq!(heard.len(), 2);
        assert_eq!(heard[0].what.name(), "state_entered");
        assert_eq!(heard[1].what.name(), "review_ready");
    }

    /// Spec F19, D-F19-85: a policy's refusal is laid into the review as it was written: the
    /// file gains `policy_refusal`, and every other member, a figure with all its digits
    /// included, is the one the review was written with.
    #[test]
    fn a_policys_refusal_is_laid_into_the_review_as_it_was_written() {
        let (folder, dir) = root();
        let lock = StateLock::acquire(folder.path(), "test", "0").unwrap();
        let files = RunFiles::create(&dir, &lock, new_run()).unwrap();
        let written = files
            .write_review(&serde_json::json!({
                "outcome": "planned",
                "figure": 0.1 + 0.2,
                "steps": [{ "n": 2, "recipe": "engine.example/install" }]
            }))
            .unwrap();
        let refusal = crate::policy::PolicyRefusal {
            code: fire_types::ActionCode::ConsentMissing,
            detail: "step 2 comes from the variant `v2`".to_owned(),
            unverified: vec![crate::policy::Unverified {
                n: 2,
                recipe: fire_types::KbRef::from("engine.example/install"),
                variant: "v2".to_owned(),
                provenance: Some(fire_types::recipe::ProvenanceStatus::Derived),
            }],
        };
        let laid = files.write_policy_refusal(&written, &refusal).unwrap();
        let on_disk: serde_json::Value = dir
            .read_json(&files.review_rel().unwrap())
            .unwrap()
            .unwrap();
        // Read back from text, a figure may differ in its last digit; the refusal holds none.
        assert_eq!(on_disk["policy_refusal"], laid["policy_refusal"]);
        assert_eq!(on_disk["steps"], written["steps"]);
        assert_eq!(
            laid["policy_refusal"],
            serde_json::to_value(&refusal).unwrap()
        );
        let mut without = laid.clone();
        without.as_object_mut().unwrap().remove("policy_refusal");
        assert_eq!(without, written);
        assert_eq!(laid["figure"].as_f64(), Some(0.1 + 0.2));
        // A document that is not one of members is refused, and the file is left as it was.
        assert!(
            files
                .write_policy_refusal(&serde_json::json!([1]), &refusal)
                .is_err()
        );
        let after: serde_json::Value = dir
            .read_json(&files.review_rel().unwrap())
            .unwrap()
            .unwrap();
        assert_eq!(after["policy_refusal"], laid["policy_refusal"]);
    }

    /// Spec F09, D-F09-111: an approval is written once into the plan, with one `approved`
    /// line that a view reads as the event; a second approval writes neither.
    #[test]
    fn an_approval_is_written_once_with_the_line_a_view_is_told_of() {
        let (folder, dir) = root();
        let lock = StateLock::acquire(folder.path(), "test", "0").unwrap();
        let mut files = RunFiles::create(&dir, &lock, new_run()).unwrap();
        for stage in [
            Stage::KbSync,
            Stage::BrainSelect,
            Stage::BrainCheck,
            Stage::Probe,
            Stage::Filter,
            Stage::Intent,
            Stage::Plan,
            Stage::Validate,
            Stage::Review,
        ] {
            files.transition(stage).unwrap();
        }
        let run_id = files.run_id();
        let plan: Plan = serde_json::from_value(serde_json::json!({
            "schema_version": 1,
            "plan_id": "pln_01JD3W5N8Q0000000000000001",
            "run_id": run_id.to_string(),
            "machine_id": files.run().machine_id.to_string(),
            "kb_release": 1,
            "profile_hash": "9c1e",
            "intent": "balanced",
            "slots": [],
            "steps": [],
            "totals": { "download_bytes": 0, "disk_bytes": 0, "elevations": 0 }
        }))
        .unwrap();
        files.write_plan(&plan).unwrap();
        let approval: fire_types::Approval = serde_json::from_value(serde_json::json!({
            "by": "user", "at": "2026-11-16T10:00:00.000Z", "max_class": "S3",
            "consent": ["licence"]
        }))
        .unwrap();
        let before = RunFiles::open(&dir, &lock, run_id).unwrap().1.len();
        assert!(matches!(
            files.approve(&approval).unwrap(),
            fire_state::Approved::Written(_)
        ));
        assert!(matches!(
            files.approve(&approval).unwrap(),
            fire_state::Approved::Already(_)
        ));
        drop(files);
        let (files, records) = RunFiles::open(&dir, &lock, run_id).unwrap();
        assert_eq!(files.plan().unwrap().unwrap().approval, Some(approval));
        assert_eq!(records.len(), before + 1);
        let told = crate::events::of_record(records.last().unwrap()).unwrap();
        assert_eq!(
            told.what,
            fire_types::RunEventKind::Approved {
                max_class: fire_types::SafetyClass::S3,
                consent: vec![fire_types::kb::ConsentFlag::Licence],
            }
        );
        assert_eq!(records.last().unwrap().state, RunState::Review);
    }

    #[test]
    fn an_illegal_move_is_refused_and_writes_nothing() {
        let (folder, dir) = root();
        let lock = StateLock::acquire(folder.path(), "test", "0").unwrap();
        let mut files = RunFiles::create(&dir, &lock, new_run()).unwrap();
        let error = files.transition(Stage::Review).unwrap_err();
        assert_eq!(error.code(), "illegal_transition");

        let run_id = files.run_id();
        drop(files);
        let (files, records) = RunFiles::open(&dir, &lock, run_id).unwrap();
        assert_eq!(files.stage().unwrap(), Stage::Welcome);
        assert!(records.is_empty(), "a refused move leaves no line");
    }

    #[test]
    fn a_run_in_a_state_this_build_does_not_have_is_refused() {
        let mut run = new_run();
        run.state = RunState::Execute;
        let error = stage_of(&run).unwrap_err();
        assert_eq!(error.code(), "unsupported_state");
        assert!(error.to_string().contains("EXECUTE"));
    }

    #[test]
    fn the_memory_log_numbers_its_records_like_a_journal() {
        let mut log = MemoryLog::new();
        log.event(Stage::Plan, &Event::BrainBudgetSpent).unwrap();
        log.event(Stage::Plan, &Event::PlanChecked).unwrap();
        assert_eq!(
            log.records().iter().map(|r| r.seq).collect::<Vec<_>>(),
            [1, 2]
        );
        assert_eq!(log.events(), [Event::BrainBudgetSpent, Event::PlanChecked]);
    }
}
