// SPDX-License-Identifier: Apache-2.0
//! A recorder over a run's own files (spec F04, D-F04-21).
//!
//! F09 owns the recorder a real run is carried with, because the run's journal has one
//! writer and that writer is the run machine. This one is the same thing over the same
//! files — `runs/<run_id>/journal.jsonl`, `undo.jsonl`, and the state root's
//! `ownership.jsonl`, each appended through `fire-state` with the lock that was lent — so that
//! this crate's own tests carry an action out against the real files, and so that F09 has one
//! to start from. Every call is flushed to the disk before it returns, because `fire-state`
//! flushes every line it appends.

use fire_kb::verify::sha256_hex;
use fire_state::atomic::{AtomicOptions, write_atomic};
use fire_state::{
    Journal, OwnershipManifest, RelPath, RunHandle, StateDir, StateError, StateLock, UndoLog,
};
use fire_types::action::{Action, ActionOutcome};
use fire_types::{
    BeforeState, JournalKind, JournalRecord, Object, OwnedKind, OwnershipChange, OwnershipRecord,
    RunId, RunState, SafetyClass, StepRef, StepResult, Timestamp, Transition, UndoAction,
    UndoRecord,
};

use super::inverse::backup_of;

use crate::effects::Recorder;

/// The name of the output that says which action of the list a line is about.
pub(crate) const ACTION: &str = "action";
/// The name of the output that holds why an action failed.
pub(crate) const CODE: &str = "code";
/// The name of the output that says a finished action is open again (D-F04-67).
pub(crate) const REOPENED: &str = "reopened";
/// The name of the output that says which declared alternative skipped an action.
pub(crate) const SKIPPED_BY: &str = "skipped_by";

/// The code a state that carried nothing is left with (spec F09, D-F09-50): no action of the
/// plan runs in it, so it was passed through. It is written as a note in that state and on
/// the transition that leaves it, and it is never a result: nothing ran, so nothing passed.
pub const NO_RECIPE: &str = "no_recipe";

/// What a run's files hold: its journal and its undo log, as they were read.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct History {
    /// Every line of the journal, in order.
    pub journal: Vec<JournalRecord>,
    /// Every record of the undo log, in order.
    pub undo: Vec<UndoRecord>,
}

impl History {
    /// Reads the two files of a run. It takes no lock and changes nothing.
    pub fn read(run: &RunHandle<'_>) -> Result<Self, StateError> {
        Ok(Self {
            journal: run.read_journal()?.0,
            undo: run.read_undo()?.0,
        })
    }
}

/// Which state of a run carries an action out, and the order the states come in: the run
/// machine's rule (spec F09, D-F09-50), handed to the recorder that writes the moves.
#[derive(Debug, Clone, Copy)]
pub struct Stages {
    /// The state that carries an action out.
    pub of: fn(&Action) -> RunState,
    /// The states a run passes through while its list is carried out, in order.
    pub order: &'static [RunState],
    /// The states of `order` that carry actions of the list. One that is left along the
    /// order with no action carried in it was passed through, and the journal says
    /// [`NO_RECIPE`].
    pub carrying: &'static [RunState],
}

/// Whoever is told of every line of the journal once it is on disk.
type Observer<'a> = Box<dyn FnMut(&JournalRecord) + 'a>;

/// A [`Recorder`] over the files of one run.
pub struct StateRecorder<'a> {
    run_id: RunId,
    state: RunState,
    journal: Journal<'a>,
    undo: UndoLog<'a>,
    dir: &'a StateDir,
    lock: &'a StateLock,
    stages: Option<Stages>,
    observer: Option<Observer<'a>>,
    /// Whether an action was started in the state the run is in.
    carried: bool,
}

impl std::fmt::Debug for StateRecorder<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StateRecorder")
            .field("run_id", &self.run_id)
            .field("state", &self.state)
            .finish_non_exhaustive()
    }
}

