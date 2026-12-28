// SPDX-License-Identifier: Apache-2.0
//! Question cards, and what an answer becomes (spec F09, D-F09-20 and D-F09-21).
//!
//! A question is a card with a closed list of options. Only the identifier of one option comes
//! back. The machine records it and shows it to the brain in the next call as data; it never
//! branches on a label or on text somebody wrote.

use serde::{Deserialize, Serialize};

use crate::error::AgentError;

/// One answer a prepared question offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct CardOption {
    /// The option's identifier, as the knowledge base declares it.
    pub id: String,
    /// What a person reads.
    pub label: String,
}

/// One candidate of a pick card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
pub struct PickOption {
    /// The candidate's identifier.
    pub id: String,
    /// Why the hard-constraint check refused it, when it did. Shown, so the person who picks
    /// knows what they are picking.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<String>,
}

/// A question put to the user.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Card {
    /// One of the knowledge base's prepared questions, with the options it declares.
    Prepared {
        /// The question's identifier.
        id: String,
        /// The question, as the knowledge base words it.
        text: String,
        /// The answers offered.
        options: Vec<CardOption>,
    },
    /// A question a brain wrote. Held to F07's limits and shown escaped.
    Free {
        /// The question.
        text: String,
        /// The answers the brain offered, as text.
        options: Vec<String>,
    },
    /// The machine could not settle a slot and hands the choice over.
    Pick {
        /// The slot.
        slot: String,
        /// Every candidate of the slot, best first.
        candidates: Vec<PickOption>,
    },
}

impl Card {
    /// The card's identifier in the journal: the prepared question's id, or the kind of card.
    pub fn name(&self) -> &str {
        match self {
            Self::Prepared { id, .. } => id,
            Self::Free { .. } => "free",
            Self::Pick { .. } => "pick",
        }
    }

    /// Whether `option` is one of the answers this card offers, compared byte for byte.
    pub fn offers(&self, option: &str) -> bool {
        match self {
            Self::Prepared { options, .. } => options.iter().any(|held| held.id == option),
            Self::Free { options, .. } => options.iter().any(|held| held == option),
            Self::Pick { candidates, .. } => candidates.iter().any(|held| held.id == option),
        }
    }

    /// The label a person read for `option`, for the record of what was answered.
    pub fn label_of(&self, option: &str) -> Option<&str> {
        match self {
            Self::Prepared { options, .. } => options
                .iter()
                .find(|held| held.id == option)
                .map(|held| held.label.as_str()),
            Self::Free { options, .. } => options
                .iter()
                .find(|held| *held == option)
                .map(String::as_str),
            Self::Pick { candidates, .. } => candidates
                .iter()
                .find(|held| held.id == option)
                .map(|held| held.id.as_str()),
        }
    }

    /// Checks an answer against the card. An answer the card does not offer is refused, and
    /// nothing is recorded for it.
    pub fn check(&self, option: &str) -> Result<(), AgentError> {
        if self.offers(option) {
            Ok(())
        } else {
            Err(AgentError::NotAnOption)
        }
    }
}

/// What came back from the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    /// The identifier of one option of the card. For a free card, the option's own text.
    Option(String),
    /// Nobody is there to answer.
    NoOne,
}

/// An answer as the next call's "last result" carries it: identifiers and the label that was
/// read, on labelled lines. It is data for the brain, and the machine never reads it back.
pub fn answer_as_data(card: &Card, option: &str) -> String {
    let label = card.label_of(option).unwrap_or(option);
    match card {
        Card::Prepared { id, .. } => {
            format!("question: {id}\nanswer: {option}\nanswer_label: {label}")
        }
        Card::Free { .. } => format!("question: free\nanswer: {label}"),
        Card::Pick { slot, .. } => format!("pick_for: {slot}\nanswer: {option}"),
    }
}

/// What the next call carries when a question went unanswered.
pub fn unanswered_as_data(card: &Card) -> String {
    format!("question: {}\nanswer: (nobody answered)", card.name())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prepared() -> Card {
        Card::Prepared {
            id: "question.example".to_owned(),
            text: "Which?".to_owned(),
            options: vec![
                CardOption {
                    id: "yes".to_owned(),
                    label: "Yes, please".to_owned(),
                },
                CardOption {
                    id: "no".to_owned(),
                    label: "No".to_owned(),
                },
            ],
        }
    }

    #[test]
    fn only_an_offered_option_is_an_answer() {
        let card = prepared();
        assert!(card.check("yes").is_ok());
        for refused in ["Yes", " yes", "maybe", "Yes, please", ""] {
            assert_eq!(
                card.check(refused).unwrap_err().code(),
                "not_an_option",
                "{refused}"
            );
        }
    }

    #[test]
    fn an_answer_is_carried_as_identifiers_and_the_label_that_was_read() {
        assert_eq!(
            answer_as_data(&prepared(), "yes"),
            "question: question.example\nanswer: yes\nanswer_label: Yes, please"
        );
        let free = Card::Free {
            text: "Laptop or desktop?".to_owned(),
            options: vec!["laptop".to_owned(), "desktop".to_owned()],
        };
        assert!(free.offers("laptop"));
        assert_eq!(
            answer_as_data(&free, "laptop"),
            "question: free\nanswer: laptop"
        );
        assert_eq!(
            unanswered_as_data(&free),
            "question: free\nanswer: (nobody answered)"
        );
    }

    #[test]
    fn a_pick_card_offers_the_candidates_and_says_which_were_refused() {
        let card = Card::Pick {
            slot: "text".to_owned(),
            candidates: vec![
                PickOption {
                    id: "cand.one".to_owned(),
                    refused: Some("does_not_fit".to_owned()),
                },
                PickOption {
                    id: "cand.two".to_owned(),
                    refused: None,
                },
            ],
        };
        assert_eq!(card.name(), "pick");
        assert!(card.offers("cand.two"));
        assert!(!card.offers("cand.three"));
        let round: Card = serde_json::from_value(serde_json::to_value(&card).unwrap()).unwrap();
        assert_eq!(round, card);
    }
}
