// SPDX-License-Identifier: Apache-2.0
//! What a run tells a view while it advances (spec F09, D-F09-38).
//!
//! An event is the public reading of one line of the run's journal: the same `seq`, the same
//! time, and only what a read-only view needs to follow a run to its review. It carries ids,
//! codes and the names of states. It never carries what was sent to a brain, what a brain wrote
//! or the words of a question, so a stream of these can be shown to anyone who may see the run;
//! the words are in the run's own documents, behind the same permission as the run.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::kb::ConsentFlag;
use crate::recipe::RebootUntil;
use crate::{
    ChosenBy, ElevationPrompt, KbRef, RunId, RunState, SafetyClass, ServiceId, ServiceState,
    StepKind, StepResult, Timestamp,
};

/// One event of a run.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunEvent {
    /// The run.
    pub run_id: RunId,
    /// The journal line this is the reading of. It rises through a run, with gaps: not every
    /// line of a journal is an event. A `progress` event reads no line: it carries the `seq`
    /// of the last line the run had written, which is its action's `step` line, so it sorts
    /// after the line that started its action (spec F09, D-F09-112).
    pub seq: u64,
    /// When that line was written; for `progress`, when the bytes were counted.
    pub at: Timestamp,
    /// What happened.
    #[serde(flatten)]
    pub what: RunEventKind,
}

/// What happened in a run: up to its review, and then as its plan is carried out (spec F09,
/// D-F09-57).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum RunEventKind {
    /// The run entered a state.
    StateEntered {
        /// The state it left.
        from: RunState,
        /// The state it is in now.
        state: RunState,
    },
    /// A question was put to the user for a slot. The question itself is read from the run.
    QuestionAsked {
        /// The slot the question is about.
        slot: String,
        /// The id of the knowledge base's prepared question. Absent when the question is not a
        /// prepared one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        question: Option<String>,
    },
    /// A candidate was chosen for a slot.
    CandidateChosen {
        /// The slot.
        slot: String,
        /// The candidate's id.
        candidate: String,
        /// Who chose it.
        by: ChosenBy,
    },
    /// A choice was refused. The slot's choice did not change.
    ChoiceRefused {
        /// The slot.
        slot: String,
        /// The candidate that was refused.
        candidate: String,
        /// Why, as the code of the check that refused it.
        code: String,
    },
    /// A slot was left without a choice.
    SlotUndecided {
        /// The slot.
        slot: String,
        /// Why, as a code.
        cause: String,
    },
    /// The review is in the run's folder and can be read.
    ReviewReady {
        /// Which plan of the run it reviews, counted from 1.
        plan_revision: u32,
        /// Whether every slot has a choice.
        complete: bool,
    },
    /// An action of the plan was started: the reading of its `step` line.
    StepStarted {
        /// The action's position in the plan's list, from 1.
        n: u32,
        /// The recipe the action was resolved from, or the built-in action it is.
        recipe: KbRef,
        /// The step's id in its recipe. Absent: a built-in action, which is no step of a recipe.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        step: Option<String>,
        /// The kind it is carried out as.
        kind: StepKind,
    },
    /// An action ended: the reading of its `result` line.
    StepFinished {
        /// The action's position in the plan's list, from 1.
        n: u32,
        /// How it ended.
        result: StepResult,
        /// Why it was refused or failed, as the action's code. Absent: it did not fail.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<String>,
    },
    /// A service action ended well, and its instance is now in this state: the reading of
    /// that action's `result` line, in the place of `step_finished`.
    ServiceState {
        /// The action's position in the plan's list, from 1.
        n: u32,
        /// The instance. Never a definition's slug.
        service: ServiceId,
        /// The state it is in.
        state: ServiceState,
    },
    /// An undo record was applied, or was kept on purpose: the reading of an `undo` line.
    UndoApplied {
        /// The undo record's number in the run's undo log.
        undo_ref: u64,
        /// Whether the record was kept and not applied: a verified model file, which a
        /// default undo leaves.
        kept: bool,
    },
    /// The action is about to start the helper, and the person is asked for an
    /// administrator: the reading of the `elevation_requested` note the executor writes just
    /// before the launcher starts the program that asks (spec F09, D-F09-111; F04,
    /// D-F04-148). Nobody is asked — and no such line is written — when the process carrying
    /// the run is an administrator already.
    ElevationRequested {
        /// The action's position in the plan's list, from 1.
        n: u32,
        /// Where the person is asked: a dialog of the system, or the terminal.
        prompt: ElevationPrompt,
    },
    /// A download is this far. It reads no journal line: the process that carries the run
    /// publishes it as it happens, at most four a second per action, so a run another
    /// process carries shows none (spec F09, D-F09-57, D-F09-112).
    Progress {
        /// The action's position in the plan's list, from 1.
        n: u32,
        /// How many bytes are on disk.
        done: u64,
        /// How many bytes the download is.
        total: u64,
    },
    /// The run waits for the machine to restart, or for the person to sign in again: the
    /// reading of the `result` line of the action that wrote the wait, in the place of
    /// `step_finished` (spec F09, D-F09-111).
    WaitingReboot {
        /// The action's position in the plan's list, from 1.
        n: u32,
        /// Whether the resume hook was set, so the run is carried on by itself after the
        /// restart.
        hook: ResumeHook,
        /// What the run waits for: a restart, or a new sign-in.
        until: RebootUntil,
        /// Who restarts the machine (spec F19, D-F19-16, `AR-F09-F19-2`). Absent on a wait
        /// written before Fire said so.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        restart_by: Option<RestartBy>,
    },
    /// The plan was approved: the reading of the `approved` note written with the approval
    /// (spec F09, D-F09-111).
    Approved {
        /// The highest class the person allowed (S2 when the approval states none).
        max_class: SafetyClass,
        /// The consent flags given with it.
        consent: Vec<ConsentFlag>,
    },
}

