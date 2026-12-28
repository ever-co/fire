// SPDX-License-Identifier: Apache-2.0
//! The one trait, exactly as the architecture gives it (spec F07, D-F07-1).
//!
//! Four very different things answer the same narrow question in the same shape: a server started
//! a minute ago on this machine, a gateway Ever runs, a provider the user pays, and no model at
//! all. The caller cannot tell them apart except through [`BrainInfo`], and that is the point.

use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use fire_types::{RunState, Timestamp};
use serde::{Deserialize, Serialize};

use crate::action::Action;
use crate::capability::Capability;
use crate::context::{ContextBlocks, PromptRef};
use crate::error::BrainError;
use crate::record::SentRecord;
use crate::schema::ActionSchema;
use crate::usage::Usage;

/// How long a call may take when the caller does not say (spec F07, Q-F07-8).
pub const DEFAULT_DEADLINE: Duration = Duration::from_secs(60);

/// Which of the four kinds a brain is.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum BrainKind {
    /// A sidecar server on this machine. Nothing leaves it.
    Local,
    /// Ever's hosted gateway, free with a sign-in.
    Ever,
    /// The user's own key for a provider, or any compatible address.
    Byok,
    /// No model at all: every decision takes the knowledge base's default.
    None,
}

impl BrainKind {
    /// The kind as it is written in files and on the command line.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Local => "local",
            Self::Ever => "ever",
            Self::Byok => "byok",
            Self::None => "none",
        }
    }

    /// The kind with this name.
    pub fn parse(name: &str) -> Option<Self> {
        [Self::Local, Self::Ever, Self::Byok, Self::None]
            .into_iter()
            .find(|kind| kind.as_str() == name)
    }

    /// Whether the minimised context of a call leaves the machine for this kind.
    pub const fn leaves_machine(self) -> bool {
        matches!(self, Self::Ever | Self::Byok)
    }

    /// Whether this kind needs a network at all.
    pub const fn needs_network(self) -> bool {
        self.leaves_machine()
    }

    /// Whether this kind needs an Ever account.
    pub const fn needs_account(self) -> bool {
        matches!(self, Self::Ever)
    }
}

impl fmt::Display for BrainKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// How fast a brain answered, measured once in `BRAIN_CHECK`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Speed {
    /// Completion tokens a second.
    pub tokens_per_second: f64,
    /// When it was measured.
    pub measured_at: Timestamp,
}

/// What a brain is: enough for the brain card, the record and the journal.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BrainInfo {
    /// Which of the four kinds.
    pub kind: BrainKind,
    /// The knowledge base's identifier for this brain, when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brain_id: Option<String>,
    /// The provider, for the two kinds that have one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// The model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// What Fire may ask of it.
    pub capability: Capability,
    /// Whether the minimised context of a call leaves the machine.
    pub data_leaves_machine: bool,
    /// The language its free text is written in, from the catalogue entry (spec F07, D-F07-21).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub language: Option<String>,
    /// How fast it answered, once that has been measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed: Option<Speed>,
}

impl BrainInfo {
    /// A brain that answers from this machine.
    pub fn local(brain_id: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            kind: BrainKind::Local,
            brain_id: Some(brain_id.into()),
            provider: None,
            model: Some(model.into()),
            capability: Capability::local_sidecar(),
            data_leaves_machine: false,
            language: None,
            speed: None,
        }
    }

    /// A brain that answers from somewhere else.
    pub fn cloud(kind: BrainKind, provider: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            kind,
            brain_id: None,
            provider: Some(provider.into()),
            model: Some(model.into()),
            capability: Capability::safe_default(),
            data_leaves_machine: kind.leaves_machine(),
            language: None,
            speed: None,
        }
    }

    /// The brain with no model.
    pub fn none() -> Self {
        Self {
            kind: BrainKind::None,
            brain_id: None,
            provider: None,
            model: None,
            capability: Capability::none(),
            data_leaves_machine: false,
            language: None,
            speed: None,
        }
    }

    /// The same brain with its capability record filled in.
    #[must_use]
    pub const fn with_capability(mut self, capability: Capability) -> Self {
        self.capability = capability;
        self
    }

    /// The same brain with its measured speed.
    #[must_use]
    pub const fn with_speed(mut self, speed: Speed) -> Self {
        self.speed = Some(speed);
        self
    }
}

/// One question to a brain.
#[derive(Clone)]
pub struct BrainCall {
    /// Which state the run is in. It decides which actions are allowed.
    pub state: RunState,
    /// Which knowledge-base prompt template to use.
    pub prompt: PromptRef,
    /// The minimised context (spec F07, D-F07-7).
    pub context: ContextBlocks,
    /// The actions and identifiers this call offers.
    pub schema: ActionSchema,
    /// How many thinking tokens the brain's catalogue entry allows. Zero unless it sets one.
    pub thinking_budget: u32,
    /// How long the whole call may take, including the one transport retry.
    pub deadline: Duration,
    /// Whether to stream for display. The answer is taken from the completed document either way.
    pub stream: bool,
}

