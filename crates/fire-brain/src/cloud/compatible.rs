// SPDX-License-Identifier: Apache-2.0
//! The common chat-completions shape (spec F07, D-F07-13).
//!
//! It covers `OpenAI`, any compatible address the user names, the local sidecar's own server,
//! and Ever's hosted gateway — which is this adapter pointed at a different address with a
//! different token, on purpose: a gateway that needed its own client could drift away from what a
//! provider does, and then Fire would be testing two things (spec F08, D-F08-12).

use std::sync::Arc;

use serde_json::{Value, json};

use crate::brain::{Brain, BrainCall, BrainFuture, BrainInfo, BrainKind};
use crate::capability::Capability;
use crate::cloud::shared::{Answer, Credentials, Shape, run_call};
use crate::stream::StreamEvent;
use crate::transport::Transport;

/// The name the action schema is given when it is sent as a tool or a response format.
pub const TOOL_NAME: &str = "fire_action";

/// What Fire says about the schema to a provider that will not enforce one.
const SCHEMA_INSTRUCTION: &str = "Answer with one JSON object and nothing else. It must match this \
     schema exactly, and every identifier in it must be one this schema lists:";

/// A brain behind an OpenAI-compatible endpoint.
pub struct CompatibleBrain {
    info: BrainInfo,
    base_url: String,
    transport: Arc<dyn Transport>,
    credentials: Box<dyn Credentials>,
}

impl CompatibleBrain {
    /// A brain at this address, speaking the common shape.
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

    /// The hosted gateway: the same adapter, an Ever token, and the `ever` kind.
    pub fn ever(
        model: Option<String>,
        base_url: impl Into<String>,
        transport: Arc<dyn Transport>,
        credentials: Box<dyn Credentials>,
    ) -> Self {
        let mut info = BrainInfo::cloud(BrainKind::Ever, "ever", model.unwrap_or_default());
        info.brain_id = Some(crate::catalogue::EVER_BRAIN_ID.to_owned());
        Self::new(info, base_url, transport, credentials)
    }

    /// The address it talks to.
    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    fn model(&self) -> &str {
        self.info.model.as_deref().unwrap_or_default()
    }
}

impl Shape for CompatibleBrain {
    fn url(&self, _call: &BrainCall) -> String {
        format!("{}/chat/completions", self.base_url)
    }

    fn body(&self, system: &str, user: &str, call: &BrainCall, capability: Capability) -> Value {
        let mut system = system.to_owned();
        if !capability.supports_strict {
            // Nothing of the user's goes in here: Fire's own sentence and Fire's own schema.
            system.push_str("\n\n");
            system.push_str(SCHEMA_INSTRUCTION);
            system.push('\n');
            system.push_str(&call.schema.json().to_string());
        }
        let mut body = json!({
            "model": self.model(),
            "messages": [
                { "role": "system", "content": system },
                { "role": "user", "content": user },
            ],
            "stream": call.stream,
        });
        if let Some(object) = body.as_object_mut() {
            if capability.supports_strict {
                // One branch per action where the decoder holds alternatives, so that it yields
                // each action's own fields; the flat object elsewhere (D-F07-25).
                let schema = if capability.supports_alternatives {
                    call.schema.branched()
                } else {
                    call.schema.json()
                };
                object.insert(
                    "response_format".to_owned(),
                    json!({
                        "type": "json_schema",
                        "json_schema": {
                            "name": TOOL_NAME,
                            "strict": true,
                            "schema": schema,
                        },
                    }),
                );
            }
            if capability.accepts_sampling_params {
                // A decision, not a conversation: the lowest temperature the shape allows.
                object.insert("temperature".to_owned(), json!(0));
            }
        }
        body
    }