impl<'a> StateRecorder<'a> {
    /// Opens the journal and the undo log of `run` for appending. Every line it writes says
    /// the run was in `state`.
    pub fn open(
        dir: &'a StateDir,
        lock: &'a StateLock,
        run: &RunHandle<'_>,
        state: RunState,
    ) -> Result<Self, StateError> {
        // Opened for appending first, so a torn last line is repaired before it is read.
        let journal = run.journal(lock)?;
        let carried = run
            .read_journal()?
            .0
            .iter()
            .any(|line| line.kind == JournalKind::Step && line.state == state);
        Ok(Self {
            run_id: run.run_id(),
            state,
            journal,
            undo: run.undo_log(lock)?,
            dir,
            lock,
            stages: None,
            observer: None,
            carried,
        })
    }

    /// The same recorder, moving the run through its states as the list is carried out:
    /// before an action's `step` line, the run is moved to the state that carries it, one
    /// `transition` line for every state on the way.
    #[must_use]
    pub const fn staged(mut self, stages: Stages) -> Self {
        self.stages = Some(stages);
        self
    }

    /// The same recorder, telling `observer` of every line of the journal once it is on
    /// disk: whoever follows a run is never told of something the files do not hold.
    #[must_use]
    pub fn observed(mut self, observer: Observer<'a>) -> Self {
        self.observer = Some(observer);
        self
    }

    /// The state the run's lines are written in.
    pub const fn state(&self) -> RunState {
        self.state
    }

    fn append(&mut self, line: JournalRecord) -> Result<JournalRecord, StateError> {
        let written = self.journal.append(line)?;
        if let Some(observer) = self.observer.as_mut() {
            observer(&written);
        }
        Ok(written)
    }

    /// Moves the run to `to`: one `transition` line, written in the state that is left. With
    /// stages, every state between the two gets its own line, in order, and a state that
    /// carries actions and carried none says [`NO_RECIPE`]: in a note, and on the line that
    /// leaves it. A state behind the one the run is in is not gone back to. Already there: no
    /// line. The run's own record is whoever observes this recorder's to write.
    pub fn transition(&mut self, to: RunState) -> Result<(), StateError> {
        let order = self.stages.map_or(&[][..], |stages| stages.order);
        let position = |state: RunState| order.iter().position(|held| *held == state);
        let (way, along): (Vec<RunState>, bool) = match (position(self.state), position(to)) {
            (Some(from), Some(until)) if from < until => (order[from + 1..=until].to_vec(), true),
            (Some(_), Some(_)) => (Vec::new(), true),
            _ if self.state == to => (Vec::new(), false),
            _ => (vec![to], false),
        };
        for next in way {
            let passed = along
                && !self.carried
                && self
                    .stages
                    .is_some_and(|stages| stages.carrying.contains(&self.state));
            if passed {
                self.note(
                    NO_RECIPE,
                    "no action of the plan runs in this state: it is passed through, and \
                     nothing was done or measured in it",
                )?;
            }
            let mut line = JournalRecord::new(self.run_id, self.state, JournalKind::Transition);
            line.transition = Some(Transition {
                from: self.state,
                to: next,
            });
            if passed {
                line.outputs
                    .insert(CODE.to_owned(), serde_json::Value::from(NO_RECIPE));
            }
            self.append(line)?;
            self.state = next;
            self.carried = false;
        }
        Ok(())
    }

    /// Moves the run back to an earlier state: one `transition` line. The one way back in a
    /// run after its review is to `REVIEW` itself, when a declared alternative asks for the
    /// plan to be amended (D-F04-29).
    pub fn back_to(&mut self, to: RunState) -> Result<(), StateError> {
        let mut line = JournalRecord::new(self.run_id, self.state, JournalKind::Transition);
        line.transition = Some(Transition {
            from: self.state,
            to,
        });
        self.append(line)?;
        self.state = to;
        Ok(())
    }

    /// One note in the journal with outputs of the caller's, in the state the run is in: what
    /// was decided after a failure, with what was compared (D-F04-67).
    pub fn noted(&mut self, outputs: Object, message: &str) -> Result<(), StateError> {
        // Something was done in this state: it is not one that was passed through.
        self.carried = true;
        let mut line = JournalRecord::new(self.run_id, self.state, JournalKind::Note);
        line.outputs = outputs;
        line.message = Some(message.to_owned());
        self.append(line).map(|_| ())
    }

