// SPDX-License-Identifier: Apache-2.0
//! The run, end to end, over a real state root and scripted ports.
//!
//! Test-only. The rankings here are built through the shared types with numbers for arithmetic;
//! the gate that runs the real estimator over a real release is `fire-eval`'s.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};

use fire_brain::{
    Brain, BrainCall, BrainError, BrainFuture, BrainInfo, BrainKind, BrainOutput, NoBrain,
    SentRecord, Usage, Validator,
};
use fire_state::{InitOptions, StateDir, StateLock};
use fire_types::kb::Slot;
use fire_types::{
    Channel, ChosenBy, InstallScope, Intent, JournalKind, JournalRecord, KbRef, MachineId, RunKind,
    RunRecord, RunState, RunStatus,
};
use serde_json::json;

use super::*;
use crate::event::Event;
use crate::files::RunFiles;
use crate::ports::NoUser;
use crate::testing::{
    FixedKnowledge, FixedPlanner, Script, ScriptedBrain, ScriptedUser, ranking, ranking_in,
    ranking_with,
};

const SMALL: &str = "engine.example/small.file";
const LARGE: &str = "engine.example/large.file";

/// A state root in a scratch folder.
struct Root {
    folder: tempfile::TempDir,
    dir: StateDir,
    machine: MachineId,
}

impl Root {
    fn new() -> Self {
        let folder = tempfile::tempdir().unwrap();
        let outcome = fire_state::init(
            folder.path(),
            &InitOptions {
                scope: InstallScope::User,
                version: "0.0.0".to_owned(),
                channel: Channel::Edge,
            },
        )
        .unwrap();
        Self {
            dir: StateDir::new(folder.path()),
            machine: outcome.install.machine_id,
            folder,
        }
    }

    fn path(&self) -> &Path {
        self.folder.path()
    }

    fn lock(&self) -> StateLock {
        StateLock::acquire(self.path(), "test", "0").unwrap()
    }

    fn run_folder(&self, run_id: RunId) -> PathBuf {
        self.path().join("runs").join(run_id.to_string())
    }

    /// Every file under the root, relative to it, without the lock's own two.
    fn files(&self) -> BTreeSet<String> {
        let mut found = BTreeSet::new();
        let mut queue = vec![self.path().to_path_buf()];
        while let Some(folder) = queue.pop() {
            for entry in std::fs::read_dir(&folder).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    queue.push(path);
                } else {
                    let name = path
                        .strip_prefix(self.path())
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/");
                    if name != "lock" && name != "lock.json" {
                        found.insert(name);
                    }
                }
            }
        }
        found
    }

    fn journal(&self, lock: &StateLock, run_id: RunId) -> Vec<JournalRecord> {
        RunFiles::open(&self.dir, lock, run_id).unwrap().1
    }
}

fn request(slots: &[Slot], attendance: Attendance) -> Request {
    Request {
        machine: Machine {
            profile_hash: "hash-1".to_owned(),
            hardware_class: Some("example.m".to_owned()),
            summary: "class: example.m".to_owned(),
        },
        intent: Intent::Balanced,
        slots: slots.to_vec(),
        constraints: Constraints::default(),
        attendance,
        limits: Limits::new(),
        thinking_budget: 0,
    }
}

fn text() -> Request {
    request(&[Slot::Text], Attendance::Unattended)
}

fn planner() -> FixedPlanner {
    FixedPlanner::roomy().ranking(ranking_with(
        &[("small", 80, 200), ("large", 500, 300)],
        &["huge"],
    ))
}

/// A brain that is a model and always names the first candidate it is offered. It counts how
/// often it is asked.
#[derive(Default)]
struct Steady {
    asked: AtomicUsize,
}

impl Steady {
    fn asked(&self) -> usize {
        self.asked.load(Ordering::Relaxed)
    }
}

impl Brain for Steady {
    fn info(&self) -> BrainInfo {
        BrainInfo::local("brain.steady", "steady")
    }

    fn decide(&self, call: BrainCall) -> BrainFuture<'_> {
        self.asked.fetch_add(1, Ordering::Relaxed);
        let info = self.info();
        let sent = SentRecord::of(&info, &call.state_name(), &call.prompt.id, &call.context);
        let enumerations = call.schema.enumerations();
        let slot = enumerations.slots().first().cloned().unwrap_or_default();
        let best = enumerations
            .slot(&slot)
            .and_then(|id| enumerations.candidates_of(&id).first().cloned())
            .unwrap_or_default();
        let answer = json!({
            "action": "propose_slot", "slot": slot, "candidate": best, "why": "it is ranked first"
        });
        let result = Validator::new(&call.schema)
            .validate(&answer)
            .map_err(BrainError::Invalid)
            .map(|action| BrainOutput {
                why: action.why().map(str::to_owned),
                action,
                usage: Usage::estimated(0, 0),
                sent,
            });
        Box::pin(std::future::ready(result))
    }
}

/// The answer a scripted brain gives the check call.
fn check_passes() -> Script {
    Script::Answer(json!({
        "action": "propose_slot", "slot": "check", "candidate": "check.first", "why": "a check"
    }))
}