    fn read(&self, value: &Value) -> Answer {
        let message = value
            .get("choices")
            .and_then(Value::as_array)
            .and_then(|choices| choices.first())
            .and_then(|choice| choice.get("message"));

        // A tool call carries the document itself; its arguments arrive as a string.
        let document = message
            .and_then(|message| message.get("tool_calls"))
            .and_then(Value::as_array)
            .and_then(|calls| calls.first())
            .and_then(|call| call.get("function"))
            .and_then(|function| function.get("arguments"))
            .and_then(Value::as_str)
            .and_then(|arguments| serde_json::from_str::<Value>(arguments).ok());

        let text = message
            .and_then(|message| message.get("content"))
            .and_then(Value::as_str)
            .map(str::to_owned);

        let usage = value.get("usage");
        Answer {
            document,
            text,
            prompt_tokens: usage
                .and_then(|usage| usage.get("prompt_tokens"))
                .and_then(Value::as_u64),
            completion_tokens: usage
                .and_then(|usage| usage.get("completion_tokens"))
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
        let delta = value
            .get("choices")?
            .as_array()?
            .first()?
            .get("delta")?
            .get("content")?
            .as_str()?;
        Some(StreamEvent::Text(delta.to_owned()))
    }
}

impl Brain for CompatibleBrain {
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
    use crate::cloud::shared::NoCredentials;
    use crate::context::{BlockName, ContextBlocks, PromptRef};
    use crate::error::InvalidCode;
    use crate::schema::{ActionSchema, Enumerations};
    use crate::transport::{Body, HttpResponse, RecordedTransport};
    use fire_types::RunState;

    fn planning_call() -> BrainCall {
        let schema = ActionSchema::build(
            RunState::Plan,
            Enumerations::new().with_slot("text", ["cand.one", "cand.two"]),
        );
        BrainCall::new(RunState::Plan, PromptRef::new("prompt.plan"), schema).with_context(
            ContextBlocks::new()
                .with(BlockName::Prompt, "prompt.plan", "You choose one option.")
                .with(BlockName::Goal, "run", "slot text, intent balanced"),
        )
    }

    fn brain(capability: Capability, transport: Arc<RecordedTransport>) -> CompatibleBrain {
        let info = BrainInfo::cloud(BrainKind::Byok, "provider.one", "model-a")
            .with_capability(capability);
        CompatibleBrain::new(
            info,
            "https://example.invalid/v1/",
            transport,
            Box::new(NoCredentials),
        )
    }

    fn good_answer() -> Value {
        json!({
            "choices": [{ "message": { "content":
                "{\"action\":\"propose_slot\",\"slot\":\"text\",\"candidate\":\"cand.one\",\"why\":\"it fits\"}" } }],
            "usage": { "prompt_tokens": 900, "completion_tokens": 40 }
        })
    }

