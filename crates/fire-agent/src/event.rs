// SPDX-License-Identifier: Apache-2.0
//! What the machine writes into a run's journal (spec F09, D-F09-22).
//!
//! The journal is the run's memory: there is no other file to resume from. So every decision the
//! machine takes is one [`Event`] with a stable code, and every brain call is one [`CallRecord`].
//! Reading a journal back ([`crate::progress::Progress`]) is a fold over exactly these.
//!
//! An event names identifiers, counts and codes. It never holds what a model wrote, with two
//! exceptions that F07's validator has already held to a length and cleared of control
//! characters: the `why` of an accepted choice and the text of a note.

use std::collections::BTreeMap;

use fire_brain::{BrainKind, Usage};
use fire_types::kb::ConsentFlag;
use fire_types::{ChosenBy, Intent, Object, PlanId, RunId, SafetyClass};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::question::Card;

/// How far down the fallback ladder a slot is (D-F09-12).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Rung {
    /// The brain is asked.
    Ask,
    /// The brain is asked once more, with the validator's message.
    AskAgain,
    /// The knowledge base's default is taken.
    Default,
    /// The choice is handed to the user.
    User,
}

/// One thing the machine did or decided, as the journal keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum Event {
    /// `KB_SYNC`: which release the run reads.
    ReleaseRecorded {
        /// The release number.
        kb_release: u64,
    },
    /// `BRAIN_SELECT`: which brain the run was started with.
    BrainRecorded {
        /// Which of the four kinds.
        kind: BrainKind,
        /// The knowledge base's identifier for it, when it has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        brain_id: Option<String>,
        /// The provider, when it has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        provider: Option<String>,
        /// The model, when it has one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        model: Option<String>,
    },
    /// `BRAIN_CHECK`: the check call validated.
    BrainChecked,
    /// The brain could not be used and the run goes on without a model (D-F09-14).
    BrainReplaced {
        /// The brain error's code.
        cause: String,
    },
    /// The brain could not be reached and the run waits for it (D-F09-14).
    BrainPaused {
        /// The brain error's code.
        cause: String,
        /// How long the far side asked to wait, in seconds, when it said.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        retry_after_s: Option<u64>,
    },
    /// `PROBE`: which machine the run plans for.
    ProfileRecorded {
        /// The profile's hash.
        profile_hash: String,
        /// The hardware class the release's rules derive for it, when they derive one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        hardware_class: Option<String>,
    },
    /// The machine or the release changed under the run; every choice is forgotten (D-F09-23).
    InputsChanged {
        /// The profile's hash now.
        profile_hash: String,
        /// The release number now.
        kb_release: u64,
    },
    /// `FILTER`: how many candidates were ranked for each slot.
    CandidatesRanked {
        /// Slot → the number of candidates that passed the hard filters.
        slots: BTreeMap<String, usize>,
    },
    /// `INTENT`: what the run is asked for.
    IntentRecorded {
        /// The intent.
        intent: Intent,
        /// The slots, in the order they are planned.
        slots: Vec<String>,
    },
    /// The slot's brain call is made once more, with the validator's message.
    AskedAgain {
        /// The slot.
        slot: String,
        /// The code of what was refused.
        cause: String,
        /// The field or argument the refusal is about.
        field: String,
    },
    /// The slot goes to the knowledge base's default.
    FellToDefault {
        /// The slot.
        slot: String,
        /// The code of what brought it there.
        cause: String,
    },
    /// The slot is handed to the user.
    HandedToUser {
        /// The slot.
        slot: String,
    },
    /// The slot has its choice.
    SlotDecided {
        /// The slot.
        slot: String,
        /// The candidate.
        candidate: String,
        /// Who chose it.
        by: ChosenBy,
        /// On which rung of the ladder.
        rung: Rung,
        /// The reason, in one sentence, as shown to the user.
        why: String,
    },
    /// The slot is left without a choice.
    SlotUndecided {
        /// The slot.
        slot: String,
        /// The code of why.
        cause: String,
        /// The knowledge base's reason, when a brain abstained with one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
    },
    /// The brain abstained for a slot.
    Abstained {
        /// The slot.
        slot: String,
        /// The knowledge base's reason it gave.
        reason: String,
    },
    /// Two samples of the deciding call did not agree (D-F09-13).
    SamplesDisagreed {
        /// The slot.
        slot: String,
        /// The candidate the first sample named.
        first: String,
        /// The candidate the second sample named, when it named one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        second: Option<String>,
    },
    /// A question was put to the user.
    QuestionAsked {
        /// The slot it was asked for.
        slot: String,
        /// The card.
        card: Card,
    },
    /// The user answered.
    QuestionAnswered {
        /// The slot.
        slot: String,
        /// The identifier of the option that was chosen.
        option: String,
    },
    /// Nobody answered, and the run did not wait.
    QuestionUnanswered {
        /// The slot.
        slot: String,
    },
    /// The brain searched the knowledge base.
    Searched {
        /// The slot.
        slot: String,
        /// What it looked for.
        query: String,
        /// How many snippets it asked for.
        k: u8,
        /// How many came back.
        found: usize,
    },
    /// The brain wrote a note.
    Noted {
        /// The slot.
        slot: String,
        /// The note.
        text: String,
    },
    /// A slot used up its questions, searches or notes without a decision.
    SlotLimitReached {
        /// The slot.
        slot: String,
        /// Which limit: `questions`, `searches` or `notes`.
        what: String,
    },
    /// The run's brain calls are spent.
    BrainBudgetSpent,
    /// A call could not be cut to fit its budget and was not made.
    ContextOverBudget {
        /// The slot.
        slot: String,
    },
    /// `VALIDATE`: the hard-constraint check refused a choice.
    ChoiceRefused {
        /// The slot.
        slot: String,
        /// The candidate that was refused.
        candidate: String,
        /// The violation's code.
        violation: String,
    },
    /// `VALIDATE`: the whole plan passed.
    PlanChecked,
    /// `REVIEW`: the plan was written.
    PlanWritten {
        /// The plan's id.
        plan_id: PlanId,
        /// How many earlier plans of this run are kept beside it.
        kept: u32,
    },
    /// `REVIEW`: the review of the plan was written into the run's folder (D-F09-37).
    ReviewWritten {
        /// Which plan of the run it reviews, counted from 1.
        plan_revision: u32,
        /// Whether every slot has a choice.
        complete: bool,
    },
    /// The user picked a candidate for a slot.
    Picked {
        /// The slot.
        slot: String,
        /// The candidate.
        candidate: String,
    },
    /// The user's pick did not pass the hard-constraint check and was not adopted.
    PickRefused {
        /// The slot.
        slot: String,
        /// The candidate.
        candidate: String,
        /// The violation's code.
        violation: String,
    },
    /// The run was opened again.
    Resumed,
    /// The plan was approved: written in `REVIEW` right after `Plan.approval`, so that a view
    /// following the run is told of it (spec F09, D-F09-111).
    Approved {
        /// The class granted: the approval's, S2 when it states none.
        max_class: SafetyClass,
        /// The consent flags given.
        #[serde(default)]
        consent: Vec<ConsentFlag>,
    },
    /// A newer plan made from the setup page took this run's place before anyone approved it:
    /// written by the server's `Host` just before the run moves to `CANCELLED` (spec F12,
    /// D-F12-92).
    Superseded {
        /// The newer run.
        by: RunId,
    },
}