/// Runs a new run as far as it goes and returns its id with what it came to.
fn start(
    root: &Root,
    lock: &StateLock,
    brain: &dyn Brain,
    planner: &FixedPlanner,
    user: &mut dyn User,
    request: &Request,
) -> (RunId, Outcome) {
    let knowledge = FixedKnowledge::new();
    let files = RunFiles::begin(&root.dir, lock, root.machine, RunKind::Setup).unwrap();
    let mut run = Run::begin(files);
    let outcome = run
        .advance(
            &mut World {
                brain,
                knowledge: &knowledge,
                planner,
                user,
            },
            request,
        )
        .unwrap();
    (run.run_id(), outcome)
}

/// Opens a run again and takes it as far as it goes.
fn resume(
    root: &Root,
    lock: &StateLock,
    run_id: RunId,
    brain: &dyn Brain,
    planner: &FixedPlanner,
    user: &mut dyn User,
    request: &Request,
) -> Result<Outcome, AgentError> {
    let knowledge = FixedKnowledge::new();
    let (files, records) = RunFiles::open(&root.dir, lock, run_id)?;
    let mut run = Run::reopen(files, &records)?;
    run.advance(
        &mut World {
            brain,
            knowledge: &knowledge,
            planner,
            user,
        },
        request,
    )
}

fn review(outcome: Outcome) -> Review {
    match outcome {
        Outcome::Review(review) => *review,
        other => panic!("the run should have reached review, and came to {other:?}"),
    }
}

fn moves(records: &[JournalRecord]) -> Vec<(RunState, RunState)> {
    records
        .iter()
        .filter_map(|record| record.transition)
        .map(|moved| (moved.from, moved.to))
        .collect()
}

fn codes(records: &[JournalRecord]) -> Vec<&'static str> {
    records
        .iter()
        .filter(|record| record.kind == JournalKind::Note)
        .map(|record| Event::from_outputs(&record.outputs).unwrap().code())
        .collect()
}

fn calls(records: &[JournalRecord]) -> usize {
    records
        .iter()
        .filter(|record| record.kind == JournalKind::Brain)
        .count()
}

#[test]
fn a_run_with_no_brain_goes_through_every_stage_to_review_and_stops() {
    let root = Root::new();
    let lock = root.lock();
    let (run_id, outcome) = start(
        &root,
        &lock,
        &NoBrain::new(),
        &planner(),
        &mut NoUser,
        &text(),
    );
    let review = review(outcome);

    let journal = root.journal(&lock, run_id);
    assert_eq!(
        moves(&journal),
        [
            (RunState::Welcome, RunState::KbSync),
            (RunState::KbSync, RunState::BrainSelect),
            (RunState::BrainSelect, RunState::BrainCheck),
            (RunState::BrainCheck, RunState::Probe),
            (RunState::Probe, RunState::Filter),
            (RunState::Filter, RunState::Intent),
            (RunState::Intent, RunState::Plan),
            (RunState::Plan, RunState::Validate),
            (RunState::Validate, RunState::Review),
        ]
    );
    assert_eq!(
        codes(&journal),
        [
            "release_recorded",
            "brain_recorded",
            "brain_checked",
            "profile_recorded",
            "candidates_ranked",
            "intent_recorded",
            "slot_decided",
            "plan_checked",
            "plan_written",
            "review_written",
        ]
    );

    assert_eq!(review.stage, "REVIEW");
    assert!(review.is_complete());
    let slot = &review.slots[0];
    assert_eq!(slot.chosen.as_ref().unwrap().id, SMALL);
    assert_eq!(slot.chosen_by, Some(ChosenBy::Default));
    assert_eq!(
        slot.others.len(),
        1,
        "the other ranked candidate can be picked"
    );
    assert_eq!(slot.kept_out.len(), 1, "and the one kept out says why");
    assert_eq!(review.brain.kind, BrainKind::None);
    assert!(!review.brain.leaves_machine);

    // The plan is F01's document, unapproved, and the run is not finished.
    let (files, _) = RunFiles::open(&root.dir, &lock, run_id).unwrap();
    let plan = files.plan().unwrap().unwrap();
    assert_eq!(plan, review.plan);
    assert!(plan.approval.is_none());
    assert_eq!(plan.slots[0].model.as_str(), "model.small");
    assert_eq!(plan.slots[0].context, Some(32_768));
    assert_eq!(plan.totals.download_bytes, 80);
    assert_eq!(files.run().state, RunState::Review);
    assert_eq!(files.run().status, RunStatus::InProgress);
    assert_eq!(files.run().intent, Some(Intent::Balanced));
    assert_eq!(files.run().slots, ["text"]);
    assert_eq!(files.run().plan_revision, 1);
}

#[test]
fn a_model_that_answers_well_is_recorded_as_the_one_that_chose() {
    let root = Root::new();
    let lock = root.lock();
    let brain = Steady::default();
    let (run_id, outcome) = start(&root, &lock, &brain, &planner(), &mut NoUser, &text());
    let review = review(outcome);
    assert_eq!(review.slots[0].chosen_by, Some(ChosenBy::Brain));
    assert_eq!(review.slots[0].why.as_deref(), Some("it is ranked first"));
    assert_eq!(review.brain.calls, 3, "the check call and two samples");
    assert_eq!(brain.asked(), 3);
    assert_eq!(calls(&root.journal(&lock, run_id)), 3);
}