    #[test]
    fn a_good_answer_becomes_a_validated_action() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &good_answer(),
        )));
        let brain = brain(Capability::safe_default(), Arc::clone(&transport));
        let output = block_on(brain.decide(planning_call())).unwrap();
        assert_eq!(output.action.name().as_str(), "propose_slot");
        assert_eq!(output.why.as_deref(), Some("it fits"));
        assert_eq!(output.usage.prompt_tokens, 900);
        assert!(!output.usage.estimated);
        assert_eq!(output.usage.attempts, 1);
        assert!(output.sent.leaves_machine);
    }

    #[test]
    fn a_decoder_that_holds_alternatives_is_sent_one_branch_per_action() {
        // D-F07-25, A-F07-22: the local sidecar's capability asks for the branched schema; a
        // record that does not state it keeps the flat object.
        let local = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &good_answer(),
        )));
        let _ = block_on(
            brain(Capability::local_sidecar(), Arc::clone(&local)).decide(planning_call()),
        );
        let schema = &local.last_request().unwrap().json().unwrap()["response_format"]["json_schema"]
            ["schema"];
        let branches = schema["anyOf"].as_array().expect("one branch per action");
        assert!(schema.get("properties").is_none());
        assert!(
            branches
                .iter()
                .any(|branch| branch["required"] == json!(["action", "slot", "candidate", "why"]))
        );

        let flat = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &good_answer(),
        )));
        let _ =
            block_on(brain(Capability::safe_default(), Arc::clone(&flat)).decide(planning_call()));
        let schema = &flat.last_request().unwrap().json().unwrap()["response_format"]["json_schema"]
            ["schema"];
        assert!(schema.get("anyOf").is_none());
        assert_eq!(schema["required"], json!(["action"]));
    }

    #[test]
    fn the_request_follows_the_capability_record() {
        let strict = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &good_answer(),
        )));
        let capability = Capability {
            supports_strict: true,
            supports_forced_tool: true,
            accepts_sampling_params: true,
            ..Capability::safe_default()
        };
        let _ = block_on(brain(capability, Arc::clone(&strict)).decide(planning_call()));
        let body = strict.last_request().unwrap().json().unwrap();
        assert_eq!(body["response_format"]["type"], json!("json_schema"));
        assert_eq!(body["temperature"], json!(0));
        assert_eq!(body["model"], json!("model-a"));

        let plain = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &good_answer(),
        )));
        let capability = Capability {
            supports_strict: false,
            supports_forced_tool: false,
            accepts_sampling_params: false,
            ..Capability::safe_default()
        };
        let _ = block_on(brain(capability, Arc::clone(&plain)).decide(planning_call()));
        let body = plain.last_request().unwrap().json().unwrap();
        assert_eq!(body.get("response_format"), None, "no schema was promised");
        assert_eq!(body.get("temperature"), None, "no sampling parameters");
        let system = body["messages"][0]["content"].as_str().unwrap();
        assert!(
            system.contains("one JSON object"),
            "the schema is described"
        );
    }

    #[test]
    fn the_address_is_the_one_that_was_named() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &good_answer(),
        )));
        let brain = brain(Capability::safe_default(), Arc::clone(&transport));
        assert_eq!(brain.base_url(), "https://example.invalid/v1");
        let _ = block_on(brain.decide(planning_call()));
        assert_eq!(
            transport.last_request().unwrap().url,
            "https://example.invalid/v1/chat/completions"
        );
    }

    #[test]
    fn what_was_sent_is_what_the_record_says() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &good_answer(),
        )));
        let output = block_on(
            brain(Capability::safe_default(), Arc::clone(&transport)).decide(planning_call()),
        )
        .unwrap();
        let body = transport.last_request().unwrap().json().unwrap();
        let user = body["messages"][1]["content"].as_str().unwrap().to_owned();
        let call = planning_call();
        assert_eq!(user, call.context.render_except(BlockName::Prompt));
        assert_eq!(output.sent.blocks.len(), 2);
        assert_eq!(output.sent.rendered(), call.context.render());
    }

    #[test]
    fn a_provider_that_promises_strict_and_answers_rubbish_is_still_refused() {
        let strict = Capability {
            supports_strict: true,
            ..Capability::safe_default()
        };
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &json!({
                "choices": [{ "message": { "content": "{\"action\":\"install\",\"what\":\"everything\"}" } }]
            }),
        )));
        let error = block_on(brain(strict, transport).decide(planning_call())).unwrap_err();
        assert_eq!(error.code(), "brain_invalid_output");
        assert!(
            error
                .to_string()
                .contains(InvalidCode::UnknownAction.as_str())
        );
    }

    #[test]
    fn a_tool_call_is_read_as_the_document_itself() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &json!({
                "choices": [{ "message": { "tool_calls": [{ "function": {
                    "name": TOOL_NAME,
                    "arguments": "{\"action\":\"note\",\"text\":\"from a tool call\"}"
                }}]}}]
            }),
        )));
        let output =
            block_on(brain(Capability::safe_default(), transport).decide(planning_call())).unwrap();
        assert_eq!(output.action.name().as_str(), "note");
        assert!(output.usage.estimated, "the provider counted nothing");
    }

    #[test]
    fn a_stream_is_collected_and_then_validated() {
        let events = vec![
            "data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"action\\\":\\\"note\\\",\"}}]}"
                .to_owned(),
            "data: {\"choices\":[{\"delta\":{\"content\":\"\\\"text\\\":\\\"streamed\\\"}\"}}]}"
                .to_owned(),
            "data: [DONE]".to_owned(),
        ];
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::new(
            200,
            Body::Events(events),
        )));
        let output = block_on(
            brain(Capability::safe_default(), Arc::clone(&transport))
                .decide(planning_call().streaming()),
        )
        .unwrap();
        assert_eq!(output.action.name().as_str(), "note");
        assert!(transport.last_request().unwrap().stream);
    }

    #[test]
    fn a_stream_that_stops_early_is_refused() {
        let events =
            vec!["data: {\"choices\":[{\"delta\":{\"content\":\"{\\\"action\\\":\"}}]}".to_owned()];
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::new(
            200,
            Body::Events(events),
        )));
        let error = block_on(
            brain(Capability::safe_default(), transport).decide(planning_call().streaming()),
        )
        .unwrap_err();
        assert_eq!(error.code(), "brain_invalid_output");
        assert!(error.to_string().contains(InvalidCode::Truncated.as_str()));
    }

    #[test]
    fn an_unreachable_provider_is_tried_once_more_and_then_reported() {
        let transport = Arc::new(RecordedTransport::new());
        let error = block_on(
            brain(Capability::safe_default(), Arc::clone(&transport)).decide(planning_call()),
        )
        .unwrap_err();
        assert_eq!(error.code(), "brain_unavailable");
        assert_eq!(transport.requests().len(), 2, "once, then once more");
    }

    #[test]
    fn a_timeout_reports_the_calls_budget_and_never_grants_a_fresh_one() {
        let transport = Arc::new(RecordedTransport::new());
        transport.push(Err(crate::transport::TransportError::Timeout));
        transport.push(Err(crate::transport::TransportError::Timeout));
        let deadline = std::time::Duration::from_secs(17);
        let error = block_on(
            brain(Capability::safe_default(), Arc::clone(&transport))
                .decide(planning_call().with_deadline(deadline)),
        )
        .unwrap_err();
        assert_eq!(error.code(), "brain_timeout");
        assert!(error.to_string().contains("17000ms"));
        assert!(
            transport
                .requests()
                .iter()
                .all(|request| request.deadline <= deadline)
        );
    }

    #[test]
    fn a_rate_limit_is_not_retried() {
        let transport = Arc::new(RecordedTransport::new());
        transport.push(Ok(
            HttpResponse::new(429, Body::text("{}")).with_header("retry-after", "20")
        ));
        let error = block_on(
            brain(Capability::safe_default(), Arc::clone(&transport)).decide(planning_call()),
        )
        .unwrap_err();
        assert_eq!(error.code(), "brain_rate_limited");
        assert_eq!(transport.requests().len(), 1);
    }

    #[test]
    fn the_gateway_is_the_same_adapter_with_a_different_address() {
        let transport = Arc::new(RecordedTransport::answering(HttpResponse::ok_json(
            &good_answer(),
        )));
        let brain = CompatibleBrain::ever(
            Some("whatever-serves-it".to_owned()),
            "https://gateway.invalid/v1",
            transport.clone(),
            Box::new(NoCredentials),
        );
        assert_eq!(brain.info().kind, BrainKind::Ever);
        assert_eq!(brain.info().brain_id.as_deref(), Some("brain.ever-api"));
        let output = block_on(brain.decide(planning_call())).unwrap();
        assert_eq!(output.action.name().as_str(), "propose_slot");
        assert_eq!(
            transport.last_request().unwrap().url,
            "https://gateway.invalid/v1/chat/completions"
        );
    }
}
