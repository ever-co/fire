// SPDX-License-Identifier: Apache-2.0
//! The Anthropic messages shape (spec F07, D-F07-13).
//!
//! Two differences this adapter absorbs, both read from the capability record rather than assumed:
//! a model that refuses a forced tool call is asked with automatic tool choice and a strict
//! schema, and a model that refuses sampling parameters is sent none — not even at their default
//! values, because the refusal is of the field, not of the value.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::brain::{Brain, BrainCall, BrainFuture, BrainInfo};
use crate::capability::Capability;
use crate::cloud::compatible::TOOL_NAME;
use crate::cloud::shared::{Answer, Credentials, Shape, run_call};
use crate::stream::StreamEvent;
use crate::transport::Transport;

/// The API version this adapter was written against. A newer one is a one-line change here and a
/// knowledge-base release, not a new adapter.
pub const API_VERSION: &str = "2026-10-21";

/// How many tokens an answer may take. This shape requires the field; an action document is
/// small, and a model that needs more than this is looping (spec F07, D-F07-9).
pub const MAX_TOKENS: u32 = 1024;

/// A brain behind the messages shape.
pub struct AnthropicBrain {
    info: BrainInfo,
    base_url: String,
    transport: Arc<dyn Transport>,
    credentials: Box<dyn Credentials>,
}

impl AnthropicBrain {
    /// A brain at this address.
    pub fn new(
        info: BrainInfo,
        base_url: impl Into<String>,
        transport: Arc<dyn Transport>,
        credentials: Box<dyn Credentials>,
    ) -> Self {
        Self {
            info,
            base_url: base_url.into().trim_end_matches('/').to_owned(),
            transport,
            credentials,
        }
    }

    fn model(&self) -> &str {
        self.info.model.as_deref().unwrap_or_default()
    }
}

impl Shape for AnthropicBrain {
    fn url(&self, _call: &BrainCall) -> String {
        format!("{}/v1/messages", self.base_url)
    }

    fn headers(&self) -> Vec<(String, String)> {
        vec![("anthropic-version".to_owned(), API_VERSION.to_owned())]
    }

    fn body(&self, system: &str, user: &str, call: &BrainCall, capability: Capability) -> Value {
        let mut body = json!({
            "model": self.model(),
            "max_tokens": MAX_TOKENS,
            "system": system,
            "messages": [{ "role": "user", "content": user }],
            "tools": [{
                "name": TOOL_NAME,
                "description": "Answer with exactly one of the actions this schema allows.",
                "input_schema": call.schema.json(),
            }],
            "tool_choice": if capability.supports_forced_tool {
                json!({ "type": "tool", "name": TOOL_NAME })
            } else {
                json!({ "type": "auto" })
            },
        });
        if let Some(object) = body.as_object_mut() {
            if call.stream {
                object.insert("stream".to_owned(), json!(true));
            }
            if capability.accepts_sampling_params {
                object.insert("temperature".to_owned(), json!(0));
            }
            if call.thinking_budget > 0 {
                object.insert(
                    "thinking".to_owned(),
                    json!({ "type": "enabled", "budget_tokens": call.thinking_budget }),
                );
            }
        }
        body
    }

    fn read(&self, value: &Value) -> Answer {
        let blocks = value
            .get("content")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();

        let document = blocks
            .iter()
            .find(|block| block.get("type").and_then(Value::as_str) == Some("tool_use"))
            .and_then(|block| block.get("input"))
            .cloned();

        let text: String = blocks
            .iter()
            .filter(|block| block.get("type").and_then(Value::as_str) == Some("text"))
            .filter_map(|block| block.get("text").and_then(Value::as_str))
            .collect();

        let usage = value.get("usage");
        Answer {
            document,
            text: (!text.is_empty()).then_some(text),
            prompt_tokens: usage
                .and_then(|usage| usage.get("input_tokens"))
                .and_then(Value::as_u64),
            completion_tokens: usage
                .and_then(|usage| usage.get("output_tokens"))
                .and_then(Value::as_u64),
        }
    }

    fn event(&self, payload: &str) -> Option<StreamEvent> {
        let payload = payload.trim();
        let payload = payload.strip_prefix("data:").unwrap_or(payload).trim();
        let value: Value = serde_json::from_str(payload).ok()?;
        match value.get("type").and_then(Value::as_str)? {
            "content_block_delta" => {
                let delta = value.get("delta")?;
                let text = delta
                    .get("text")
                    .or_else(|| delta.get("partial_json"))
                    .and_then(Value::as_str)?;
                Some(StreamEvent::Text(text.to_owned()))
            }
            "message_stop" => Some(StreamEvent::Done),
            _ => None,
        }
    }
}

impl Brain for AnthropicBrain {
    fn info(&self) -> BrainInfo {
        self.info.clone()
    }