#[test]
fn after_a_run_the_state_root_holds_one_more_folder_and_nothing_else() {
    let root = Root::new();
    let lock = root.lock();
    let before = root.files();
    let (run_id, _) = start(
        &root,
        &lock,
        &Steady::default(),
        &planner(),
        &mut NoUser,
        &text(),
    );
    let after = root.files();

    let new: Vec<&String> = after.difference(&before).collect();
    let folder = format!("runs/{run_id}");
    assert_eq!(
        new,
        [
            &format!("{folder}/journal.jsonl"),
            &format!("{folder}/plan.json"),
            &format!("{folder}/review.json"),
            &format!("{folder}/run.json"),
        ]
    );
    assert!(before.is_subset(&after), "nothing that was there is gone");
}

#[test]
fn a_brain_that_answers_nonsense_leaves_the_plan_the_brain_with_no_model_makes() {
    let root = Root::new();
    let lock = root.lock();
    let (_, floor) = start(
        &root,
        &lock,
        &NoBrain::new(),
        &planner(),
        &mut NoUser,
        &text(),
    );
    let floor = review(floor);

    let brain = ScriptedBrain::model([
        check_passes(),
        Script::Answer(json!({ "action": "download", "url": "https://example.org/x" })),
        Script::Answer(
            json!({ "action": "propose_slot", "slot": "text", "candidate": "x", "why": "y" }),
        ),
    ]);
    let (run_id, outcome) = start(&root, &lock, &brain, &planner(), &mut NoUser, &text());
    let made = review(outcome);

    assert_eq!(made.plan.slots[0].artifact, floor.plan.slots[0].artifact);
    assert_eq!(made.plan.slots[0].chosen_by, ChosenBy::Default);
    assert_eq!(made.plan.steps, floor.plan.steps);
    assert_eq!(made.plan.totals, floor.plan.totals);
    let journal = root.journal(&lock, run_id);
    let ladder: Vec<&str> = codes(&journal)
        .into_iter()
        .filter(|code| matches!(*code, "asked_again" | "fell_to_default" | "slot_decided"))
        .collect();
    assert_eq!(ladder, ["asked_again", "fell_to_default", "slot_decided"]);
}

#[test]
fn a_choice_the_check_refuses_goes_back_to_be_chosen_again() {
    // Two slots that each plan 600 of the 900 usable bytes: the slot decided second — text,
    // which keeps room for the on-demand image beside it (D-F09-96) — has its first choice
    // refused, and its ladder finds the one that fits beside the first.
    let planner = FixedPlanner::roomy()
        .ranking(ranking_in("image", &[("small", 80, 600)]))
        .ranking(ranking_with(&[("large", 80, 600), ("tiny", 40, 100)], &[]));
    let root = Root::new();
    let lock = root.lock();
    let both = request(&[Slot::Text, Slot::Image], Attendance::Unattended);
    let (run_id, outcome) = start(&root, &lock, &NoBrain::new(), &planner, &mut NoUser, &both);
    let review = review(outcome);

    assert_eq!(review.slots[0].chosen.as_ref().unwrap().id, SMALL);
    assert_eq!(
        review.slots[1].chosen.as_ref().unwrap().id,
        "engine.example/tiny.file"
    );
    assert_eq!(review.slots[1].refused.len(), 1);
    assert_eq!(review.slots[1].refused[0].candidate, LARGE);
    assert_eq!(review.slots[1].refused[0].violation, "residency");

    let journal = root.journal(&lock, run_id);
    assert!(
        moves(&journal).contains(&(RunState::Validate, RunState::Plan)),
        "the run went back to PLAN"
    );
    let ladder: Vec<&str> = codes(&journal)
        .into_iter()
        .filter(|code| matches!(*code, "choice_refused" | "asked_again" | "plan_checked"))
        .collect();
    assert_eq!(ladder, ["choice_refused", "asked_again", "plan_checked"]);
}

/// Spec F09, D-F09-142, the third wall: a model nobody has run is not the ladder's choice — the
/// knowledge base's default here — whatever its place; the next candidate is chosen, and where
/// there is none the slot is left undecided.
#[test]
fn a_model_nobody_has_run_is_never_the_ladders_choice() {
    let planner = FixedPlanner::roomy().ranking(ranking(&["untested.solo.aaaaaaaa", "small"], &[]));
    let root = Root::new();
    let lock = root.lock();
    let text = request(&[Slot::Text], Attendance::Unattended);
    let (_, outcome) = start(&root, &lock, &NoBrain::new(), &planner, &mut NoUser, &text);
    let reviewed = review(outcome);
    let slot = &reviewed.slots[0];
    assert_eq!(
        slot.chosen.as_ref().unwrap().id,
        "engine.example/small.file"
    );
    assert_eq!(slot.refused.len(), 1);
    assert_eq!(slot.refused[0].violation, "candidate_not_asked_for");
    assert_eq!(
        slot.refused[0].candidate,
        "engine.example/untested.solo.aaaaaaaa.file"
    );

    let alone = FixedPlanner::roomy().ranking(ranking(&["untested.solo.aaaaaaaa"], &[]));
    let root = Root::new();
    let lock = root.lock();
    let (_, outcome) = start(&root, &lock, &NoBrain::new(), &alone, &mut NoUser, &text);
    let reviewed = review(outcome);
    assert!(
        reviewed.slots[0].chosen.is_none(),
        "asked to see it, nothing chooses it"
    );
}

