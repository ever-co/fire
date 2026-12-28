// SPDX-License-Identifier: Apache-2.0
//! The closed set of actions a brain may emit (spec F07, D-F07-5).
//!
//! The architecture's table, unchanged. `rollback` and `approve` belong to the user and to a
//! controller, so there is no variant and no parsing branch for them here.
//!
//! Every identifier argument is a [`ValidId`], and the only way to make one is to look a string up
//! in the [`Enumerations`](crate::schema::Enumerations) the caller sent with the call. Every free
//! text is a [`Text`], which has a length limit and no control characters. So an [`Action`] cannot
//! exist with a value Fire did not offer, and the safety property is a property of the types.

use std::fmt;

use fire_types::RunState;
use serde_json::{Map, Value, json};

/// An identifier a brain chose, which Fire had already offered for this call.
///
/// Built only by [`Enumerations`](crate::schema::Enumerations). It is not `From<String>`, not
/// `FromStr` and has no public constructor, on purpose.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ValidId(String);

impl ValidId {
    /// Wraps a string the enumerations already matched.
    pub(crate) fn new(id: &str) -> Self {
        Self(id.to_owned())
    }

    /// The identifier itself. Safe to compare, to log and to put in a record: it came from Fire.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ValidId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// Free text a brain wrote: within its length limit, with no control characters.
///
/// It is shown escaped and read by a person. Nothing branches on it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Text(String);

impl Text {
    /// Wraps text the validator already checked.
    pub(crate) fn new(text: &str) -> Self {
        Self(text.to_owned())
    }

    /// The text itself.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// The value for a parameter a recipe left open to the brain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParamValue {
    /// One of the values the parameter's enumeration holds.
    Choice(ValidId),
    /// An integer inside the parameter's bound.
    Int(i64),
}

/// What to do after a step failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Alternative {
    /// One of the alternatives the recipe declared.
    Declared(ValidId),
    /// Put it to the user.
    AskUser,
    /// Give up on this step.
    Abort,
}

/// The next point of a tuning grid, or the end of the search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConfigChoice {
    /// One of the grid points the knowledge base declared for this service.
    Point(ValidId),
    /// Stop tuning and keep the best point so far.
    Stop,
}

/// What a brain may ask the user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Question {
    /// One of the knowledge base's prepared questions.
    Known(ValidId),
    /// A question the brain wrote, shown escaped.
    Free(Text),
}

/// One answer offered with a question.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Opt {
    /// One of the option identifiers the prepared question declares.
    Known(ValidId),
    /// An option the brain wrote, shown escaped.
    Free(Text),
}

/// The name of an action, as it is written on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ActionName {
    /// Search the filtered article set.
    KbSearch,
    /// Choose a candidate for one slot.
    ProposeSlot,
    /// Fill a parameter a recipe left open.
    SetParam,
    /// Pick one of a failed step's declared alternatives.
    ChooseAlternative,
    /// Pick the next point of a tuning grid, or stop.
    PickConfig,
    /// Put a question to the user.
    AskUser,
    /// Abstain: no candidate is right.
    NoneFits,
    /// Write something down for later calls.
    Note,
}

/// Every action name, in the order the architecture's table gives them.
pub const ALL_ACTIONS: [ActionName; 8] = [
    ActionName::KbSearch,
    ActionName::ProposeSlot,
    ActionName::SetParam,
    ActionName::ChooseAlternative,
    ActionName::PickConfig,
    ActionName::AskUser,
    ActionName::NoneFits,
    ActionName::Note,
];

impl ActionName {
    /// The name as it is written on the wire.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::KbSearch => "kb_search",
            Self::ProposeSlot => "propose_slot",
            Self::SetParam => "set_param",
            Self::ChooseAlternative => "choose_alternative",
            Self::PickConfig => "pick_config",
            Self::AskUser => "ask_user",
            Self::NoneFits => "none_fits",
            Self::Note => "note",
        }
    }

    /// The action with this wire name, if Fire defines one.
    pub fn parse(name: &str) -> Option<Self> {
        ALL_ACTIONS.into_iter().find(|it| it.as_str() == name)
    }

    /// Whether this action is allowed in that state (the architecture's §7.2 "Allowed in").
    pub const fn allowed_in(self, state: RunState) -> bool {
        match self {
            Self::KbSearch | Self::AskUser | Self::Note => {
                matches!(state, RunState::Plan | RunState::Execute | RunState::Tune)
            }
            Self::ProposeSlot | Self::NoneFits => matches!(state, RunState::Plan),
            Self::SetParam | Self::ChooseAlternative => matches!(state, RunState::Execute),
            Self::PickConfig => matches!(state, RunState::Tune),
        }
    }

    /// The fields this action carries, besides `action` itself.
    pub const fn fields(self) -> &'static [&'static str] {
        match self {
            Self::KbSearch => &["query", "k"],
            Self::ProposeSlot => &["slot", "candidate", "why"],
            Self::SetParam => &["step", "param", "value"],
            Self::ChooseAlternative => &["step", "alt"],
            Self::PickConfig => &["service", "config"],
            Self::AskUser => &["question", "options"],
            Self::NoneFits => &["reason", "why"],
            Self::Note => &["text"],
        }
    }
}

