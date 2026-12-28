// SPDX-License-Identifier: Apache-2.0
//! The scripted user (spec F09, D-F09-26).
//!
//! A scenario says which option its user picks on which card. A card the scenario has no answer
//! for goes unanswered, which is also how a scenario says "nobody is there".

use std::collections::BTreeMap;

use fire_agent::{Card, Reply, User};

/// A user who answers the cards a scenario scripted, and no others.
#[derive(Debug, Clone, Default)]
pub struct ScriptedUser {
    answers: BTreeMap<String, String>,
    asked: Vec<Card>,
}

impl ScriptedUser {
    /// A user with no answers: every card goes unanswered.
    pub fn new() -> Self {
        Self::default()
    }

    /// The same user, answering the card with this name — a prepared question's identifier,
    /// `free` or `pick` — with this option.
    #[must_use]
    pub fn answering(mut self, card: &str, option: &str) -> Self {
        self.answers.insert(card.to_owned(), option.to_owned());
        self
    }

    /// Every card that was put to this user, in order.
    pub fn asked(&self) -> &[Card] {
        &self.asked
    }
}

impl User for ScriptedUser {
    fn answer(&mut self, card: &Card) -> Reply {
        self.asked.push(card.clone());
        self.answers
            .get(card.name())
            .map_or(Reply::NoOne, |option| Reply::Option(option.clone()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_agent::CardOption;

    #[test]
    fn a_scripted_card_is_answered_and_any_other_is_not() {
        let card = |id: &str| Card::Prepared {
            id: id.to_owned(),
            text: "Which?".to_owned(),
            options: vec![CardOption {
                id: "yes".to_owned(),
                label: "Yes".to_owned(),
            }],
        };
        let mut user = ScriptedUser::new().answering("question.one", "yes");
        assert_eq!(
            user.answer(&card("question.one")),
            Reply::Option("yes".to_owned())
        );
        assert_eq!(user.answer(&card("question.two")), Reply::NoOne);
        assert_eq!(user.asked().len(), 2);
    }
}