#[test]
fn when_no_candidate_passes_the_slot_is_left_undecided_and_the_review_says_why() {
    let planner = FixedPlanner::roomy()
        .ranking(ranking_with(&[("small", 80, 600)], &[]))
        .ranking(ranking_in("image", &[("large", 80, 600), ("big", 80, 500)]));
    let root = Root::new();
    let lock = root.lock();
    let both = request(&[Slot::Text, Slot::Image], Attendance::Unattended);
    let (_, outcome) = start(&root, &lock, &NoBrain::new(), &planner, &mut NoUser, &both);
    let review = review(outcome);

    assert!(!review.is_complete());
    let image = &review.slots[1];
    assert!(image.chosen.is_none());
    assert_eq!(
        image.undecided.as_ref().unwrap().cause,
        "no_candidate_passes"
    );
    assert_eq!(image.unanswered.len(), 1, "the pick card nobody answered");
    assert_eq!(
        review.plan.slots.len(),
        1,
        "the plan holds what was decided"
    );
}

#[test]
fn a_run_killed_after_any_journal_line_resumes_to_the_same_plan() {
    // The uninterrupted run.
    let whole = Root::new();
    let lock = whole.lock();
    let (run_id, outcome) = start(
        &whole,
        &lock,
        &Steady::default(),
        &planner(),
        &mut NoUser,
        &text(),
    );
    let expected = review(outcome);
    let lines = whole.journal(&lock, run_id).len();
    drop(lock);
    assert!(lines > 15);

    for kept in 0..lines {
        let root = Root::new();
        let lock = root.lock();
        let (run_id, _) = start(
            &root,
            &lock,
            &Steady::default(),
            &planner(),
            &mut NoUser,
            &text(),
        );
        // The process dies after `kept` lines: the rest of the journal was never written, and
        // neither was the plan when its own line is among them.
        let folder = root.run_folder(run_id);
        let journal = std::fs::read_to_string(folder.join("journal.jsonl")).unwrap();
        let kept_lines: Vec<&str> = journal.lines().take(kept).collect();
        let decided = kept_lines.iter().any(|line| line.contains("slot_decided"));
        let planned = kept_lines.iter().any(|line| line.contains("plan_written"));
        let mut cut = kept_lines.join("\n");
        if kept > 0 {
            cut.push('\n');
        }
        std::fs::write(folder.join("journal.jsonl"), cut).unwrap();
        if !planned {
            std::fs::remove_file(folder.join("plan.json")).unwrap();
        }

        let brain = Steady::default();
        let resumed = resume(
            &root,
            &lock,
            run_id,
            &brain,
            &planner(),
            &mut NoUser,
            &text(),
        )
        .unwrap_or_else(|error| panic!("killed after {kept} lines: {error}"));
        let resumed = review(resumed);
        assert_eq!(
            resumed.plan.slots, expected.plan.slots,
            "killed after {kept} lines"
        );
        assert_eq!(resumed.slots[0].chosen_by, Some(ChosenBy::Brain));
        if decided {
            assert_eq!(
                brain.asked(),
                0,
                "killed after {kept} lines: a slot that was decided is not asked again"
            );
        }
    }
}

#[test]
fn a_run_resumed_on_another_machine_or_release_forgets_its_choices_and_reads_both_again() {
    let root = Root::new();
    let lock = root.lock();
    let (run_id, first) = start(
        &root,
        &lock,
        &NoBrain::new(),
        &planner(),
        &mut NoUser,
        &text(),
    );
    let first = review(first);

    let mut moved = text();
    moved.machine.profile_hash = "hash-2".to_owned();
    let again = review(
        resume(
            &root,
            &lock,
            run_id,
            &NoBrain::new(),
            &planner(),
            &mut NoUser,
            &moved,
        )
        .unwrap(),
    );
    assert_eq!(again.profile_hash, "hash-2");
    assert_ne!(
        again.plan.plan_id, first.plan.plan_id,
        "a new plan was made"
    );

    let journal = root.journal(&lock, run_id);
    let events = codes(&journal);
    assert!(events.contains(&"inputs_changed"));
    assert!(moves(&journal).contains(&(RunState::Review, RunState::Probe)));
    assert_eq!(
        events
            .iter()
            .filter(|code| **code == "slot_decided")
            .count(),
        2,
        "the slot was decided again"
    );
    let (files, _) = RunFiles::open(&root.dir, &lock, run_id).unwrap();
    assert_eq!(files.run().plan_revision, 2, "and the earlier plan is kept");
}

#[test]
fn a_finished_run_opened_again_costs_no_brain_call_and_gives_the_same_plan() {
    let root = Root::new();
    let lock = root.lock();
    let (run_id, first) = start(
        &root,
        &lock,
        &Steady::default(),
        &planner(),
        &mut NoUser,
        &text(),
    );
    let first = review(first);
    let brain = Steady::default();
    let again = review(
        resume(
            &root,
            &lock,
            run_id,
            &brain,
            &planner(),
            &mut NoUser,
            &text(),
        )
        .unwrap(),
    );
    assert_eq!(brain.asked(), 0);
    assert_eq!(again.plan, first.plan);
}

