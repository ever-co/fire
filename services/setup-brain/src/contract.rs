// SPDX-License-Identifier: Apache-2.0
//! What the gateway and Fire agree on (spec F08, D-F08-12).
//!
//! One route, the common chat-completions shape, and one error body. Fire's `ever` brain is the
//! same adapter it uses for a provider, pointed at this address with an Ever token — so this
//! contract is deliberately not Fire-shaped: it knows nothing about actions, slots or the
//! knowledge base, and it never rewrites a request (D-F08-18).

use serde::{Deserialize, Serialize};
use serde_json::Value;

/// The one route.
pub const ROUTE: &str = "/v1/chat/completions";

/// The header that carries the per-device key.
pub const DEVICE_HEADER: &str = "x-fire-device";

/// The header that names the run a request belongs to, so runs can be counted.
pub const RUN_HEADER: &str = "x-fire-run";

/// The scope a token must carry.
pub const REQUIRED_SCOPE: &str = "fire:setup";

/// One message of a request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Message {
    /// `system`, `user` or `assistant`.
    pub role: String,
    /// The text.
    pub content: String,
}

/// What Fire sends. The subset of the common shape Fire actually uses, and no more.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChatRequest {
    /// Which model to use. The gateway may ignore it and use the one it serves.
    #[serde(default)]
    pub model: String,
    /// The messages.
    pub messages: Vec<Message>,
    /// Whether to answer as a stream of events.
    #[serde(default)]
    pub stream: bool,
    /// The most tokens the answer may take.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_tokens: Option<u32>,
    /// The schema Fire asks the model to be held to. Passed through, never interpreted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_format: Option<Value>,
    /// The tool definitions, where a provider takes them instead. Passed through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Value>,
    /// Sampling, where the model takes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f64>,
}

/// One answer of a response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Choice {
    /// Its position.
    #[serde(default)]
    pub index: u32,
    /// The message.
    pub message: Message,
    /// Why the model stopped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finish_reason: Option<String>,
}

/// What the model used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Tokens in the request.
    pub prompt_tokens: u64,
    /// Tokens in the answer.
    pub completion_tokens: u64,
    /// Both together.
    pub total_tokens: u64,
}

/// What the gateway sends back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChatResponse {
    /// An identifier for this answer.
    pub id: String,
    /// Always `chat.completion`.
    pub object: String,
    /// Which model answered. Fire shows this, so the gateway says which it used.
    pub model: String,
    /// The answers.
    pub choices: Vec<Choice>,
    /// What it used.
    pub usage: Usage,
    /// The budgets this account and device have, so a change needs no Fire release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<Value>,
}

/// Which budget ran out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Budget {
    /// Requests a minute, for the account.
    AccountRequestsPerMinute,
    /// Requests a minute, for this device.
    DeviceRequestsPerMinute,
    /// Tokens a day, for the account.
    AccountTokensPerDay,
    /// Whole setup runs a day, for the account.
    AccountRunsPerDay,
    /// Streams at once, for this device.
    DeviceConcurrentStreams,
}

impl Budget {
    /// The name as it is written on the wire.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::AccountRequestsPerMinute => "account_requests_per_minute",
            Self::DeviceRequestsPerMinute => "device_requests_per_minute",
            Self::AccountTokensPerDay => "account_tokens_per_day",
            Self::AccountRunsPerDay => "account_runs_per_day",
            Self::DeviceConcurrentStreams => "device_concurrent_streams",
        }
    }
}

/// The body of a refusal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorBody {
    /// The one field.
    pub error: ErrorDetail,
}

/// What went wrong.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorDetail {
    /// `rate_limited`, `unauthorized`, `forbidden`, `bad_request` or `upstream_failed`.
    #[serde(rename = "type")]
    pub kind: String,
    /// Which budget ran out, for a rate limit.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget: Option<String>,
    /// How long to wait, in whole seconds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_after_s: Option<u64>,
    /// When the budget comes back.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resets_at: Option<String>,
}

impl ErrorBody {
    /// A rate limit, with everything Fire reads from it (spec F08, D-F08-15).
    pub fn rate_limited(budget: Budget, retry_after_s: u64, resets_at: String) -> Self {
        Self {
            error: ErrorDetail {
                kind: "rate_limited".to_owned(),
                budget: Some(budget.as_str().to_owned()),
                retry_after_s: Some(retry_after_s),
                resets_at: Some(resets_at),
            },
        }
    }

    /// Anything else. Nothing from a request's body ever goes in here.
    pub fn of(kind: &str) -> Self {
        Self {
            error: ErrorDetail {
                kind: kind.to_owned(),
                budget: None,
                retry_after_s: None,
                resets_at: None,
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_request_round_trips() {
        let request = ChatRequest {
            model: "whatever-serves-it".to_owned(),
            messages: vec![
                Message {
                    role: "system".to_owned(),
                    content: "You choose one option.".to_owned(),
                },
                Message {
                    role: "user".to_owned(),
                    content: "the minimised context".to_owned(),
                },
            ],
            stream: false,
            max_tokens: Some(1024),
            response_format: Some(json!({ "type": "json_schema" })),
            tools: None,
            temperature: None,
        };
        let text = serde_json::to_string(&request).unwrap();
        assert_eq!(serde_json::from_str::<ChatRequest>(&text).unwrap(), request);
        assert!(!text.contains("\"tools\""), "an absent field is not sent");
    }

    #[test]
    fn a_refusal_carries_everything_fire_reads() {
        let body = ErrorBody::rate_limited(
            Budget::AccountRequestsPerMinute,
            42,
            "2026-11-13T10:00:00.000Z".to_owned(),
        );
        let value = serde_json::to_value(&body).unwrap();
        assert_eq!(value["error"]["type"], json!("rate_limited"));
        assert_eq!(
            value["error"]["budget"],
            json!("account_requests_per_minute")
        );
        assert_eq!(value["error"]["retry_after_s"], json!(42));
        assert!(value["error"]["resets_at"].is_string());
    }

    #[test]
    fn every_budget_has_its_own_name() {
        let names: Vec<&str> = [
            Budget::AccountRequestsPerMinute,
            Budget::DeviceRequestsPerMinute,
            Budget::AccountTokensPerDay,
            Budget::AccountRunsPerDay,
            Budget::DeviceConcurrentStreams,
        ]
        .into_iter()
        .map(Budget::as_str)
        .collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), names.len());
    }

    #[test]
    fn an_error_that_is_not_a_rate_limit_carries_no_budget() {
        let value = serde_json::to_value(ErrorBody::of("unauthorized")).unwrap();
        assert_eq!(value["error"]["type"], json!("unauthorized"));
        assert_eq!(value["error"].get("budget"), None);
    }
}