    /// The line that opens a finished action again: it names the action, as its own lines do.
    pub(crate) fn reopened(&mut self, action: &Action) -> Result<(), StateError> {
        let mut line = self.line(JournalKind::Note, action);
        line.outputs
            .insert(ACTION.to_owned(), serde_json::Value::from(action.n()));
        line.outputs
            .insert(REOPENED.to_owned(), serde_json::Value::Bool(true));
        line.outputs
            .insert(CODE.to_owned(), serde_json::Value::from(REOPENED));
        line.message = Some(
            "a declared retry changed what this action is: its effect was taken back, and it is \
             carried out again"
                .to_owned(),
        );
        self.append(line).map(|_| ())
    }

    /// One note in the journal, in the state the run is in: a code, and a sentence.
    pub fn note(&mut self, code: &str, message: &str) -> Result<(), StateError> {
        let mut line = JournalRecord::new(self.run_id, self.state, JournalKind::Note);
        line.outputs
            .insert(CODE.to_owned(), serde_json::Value::from(code));
        line.message = Some(message.to_owned());
        self.append(line).map(|_| ())
    }

    /// Writes one file of the state root whole, as an effect of the run that is no action of
    /// its list (spec F09, D-F09-55): the `step` line, a copy of what was there, the undo
    /// record, the ownership line, the file, the `result` line. Its inverse is
    /// `restore_file`, which puts back what was there or removes the file.
    pub fn publish(&mut self, step: &StepRef, relative: &str, bytes: &[u8]) -> Result<(), String> {
        let path = RelPath::new(relative)
            .map_err(|error| error.to_string())?
            .under(self.dir.root());
        self.replaced(step, relative, &Object::new(), &mut || {
            write_atomic(&path, bytes, AtomicOptions::default()).map_err(|error| error.to_string())
        })?
    }

    /// The five writes of D-F04-21 around `make`, which replaces one document of the state
    /// root whole (D-F04-70): see [`Recorder::replace`].
    fn replaced(
        &mut self,
        step: &StepRef,
        relative: &str,
        outputs: &Object,
        make: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Result<(), String>, String> {
        let said = |error: StateError| error.to_string();
        let path = RelPath::new(relative).map_err(said)?.under(self.dir.root());
        let line_of = |recorder: &Self, kind: JournalKind| {
            let mut line = JournalRecord::new(recorder.run_id, recorder.state, kind);
            line.step = Some(step.clone());
            line.safety = Some(SafetyClass::S1);
            line.outputs.clone_from(outputs);
            line.outputs
                .insert("dest".to_owned(), serde_json::Value::from(relative));
            line
        };
        let started = self
            .append(line_of(self, JournalKind::Step))
            .map_err(said)?;
        self.carried = true;
        let was = match std::fs::read(&path) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.to_string()),
        };
        let mut before = BeforeState {
            existed: Some(was.is_some()),
            ..BeforeState::default()
        };
        if let Some(old) = &was {
            let copy = backup_of(self.run_id, self.undo.last_seq() + 1);
            let place = self.dir.root().join(&copy);
            place
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .map_err(|error| error.to_string())?;
            write_atomic(&place, old, AtomicOptions::default()).map_err(said)?;
            before.sha256 = Some(sha256_hex(old));
            before.backup_path = Some(copy);
        }
        let record = self
            .undo
            .append(UndoRecord {
                seq: 0,
                at: Timestamp::now(),
                run_id: self.run_id,
                journal_seq: started.seq,
                step: Some(step.clone()),
                safety: SafetyClass::S1,
                action: UndoAction::RestoreFile {
                    path: relative.to_owned(),
                },
                before: Some(before),
            })
            .map_err(said)?;
        let change = if was.is_some() {
            OwnershipChange::Changed
        } else {
            OwnershipChange::Created
        };
        OwnershipManifest::new(self.dir)
            .append(
                self.lock,
                &OwnershipRecord::new(Some(self.run_id), OwnedKind::File, relative, change),
            )
            .map_err(said)?;
        if let Err(why) = make() {
            // Nothing was made, or not all of it: the record is closed by its own inverse,
            // which puts back what was there, and the line says so.
            let mut inverse = super::Inverse::new(self.dir, self.lock, super::Models::Keep);
            fire_state::UndoEffects::apply(&mut inverse, &record)?;
            Recorder::reverted(self, &record)?;
            let mut line = line_of(self, JournalKind::Result);
            line.result = Some(StepResult::Failed);
            line.outputs
                .insert("detail".to_owned(), serde_json::Value::from(why.as_str()));
            self.append(line).map_err(said)?;
            return Ok(Err(why));
        }
        let mut line = line_of(self, JournalKind::Result);
        line.result = Some(StepResult::Ok);
        line.undo_ref = Some(record.seq);
        self.append(line).map(|_| Ok(())).map_err(said)
    }

    fn line(&self, kind: JournalKind, action: &Action) -> JournalRecord {
        let mut line = JournalRecord::new(self.run_id, self.state, kind);
        line.step = Some(action.step().clone());
        line.safety = Some(action.safety());
        line
    }
}

