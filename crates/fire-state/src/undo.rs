// SPDX-License-Identifier: Apache-2.0
//! Undo replay (spec F01, D-F01-19 and D-F01-27).
//!
//! Undoing a run walks its undo records from the last to the first and hands each to an effect
//! handler. What a handler does belongs to spec F04; this module owns the order, the journal
//! entries, picking up where an interrupted undo stopped, and the one reading of where each
//! record of a run stands ([`standing`]).

use std::collections::BTreeMap;

use fire_types::{JournalKind, JournalRecord, RunState, StepResult, UndoRecord};

use crate::{Result, RunHandle, StateLock};

/// Which of the two successes an inverse was.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Applied {
    /// The inverse was applied: what the effect made is gone, or was never there.
    Undone,
    /// The inverse was **not applied, on purpose**: what the effect made is kept. It stays
    /// accounted for by its undo record, which stays open for a later replay that removes it.
    /// It is what a default undo answers for a verified model file (spec F04, D-F04-26).
    Kept,
}

/// Applies the inverse of one effect.
///
/// A handler must tolerate an effect that never happened: the undo record is written before the
/// effect is applied, so a crash between the two leaves a record with nothing to undo.
///
/// Whether something is kept is the handler's to say, not the replay's: the handler knows what
/// the record's effect made and what the undo was asked to remove. A handler that was asked to
/// remove what an earlier replay kept answers [`Applied::Undone`] for the same record.
pub trait UndoEffects {
    /// Undoes what `record` describes, and says which success it was. An error is a short
    /// reason for the journal and the report.
    fn apply(&mut self, record: &UndoRecord) -> std::result::Result<Applied, String>;
}

/// What a replay did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UndoReport {
    /// Records undone by this replay, in the order they were undone (last effect first).
    pub undone: Vec<u64>,
    /// Records an earlier replay had already undone.
    pub already_undone: Vec<u64>,
    /// Records the handler kept, by this replay or by an earlier one whose answer still
    /// stands. Each is journalled once as kept, is not undone, and does not make the replay
    /// incomplete. A later replay hands it to its handler again.
    pub kept: Vec<u64>,
    /// Records that cannot be undone. They were not attempted.
    pub irreversible: Vec<u64>,
    /// The record at which the replay stopped, if one failed. Earlier records were not tried.
    pub failed: Option<UndoFailure>,
}

impl UndoReport {
    /// Whether the replay ran to its end: nothing failed. A kept record does not make a replay
    /// incomplete, and neither does an irreversible one.
    pub fn is_complete(&self) -> bool {
        self.failed.is_none()
    }
}

/// Where one undo record of a run stands, read from the run's journal.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum RecordStanding {
    /// Neither undone nor kept: no replay has reached it, or the last one failed at it. Its
    /// effect is, as far as the records say, still there.
    Open,
    /// The journal shows it undone. It is never handed to a handler again.
    Undone,
    /// The last replay that reached it kept it. Its effect is still there, on purpose.
    Kept,
    /// It can never be applied.
    Irreversible,
}

/// Where every undo record of a run stands.
///
/// This is the one reading of that question (spec F01, D-F01-27). The order in which runs may
/// be undone (spec F04, D-F04-25) is stated in its terms: a run **has open effects** while one
/// of its records is [`RecordStanding::Open`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UndoStanding {
    /// Records that are neither undone nor kept, in the order of the log.
    pub open: Vec<u64>,
    /// Records the journal shows as undone.
    pub undone: Vec<u64>,
    /// Records that were kept and still are.
    pub kept: Vec<u64>,
    /// Records that can never be applied.
    pub irreversible: Vec<u64>,
}

impl UndoStanding {
    /// Whether the run still has an effect that an undo would revert.
    ///
    /// A kept record is not an open effect: a file in the store rests on nothing a run
    /// installed, so it holds no earlier run back, and a run whose every other record is
    /// undone counts as undone. An irreversible record is not one either: it can never be
    /// applied, so waiting for it would hold every earlier run back for ever.
    pub fn has_open_effects(&self) -> bool {
        !self.open.is_empty()
    }
}