impl Event {
    /// The event's stable code: the name the journal files it under.
    pub fn code(&self) -> &'static str {
        match self {
            Self::ReleaseRecorded { .. } => "release_recorded",
            Self::BrainRecorded { .. } => "brain_recorded",
            Self::BrainChecked => "brain_checked",
            Self::BrainReplaced { .. } => "brain_replaced",
            Self::BrainPaused { .. } => "brain_paused",
            Self::ProfileRecorded { .. } => "profile_recorded",
            Self::InputsChanged { .. } => "inputs_changed",
            Self::CandidatesRanked { .. } => "candidates_ranked",
            Self::IntentRecorded { .. } => "intent_recorded",
            Self::AskedAgain { .. } => "asked_again",
            Self::FellToDefault { .. } => "fell_to_default",
            Self::HandedToUser { .. } => "handed_to_user",
            Self::SlotDecided { .. } => "slot_decided",
            Self::SlotUndecided { .. } => "slot_undecided",
            Self::Abstained { .. } => "abstained",
            Self::SamplesDisagreed { .. } => "samples_disagreed",
            Self::QuestionAsked { .. } => "question_asked",
            Self::QuestionAnswered { .. } => "question_answered",
            Self::QuestionUnanswered { .. } => "question_unanswered",
            Self::Searched { .. } => "searched",
            Self::Noted { .. } => "noted",
            Self::SlotLimitReached { .. } => "slot_limit_reached",
            Self::BrainBudgetSpent => "brain_budget_spent",
            Self::ContextOverBudget { .. } => "context_over_budget",
            Self::ChoiceRefused { .. } => "choice_refused",
            Self::PlanChecked => "plan_checked",
            Self::PlanWritten { .. } => "plan_written",
            Self::ReviewWritten { .. } => "review_written",
            Self::Picked { .. } => "picked",
            Self::PickRefused { .. } => "pick_refused",
            Self::Resumed => "resumed",
            Self::Approved { .. } => "approved",
            Self::Superseded { .. } => "superseded",
        }
    }

    /// One sentence for a person reading the journal. Fire's own interface text: it says what
    /// the machine did and never repeats what a model wrote.
    pub fn sentence(&self) -> &'static str {
        match self {
            Self::ReleaseRecorded { .. } => "The run reads this release of the knowledge base.",
            Self::BrainRecorded { .. } => "The run was started with this brain.",
            Self::BrainChecked => "The brain answered the check call with a valid action.",
            Self::BrainReplaced { .. } => {
                "The brain could not be used, so the rest of the run takes the knowledge base's \
                 defaults."
            }
            Self::BrainPaused { .. } => "The brain could not be reached; the run waits for it.",
            Self::ProfileRecorded { .. } => "The run plans for this machine profile.",
            Self::InputsChanged { .. } => {
                "The machine or the knowledge base changed since the run was planned, so every \
                 choice was forgotten and the candidates are ranked again."
            }
            Self::CandidatesRanked { .. } => "The candidates were ranked for each slot.",
            Self::IntentRecorded { .. } => "The run plans these slots for this intent.",
            Self::AskedAgain { .. } => {
                "The answer was refused, so the brain is asked once more with the reason."
            }
            Self::FellToDefault { .. } => {
                "The slot takes the highest-ranked candidate that passes the checks."
            }
            Self::HandedToUser { .. } => {
                "No candidate passes the checks for this slot, so the choice is handed to the user."
            }
            Self::SlotDecided { .. } => "The slot has its choice.",
            Self::SlotUndecided { .. } => "The slot is left without a choice.",
            Self::Abstained { .. } => "The brain said that no candidate is right for this slot.",
            Self::SamplesDisagreed { .. } => {
                "Asked twice, the brain named two different candidates."
            }
            Self::QuestionAsked { .. } => "A question was put to the user.",
            Self::QuestionAnswered { .. } => "The user answered.",
            Self::QuestionUnanswered { .. } => "Nobody was there to answer, and the run went on.",
            Self::Searched { .. } => "The brain searched the knowledge base.",
            Self::Noted { .. } => "The brain wrote a note for later calls.",
            Self::SlotLimitReached { .. } => {
                "The brain used up what it may ask for one slot without deciding."
            }
            Self::BrainBudgetSpent => {
                "The run has made every brain call it may make; what is left takes the defaults."
            }
            Self::ContextOverBudget { .. } => {
                "The call could not be cut to fit its budget, so it was not made."
            }
            Self::ChoiceRefused { .. } => "The hard-constraint check refused the choice.",
            Self::PlanChecked => "Every choice passed the hard-constraint check.",
            Self::PlanWritten { .. } => "The plan was written for review. Nothing was changed.",
            Self::ReviewWritten { .. } => "The review of the plan was written beside it.",
            Self::Picked { .. } => "The user picked a candidate.",
            Self::PickRefused { .. } => {
                "The pick did not pass the hard-constraint check, so the plan stays as it was."
            }
            Self::Resumed => "The run was opened again from its files.",
            Self::Approved { .. } => "The plan was approved.",
            Self::Superseded { .. } => {
                "A newer plan took this one's place before it was approved. Nothing was changed."
            }
        }
    }

    /// The event as the journal's `outputs` object.
    pub fn to_outputs(&self) -> Object {
        match serde_json::to_value(self) {
            Ok(Value::Object(object)) => object,
            // An event is a struct-like enum of plain fields; it always serialises to an object.
            _ => Object::new(),
        }
    }

    /// Reads an event back from a journal record's `outputs`.
    pub fn from_outputs(outputs: &Object) -> Result<Self, serde_json::Error> {
        serde_json::from_value(Value::Object(outputs.clone()))
    }
}

