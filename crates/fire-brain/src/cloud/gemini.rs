// SPDX-License-Identifier: Apache-2.0
//! The Gemini shape (spec F07, D-F07-13).
//!
//! One thing worth saying out loud: this provider accepts its key in a query string, and Fire
//! never does that. A key in a URL ends up in proxy logs, in browser history and in error
//! reports; it goes in the header the provider also accepts, and nowhere else.

use std::sync::Arc;

use serde_json::{Value, json};

use crate::brain::{Brain, BrainCall, BrainFuture, BrainInfo};
use crate::capability::Capability;
use crate::cloud::shared::{Answer, Credentials, Shape, run_call};
use crate::stream::StreamEvent;
use crate::transport::Transport;

/// The header this provider accepts a key in. Never the query string.
pub const KEY_HEADER: &str = "x-goog-api-key";

/// A brain behind the Gemini shape.
pub struct GeminiBrain {
    info: BrainInfo,
    base_url: String,
    transport: Arc<dyn Transport>,
    credentials: Box<dyn Credentials>,
}

impl GeminiBrain {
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

impl Shape for GeminiBrain {
    fn url(&self, call: &BrainCall) -> String {
        let method = if call.stream {
            "streamGenerateContent?alt=sse"
        } else {
            "generateContent"
        };
        format!("{}/models/{}:{method}", self.base_url, self.model())
    }

    fn body(&self, system: &str, user: &str, call: &BrainCall, capability: Capability) -> Value {
        let mut generation = json!({});
        if let Some(object) = generation.as_object_mut() {
            if capability.supports_strict {
                object.insert("responseMimeType".to_owned(), json!("application/json"));
                object.insert("responseSchema".to_owned(), call.schema.json().clone());
            }
            if capability.accepts_sampling_params {
                object.insert("temperature".to_owned(), json!(0));
            }
            if call.thinking_budget > 0 {
                object.insert(
                    "thinkingConfig".to_owned(),
                    json!({ "thinkingBudget": call.thinking_budget }),
                );
            }
        }
        let mut body = json!({
            "systemInstruction": { "parts": [{ "text": system }] },
            "contents": [{ "role": "user", "parts": [{ "text": user }] }],
        });
        if let Some(object) = body.as_object_mut()
            && generation.as_object().is_some_and(|it| !it.is_empty())
        {
            object.insert("generationConfig".to_owned(), generation);
        }
        body
    }

    fn read(&self, value: &Value) -> Answer {
        let parts = value
            .get("candidates")
            .and_then(Value::as_array)
            .and_then(|candidates| candidates.first())
            .and_then(|candidate| candidate.get("content"))
            .and_then(|content| content.get("parts"))
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or_default();

        let document = parts
            .iter()
            .find_map(|part| part.get("functionCall"))
            .and_then(|call| call.get("args"))
            .cloned();

        let text: String = parts
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect();

        let usage = value.get("usageMetadata");
        Answer {
            document,
            text: (!text.is_empty()).then_some(text),
            prompt_tokens: usage
                .and_then(|usage| usage.get("promptTokenCount"))
                .and_then(Value::as_u64),
            completion_tokens: usage
                .and_then(|usage| usage.get("candidatesTokenCount"))
                .and_then(Value::as_u64),
        }
    }

    fn event(&self, payload: &str) -> Option<StreamEvent> {
        let payload = payload.trim();
        let payload = payload.strip_prefix("data:").unwrap_or(payload).trim();
        if payload == "[DONE]" {
            return Some(StreamEvent::Done);
        }
        let value: Value = serde_json::from_str(payload).ok()?;
        let candidate = value.get("candidates")?.as_array()?.first()?;
        if candidate.get("finishReason").is_some() {
            // The last event carries both the final text and the reason it stopped.
            let text: String = candidate
                .get("content")
                .and_then(|content| content.get("parts"))
                .and_then(Value::as_array)
                .map(|parts| {
                    parts
                        .iter()
                        .filter_map(|part| part.get("text").and_then(Value::as_str))
                        .collect()
                })
                .unwrap_or_default();
            return Some(if text.is_empty() {
                StreamEvent::Done
            } else {
                StreamEvent::Text(text)
            });
        }
        let text: String = candidate
            .get("content")?
            .get("parts")?
            .as_array()?
            .iter()
            .filter_map(|part| part.get("text").and_then(Value::as_str))
            .collect();
        (!text.is_empty()).then_some(StreamEvent::Text(text))
    }
}

impl Brain for GeminiBrain {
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