impl fmt::Display for ActionName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The actions a brain may emit, and the only shape a validated answer takes.
///
/// There is no public constructor: an [`Action`] comes out of
/// [`Validator::validate`](crate::validate::Validator::validate) or it does not exist.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Action {
    /// Search the filtered article set. Read-only.
    KbSearch {
        /// What to look for.
        query: Text,
        /// How many snippets to bring back, 1 to 5.
        k: u8,
    },
    /// Record a choice for one modality slot. Nothing changes on the machine.
    ProposeSlot {
        /// The slot.
        slot: ValidId,
        /// The candidate chosen for it.
        candidate: ValidId,
        /// One short sentence a person would recognise as the real reason.
        why: Text,
    },
    /// Fill a parameter the recipe left open to the brain.
    SetParam {
        /// The step the parameter belongs to.
        step: ValidId,
        /// The parameter.
        param: ValidId,
        /// Its value.
        value: ParamValue,
    },
    /// Pick one of a failed step's declared alternatives.
    ChooseAlternative {
        /// The step that failed.
        step: ValidId,
        /// What to do instead.
        alt: Alternative,
    },
    /// Pick the next point of the tuning grid, or stop.
    PickConfig {
        /// The service being tuned.
        service: ValidId,
        /// The next point, or the end of the search.
        config: ConfigChoice,
    },
    /// Put a question to the user as a card in the setup view.
    AskUser {
        /// The question.
        question: Question,
        /// At most five answers to offer.
        options: Vec<Opt>,
    },
    /// Abstain, with a prepared reason. Fire falls back to the default or asks.
    NoneFits {
        /// Which of the knowledge base's reasons applies.
        reason: ValidId,
        /// One short sentence.
        why: Text,
    },
    /// A note for later calls of the same run.
    Note {
        /// What to remember.
        text: Text,
    },
}

impl Action {
    /// Which action this is.
    pub const fn name(&self) -> ActionName {
        match self {
            Self::KbSearch { .. } => ActionName::KbSearch,
            Self::ProposeSlot { .. } => ActionName::ProposeSlot,
            Self::SetParam { .. } => ActionName::SetParam,
            Self::ChooseAlternative { .. } => ActionName::ChooseAlternative,
            Self::PickConfig { .. } => ActionName::PickConfig,
            Self::AskUser { .. } => ActionName::AskUser,
            Self::NoneFits { .. } => ActionName::NoneFits,
            Self::Note { .. } => ActionName::Note,
        }
    }

    /// The short free text the action carries, when it carries one.
    pub fn why(&self) -> Option<&str> {
        match self {
            Self::ProposeSlot { why, .. } | Self::NoneFits { why, .. } => Some(why.as_str()),
            _ => None,
        }
    }

    /// The action as the journal records it: the same values, read back as JSON.
    pub fn to_json(&self) -> Value {
        let mut object = Map::new();
        object.insert("action".to_owned(), json!(self.name().as_str()));
        match self {
            Self::KbSearch { query, k } => {
                object.insert("query".to_owned(), json!(query.as_str()));
                object.insert("k".to_owned(), json!(k));
            }
            Self::ProposeSlot {
                slot,
                candidate,
                why,
            } => {
                object.insert("slot".to_owned(), json!(slot.as_str()));
                object.insert("candidate".to_owned(), json!(candidate.as_str()));
                object.insert("why".to_owned(), json!(why.as_str()));
            }
            Self::SetParam { step, param, value } => {
                object.insert("step".to_owned(), json!(step.as_str()));
                object.insert("param".to_owned(), json!(param.as_str()));
                object.insert(
                    "value".to_owned(),
                    match value {
                        ParamValue::Choice(id) => json!(id.as_str()),
                        ParamValue::Int(number) => json!(number),
                    },
                );
            }
            Self::ChooseAlternative { step, alt } => {
                object.insert("step".to_owned(), json!(step.as_str()));
                object.insert(
                    "alt".to_owned(),
                    match alt {
                        Alternative::Declared(id) => json!(id.as_str()),
                        Alternative::AskUser => json!(ASK_USER),
                        Alternative::Abort => json!(ABORT),
                    },
                );
            }
            Self::PickConfig { service, config } => {
                object.insert("service".to_owned(), json!(service.as_str()));
                object.insert(
                    "config".to_owned(),
                    match config {
                        ConfigChoice::Point(id) => json!(id.as_str()),
                        ConfigChoice::Stop => json!(STOP),
                    },
                );
            }
            Self::AskUser { question, options } => {
                object.insert(
                    "question".to_owned(),
                    match question {
                        Question::Known(id) => json!(id.as_str()),
                        Question::Free(text) => json!(text.as_str()),
                    },
                );
                let options: Vec<Value> = options
                    .iter()
                    .map(|option| match option {
                        Opt::Known(id) => json!(id.as_str()),
                        Opt::Free(text) => json!(text.as_str()),
                    })
                    .collect();
                object.insert("options".to_owned(), Value::Array(options));
            }
            Self::NoneFits { reason, why } => {
                object.insert("reason".to_owned(), json!(reason.as_str()));
                object.insert("why".to_owned(), json!(why.as_str()));
            }
            Self::Note { text } => {
                object.insert("text".to_owned(), json!(text.as_str()));
            }
        }
        Value::Object(object)
    }
}