    fn decide(&self, call: BrainCall) -> BrainFuture<'_> {
        Box::pin(run_call(
            self,
            &self.info,
            self.transport.as_ref(),
            self.credentials.as_ref(),
            call,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_on;
    use crate::brain::BrainKind;
    use crate::cloud::shared::{FixedKey, KeyCredentials, KeySource};
    use crate::context::{BlockName, ContextBlocks, PromptRef};
    use crate::schema::{ActionSchema, Enumerations};
    use crate::transport::{Body, HttpResponse, RecordedTransport};
    use fire_state::SecretValue;
    use fire_types::RunState;

    fn call() -> BrainCall {
        let schema = ActionSchema::build(
            RunState::Plan,
            Enumerations::new().with_slot("text", ["cand.one"]),
        );
        BrainCall::new(RunState::Plan, PromptRef::new("prompt.plan"), schema).with_context(
            ContextBlocks::new()
                .with(BlockName::Prompt, "prompt.plan", "You choose one option.")
                .with(BlockName::Goal, "run", "slot text"),
        )
    }

    fn brain(capability: Capability, transport: Arc<RecordedTransport>) -> AnthropicBrain {
        let key = Box::new(FixedKey::new(SecretValue::new("a-key"))) as Box<dyn KeySource>;
        AnthropicBrain::new(
            BrainInfo::cloud(BrainKind::Byok, "provider.anthropic", "a-model")
                .with_capability(capability),
            "https://example.invalid",
            transport,
            Box::new(KeyCredentials::header("x-api-key", key)),
        )
    }

    fn tool_answer() -> Value {
        json!({
            "content": [{
                "type": "tool_use",
                "name": TOOL_NAME,
                "input": { "action": "propose_slot", "slot": "text",
                           "candidate": "cand.one", "why": "it fits" }
            }],
            "usage": { "input_tokens": 800, "output_tokens": 30 }
        })
    }

    #[test]
    fn a_tool_answer_becomes_a_validated_action() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &tool_answer(),
        )));
        let output = block_on(brain(Capability::safe_default(), transport).decide(call())).unwrap();
        assert_eq!(output.action.name().as_str(), "propose_slot");
        assert_eq!(output.usage.prompt_tokens, 800);
    }

    #[test]
    fn a_model_that_refuses_a_forced_tool_is_asked_automatically() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &tool_answer(),
        )));
        let capability = Capability {
            supports_strict: true,
            supports_forced_tool: false,
            accepts_sampling_params: false,
            ..Capability::safe_default()
        };
        let _ = block_on(brain(capability, Arc::clone(&transport)).decide(call()));
        let body = transport.last_request().unwrap().json().unwrap();
        assert_eq!(body["tool_choice"]["type"], json!("auto"));
        assert_eq!(body.get("temperature"), None, "not even at its default");
        assert_eq!(body["tools"][0]["name"], json!(TOOL_NAME));
        assert_eq!(body["max_tokens"], json!(MAX_TOKENS));
    }

    #[test]
    fn a_model_that_allows_a_forced_tool_gets_one() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &tool_answer(),
        )));
        let capability = Capability {
            supports_forced_tool: true,
            accepts_sampling_params: true,
            ..Capability::safe_default()
        };
        let _ = block_on(brain(capability, Arc::clone(&transport)).decide(call()));
        let body = transport.last_request().unwrap().json().unwrap();
        assert_eq!(body["tool_choice"]["type"], json!("tool"));
        assert_eq!(body["tool_choice"]["name"], json!(TOOL_NAME));
        assert_eq!(body["temperature"], json!(0));
    }

    #[test]
    fn the_key_goes_in_this_providers_own_header_and_the_version_with_it() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &tool_answer(),
        )));
        let _ = block_on(brain(Capability::safe_default(), Arc::clone(&transport)).decide(call()));
        let request = transport.last_request().unwrap();
        assert_eq!(request.header("x-api-key"), Some("a-key"));
        assert_eq!(request.header("anthropic-version"), Some(API_VERSION));
        assert_eq!(request.header("authorization"), None);
        assert_eq!(request.url, "https://example.invalid/v1/messages");
    }

    #[test]
    fn a_text_answer_is_read_when_no_tool_was_called() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &json!({
                "content": [{ "type": "text", "text":
                    "Here is my answer: {\"action\":\"note\",\"text\":\"written as prose\"}" }]
            }),
        )));
        let loose = Capability {
            supports_strict: false,
            ..Capability::safe_default()
        };
        let output = block_on(brain(loose, transport).decide(call())).unwrap();
        assert_eq!(output.action.name().as_str(), "note");
    }

    #[test]
    fn a_stream_is_collected() {
        let events = vec![
            json!({ "type": "content_block_delta",
                    "delta": { "type": "text_delta", "text": "{\"action\":\"note\"," } })
            .to_string(),
            json!({ "type": "content_block_delta",
                    "delta": { "type": "text_delta", "text": "\"text\":\"streamed\"}" } })
            .to_string(),
            json!({ "type": "message_stop" }).to_string(),
        ];
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::new(
            200,
            Body::Events(events),
        )));
        let output =
            block_on(brain(Capability::safe_default(), transport).decide(call().streaming()))
                .unwrap();
        assert_eq!(output.action.name().as_str(), "note");
    }

    #[test]
    fn the_thinking_budget_is_sent_only_when_the_catalogue_set_one() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &tool_answer(),
        )));
        let _ = block_on(brain(Capability::safe_default(), Arc::clone(&transport)).decide(call()));
        assert_eq!(
            transport
                .last_request()
                .unwrap()
                .json()
                .unwrap()
                .get("thinking"),
            None
        );

        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &tool_answer(),
        )));
        let _ = block_on(
            brain(Capability::safe_default(), Arc::clone(&transport))
                .decide(call().with_thinking_budget(512)),
        );
        let body = transport.last_request().unwrap().json().unwrap();
        assert_eq!(body["thinking"]["budget_tokens"], json!(512));
    }
}