#[test]
fn a_question_nobody_answered_is_put_again_once_and_its_answer_reaches_the_brain() {
    let asks = || {
        ScriptedBrain::model([
            check_passes(),
            Script::Answer(json!({
                "action": "ask_user", "question": "question.example", "options": []
            })),
        ])
    };
    let root = Root::new();
    let lock = root.lock();
    let attended = request(&[Slot::Text], Attendance::Attended);
    let (run_id, outcome) = start(&root, &lock, &asks(), &planner(), &mut NoUser, &attended);
    let Outcome::Waiting(card) = outcome else {
        panic!("the run should wait for the answer");
    };
    assert_eq!(card.name(), "question.example");

    // Opened again with nobody there: the same card, and it was not asked a second time.
    let silent = ScriptedBrain::model([]);
    let outcome = resume(
        &root,
        &lock,
        run_id,
        &silent,
        &planner(),
        &mut NoUser,
        &attended,
    )
    .unwrap();
    assert_eq!(outcome, Outcome::Waiting(card));
    assert_eq!(silent.calls().len(), 0);
    let asked = codes(&root.journal(&lock, run_id))
        .into_iter()
        .filter(|code| *code == "question_asked")
        .count();
    assert_eq!(asked, 1);

    // Opened again with the answer.
    let decides = ScriptedBrain::model([
        Script::Answer(json!({
            "action": "propose_slot", "slot": "text", "candidate": LARGE, "why": "they said no"
        })),
        Script::Answer(json!({
            "action": "propose_slot", "slot": "text", "candidate": LARGE, "why": "they said no"
        })),
    ]);
    let mut user = ScriptedUser::answering(["no"]);
    let outcome = resume(
        &root,
        &lock,
        run_id,
        &decides,
        &planner(),
        &mut user,
        &attended,
    )
    .unwrap();
    assert_eq!(review(outcome).slots[0].chosen.as_ref().unwrap().id, LARGE);
    let told = decides.calls()[0]
        .block(fire_brain::BlockName::LastResult)
        .unwrap()
        .text
        .clone();
    assert_eq!(
        told,
        "question: question.example\nanswer: no\nanswer_label: No"
    );
}

/// Spec F09, D-F09-113 (F12's `AR-F09-24`): the answer a page sends is checked against the
/// card the run waits on, written, and then the run is carried on as if the answer had been
/// given while it waited.
#[test]
fn an_answer_sent_to_the_run_is_checked_written_and_then_carried_on() {
    let asks = ScriptedBrain::model([
        check_passes(),
        Script::Answer(json!({
            "action": "ask_user", "question": "question.example", "options": []
        })),
    ]);
    let root = Root::new();
    let lock = root.lock();
    let attended = request(&[Slot::Text], Attendance::Attended);
    let (run_id, outcome) = start(&root, &lock, &asks, &planner(), &mut NoUser, &attended);
    assert!(matches!(outcome, Outcome::Waiting(_)));

    let (files, records) = RunFiles::open(&root.dir, &lock, run_id).unwrap();
    let mut run = Run::reopen(files, &records).unwrap();
    let (slot, card) = run.waiting_on().unwrap();
    assert_eq!((slot, card.name()), ("text", "question.example"));
    let before = root.journal(&lock, run_id).len();

    // Each refusal writes nothing.
    let other = run.answer("question.other", "no").unwrap_err();
    assert_eq!(other.code(), "other_question");
    assert!(other.to_string().contains("question.example"), "{other}");
    for refused in ["No", " no", "maybe", ""] {
        let error = run.answer("question.example", refused).unwrap_err();
        assert_eq!(error.code(), "not_an_option", "{refused}");
    }
    assert_eq!(root.journal(&lock, run_id).len(), before);

    // The answer is written, and nothing else is done.
    run.answer("question.example", "no").unwrap();
    let journal = root.journal(&lock, run_id);
    assert_eq!(journal.len(), before + 1);
    assert_eq!(codes(&journal).last(), Some(&"question_answered"));
    assert_eq!(calls(&journal), calls(&records));
    assert!(run.waiting_on().is_none());
    assert_eq!(
        run.answer("question.example", "no").unwrap_err().code(),
        "nothing_asked"
    );

    // Carried on with nobody there: the answer is the one written, and it reaches the brain.
    let decides = ScriptedBrain::model([
        Script::Answer(json!({
            "action": "propose_slot", "slot": "text", "candidate": LARGE, "why": "they said no"
        })),
        Script::Answer(json!({
            "action": "propose_slot", "slot": "text", "candidate": LARGE, "why": "they said no"
        })),
    ]);
    let knowledge = FixedKnowledge::new();
    let made = review(
        run.advance(
            &mut World {
                brain: &decides,
                knowledge: &knowledge,
                planner: &planner(),
                user: &mut NoUser,
            },
            &attended,
        )
        .unwrap(),
    );
    assert_eq!(made.slots[0].chosen.as_ref().unwrap().id, LARGE);
    let told = decides.calls()[0]
        .block(fire_brain::BlockName::LastResult)
        .unwrap()
        .text
        .clone();
    assert_eq!(
        told,
        "question: question.example\nanswer: no\nanswer_label: No"
    );
    // A run in its review waits on no question.
    assert!(run.waiting_on().is_none());
    assert_eq!(
        run.answer("question.example", "no").unwrap_err().code(),
        "nothing_asked"
    );
}