/// Whether the resume hook of a run that waits for a restart was set (spec F04, D-F04-84).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResumeHook {
    /// It is set: the run is carried on by itself after the restart.
    Set,
    /// This session has no place a hook runs from: the person opens Fire and carries the run
    /// on.
    #[serde(rename = "none")]
    NotSet,
    /// No entry in a person's profile: Fire's service carries the run on at the next boot, or
    /// the controller that restarts the machine asks for it (spec F19, D-F19-16,
    /// `AR-F04-F19-1`).
    Service,
}

/// Who restarts a machine a run waits on (spec F19, D-F19-16, `AR-F09-F19-2`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RestartBy {
    /// A person: `--reboot ask` or `later`.
    Person,
    /// Fire asks the system to restart: `--reboot now`, or a policy whose `reboot` is `self`.
    Fire,
    /// The controller the machine is attached to, in its own window: `--reboot delegate`.
    Controller,
}

impl RestartBy {
    /// The word as the journal writes it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Person => "person",
            Self::Fire => "fire",
            Self::Controller => "controller",
        }
    }
}

impl ResumeHook {
    /// The word as the journal writes it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Set => "set",
            Self::NotSet => "none",
            Self::Service => "service",
        }
    }
}

impl RunEventKind {
    /// The event's name, as it is written in the `type` field and on an event stream.
    pub const fn name(&self) -> &'static str {
        match self {
            Self::StateEntered { .. } => "state_entered",
            Self::QuestionAsked { .. } => "question_asked",
            Self::CandidateChosen { .. } => "candidate_chosen",
            Self::ChoiceRefused { .. } => "choice_refused",
            Self::SlotUndecided { .. } => "slot_undecided",
            Self::ReviewReady { .. } => "review_ready",
            Self::StepStarted { .. } => "step_started",
            Self::StepFinished { .. } => "step_finished",
            Self::ServiceState { .. } => "service_state",
            Self::UndoApplied { .. } => "undo_applied",
            Self::ElevationRequested { .. } => "elevation_requested",
            Self::Progress { .. } => "progress",
            Self::WaitingReboot { .. } => "waiting_reboot",
            Self::Approved { .. } => "approved",
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn the_name_is_the_type_the_document_carries() {
        let kinds = [
            RunEventKind::StateEntered {
                from: RunState::Plan,
                state: RunState::Validate,
            },
            RunEventKind::QuestionAsked {
                slot: "text".to_owned(),
                question: None,
            },
            RunEventKind::CandidateChosen {
                slot: "text".to_owned(),
                candidate: "engine.a/file.b".to_owned(),
                by: ChosenBy::Default,
            },
            RunEventKind::ChoiceRefused {
                slot: "text".to_owned(),
                candidate: "engine.a/file.b".to_owned(),
                code: "DISK_SPACE".to_owned(),
            },
            RunEventKind::SlotUndecided {
                slot: "text".to_owned(),
                cause: "no_candidates".to_owned(),
            },
            RunEventKind::ReviewReady {
                plan_revision: 1,
                complete: true,
            },
            RunEventKind::StepStarted {
                n: 1,
                recipe: KbRef::from("engine.a/install"),
                step: Some("get".to_owned()),
                kind: StepKind::Fetch,
            },
            RunEventKind::StepFinished {
                n: 1,
                result: StepResult::Failed,
                code: Some("OFFLINE".to_owned()),
            },
            RunEventKind::ServiceState {
                n: 7,
                service: ServiceId::generate(),
                state: ServiceState::Ready,
            },
            RunEventKind::UndoApplied {
                undo_ref: 3,
                kept: false,
            },
            RunEventKind::ElevationRequested {
                n: 2,
                prompt: ElevationPrompt::Terminal,
            },
            RunEventKind::Progress {
                n: 3,
                done: 1_024,
                total: 4_096,
            },
            RunEventKind::WaitingReboot {
                n: 4,
                hook: ResumeHook::NotSet,
                until: RebootUntil::Boot,
                restart_by: None,
            },
            RunEventKind::WaitingReboot {
                n: 5,
                hook: ResumeHook::Service,
                until: RebootUntil::Boot,
                restart_by: Some(RestartBy::Controller),
            },
            RunEventKind::Approved {
                max_class: SafetyClass::S4,
                consent: vec![ConsentFlag::Licence],
            },
        ];
        for kind in kinds {
            let event = RunEvent {
                run_id: RunId::generate(),
                seq: 7,
                at: Timestamp::now(),
                what: kind.clone(),
            };
            let document = serde_json::to_value(&event).unwrap();
            assert_eq!(document["type"], kind.name());
            assert_eq!(document["seq"], 7);
            assert_eq!(serde_json::from_value::<RunEvent>(document).unwrap(), event);
        }
    }
}
