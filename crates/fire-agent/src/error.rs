// SPDX-License-Identifier: Apache-2.0
//! Why the machine refused, with a stable code for each reason (spec F09, D-F09-24).
//!
//! The machine fails closed: a refusal writes nothing, except that a refused answer from a brain
//! moves that slot's attempt counter. Every variant has a code a script can branch on and a
//! sentence a person can read, and neither ever carries what a model wrote.

use fire_brain::KnowledgeError;
use fire_state::StateError;

use crate::stage::Stage;

/// Why the machine could not do what it was asked.
#[derive(Debug, thiserror::Error)]
pub enum AgentError {
    /// A move that is not in the table of stages.
    #[error("a run may not move from {from} to {to}")]
    IllegalTransition {
        /// The stage the run stands in.
        from: Stage,
        /// The stage that was asked for.
        to: Stage,
    },
    /// The run file names a state this build has no stage for.
    #[error(
        "the run stands in {state}, which this build cannot continue; it was written by a build \
         that can do more than plan"
    )]
    UnsupportedState {
        /// The state as the file writes it.
        state: String,
    },
    /// The journal holds a record this build cannot read.
    #[error("the run's journal holds a record this build does not know: {detail}")]
    UnsupportedJournal {
        /// What could not be read.
        detail: String,
    },
    /// A run was asked for with nothing to plan.
    #[error("a run needs at least one slot to plan, and none was named")]
    NoSlots,
    /// A slot was named that the ranking does not hold.
    #[error("`{slot}` is not a slot of this run")]
    UnknownSlot {
        /// The slot that was named.
        slot: String,
    },
    /// A candidate was picked that the catalog does not hold for that slot.
    #[error("`{candidate}` is not a candidate for the {slot} slot on this machine")]
    UnknownCandidate {
        /// The slot.
        slot: String,
        /// The candidate that was named.
        candidate: String,
    },
    /// An answer was given that the card does not offer.
    #[error("that is not one of the options the question offers")]
    NotAnOption,
    /// An answer was given and nothing was asked.
    #[error("the run is not waiting for an answer")]
    NothingAsked,
    /// An answer was given to a question the run is not waiting on (spec F09, D-F09-113).
    #[error("the run waits for an answer to another question, `{asked}`")]
    OtherQuestion {
        /// The question the run waits on, as its journal line names it.
        asked: String,
    },
    /// The run is not in the stage the request needs.
    #[error("the run stands in {found}, and this needs it to be in {needed}")]
    WrongStage {
        /// The stage the run stands in.
        found: Stage,
        /// The stage the request needs.
        needed: Stage,
    },
    /// The knowledge base could not be read.
    #[error("the knowledge base could not be read: {0}")]
    Knowledge(#[from] KnowledgeError),
    /// The candidates could not be ranked.
    #[error("the candidates could not be ranked: {reason}")]
    Ranking {
        /// What was missing, in one sentence.
        reason: String,
    },
    /// The run files could not be read or written.
    #[error(transparent)]
    State(#[from] StateError),
}

impl AgentError {
    /// The code a script and the command line branch on.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::IllegalTransition { .. } => "illegal_transition",
            Self::UnsupportedState { .. } => "unsupported_state",
            Self::UnsupportedJournal { .. } => "unsupported_journal",
            Self::NoSlots => "no_slots",
            Self::UnknownSlot { .. } => "unknown_slot",
            Self::UnknownCandidate { .. } => "unknown_candidate",
            Self::NotAnOption => "not_an_option",
            Self::NothingAsked => "nothing_asked",
            Self::OtherQuestion { .. } => "other_question",
            Self::WrongStage { .. } => "wrong_stage",
            Self::Knowledge(_) => "knowledge_unreadable",
            Self::Ranking { .. } => "ranking_failed",
            Self::State(_) => "state",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_refusal_has_its_own_code_and_a_sentence() {
        let errors = [
            AgentError::IllegalTransition {
                from: Stage::Welcome,
                to: Stage::Review,
            },
            AgentError::UnsupportedState {
                state: "EXECUTE".to_owned(),
            },
            AgentError::UnsupportedJournal {
                detail: "a code".to_owned(),
            },
            AgentError::NoSlots,
            AgentError::UnknownSlot {
                slot: "text".to_owned(),
            },
            AgentError::UnknownCandidate {
                slot: "text".to_owned(),
                candidate: "one".to_owned(),
            },
            AgentError::NotAnOption,
            AgentError::NothingAsked,
            AgentError::OtherQuestion {
                asked: "question.example".to_owned(),
            },
            AgentError::WrongStage {
                found: Stage::Plan,
                needed: Stage::Review,
            },
            AgentError::Knowledge(KnowledgeError::Missing {
                what: "a prompt".to_owned(),
            }),
            AgentError::Ranking {
                reason: "no catalog".to_owned(),
            },
            AgentError::State(StateError::WrongLock),
        ];
        let mut codes: Vec<&str> = errors.iter().map(AgentError::code).collect();
        for error in &errors {
            assert!(!error.to_string().is_empty(), "{}", error.code());
        }
        codes.sort_unstable();
        let count = codes.len();
        codes.dedup();
        assert_eq!(codes.len(), count, "two refusals share a code");
    }
}