    fn brain(capability: Capability, transport: Arc<RecordedTransport>) -> GeminiBrain {
        let key = Box::new(FixedKey::new(SecretValue::new("a-key"))) as Box<dyn KeySource>;
        GeminiBrain::new(
            BrainInfo::cloud(BrainKind::Byok, "provider.google", "a-model")
                .with_capability(capability),
            "https://example.invalid/v1beta",
            transport,
            Box::new(KeyCredentials::header(KEY_HEADER, key)),
        )
    }

    fn good_answer() -> Value {
        json!({
            "candidates": [{ "content": { "parts": [{ "text":
                "{\"action\":\"propose_slot\",\"slot\":\"text\",\"candidate\":\"cand.one\",\"why\":\"it fits\"}" }]}}],
            "usageMetadata": { "promptTokenCount": 700, "candidatesTokenCount": 25 }
        })
    }

    #[test]
    fn an_answer_becomes_a_validated_action() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &good_answer(),
        )));
        let output = block_on(brain(Capability::safe_default(), transport).decide(call())).unwrap();
        assert_eq!(output.action.name().as_str(), "propose_slot");
        assert_eq!(output.usage.prompt_tokens, 700);
        assert_eq!(output.usage.completion_tokens, 25);
    }

    #[test]
    fn the_key_is_in_a_header_and_never_in_the_address() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &good_answer(),
        )));
        let _ = block_on(brain(Capability::safe_default(), Arc::clone(&transport)).decide(call()));
        let request = transport.last_request().unwrap();
        assert_eq!(request.header(KEY_HEADER), Some("a-key"));
        assert!(!request.url.contains("a-key"));
        assert!(!request.url.contains("key="));
        assert_eq!(
            request.url,
            "https://example.invalid/v1beta/models/a-model:generateContent"
        );
    }

    #[test]
    fn the_schema_and_the_sampling_follow_the_record() {
        let strict = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &good_answer(),
        )));
        let capability = Capability {
            supports_strict: true,
            accepts_sampling_params: true,
            ..Capability::safe_default()
        };
        let _ = block_on(brain(capability, Arc::clone(&strict)).decide(call()));
        let body = strict.last_request().unwrap().json().unwrap();
        assert_eq!(
            body["generationConfig"]["responseMimeType"],
            json!("application/json")
        );
        assert!(body["generationConfig"]["responseSchema"]["properties"].is_object());
        assert_eq!(body["generationConfig"]["temperature"], json!(0));

        let plain = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &good_answer(),
        )));
        let capability = Capability {
            supports_strict: false,
            accepts_sampling_params: false,
            ..Capability::safe_default()
        };
        let _ = block_on(brain(capability, Arc::clone(&plain)).decide(call()));
        let body = plain.last_request().unwrap().json().unwrap();
        assert_eq!(body.get("generationConfig"), None);
    }

    #[test]
    fn a_function_call_is_read_as_the_document() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &json!({
                "candidates": [{ "content": { "parts": [{ "functionCall": {
                    "name": "fire_action",
                    "args": { "action": "note", "text": "from a function call" }
                }}]}}]
            }),
        )));
        let output = block_on(brain(Capability::safe_default(), transport).decide(call())).unwrap();
        assert_eq!(output.action.name().as_str(), "note");
    }

    #[test]
    fn a_stream_has_its_own_address_and_is_collected() {
        let events = vec![
            json!({ "candidates": [{ "content": { "parts": [{ "text": "{\"action\":\"note\"," }] } }] })
                .to_string(),
            json!({ "candidates": [{ "content": { "parts": [{ "text": "\"text\":\"streamed\"}" }] },
                                     "finishReason": "STOP" }] })
            .to_string(),
            "[DONE]".to_owned(),
        ];
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::new(
            200,
            Body::Events(events),
        )));
        let output = block_on(
            brain(Capability::safe_default(), Arc::clone(&transport)).decide(call().streaming()),
        )
        .unwrap();
        assert_eq!(output.action.name().as_str(), "note");
        assert!(
            transport
                .last_request()
                .unwrap()
                .url
                .contains("streamGenerateContent")
        );
    }
}