/// What a brain call was for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Purpose {
    /// The one check call of `BRAIN_CHECK`.
    Check,
    /// A call that decides a slot.
    Plan,
}

/// How a brain call ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "outcome", rename_all = "snake_case")]
pub enum CallOutcome {
    /// A valid action, as F07 records it.
    Action {
        /// The action's own record.
        action: Value,
    },
    /// The answer was refused by Fire's validator. Nothing changed.
    Refused {
        /// Which check refused it.
        code: String,
        /// The field or argument it is about.
        field: String,
    },
    /// There was no answer.
    Error {
        /// The brain error's code.
        code: String,
    },
}

/// One brain call, as the journal's `brain` object keeps it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CallRecord {
    /// What the call was for.
    pub purpose: Purpose,
    /// The slot it decides, for a planning call.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slot: Option<String>,
    /// The rung of the ladder it was made on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rung: Option<Rung>,
    /// Which sample of the deciding call it is, from 1.
    pub sample: u32,
    /// Which kind of brain answered.
    pub kind: BrainKind,
    /// The model, when the brain has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The prompt template that was used.
    pub prompt: String,
    /// The digest of what was sent, which matches F07's record of it.
    pub digest: String,
    /// About how many tokens were sent, the action schema included.
    pub tokens: usize,
    /// Whether what was sent left the machine.
    pub leaves_machine: bool,
    /// How it ended.
    #[serde(flatten)]
    pub outcome: CallOutcome,
    /// What the call used, when there was an answer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Usage>,
}