/// The literal a brain writes instead of an alternative id to hand a failed step to the user.
pub const ASK_USER: &str = "ask_user";
/// The literal a brain writes instead of an alternative id to give up on a step.
pub const ABORT: &str = "abort";
/// The literal a brain writes instead of a grid point to end a tuning search.
pub const STOP: &str = "stop";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_round_trip_and_nothing_else_parses() {
        for name in ALL_ACTIONS {
            assert_eq!(ActionName::parse(name.as_str()), Some(name));
        }
        for refused in ["rollback", "approve", "install", "run", "", "KB_SEARCH"] {
            assert_eq!(ActionName::parse(refused), None, "{refused}");
        }
    }

    #[test]
    fn the_states_match_the_architectures_table() {
        assert!(ActionName::ProposeSlot.allowed_in(RunState::Plan));
        assert!(!ActionName::ProposeSlot.allowed_in(RunState::Execute));
        assert!(!ActionName::ProposeSlot.allowed_in(RunState::Tune));

        assert!(ActionName::SetParam.allowed_in(RunState::Execute));
        assert!(!ActionName::SetParam.allowed_in(RunState::Plan));

        assert!(ActionName::PickConfig.allowed_in(RunState::Tune));
        assert!(!ActionName::PickConfig.allowed_in(RunState::Execute));

        for state in [RunState::Plan, RunState::Execute, RunState::Tune] {
            assert!(ActionName::Note.allowed_in(state));
            assert!(ActionName::AskUser.allowed_in(state));
            assert!(ActionName::KbSearch.allowed_in(state));
        }
        // No action at all is allowed in a state the brain does not act in.
        for state in [
            RunState::Welcome,
            RunState::KbSync,
            RunState::Probe,
            RunState::Validate,
            RunState::Review,
            RunState::Verify,
            RunState::Publish,
            RunState::Done,
        ] {
            assert!(
                ALL_ACTIONS.into_iter().all(|name| !name.allowed_in(state)),
                "{state:?}"
            );
        }
    }

    #[test]
    fn an_action_reads_back_as_the_values_it_holds() {
        let action = Action::ProposeSlot {
            slot: ValidId::new("text"),
            candidate: ValidId::new("engine.one/model.two"),
            why: Text::new("it fits in memory with room for the cache"),
        };
        assert_eq!(
            action.to_json(),
            json!({
                "action": "propose_slot",
                "slot": "text",
                "candidate": "engine.one/model.two",
                "why": "it fits in memory with room for the cache",
            })
        );
        assert_eq!(action.name(), ActionName::ProposeSlot);
        assert_eq!(
            action.why(),
            Some("it fits in memory with room for the cache")
        );
    }

    #[test]
    fn the_literals_read_back_as_literals() {
        let abort = Action::ChooseAlternative {
            step: ValidId::new("step.3"),
            alt: Alternative::Abort,
        };
        assert_eq!(abort.to_json()["alt"], json!("abort"));
        let stop = Action::PickConfig {
            service: ValidId::new("svc.one"),
            config: ConfigChoice::Stop,
        };
        assert_eq!(stop.to_json()["config"], json!("stop"));
    }

    #[test]
    fn every_action_names_its_fields() {
        for name in ALL_ACTIONS {
            assert!(!name.fields().is_empty(), "{name}");
            assert!(!name.fields().contains(&"action"), "{name}");
        }
    }
}