#[test]
fn an_unreachable_brain_pauses_an_attended_run_and_never_fails_one() {
    let down = || ScriptedBrain::model([Script::Fail(BrainError::unavailable("no route"))]);
    let root = Root::new();
    let lock = root.lock();

    let attended = request(&[Slot::Text], Attendance::Attended);
    let (run_id, outcome) = start(&root, &lock, &down(), &planner(), &mut NoUser, &attended);
    assert!(matches!(outcome, Outcome::Paused { ref cause, .. } if cause == "brain_unavailable"));
    let (files, _) = RunFiles::open(&root.dir, &lock, run_id).unwrap();
    assert_eq!(files.run().state, RunState::PausedBrain);
    assert_eq!(files.run().status, RunStatus::Paused);
    drop(files);
    // Resumed once the brain is back, it goes on from the stage that was waiting.
    let back = review(
        resume(
            &root,
            &lock,
            run_id,
            &Steady::default(),
            &planner(),
            &mut NoUser,
            &attended,
        )
        .unwrap(),
    );
    assert_eq!(back.slots[0].chosen_by, Some(ChosenBy::Brain));
    assert!(
        moves(&root.journal(&lock, run_id))
            .contains(&(RunState::PausedBrain, RunState::BrainCheck))
    );

    // Nobody waits: the run goes on without a model and says so.
    let (_, outcome) = start(&root, &lock, &down(), &planner(), &mut NoUser, &text());
    let made = review(outcome);
    assert_eq!(made.brain.replaced.as_deref(), Some("brain_unavailable"));
    assert_eq!(made.slots[0].chosen_by, Some(ChosenBy::Default));
    assert!(made.notes.iter().any(|note| note.code == "brain_replaced"));
    assert!(!made.brain.leaves_machine);
}

#[test]
fn the_call_after_the_runs_budget_is_not_made() {
    let root = Root::new();
    let lock = root.lock();
    let brain = Steady::default();
    let mut tight = text();
    tight.limits = Limits::new().with_brain_calls(1);
    let (run_id, outcome) = start(&root, &lock, &brain, &planner(), &mut NoUser, &tight);
    let made = review(outcome);
    assert_eq!(brain.asked(), 1, "the check call, and nothing after it");
    assert_eq!(made.slots[0].chosen_by, Some(ChosenBy::Default));
    assert!(codes(&root.journal(&lock, run_id)).contains(&"brain_budget_spent"));
}

/// A pick may name one file of a model by its id, as `--model <repository>:<label>` does for a
/// curated model: that file is what is planned.
#[test]
fn a_pick_may_name_one_file_of_a_model() {
    let root = Root::new();
    let lock = root.lock();
    let knowledge = FixedKnowledge::new();
    let (planner, brain) = (planner(), NoBrain::new());
    let request = text();
    let files = RunFiles::begin(&root.dir, &lock, root.machine, RunKind::Setup).unwrap();
    let mut run = Run::begin(files);
    let mut user = NoUser;
    let mut world = World {
        brain: &brain,
        knowledge: &knowledge,
        planner: &planner,
        user: &mut user,
    };
    let first = review(run.advance(&mut world, &request).unwrap());
    assert_eq!(first.slots[0].chosen.as_ref().unwrap().id, SMALL);
    let by_file = review(
        run.pick(&mut world, &request, Slot::Text, &KbRef::from("large.file"))
            .unwrap(),
    );
    assert_eq!(by_file.slots[0].chosen.as_ref().unwrap().id, LARGE);
    assert_eq!(by_file.slots[0].chosen_by, Some(ChosenBy::User));
}

#[test]
fn a_pick_that_passes_replaces_the_plan_and_one_that_fails_leaves_it() {
    let root = Root::new();
    let lock = root.lock();
    let knowledge = FixedKnowledge::new();
    let (planner, brain) = (planner(), NoBrain::new());
    let request = text();
    let files = RunFiles::begin(&root.dir, &lock, root.machine, RunKind::Setup).unwrap();
    let mut run = Run::begin(files);
    let mut user = NoUser;
    let mut world = World {
        brain: &brain,
        knowledge: &knowledge,
        planner: &planner,
        user: &mut user,
    };
    let first = review(run.advance(&mut world, &request).unwrap());
    assert_eq!(first.slots[0].chosen.as_ref().unwrap().id, SMALL);

    // A model that fits: the plan is replaced and the earlier one is kept.
    let picked = review(
        run.pick(
            &mut world,
            &request,
            Slot::Text,
            &KbRef::from("model.large"),
        )
        .unwrap(),
    );
    assert_eq!(picked.slots[0].chosen.as_ref().unwrap().id, LARGE);
    assert_eq!(picked.slots[0].chosen_by, Some(ChosenBy::User));
    assert!(picked.refused_pick.is_none());
    assert_ne!(picked.plan.plan_id, first.plan.plan_id);
    assert_eq!(picked.plan.totals.download_bytes, 500);

    // A model the ranking kept out: the plan stays, and the review says what it would do here.
    let refused = review(
        run.pick(&mut world, &request, Slot::Text, &KbRef::from("model.huge"))
            .unwrap(),
    );
    assert_eq!(refused.plan, picked.plan, "the plan is as it was");
    let pick = refused.refused_pick.unwrap();
    assert_eq!(pick.violation, "rejected");
    assert!(pick.detail.contains("does not fit"));
    assert_eq!(pick.kept_out.len(), 1);
    assert!(
        pick.kept_out[0].filtered.memory.is_some(),
        "its memory plan is there to be shown"
    );

    // A model the catalog does not hold is refused before anything is written.
    let run_id = run.run_id();
    let error = run
        .pick(&mut world, &request, Slot::Text, &KbRef::from("model.none"))
        .unwrap_err();
    assert_eq!(error.code(), "unknown_candidate");
    assert_eq!(run.stage(), Stage::Review);
    drop(run);

    let journal = root.journal(&lock, run_id);
    let events = codes(&journal);
    assert_eq!(events.iter().filter(|c| **c == "plan_written").count(), 2);
    assert_eq!(events.iter().filter(|c| **c == "pick_refused").count(), 1);
    assert_eq!(
        moves(&journal)
            .iter()
            .filter(|moved| **moved == (RunState::Review, RunState::Validate))
            .count(),
        2
    );
    let (files, _) = RunFiles::open(&root.dir, &lock, run_id).unwrap();
    assert_eq!(files.run().plan_revision, 2);
    assert!(root.run_folder(run_id).join("plan.1.json").is_file());
}

