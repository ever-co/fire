// SPDX-License-Identifier: Apache-2.0
//! The hosted setup-brain gateway (spec F08).
//!
//! The free brain is a gateway Ever runs in front of one model: an OpenAI-compatible endpoint,
//! reachable with an Ever sign-in, limited per account **and** per device, whose rate-limit answer
//! Fire treats as a pause rather than a failure.
//!
//! # What this crate is
//!
//! The contract and the decision, both pure and both tested: the request and response types Fire's
//! own adapter speaks, the limit model, the 429 Fire relies on, and the one line the service
//! writes down. It links no web framework, because the valuable part is which request is admitted,
//! which is refused, with what delay, and what is written about it — and because the dependency
//! rules of this workspace's lockfile apply to every crate in it.
//!
//! # What it is not
//!
//! A deployment. Where the gateway runs and which model serves it is not decided here; the HTTP
//! wiring and the upstream client are not built yet, and change nothing here. This crate is
//! never shipped in a Fire bundle.
//!
//! # What it holds about Fire
//!
//! Nothing. It does not read the knowledge base, does not know what an action or a slot is, does
//! not validate an answer and never rewrites a request. Fire validates every answer itself
//! (spec F07, D-F07-6), and a gateway that "helped" would be a second place a decision could be
//! made.

#![forbid(unsafe_code)]

pub mod contract;
pub mod gateway;
pub mod limits;
pub mod log;

pub use contract::{Budget, ChatRequest, ChatResponse, ErrorBody, Message, ROUTE};
pub use gateway::{Gateway, Incoming, Served, Upstream, UpstreamError};
pub use limits::{Admission, Budgets, Clock, Decision, Key, Limiter, SystemClock};
pub use log::RequestRecord;

#[cfg(test)]
mod tests {
    use super::*;
    use contract::{Choice, Usage};
    use fire_brain::brain::{BrainCall, BrainInfo, BrainKind};
    use fire_brain::capability::Capability;
    use fire_brain::cloud::CompatibleBrain;
    use fire_brain::cloud::shared::{NoCredentials, Shape};
    use fire_brain::context::{BlockName, ContextBlocks, PromptRef};
    use fire_brain::schema::{ActionSchema, Enumerations};
    use fire_brain::transport::NoTransport;
    use fire_types::RunState;
    use std::sync::Arc;

    /// The two sides agree on the shape (spec F08, A-F08-12): the service builds a response from
    /// its own types, and Fire's own adapter — the real one, not a copy — reads it back.
    #[test]
    fn the_client_reads_what_the_service_writes() {
        let answer = ChatResponse {
            id: "an-answer".to_owned(),
            object: "chat.completion".to_owned(),
            model: "whatever-serves-it".to_owned(),
            choices: vec![Choice {
                index: 0,
                message: Message {
                    role: "assistant".to_owned(),
                    content: "{\"action\":\"note\",\"text\":\"agreed\"}".to_owned(),
                },
                finish_reason: Some("stop".to_owned()),
            }],
            usage: Usage {
                prompt_tokens: 900,
                completion_tokens: 40,
                total_tokens: 940,
            },
            limits: None,
        };
        let value = serde_json::to_value(&answer).unwrap();

        let client = CompatibleBrain::new(
            BrainInfo::cloud(BrainKind::Ever, "ever", "whatever-serves-it"),
            "https://gateway.invalid/v1",
            Arc::new(NoTransport),
            Box::new(NoCredentials),
        );
        let read = client.read(&value);
        assert_eq!(
            read.text.as_deref(),
            Some("{\"action\":\"note\",\"text\":\"agreed\"}")
        );
        assert_eq!(read.prompt_tokens, Some(900));
        assert_eq!(read.completion_tokens, Some(40));
    }

    /// And the other way: what Fire's adapter builds is a request this service can read.
    #[test]
    fn the_service_reads_what_the_client_writes() {
        let client = CompatibleBrain::new(
            BrainInfo::cloud(BrainKind::Ever, "ever", "whatever-serves-it"),
            "https://gateway.invalid/v1",
            Arc::new(NoTransport),
            Box::new(NoCredentials),
        );
        let call = BrainCall::new(
            RunState::Plan,
            PromptRef::new("prompt.plan"),
            ActionSchema::build(
                RunState::Plan,
                Enumerations::new().with_slot("text", ["cand.one"]),
            ),
        )
        .with_context(
            ContextBlocks::new()
                .with(BlockName::Prompt, "prompt.plan", "You choose one option.")
                .with(BlockName::Goal, "run", "slot text"),
        );
        let body = client.body(
            "You choose one option.",
            "slot text",
            &call,
            Capability::safe_default(),
        );

        let request: ChatRequest = serde_json::from_value(body).expect("the service reads it");
        assert_eq!(request.messages.len(), 2);
        assert_eq!(request.messages[0].role, "system");
        assert_eq!(request.model, "whatever-serves-it");
        assert!(!request.stream);
    }

    #[test]
    fn the_route_is_the_one_the_client_calls() {
        // The client is given the gateway's origin and the version segment, as the selection
        // carries it; what it then calls must be exactly this service's one route.
        let origin = "https://gateway.invalid";
        let client = CompatibleBrain::new(
            BrainInfo::cloud(BrainKind::Ever, "ever", "a-model"),
            format!("{origin}/v1"),
            Arc::new(NoTransport),
            Box::new(NoCredentials),
        );
        let call = BrainCall::new(
            RunState::Plan,
            PromptRef::new("prompt.plan"),
            ActionSchema::build(RunState::Plan, Enumerations::new()),
        );
        assert_eq!(client.url(&call), format!("{origin}{ROUTE}"));
    }
}