/// The last undo entry of the journal for each undo record, by the record's `seq`.
fn last_entries(journal: &[JournalRecord]) -> BTreeMap<u64, &JournalRecord> {
    journal
        .iter()
        .filter(|entry| entry.kind == JournalKind::Undo)
        .filter_map(|entry| entry.undo_ref.map(|seq| (seq, entry)))
        .collect()
}

/// Where one record stands, given the last undo entry the journal holds for it.
fn standing_of(record: &UndoRecord, last: Option<&JournalRecord>) -> RecordStanding {
    match last {
        Some(entry) if entry.result == Some(StepResult::Ok) => RecordStanding::Undone,
        _ if record.action.is_irreversible() => RecordStanding::Irreversible,
        Some(entry) if entry.is_kept_undo() => RecordStanding::Kept,
        _ => RecordStanding::Open,
    }
}

/// Reads where every undo record of a run stands. It takes no lock and changes nothing.
pub fn standing(run: &RunHandle<'_>) -> Result<UndoStanding> {
    let (records, _) = run.read_undo()?;
    let (journal, _) = run.read_journal()?;
    let last = last_entries(&journal);
    let mut out = UndoStanding::default();
    for record in &records {
        let group = match standing_of(record, last.get(&record.seq).copied()) {
            RecordStanding::Open => &mut out.open,
            RecordStanding::Undone => &mut out.undone,
            RecordStanding::Kept => &mut out.kept,
            RecordStanding::Irreversible => &mut out.irreversible,
        };
        group.push(record.seq);
    }
    Ok(out)
}

/// The record a replay stopped at.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoFailure {
    /// The undo record.
    pub seq: u64,
    /// The handler's reason.
    pub reason: String,
}