#[test]
fn a_run_this_build_cannot_continue_is_refused() {
    let root = Root::new();
    let lock = root.lock();
    let record = RunRecord::new(root.machine, RunKind::Setup, RunState::Execute);
    let run_id = record.run_id;
    drop(RunFiles::create(&root.dir, &lock, record).unwrap());
    let before = root.files();
    let error = resume(
        &root,
        &lock,
        run_id,
        &NoBrain::new(),
        &planner(),
        &mut NoUser,
        &text(),
    )
    .unwrap_err();
    assert_eq!(error.code(), "unsupported_state");
    assert_eq!(root.files(), before, "and nothing was written");
    let (files, records) = RunFiles::open(&root.dir, &lock, run_id).unwrap();
    assert_eq!(files.run().state, RunState::Execute);
    assert_eq!(records.len(), 0);
}

#[test]
fn a_journal_one_move_ahead_of_the_run_record_wins() {
    let root = Root::new();
    let lock = root.lock();
    let (run_id, _) = start(
        &root,
        &lock,
        &NoBrain::new(),
        &planner(),
        &mut NoUser,
        &text(),
    );
    // The process died between the journal line and `run.json`: the record is one move behind.
    let (mut files, _) = RunFiles::open(&root.dir, &lock, run_id).unwrap();
    files.settle(Stage::Validate).unwrap();
    drop(files);

    let outcome = resume(
        &root,
        &lock,
        run_id,
        &NoBrain::new(),
        &planner(),
        &mut NoUser,
        &text(),
    )
    .unwrap();
    assert!(matches!(outcome, Outcome::Review(_)));
    let (files, _) = RunFiles::open(&root.dir, &lock, run_id).unwrap();
    assert_eq!(files.run().state, RunState::Review);
}

#[test]
fn a_run_with_nothing_to_plan_is_refused() {
    let root = Root::new();
    let lock = root.lock();
    let knowledge = FixedKnowledge::new();
    let files = RunFiles::begin(&root.dir, &lock, root.machine, RunKind::Setup).unwrap();
    let mut run = Run::begin(files);
    let error = run
        .advance(
            &mut World {
                brain: &NoBrain::new(),
                knowledge: &knowledge,
                planner: &planner(),
                user: &mut NoUser,
            },
            &request(&[], Attendance::Unattended),
        )
        .unwrap_err();
    assert_eq!(error.code(), "no_slots");
    assert_eq!(run.stage(), Stage::Welcome);
}

#[test]
fn a_slot_the_ranking_has_nothing_for_is_undecided_with_the_rankings_own_reasons() {
    let planner = FixedPlanner::roomy().ranking(ranking(&[], &["huge"]));
    let root = Root::new();
    let lock = root.lock();
    let (_, outcome) = start(
        &root,
        &lock,
        &Steady::default(),
        &planner,
        &mut NoUser,
        &text(),
    );
    let made = review(outcome);
    assert!(made.slots[0].chosen.is_none());
    assert_eq!(
        made.slots[0].undecided.as_ref().unwrap().cause,
        "no_candidates"
    );
    assert_eq!(made.slots[0].kept_out.len(), 1);
    assert_eq!(made.plan.slots.len(), 0);
    assert_eq!(
        made.brain.calls, 1,
        "only the check call: there was nothing to ask about"
    );
}

// ── M6: a plan of several slots (spec F09, §16) ─────────────────────────────

/// The knowledge base's `medium` rule: text and embeddings resident, the rest on demand.
fn medium_rule() -> crate::residency::HeldRule {
    crate::residency::HeldRule {
        id: "medium".to_owned(),
        resident: vec![Slot::Text, Slot::Embeddings],
        on_demand: vec![Slot::Rerank, Slot::Stt, Slot::Tts, Slot::Image, Slot::Video],
        idle_unload_s: Some(600),
    }
}