impl Recorder for StateRecorder<'_> {
    fn started(&mut self, action: &Action, outputs: Object) -> Result<u64, String> {
        if let Some(stages) = self.stages {
            self.transition((stages.of)(action))
                .map_err(|error| error.to_string())?;
        }
        self.carried = true;
        let mut line = self.line(JournalKind::Step, action);
        line.outputs = outputs;
        self.append(line)
            .map(|written| written.seq)
            .map_err(|error| error.to_string())
    }

    fn next_undo(&self) -> u64 {
        self.undo.last_seq() + 1
    }

    fn undo(
        &mut self,
        action: &Action,
        journal_seq: u64,
        inverse: UndoAction,
        before: Option<BeforeState>,
    ) -> Result<UndoRecord, String> {
        self.undo
            .append(UndoRecord {
                seq: 0,
                at: Timestamp::now(),
                run_id: self.run_id,
                journal_seq,
                step: Some(action.step().clone()),
                safety: action.safety(),
                action: inverse,
                before,
            })
            .map_err(|error| error.to_string())
    }

    fn owned(
        &mut self,
        kind: OwnedKind,
        target: &str,
        change: OwnershipChange,
    ) -> Result<(), String> {
        OwnershipManifest::new(self.dir)
            .append(
                self.lock,
                &OwnershipRecord::new(Some(self.run_id), kind, target, change),
            )
            .map_err(|error| error.to_string())
    }

    fn finished(&mut self, action: &Action, outcome: &ActionOutcome) -> Result<(), String> {
        let mut line = self.line(JournalKind::Result, action);
        line.result = Some(outcome.result);
        line.duration_ms = Some(outcome.duration_ms);
        line.outputs.clone_from(&outcome.outputs);
        if let Some(code) = outcome.code {
            line.outputs.insert(
                CODE.to_owned(),
                serde_json::to_value(code).unwrap_or_default(),
            );
        }
        line.undo_ref = outcome.undo_ref;
        self.append(line)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }

    fn enter(&mut self, state: RunState) -> Result<(), String> {
        self.transition(state).map_err(|error| error.to_string())
    }

    fn note(&mut self, outputs: Object, message: &str) -> Result<(), String> {
        self.noted(outputs, message)
            .map_err(|error| error.to_string())
    }

    fn replace(
        &mut self,
        step: &StepRef,
        relative: &str,
        outputs: Object,
        make: &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<Result<(), String>, String> {
        self.replaced(step, relative, &outputs, make)
    }

    fn reverted(&mut self, record: &UndoRecord) -> Result<(), String> {
        let mut line = JournalRecord::new(self.run_id, self.state, JournalKind::Undo);
        line.step.clone_from(&record.step);
        line.safety = Some(record.safety);
        line.undo_ref = Some(record.seq);
        line.result = Some(StepResult::Ok);
        self.append(line)
            .map(|_| ())
            .map_err(|error| error.to_string())
    }
}
