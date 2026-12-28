// SPDX-License-Identifier: Apache-2.0
//! Journal records (`runs/<run_id>/journal.jsonl`): one line per transition, brain call, step,
//! result or undo.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{KbRef, Object, RunId, RunState, SafetyClass, StepKind, Timestamp};

/// One line of a run's journal. Append-only; `seq` rises by one per record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct JournalRecord {
    /// Position in the journal, from 1. Assigned when the record is appended.
    pub seq: u64,
    /// When the record was written.
    pub at: Timestamp,
    /// The run.
    pub run_id: RunId,
    /// The run's state when the record was written.
    pub state: RunState,
    /// What the record is about.
    pub kind: JournalKind,
    /// For a transition: from which state to which.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transition: Option<Transition>,
    /// For a step, a result or an undo: which step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<StepRef>,
    /// The safety class of the step.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub safety: Option<SafetyClass>,
    /// How it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<StepResult>,
    /// How long it took, in milliseconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub duration_ms: Option<u64>,
    /// Named outputs of the step. Paths inside the state root are relative to it.
    #[serde(default, skip_serializing_if = "Object::is_empty")]
    pub outputs: Object,
    /// The undo record of this effect, or the undo record this line reports as undone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_ref: Option<u64>,
    /// For a brain call: the brain, a hash of the prompt, the output, the validation result.
    /// Owned by spec F07.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain: Option<Object>,
    /// A short note for a person reading the journal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
}

impl JournalRecord {
    /// A record with only the required fields set. `seq` is assigned on append.
    pub fn new(run_id: RunId, state: RunState, kind: JournalKind) -> Self {
        Self {
            seq: 0,
            at: Timestamp::now(),
            run_id,
            state,
            kind,
            transition: None,
            step: None,
            safety: None,
            result: None,
            duration_ms: None,
            outputs: Object::new(),
            undo_ref: None,
            brain: None,
            message: None,
        }
    }

    /// The name of the output that marks an undo line as **kept** (spec F01, D-F01-27).
    pub const KEPT_OUTPUT: &'static str = "kept";

    /// Makes this undo line say **kept**: the result `skipped` and the output `kept: true`.
    ///
    /// Kept is the outcome of an undo record whose inverse was not applied on purpose: what the
    /// effect made is still there, is still accounted for by the record, and a later replay may
    /// still apply it. It is not "undone" and it is not "irreversible".
    pub fn mark_kept(&mut self) {
        self.result = Some(StepResult::Skipped);
        self.outputs
            .insert(Self::KEPT_OUTPUT.to_owned(), serde_json::Value::Bool(true));
    }

    /// Whether this line reports an undo record as kept. The one reading of that fact: a line
    /// of kind `undo`, with the result `skipped` and the output `kept` set to `true`. A skipped
    /// undo line without that output is an irreversible record that was not attempted.
    pub fn is_kept_undo(&self) -> bool {
        self.kind == JournalKind::Undo
            && self.result == Some(StepResult::Skipped)
            && self.outputs.get(Self::KEPT_OUTPUT) == Some(&serde_json::Value::Bool(true))
    }
}

/// The `code` of the note the executor writes just before the helper's launcher starts the
/// program that asks the person for an administrator (spec F04, D-F04-148; F09, D-F09-111). Its
/// other outputs are `action`, the action's number, and `prompt`, an
/// [`ElevationPrompt`](crate::ElevationPrompt). A view reads it as `elevation_requested`.
pub const ELEVATION_REQUESTED: &str = "elevation_requested";

/// What a journal record is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JournalKind {
    /// The run moved from one state to another.
    Transition,
    /// A call to the brain.
    Brain,
    /// A step started.
    Step,
    /// A step ended.
    Result,
    /// An undo record was replayed.
    Undo,
    /// A note.
    Note,
}

/// A move of the state machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Transition {
    /// The state left.
    pub from: RunState,
    /// The state entered.
    pub to: RunState,
}

/// Which step of which recipe, or which built-in action of Fire.
///
/// A line written before M3 holds `recipe`, `variant`, `n` and `kind` and nothing else, and
/// still reads: what it does not state is absent here, never a guess (spec F01, D-F01-24).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StepRef {
    /// The recipe, as the knowledge base names it (`<subject>/<verb>`), or one of Fire's own
    /// built-in actions, named `<area>/<action>` (see [`crate::BuiltinAction`]). The two cannot be
    /// confused: a recipe id begins with an article id, and an article id has a dot in it.
    pub recipe: KbRef,
    /// The recipe variant the step belongs to. Absent for a built-in action, which has no
    /// variant. Never an empty string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub variant: Option<String>,
    /// Position of the step in its list, from 1. The list is the one `phase` names. On a line
    /// that states no phase it is the position its writer counted, which before M3 was the
    /// position in the recipe.
    pub n: u32,
    /// What kind of step it is. A built-in action states the kind it is carried out as.
    pub kind: StepKind,
    /// The step's id in its recipe: what `on_failure` and the knowledge base's run log are keyed
    /// by. Absent on a line written before M3, and for a built-in action, which is no step of a
    /// recipe. Absent means "not recorded"; it is never an empty string.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// Which list of the variant the step is in. Absent on a line written before M3 and for a
    /// built-in action. Absent means "not recorded": a reader must not take it for `steps`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phase: Option<StepPhase>,
}