/// What each slot's ranking was told the others hold, by slot, in the order it was asked.
fn reserved_asked(planner: &FixedPlanner) -> Vec<(Slot, u64)> {
    planner
        .asked
        .lock()
        .unwrap()
        .iter()
        .map(|asked| {
            (
                asked.slot,
                crate::residency::bytes_on(&asked.reserved, fire_types::RAM_DEVICE),
            )
        })
        .collect()
}

#[test]
fn several_slots_are_ranked_in_three_groups_each_told_what_the_others_hold() {
    // A-F09-55, A-F09-56: the rule that holds is the plan's residency; resident slots other
    // than text first, then on-demand ones, then text, which keeps the largest on-demand claim
    // free beside it.
    let planner = FixedPlanner::roomy()
        .ranking(ranking_with(&[("small", 80, 300)], &[]))
        .ranking(ranking_in("embeddings", &[("embed", 40, 100)]))
        .ranking(ranking_in("stt", &[("whisper", 40, 200)]))
        .ranking(ranking_in("image", &[("picture", 40, 250)]));
    let root = Root::new();
    let lock = root.lock();
    let mut knowledge = FixedKnowledge::new();
    knowledge.residency = Some(medium_rule());
    let mut user = NoUser;
    let mut world = World {
        brain: &NoBrain::new(),
        knowledge: &knowledge,
        planner: &planner,
        user: &mut user,
    };
    let asked = request(
        &[Slot::Text, Slot::Stt, Slot::Embeddings, Slot::Image],
        Attendance::Unattended,
    );
    let mut run =
        Run::begin(RunFiles::begin(&root.dir, &lock, root.machine, RunKind::Setup).unwrap());
    let made = review(run.advance(&mut world, &asked).unwrap());

    assert_eq!(made.plan.residency.rule.as_deref(), Some("medium"));
    assert_eq!(made.plan.residency.resident, ["text", "embeddings"]);
    assert_eq!(made.plan.residency.on_demand, ["stt", "image"]);
    assert_eq!(made.plan.residency.idle_unload_s, Some(600));
    // The slots are decided, and listed, in the order of the three groups.
    let order: Vec<&str> = made.slots.iter().map(|slot| slot.slot.as_str()).collect();
    assert_eq!(order, ["embeddings", "stt", "image", "text"]);
    assert!(made.slots.iter().all(|slot| slot.chosen.is_some()));
    assert_eq!(
        made.slots[1].residency,
        Some(crate::plan::SlotResidency::OnDemand)
    );
    // The last ranking of each slot: embeddings nothing, the on-demand ones the resident
    // embeddings, text the embeddings and the larger of the two on-demand claims.
    let mut last: std::collections::BTreeMap<Slot, u64> = std::collections::BTreeMap::new();
    for (slot, bytes) in reserved_asked(&planner) {
        last.insert(slot, bytes);
    }
    assert_eq!(last[&Slot::Embeddings], 0);
    assert_eq!(last[&Slot::Stt], 100);
    assert_eq!(last[&Slot::Image], 100);
    assert_eq!(last[&Slot::Text], 100 + 250);
    // The review shows the device: what the residents hold, the largest on-demand slot, what
    // is left of the 900 usable bytes.
    assert_eq!(made.devices.len(), 1);
    let ram = &made.devices[0];
    assert_eq!(
        (
            ram.budget_bytes,
            ram.resident_bytes,
            ram.largest_on_demand_bytes,
            ram.left_bytes
        ),
        (900, 400, 250, 250)
    );
    assert!(
        !made
            .notes
            .iter()
            .any(|note| note.code == "residency_policy_missing")
    );
}

#[test]
fn without_a_residency_rule_text_stays_and_the_others_load_on_demand_and_one_slot_is_as_before() {
    // A-F09-54, A-F09-55's fallback.
    let planner = FixedPlanner::roomy()
        .ranking(ranking_with(&[("small", 80, 300)], &[]))
        .ranking(ranking_in("embeddings", &[("embed", 40, 100)]));
    let root = Root::new();
    let lock = root.lock();
    let both = request(&[Slot::Text, Slot::Embeddings], Attendance::Unattended);
    let (_, outcome) = start(&root, &lock, &NoBrain::new(), &planner, &mut NoUser, &both);
    let made = review(outcome);
    assert_eq!(made.plan.residency.rule, None);
    assert_eq!(made.plan.residency.resident, ["text"]);
    assert_eq!(made.plan.residency.on_demand, ["embeddings"]);
    assert!(
        made.notes
            .iter()
            .any(|note| note.code == "residency_policy_missing")
    );

    // One slot: no residency, no device summary, no slot residency — as every plan before.
    let alone = FixedPlanner::roomy().ranking(ranking_with(&[("small", 80, 300)], &[]));
    let root = Root::new();
    let lock = root.lock();
    let (_, outcome) = start(&root, &lock, &NoBrain::new(), &alone, &mut NoUser, &text());
    let made = review(outcome);
    assert_eq!(made.plan.residency, fire_types::Residency::default());
    assert_eq!(made.devices, Vec::new());
    assert_eq!(made.slots[0].residency, None);
    assert!(
        !made
            .notes
            .iter()
            .any(|note| note.code == "residency_policy_missing")
    );
    // Nothing was reserved for the one slot's ranking.
    assert!(reserved_asked(&alone).iter().all(|(_, bytes)| *bytes == 0));
}