impl BrainCall {
    /// A call in one state with one schema, with the defaults for everything else.
    pub fn new(state: RunState, prompt: PromptRef, schema: ActionSchema) -> Self {
        Self {
            state,
            prompt,
            context: ContextBlocks::new(),
            schema,
            thinking_budget: 0,
            deadline: DEFAULT_DEADLINE,
            stream: false,
        }
    }

    /// The same call carrying this context.
    #[must_use]
    pub fn with_context(mut self, context: ContextBlocks) -> Self {
        self.context = context;
        self
    }

    /// The same call with this deadline.
    #[must_use]
    pub const fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }

    /// The same call with this thinking budget.
    #[must_use]
    pub const fn with_thinking_budget(mut self, budget: u32) -> Self {
        self.thinking_budget = budget;
        self
    }

    /// The same call, streaming for display.
    #[must_use]
    pub const fn streaming(mut self) -> Self {
        self.stream = true;
        self
    }

    /// The state as it is written in a record.
    pub fn state_name(&self) -> String {
        serde_json::to_value(self.state)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default()
    }
}

// Written by hand and deliberately incomplete: the context's text is not for a debug line.
#[allow(clippy::missing_fields_in_debug)]
impl fmt::Debug for BrainCall {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BrainCall")
            .field("state", &self.state)
            .field("prompt", &self.prompt.id)
            .field("blocks", &self.context.blocks().len())
            .field("tokens", &self.context.tokens())
            .field("allowed", &self.schema.allowed().len())
            .field("deadline", &self.deadline)
            .finish()
    }
}

/// One answer from a brain: already validated, with what it cost and what was sent.
#[derive(Debug, Clone, PartialEq)]
pub struct BrainOutput {
    /// The action, which exists only because the validator accepted it.
    pub action: Action,
    /// The short free text the action carried, when it carried one.
    pub why: Option<String>,
    /// What the call used.
    pub usage: Usage,
    /// What was sent.
    pub sent: SentRecord,
}

/// The future a [`Brain`] returns. A plain boxed future: this crate links no runtime.
pub type BrainFuture<'a> =
    Pin<Box<dyn Future<Output = Result<BrainOutput, BrainError>> + Send + 'a>>;

/// Something that can answer one narrow question with one action.
pub trait Brain: Send + Sync {
    /// What this brain is.
    fn info(&self) -> BrainInfo;

    /// Answers one call. The answer is validated before it is returned, always and for every kind.
    fn decide(&self, call: BrainCall) -> BrainFuture<'_>;
}

/// Boxes a result as a [`BrainFuture`].
pub(crate) fn ready(result: Result<BrainOutput, BrainError>) -> BrainFuture<'static> {
    Box::pin(std::future::ready(result))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_kinds_round_trip_and_say_what_they_need() {
        for kind in [
            BrainKind::Local,
            BrainKind::Ever,
            BrainKind::Byok,
            BrainKind::None,
        ] {
            assert_eq!(BrainKind::parse(kind.as_str()), Some(kind));
        }
        assert_eq!(BrainKind::parse("external"), None);

        assert!(!BrainKind::Local.leaves_machine());
        assert!(!BrainKind::None.leaves_machine());
        assert!(BrainKind::Ever.leaves_machine());
        assert!(BrainKind::Byok.leaves_machine());

        assert!(BrainKind::Ever.needs_account());
        assert!(!BrainKind::Byok.needs_account());
        assert!(!BrainKind::Local.needs_network());
        assert!(!BrainKind::None.needs_network());
    }

    #[test]
    fn the_two_local_kinds_report_that_nothing_leaves() {
        assert!(!BrainInfo::none().data_leaves_machine);
        assert!(!BrainInfo::local("brain.local", "a-model").data_leaves_machine);
        assert!(BrainInfo::cloud(BrainKind::Byok, "provider.one", "model-a").data_leaves_machine);
    }

    #[test]
    fn a_call_debugs_without_its_context() {
        use crate::schema::Enumerations;
        let call = BrainCall::new(
            RunState::Plan,
            PromptRef::new("prompt.plan"),
            ActionSchema::build(RunState::Plan, Enumerations::new()),
        )
        .with_context(ContextBlocks::new().with(
            crate::context::BlockName::Goal,
            "run",
            "a secret-looking goal",
        ));
        let shown = format!("{call:?}");
        assert!(!shown.contains("a secret-looking goal"));
        assert!(shown.contains("blocks: 1"));
        assert_eq!(call.state_name(), "PLAN");
    }

    #[test]
    fn a_call_has_a_deadline_even_when_the_caller_forgets() {
        use crate::schema::Enumerations;
        let call = BrainCall::new(
            RunState::Plan,
            PromptRef::new("prompt.plan"),
            ActionSchema::build(RunState::Plan, Enumerations::new()),
        );
        assert_eq!(call.deadline, DEFAULT_DEADLINE);
        assert_eq!(call.thinking_budget, 0);
        assert!(!call.stream);
    }
}