/// The list of a recipe variant a step is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepPhase {
    /// The variant's `steps`: what the recipe does.
    Steps,
    /// The variant's `verify`: what proves it worked, run at the end of the same plan step.
    Verify,
    /// The variant's explicit `rollback` steps.
    Rollback,
}

/// How a step, or an undo, ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepResult {
    /// It worked.
    Ok,
    /// It failed.
    Failed,
    /// It was not attempted, or — for a step — its effect was already in place. For an undo:
    /// the record is irreversible, or it was kept (see [`JournalRecord::is_kept_undo`]).
    Skipped,
    /// It was cancelled.
    Cancelled,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_design_example_round_trips() {
        let source = json!({
            "seq": 41,
            "at": "2026-11-12T10:04:11.000Z",
            "run_id": "run_01JD3W5N8Q0000000000000002",
            "state": "EXECUTE",
            "kind": "step",
            "step": { "recipe": "engine.example/install", "variant": "win-x64-gpu", "n": 2, "kind": "unpack" },
            "safety": "S1",
            "result": "ok",
            "duration_ms": 1840,
            "outputs": { "dest": "engines/example/b1" },
            "undo_ref": 17
        });
        let record: JournalRecord = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(record.seq, 41);
        assert_eq!(record.step.as_ref().unwrap().kind, StepKind::Unpack);
        assert_eq!(serde_json::to_value(&record).unwrap(), source);
    }

    #[test]
    fn an_old_journal_line_still_reads() {
        // A `step` line exactly as M0 to M2 wrote it: no `id`, no `phase`.
        let source = json!({
            "seq": 7, "at": "2026-11-12T10:04:11.000Z", "run_id": "run_01JD3W5N8Q0000000000000002",
            "state": "EXECUTE", "kind": "step",
            "step": { "recipe": "engine.example/install", "variant": "win-x64-gpu", "n": 2, "kind": "unpack" }
        });
        let record: JournalRecord = serde_json::from_value(source.clone()).unwrap();
        let step = record.step.as_ref().unwrap();
        assert_eq!(step.variant.as_deref(), Some("win-x64-gpu"));
        // What the line does not state is absent, and is not written back as anything.
        assert_eq!(step.id, None);
        assert_eq!(step.phase, None);
        assert_eq!(serde_json::to_value(&record).unwrap(), source);
    }

    #[test]
    fn a_step_names_its_id_and_its_phase_and_a_built_in_has_no_variant() {
        let of_a_recipe: StepRef = serde_json::from_value(json!({
            "recipe": "engine.example/install", "variant": "win-x64-cpu", "n": 1,
            "kind": "run", "id": "version", "phase": "verify"
        }))
        .unwrap();
        assert_eq!(of_a_recipe.id.as_deref(), Some("version"));
        assert_eq!(of_a_recipe.phase, Some(StepPhase::Verify));

        let built_in = StepRef {
            recipe: KbRef::from(crate::BuiltinAction::StoreModel.as_str()),
            variant: None,
            n: 1,
            kind: StepKind::Fetch,
            id: None,
            phase: None,
        };
        assert_eq!(
            serde_json::to_value(&built_in).unwrap(),
            json!({ "recipe": "store/model", "n": 1, "kind": "fetch" })
        );
        // A phase outside the list is refused: the list is closed.
        assert!(
            serde_json::from_value::<StepRef>(json!({
                "recipe": "engine.example/install", "n": 1, "kind": "run", "phase": "cleanup"
            }))
            .is_err()
        );
    }

    #[test]
    fn a_kept_undo_line_is_told_from_an_irreversible_one() {
        let run = RunId::generate();
        let mut kept = JournalRecord::new(run, RunState::RollingBack, JournalKind::Undo);
        kept.undo_ref = Some(3);
        kept.mark_kept();
        assert!(kept.is_kept_undo());
        assert_eq!(
            serde_json::to_value(&kept).unwrap()["outputs"],
            json!({ "kept": true })
        );

        let mut irreversible = JournalRecord::new(run, RunState::RollingBack, JournalKind::Undo);
        irreversible.result = Some(StepResult::Skipped);
        assert!(!irreversible.is_kept_undo());
        // A step that was skipped is not an undo line, whatever its outputs say.
        let mut step = JournalRecord::new(run, RunState::Execute, JournalKind::Result);
        step.mark_kept();
        assert!(!step.is_kept_undo());
    }

    #[test]
    fn a_null_brain_field_reads_as_absent() {
        let source = json!({
            "seq": 1, "at": "2026-11-12T10:04:11Z", "run_id": "run_01JD3W5N8Q0000000000000002",
            "state": "PLAN", "kind": "note", "brain": null
        });
        let record: JournalRecord = serde_json::from_value(source).unwrap();
        assert!(record.brain.is_none());
    }
}