/// Replays a run's undo records in reverse through `effects`.
///
/// Every outcome is journalled under `state` (normally `ROLLING_BACK`) with `undo_ref` set, so a
/// second replay skips what is already undone. Replay stops at the first failure.
///
/// The journal is opened for each line the replay writes, and closed again: an inverse may
/// journal lines of its own — a variant's own `rollback` steps are carried out with their
/// `step` and `result` lines (spec F04, D-F04-132) — and a line the replay writes after it is
/// numbered after them (D-F01-34).
///
/// A record the handler keeps is journalled as kept — the result `skipped`, the output
/// `kept: true` — unless the journal's last word on it already is that, so a record kept by
/// ten replays is said to be kept once. It is handed to the handler again by every later
/// replay, and the first that answers "undone" is journalled as such.
pub fn replay(
    run: &RunHandle<'_>,
    lock: &StateLock,
    state: RunState,
    effects: &mut dyn UndoEffects,
) -> Result<UndoReport> {
    let (records, _) = run.read_undo()?;
    // Opened once first, so that a torn last line is repaired before it is read.
    drop(run.journal(lock)?);
    let (earlier, _) = run.read_journal()?;
    let last = last_entries(&earlier);
    let append =
        |entry: JournalRecord| -> Result<()> { run.journal(lock)?.append(entry).map(|_| ()) };

    let mut report = UndoReport::default();
    for record in records.iter().rev() {
        let said = last.get(&record.seq).copied();
        let before = standing_of(record, said);
        if before == RecordStanding::Undone {
            report.already_undone.push(record.seq);
            continue;
        }
        let mut entry = JournalRecord::new(run.run_id(), state, JournalKind::Undo);
        entry.step.clone_from(&record.step);
        entry.safety = Some(record.safety);
        entry.undo_ref = Some(record.seq);

        if before == RecordStanding::Irreversible {
            report.irreversible.push(record.seq);
            if said.is_none() {
                entry.result = Some(StepResult::Skipped);
                entry.message = Some("irreversible: not attempted".to_owned());
                append(entry)?;
            }
            continue;
        }
        match effects.apply(record) {
            Ok(Applied::Undone) => {
                entry.result = Some(StepResult::Ok);
                append(entry)?;
                report.undone.push(record.seq);
            }
            Ok(Applied::Kept) => {
                if before != RecordStanding::Kept {
                    entry.mark_kept();
                    entry.message = Some("kept: not removed".to_owned());
                    append(entry)?;
                }
                report.kept.push(record.seq);
            }
            Err(reason) => {
                entry.result = Some(StepResult::Failed);
                entry.message = Some(reason.clone());
                append(entry)?;
                report.failed = Some(UndoFailure {
                    seq: record.seq,
                    reason,
                });
                break;
            }
        }
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{RunStore, StateDir};
    use fire_types::{
        KbRef, MachineId, PathKind, RunKind, RunRecord, SafetyClass, Timestamp, UndoAction,
    };

    /// Fake effects: records what it was asked to undo and fails where it is told to. Like the
    /// real handler, it keeps a fetched artifact unless it was asked to remove them.
    #[derive(Default)]
    struct FakeEffects {
        applied: Vec<u64>,
        asked: Vec<u64>,
        fail_at: Option<u64>,
        remove_kept: bool,
    }

    impl UndoEffects for FakeEffects {
        fn apply(&mut self, record: &UndoRecord) -> std::result::Result<Applied, String> {
            self.asked.push(record.seq);
            if self.fail_at == Some(record.seq) {
                return Err("the folder is in use".to_owned());
            }
            if matches!(record.action, UndoAction::RemoveArtifact { .. }) && !self.remove_kept {
                return Ok(Applied::Kept);
            }
            self.applied.push(record.seq);
            Ok(Applied::Undone)
        }
    }

    fn action(n: u64, irreversible: bool) -> UndoAction {
        if irreversible {
            UndoAction::Irreversible {
                reason: "the installer has no uninstaller".to_owned(),
            }
        } else {
            UndoAction::RemovePath {
                path: format!("engines/example/{n}"),
                kind: PathKind::Dir,
            }
        }
    }

    /// A run with five undo records; the third is irreversible.
    fn run_with_five_effects(dir: &StateDir, lock: &StateLock) -> RunRecord {
        let run = RunRecord::new(MachineId::generate(), RunKind::Setup, RunState::Execute);
        let handle = RunStore::new(dir).create(lock, &run).unwrap();
        let mut log = handle.undo_log(lock).unwrap();
        for n in 1..=5 {
            log.append(UndoRecord {
                seq: 0,
                at: Timestamp::now(),
                run_id: run.run_id,
                journal_seq: n,
                step: None,
                safety: SafetyClass::S1,
                action: action(n, n == 3),
                before: None,
            })
            .unwrap();
        }
        run
    }

    #[test]
    fn replays_in_reverse_and_skips_what_is_irreversible() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = run_with_five_effects(&dir, &lock);
        let handle = RunStore::new(&dir).open(run.run_id).unwrap();

        let mut effects = FakeEffects::default();
        let report = replay(&handle, &lock, RunState::RollingBack, &mut effects).unwrap();
        assert_eq!(effects.applied, [5, 4, 2, 1]);
        assert_eq!(report.undone, [5, 4, 2, 1]);
        assert_eq!(report.irreversible, [3]);
        assert!(report.is_complete());

        let (journal, _) = handle.read_journal().unwrap();
        let outcomes: Vec<_> = journal
            .iter()
            .map(|entry| (entry.undo_ref.unwrap(), entry.result.unwrap()))
            .collect();
        assert_eq!(
            outcomes,
            [
                (5, StepResult::Ok),
                (4, StepResult::Ok),
                (3, StepResult::Skipped),
                (2, StepResult::Ok),
                (1, StepResult::Ok),
            ]
        );
        assert!(
            journal
                .iter()
                .all(|entry| entry.state == RunState::RollingBack)
        );
    }

    #[test]
    fn stops_at_a_failure_and_a_second_replay_continues_from_there() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = run_with_five_effects(&dir, &lock);
        let handle = RunStore::new(&dir).open(run.run_id).unwrap();

        let mut failing = FakeEffects {
            fail_at: Some(2),
            ..FakeEffects::default()
        };
        let first = replay(&handle, &lock, RunState::RollingBack, &mut failing).unwrap();
        assert_eq!(failing.applied, [5, 4]);
        assert_eq!(first.undone, [5, 4]);
        assert_eq!(first.irreversible, [3]);
        assert_eq!(
            first.failed,
            Some(UndoFailure {
                seq: 2,
                reason: "the folder is in use".to_owned()
            })
        );
        assert!(!first.is_complete());

        let mut working = FakeEffects::default();
        let second = replay(&handle, &lock, RunState::RollingBack, &mut working).unwrap();
        assert_eq!(working.applied, [2, 1]);
        assert_eq!(second.undone, [2, 1]);
        assert_eq!(second.already_undone, [5, 4]);
        assert_eq!(second.irreversible, [3]);
        assert!(second.is_complete());

        // Nothing is left for a third replay, and the irreversible record is journalled once.
        let mut idle = FakeEffects::default();
        let third = replay(&handle, &lock, RunState::RollingBack, &mut idle).unwrap();
        assert_eq!(idle.applied.len(), 0);
        assert_eq!(third.already_undone, [5, 4, 2, 1]);
        let (journal, _) = handle.read_journal().unwrap();
        let skipped = journal
            .iter()
            .filter(|entry| entry.result == Some(StepResult::Skipped))
            .count();
        assert_eq!(skipped, 1);
    }

    /// A run that unpacked an engine (1), fetched a model (2) and registered a service (3).
    fn run_that_fetched_a_model(dir: &StateDir, lock: &StateLock) -> RunRecord {
        let run = RunRecord::new(MachineId::generate(), RunKind::Setup, RunState::Execute);
        let handle = RunStore::new(dir).create(lock, &run).unwrap();
        let mut log = handle.undo_log(lock).unwrap();
        let actions = [
            action(1, false),
            UndoAction::RemoveArtifact {
                artifact: KbRef::from("example-9b.q4"),
            },
            action(3, false),
        ];
        for (n, action) in (1..).zip(actions) {
            log.append(UndoRecord {
                seq: 0,
                at: Timestamp::now(),
                run_id: run.run_id,
                journal_seq: n,
                step: None,
                safety: SafetyClass::S1,
                action,
                before: None,
            })
            .unwrap();
        }
        run
    }

    fn kept_lines(handle: &RunHandle<'_>) -> usize {
        let (journal, _) = handle.read_journal().unwrap();
        journal.iter().filter(|entry| entry.is_kept_undo()).count()
    }

    #[test]
    fn a_kept_record_is_journalled_once_and_stays_open() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = run_that_fetched_a_model(&dir, &lock);
        let handle = RunStore::new(&dir).open(run.run_id).unwrap();

        // Before any undo, every effect is open.
        let before = standing(&handle).unwrap();
        assert_eq!(before.open, [1, 2, 3]);
        assert!(before.has_open_effects());

        // A default undo: the model is kept, everything else is undone, and that is complete.
        let mut default = FakeEffects::default();
        let first = replay(&handle, &lock, RunState::RollingBack, &mut default).unwrap();
        assert_eq!(default.asked, [3, 2, 1]);
        assert_eq!(default.applied, [3, 1]);
        assert_eq!(first.undone, [3, 1]);
        assert_eq!(first.kept, [2]);
        assert!(first.is_complete());
        assert_eq!(kept_lines(&handle), 1);

        // Journalled as `undo`, `skipped`, `kept: true`, pointing at its record.
        let (journal, _) = handle.read_journal().unwrap();
        let line = journal.iter().find(|entry| entry.is_kept_undo()).unwrap();
        assert_eq!(line.undo_ref, Some(2));
        assert_eq!(line.result, Some(StepResult::Skipped));
        assert_eq!(line.outputs["kept"], serde_json::json!(true));

        // The run has no open effect, and the kept record is accounted for as kept.
        let after = standing(&handle).unwrap();
        assert_eq!(after.undone, [1, 3]);
        assert_eq!(after.kept, [2]);
        assert_eq!(after.open, Vec::<u64>::new());
        assert!(!after.has_open_effects());

        // A second default undo asks the handler about the kept record again — it stays open
        // for a replay — keeps it again, and does not say so a second time.
        let mut again = FakeEffects::default();
        let second = replay(&handle, &lock, RunState::RollingBack, &mut again).unwrap();
        assert_eq!(again.asked, [2]);
        assert_eq!(second.kept, [2]);
        assert_eq!(second.already_undone, [3, 1]);
        assert_eq!(second.undone, Vec::<u64>::new());
        assert_eq!(kept_lines(&handle), 1);
    }

    #[test]
    fn a_later_replay_that_was_asked_to_applies_what_was_kept() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = run_that_fetched_a_model(&dir, &lock);
        let handle = RunStore::new(&dir).open(run.run_id).unwrap();

        let mut default = FakeEffects::default();
        replay(&handle, &lock, RunState::RollingBack, &mut default).unwrap();

        // The undo that removes models: the kept record is applied and journalled as undone.
        let mut removing = FakeEffects {
            remove_kept: true,
            ..FakeEffects::default()
        };
        let report = replay(&handle, &lock, RunState::RollingBack, &mut removing).unwrap();
        assert_eq!(removing.applied, [2]);
        assert_eq!(report.undone, [2]);
        assert_eq!(report.kept, Vec::<u64>::new());
        assert_eq!(report.already_undone, [3, 1]);

        let after = standing(&handle).unwrap();
        assert_eq!(after.undone, [1, 2, 3]);
        assert_eq!(after.kept, Vec::<u64>::new());
        let (journal, _) = handle.read_journal().unwrap();
        let about_the_model: Vec<_> = journal
            .iter()
            .filter(|entry| entry.undo_ref == Some(2))
            .map(|entry| (entry.result.unwrap(), entry.is_kept_undo()))
            .collect();
        assert_eq!(
            about_the_model,
            [(StepResult::Skipped, true), (StepResult::Ok, false)]
        );

        // Nothing is left: a third replay asks the handler about nothing.
        let mut idle = FakeEffects {
            remove_kept: true,
            ..FakeEffects::default()
        };
        let third = replay(&handle, &lock, RunState::RollingBack, &mut idle).unwrap();
        assert_eq!(idle.asked.len(), 0);
        assert_eq!(third.already_undone, [3, 2, 1]);
    }

    #[test]
    fn a_kept_record_does_not_hold_an_earlier_run_back_and_an_open_one_does() {
        // Spec F04, D-F04-25: a run may be undone only when no later run has open effects —
        // undo records that were neither undone nor kept.
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let earlier = run_with_five_effects(&dir, &lock);
        let later = run_that_fetched_a_model(&dir, &lock);
        let store = RunStore::new(&dir);
        let earlier = store.open(earlier.run_id).unwrap();
        let later = store.open(later.run_id).unwrap();

        // The later run has open effects: the earlier one is held back.
        assert!(standing(&later).unwrap().has_open_effects());

        // A replay of the later run that fails half-way leaves it with an open effect still.
        let mut failing = FakeEffects {
            fail_at: Some(1),
            ..FakeEffects::default()
        };
        let stopped = replay(&later, &lock, RunState::RollingBack, &mut failing).unwrap();
        assert!(!stopped.is_complete());
        assert_eq!(stopped.kept, [2]);
        let half = standing(&later).unwrap();
        assert_eq!(
            (half.open.as_slice(), half.kept.as_slice()),
            (&[1][..], &[2][..])
        );
        assert!(half.has_open_effects());

        // Undone by default, the later run keeps its model and has no open effect: the kept
        // record does not hold the earlier run back, and the earlier run is undone whole.
        let mut default = FakeEffects::default();
        replay(&later, &lock, RunState::RollingBack, &mut default).unwrap();
        let done = standing(&later).unwrap();
        assert_eq!(done.kept, [2]);
        assert!(!done.has_open_effects());

        let mut effects = FakeEffects::default();
        let report = replay(&earlier, &lock, RunState::RollingBack, &mut effects).unwrap();
        assert!(report.is_complete());
        let all = standing(&earlier).unwrap();
        assert_eq!(all.undone, [1, 2, 4, 5]);
        // An irreversible record is not an open effect either: it can never be applied.
        assert_eq!(all.irreversible, [3]);
        assert!(!all.has_open_effects());
    }

    #[test]
    fn a_kept_record_whose_removal_failed_is_open_until_it_is_kept_or_removed() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = run_that_fetched_a_model(&dir, &lock);
        let handle = RunStore::new(&dir).open(run.run_id).unwrap();

        let mut default = FakeEffects::default();
        replay(&handle, &lock, RunState::RollingBack, &mut default).unwrap();

        // Asked to remove it, the handler fails: what is on disk is no longer known to be the
        // whole kept thing, so the record is open, not kept.
        let mut failing = FakeEffects {
            remove_kept: true,
            fail_at: Some(2),
            ..FakeEffects::default()
        };
        let report = replay(&handle, &lock, RunState::RollingBack, &mut failing).unwrap();
        assert_eq!(report.failed.as_ref().map(|failure| failure.seq), Some(2));
        assert_eq!(standing(&handle).unwrap().open, [2]);

        // A default undo after that keeps it again, and says so again: the journal's last word
        // on the record was the failure.
        let mut default = FakeEffects::default();
        let kept = replay(&handle, &lock, RunState::RollingBack, &mut default).unwrap();
        assert_eq!(kept.kept, [2]);
        assert_eq!(kept_lines(&handle), 2);
        assert_eq!(standing(&handle).unwrap().kept, [2]);
    }

    /// An inverse that writes lines of its own into the run's journal, as a variant's own
    /// `rollback` steps are carried out (spec F04, D-F04-132).
    struct Journalling<'a> {
        run: &'a RunHandle<'a>,
        lock: &'a StateLock,
    }

    impl UndoEffects for Journalling<'_> {
        fn apply(&mut self, record: &UndoRecord) -> std::result::Result<Applied, String> {
            let mut line =
                JournalRecord::new(self.run.run_id(), RunState::RollingBack, JournalKind::Step);
            line.message = Some(format!("a step of record {}", record.seq));
            self.run
                .journal(self.lock)
                .and_then(|mut journal| journal.append(line))
                .map_err(|error| error.to_string())?;
            Ok(Applied::Undone)
        }
    }

    /// D-F01-34: the replay's own lines are numbered after what an inverse wrote, and the
    /// journal reads whole.
    #[test]
    fn an_inverse_that_journals_its_own_lines_is_not_overtaken() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = run_with_five_effects(&dir, &lock);
        let handle = RunStore::new(&dir).open(run.run_id).unwrap();
        let report = replay(
            &handle,
            &lock,
            RunState::RollingBack,
            &mut Journalling {
                run: &handle,
                lock: &lock,
            },
        )
        .unwrap();
        assert_eq!(report.undone, [5, 4, 2, 1]);
        let (journal, _) = handle.read_journal().unwrap();
        let kinds: Vec<(JournalKind, Option<u64>)> = journal
            .iter()
            .map(|line| (line.kind, line.undo_ref))
            .collect();
        assert_eq!(
            kinds,
            [
                (JournalKind::Step, None),
                (JournalKind::Undo, Some(5)),
                (JournalKind::Step, None),
                (JournalKind::Undo, Some(4)),
                (JournalKind::Undo, Some(3)),
                (JournalKind::Step, None),
                (JournalKind::Undo, Some(2)),
                (JournalKind::Step, None),
                (JournalKind::Undo, Some(1)),
            ]
        );
        assert!(journal.iter().zip(1..).all(|(line, seq)| line.seq == seq));
    }

    #[test]
    fn a_run_without_effects_has_nothing_to_undo() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let run = RunRecord::new(MachineId::generate(), RunKind::Setup, RunState::Plan);
        let handle = RunStore::new(&dir).create(&lock, &run).unwrap();
        let mut effects = FakeEffects::default();
        let report = replay(&handle, &lock, RunState::RollingBack, &mut effects).unwrap();
        assert_eq!(report, UndoReport::default());
        assert_eq!(standing(&handle).unwrap(), UndoStanding::default());
    }
}