impl CallRecord {
    /// The record as the journal's `brain` object.
    pub fn to_object(&self) -> Object {
        match serde_json::to_value(self) {
            Ok(Value::Object(object)) => object,
            _ => Object::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    // One of every event, so that a new one cannot be added without being round-tripped.
    #[allow(clippy::too_many_lines)]
    fn one_of_each() -> Vec<Event> {
        let slot = || "text".to_owned();
        vec![
            Event::ReleaseRecorded { kb_release: 7 },
            Event::BrainRecorded {
                kind: BrainKind::None,
                brain_id: None,
                provider: None,
                model: None,
            },
            Event::BrainChecked,
            Event::BrainReplaced {
                cause: "brain_unavailable".to_owned(),
            },
            Event::BrainPaused {
                cause: "brain_rate_limited".to_owned(),
                retry_after_s: Some(30),
            },
            Event::ProfileRecorded {
                profile_hash: "abc".to_owned(),
                hardware_class: None,
            },
            Event::InputsChanged {
                profile_hash: "def".to_owned(),
                kb_release: 8,
            },
            Event::CandidatesRanked {
                slots: BTreeMap::from([(slot(), 3)]),
            },
            Event::IntentRecorded {
                intent: Intent::Balanced,
                slots: vec![slot()],
            },
            Event::AskedAgain {
                slot: slot(),
                cause: "unknown_value".to_owned(),
                field: "candidate".to_owned(),
            },
            Event::FellToDefault {
                slot: slot(),
                cause: "brain_invalid_output".to_owned(),
            },
            Event::HandedToUser { slot: slot() },
            Event::SlotDecided {
                slot: slot(),
                candidate: "cand.one".to_owned(),
                by: ChosenBy::Default,
                rung: Rung::Default,
                why: "because".to_owned(),
            },
            Event::SlotUndecided {
                slot: slot(),
                cause: "no_candidate_passes".to_owned(),
                reason: None,
            },
            Event::Abstained {
                slot: slot(),
                reason: "reason.example".to_owned(),
            },
            Event::SamplesDisagreed {
                slot: slot(),
                first: "cand.one".to_owned(),
                second: Some("cand.two".to_owned()),
            },
            Event::QuestionAsked {
                slot: slot(),
                card: Card::Free {
                    text: "Which?".to_owned(),
                    options: vec!["a".to_owned()],
                },
            },
            Event::QuestionAnswered {
                slot: slot(),
                option: "a".to_owned(),
            },
            Event::QuestionUnanswered { slot: slot() },
            Event::Searched {
                slot: slot(),
                query: "memory".to_owned(),
                k: 2,
                found: 1,
            },
            Event::Noted {
                slot: slot(),
                text: "a note".to_owned(),
            },
            Event::SlotLimitReached {
                slot: slot(),
                what: "notes".to_owned(),
            },
            Event::BrainBudgetSpent,
            Event::ContextOverBudget { slot: slot() },
            Event::ChoiceRefused {
                slot: slot(),
                candidate: "cand.one".to_owned(),
                violation: "does_not_fit".to_owned(),
            },
            Event::PlanChecked,
            Event::PlanWritten {
                plan_id: PlanId::generate(),
                kept: 0,
            },
            Event::ReviewWritten {
                plan_revision: 1,
                complete: true,
            },
            Event::Picked {
                slot: slot(),
                candidate: "cand.two".to_owned(),
            },
            Event::PickRefused {
                slot: slot(),
                candidate: "cand.two".to_owned(),
                violation: "disk_space".to_owned(),
            },
            Event::Resumed,
            Event::Approved {
                max_class: SafetyClass::S3,
                consent: vec![ConsentFlag::Licence],
            },
            Event::Superseded {
                by: fire_types::RunId::generate(),
            },
        ]
    }

    #[test]
    fn every_event_round_trips_through_the_journals_outputs() {
        for event in one_of_each() {
            let outputs = event.to_outputs();
            assert_eq!(
                outputs.get("code").and_then(Value::as_str),
                Some(event.code()),
                "the code a reader greps for is the one in the file"
            );
            assert_eq!(Event::from_outputs(&outputs).unwrap(), event);
        }
    }

    #[test]
    fn every_code_is_distinct_and_has_a_sentence() {
        let events = one_of_each();
        let mut codes: Vec<&str> = events.iter().map(Event::code).collect();
        for event in &events {
            assert!(event.sentence().ends_with('.'), "{}", event.code());
        }
        codes.sort_unstable();
        let count = codes.len();
        codes.dedup();
        assert_eq!(codes.len(), count);
    }

    #[test]
    fn an_unknown_code_is_refused_rather_than_read_as_something_else() {
        let mut outputs = Object::new();
        outputs.insert("code".to_owned(), json!("installed_something"));
        assert!(Event::from_outputs(&outputs).is_err());
    }

    #[test]
    fn a_call_record_carries_its_outcome_flat() {
        let record = CallRecord {
            purpose: Purpose::Plan,
            slot: Some("text".to_owned()),
            rung: Some(Rung::Ask),
            sample: 1,
            kind: BrainKind::None,
            model: None,
            prompt: "prompt.plan".to_owned(),
            digest: "d1".to_owned(),
            tokens: 400,
            leaves_machine: false,
            outcome: CallOutcome::Refused {
                code: "unknown_value".to_owned(),
                field: "candidate".to_owned(),
            },
            usage: None,
        };
        let object = record.to_object();
        assert_eq!(object["outcome"], json!("refused"));
        assert_eq!(object["code"], json!("unknown_value"));
        assert_eq!(object["rung"], json!("ask"));
        let back: CallRecord = serde_json::from_value(Value::Object(object)).unwrap();
        assert_eq!(back, record);
    }
}
