// SPDX-License-Identifier: Apache-2.0
//! The decision one request gets (spec F08, D-F08-13 and D-F08-17).
//!
//! Pure: authenticate, resolve the limits, admit or refuse, pass the request on untouched, write
//! one line down. The HTTP wiring around it is not built yet, and where it is deployed is not
//! decided here — neither changes what is here.

use serde_json::{Value, json};

use crate::contract::{Budget, ChatRequest, ChatResponse, ErrorBody, REQUIRED_SCOPE, RUN_HEADER};
use crate::limits::{Admission, Decision, Key, Limiter};
use crate::log::{Outcome, RequestRecord};

/// What the gateway was given: the token's claims, the headers it reads, and the request.
#[derive(Debug, Clone, PartialEq)]
pub struct Incoming {
    /// The account the bearer token resolved to, if it resolved.
    pub subject: Option<String>,
    /// The scope the token carries.
    pub scope: Option<String>,
    /// The per-device key from its header.
    pub device: Option<String>,
    /// The run from its header, when there is one.
    pub run: Option<String>,
    /// The request body.
    pub request: ChatRequest,
}

/// What goes back.
#[derive(Debug, Clone, PartialEq)]
pub struct Served {
    /// The status.
    pub status: u16,
    /// The headers, lower-cased.
    pub headers: Vec<(String, String)>,
    /// The body.
    pub body: Value,
    /// The one line that is written down.
    pub log: RequestRecord,
}

/// Why the upstream model did not answer. Its own words never leave this type.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("the model behind the gateway did not answer")]
pub struct UpstreamError;

/// The model the gateway puts in front of. A double in tests records every call it gets — which
/// is how "a refusal never reaches the model" is proven.
pub trait Upstream: Send + Sync {
    /// Asks the model.
    fn complete(&self, request: &ChatRequest) -> Result<ChatResponse, UpstreamError>;
}

/// The gateway itself.
pub struct Gateway {
    limiter: Limiter,
    salt: String,
}

impl Gateway {
    /// A gateway with this limiter and this log salt.
    pub fn new(limiter: Limiter, salt: impl Into<String>) -> Self {
        Self {
            limiter,
            salt: salt.into(),
        }
    }

    /// The limiter, so a caller can record what an answer used.
    pub const fn limiter(&self) -> &Limiter {
        &self.limiter
    }

    /// Serves one request.
    pub fn handle(&self, incoming: &Incoming, upstream: &dyn Upstream) -> Served {
        let at_ms = 0;
        let unknown = Key {
            subject: incoming.subject.clone().unwrap_or_default(),
            device: incoming.device.clone().unwrap_or_default(),
        };

        // Authentication first: an unauthenticated request never touches a budget or a model.
        let Some(subject) = incoming.subject.clone() else {
            return self.refused(&unknown, at_ms, 401, "unauthorized", &incoming.request);
        };
        let scope_is_right = incoming
            .scope
            .as_deref()
            .is_some_and(|scope| scope.split_whitespace().any(|one| one == REQUIRED_SCOPE));
        if !scope_is_right {
            return self.refused(&unknown, at_ms, 403, "forbidden", &incoming.request);
        }
        let Some(device) = incoming.device.clone() else {
            // Without a device key the limits cannot be keyed, so the request is not served.
            return self.refused(&unknown, at_ms, 400, "bad_request", &incoming.request);
        };

        let key = Key { subject, device };
        let admission = Admission {
            key: key.clone(),
            run: incoming.run.clone(),
            stream: incoming.request.stream,
        };

        if let Decision::Refuse {
            budget,
            retry_after_s,
            resets_at_ms,
        } = self.limiter.admit(&admission)
        {
            return self.rate_limited(
                &key,
                at_ms,
                &incoming.request,
                budget,
                retry_after_s,
                resets_at_ms,
            );
        }

        // Only now does anything reach the model, and it reaches it unchanged.
        let Ok(mut answer) = upstream.complete(&incoming.request) else {
            if incoming.request.stream {
                self.limiter.stream_closed(&key);
            }
            return self.refused(&key, at_ms, 502, "upstream_failed", &incoming.request);
        };
        self.limiter.record_usage(&key, answer.usage.total_tokens);
        if incoming.request.stream {
            self.limiter.stream_closed(&key);
        }
        answer.limits = Some(serde_json::to_value(self.limiter.budgets()).unwrap_or(Value::Null));
        let outcome = Outcome {
            status: 200,
            latency_ms: 0,
            prompt_tokens: answer.usage.prompt_tokens,
            completion_tokens: answer.usage.completion_tokens,
            refused: None,
        };
        let model = answer.model.clone();
        Served {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: serde_json::to_value(&answer).unwrap_or(Value::Null),
            log: RequestRecord::of(&self.salt, &key, at_ms, &model, &outcome),
        }
    }

    /// The 429 Fire relies on: a whole-second delay, the budget's name, and a body that says both
    /// again (spec F08, D-F08-15).
    fn rate_limited(
        &self,
        key: &Key,
        at_ms: i64,
        request: &ChatRequest,
        budget: Budget,
        retry_after_s: u64,
        resets_at_ms: i64,
    ) -> Served {
        let body = ErrorBody::rate_limited(budget, retry_after_s, iso(resets_at_ms));
        Served {
            status: 429,
            headers: vec![
                ("retry-after".to_owned(), retry_after_s.to_string()),
                (
                    "ratelimit-policy".to_owned(),
                    format!("\"{}\"", budget.as_str()),
                ),
                (
                    "ratelimit".to_owned(),
                    format!("\"{}\";r=0;t={retry_after_s}", budget.as_str()),
                ),
            ],
            body: serde_json::to_value(&body).unwrap_or(Value::Null),
            log: RequestRecord::of(
                &self.salt,
                key,
                at_ms,
                &request.model,
                &Outcome::refused(429, Some(budget)),
            ),
        }
    }

    fn refused(
        &self,
        key: &Key,
        at_ms: i64,
        status: u16,
        kind: &str,
        request: &ChatRequest,
    ) -> Served {
        Served {
            status,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: serde_json::to_value(ErrorBody::of(kind)).unwrap_or(Value::Null),
            log: RequestRecord::of(
                &self.salt,
                key,
                at_ms,
                &request.model,
                &Outcome::refused(status, None),
            ),
        }
    }
}

/// A moment in the one shape Fire writes times in.
fn iso(ms: i64) -> String {
    fire_types::Timestamp::from_unix_millis(ms)
        .map(|at| serde_json::to_value(at).unwrap_or(Value::Null))
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_else(|| json!(ms).to_string())
}

/// The header a caller reads the run from.
pub const RUN_HEADER_NAME: &str = RUN_HEADER;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{Choice, Message, Usage};
    use crate::limits::{Budgets, SystemClock};
    use std::sync::Mutex;

    struct Model {
        asked: Mutex<Vec<ChatRequest>>,
        fails: bool,
    }

    impl Model {
        fn new() -> Self {
            Self {
                asked: Mutex::new(Vec::new()),
                fails: false,
            }
        }

        fn failing() -> Self {
            Self {
                asked: Mutex::new(Vec::new()),
                fails: true,
            }
        }

        fn calls(&self) -> usize {
            self.asked.lock().map_or(0, |held| held.len())
        }
    }

    impl Upstream for Model {
        fn complete(&self, request: &ChatRequest) -> Result<ChatResponse, UpstreamError> {
            if let Ok(mut held) = self.asked.lock() {
                held.push(request.clone());
            }
            if self.fails {
                return Err(UpstreamError);
            }
            Ok(ChatResponse {
                id: "an-answer".to_owned(),
                object: "chat.completion".to_owned(),
                model: "whatever-serves-it".to_owned(),
                choices: vec![Choice {
                    index: 0,
                    message: Message {
                        role: "assistant".to_owned(),
                        content: "{\"action\":\"note\",\"text\":\"from the gateway\"}".to_owned(),
                    },
                    finish_reason: Some("stop".to_owned()),
                }],
                usage: Usage {
                    prompt_tokens: 900,
                    completion_tokens: 40,
                    total_tokens: 940,
                },
                limits: None,
            })
        }
    }

    fn gateway(budgets: Budgets) -> Gateway {
        Gateway::new(Limiter::new(budgets, Box::new(SystemClock)), "a-salt")
    }

    fn incoming() -> Incoming {
        Incoming {
            subject: Some("an-account".to_owned()),
            scope: Some(REQUIRED_SCOPE.to_owned()),
            device: Some("a-device".to_owned()),
            run: None,
            request: ChatRequest {
                model: "whatever-serves-it".to_owned(),
                messages: vec![Message {
                    role: "user".to_owned(),
                    content: "a distinctive sentence from the machine summary".to_owned(),
                }],
                stream: false,
                max_tokens: None,
                response_format: None,
                tools: None,
                temperature: None,
            },
        }
    }

    #[test]
    fn a_good_request_reaches_the_model_and_comes_back_with_the_budgets() {
        let model = Model::new();
        let served = gateway(Budgets::default()).handle(&incoming(), &model);
        assert_eq!(served.status, 200);
        assert_eq!(model.calls(), 1);
        assert_eq!(served.body["model"], json!("whatever-serves-it"));
        assert_eq!(served.body["limits"]["account_runs_per_day"], json!(3));
        assert_eq!(served.log.prompt_tokens, 900);
    }

    #[test]
    fn the_request_reaches_the_model_unchanged() {
        let model = Model::new();
        let incoming = incoming();
        let _ = gateway(Budgets::default()).handle(&incoming, &model);
        let asked = model.asked.lock().unwrap().first().cloned().unwrap();
        assert_eq!(asked, incoming.request, "the gateway rewrites nothing");
    }

    #[test]
    fn no_token_no_scope_and_no_device_each_stop_before_the_model() {
        for (change, status) in [
            (
                Incoming {
                    subject: None,
                    ..incoming()
                },
                401,
            ),
            (
                Incoming {
                    scope: Some("something:else".to_owned()),
                    ..incoming()
                },
                403,
            ),
            (
                Incoming {
                    device: None,
                    ..incoming()
                },
                400,
            ),
        ] {
            let model = Model::new();
            let served = gateway(Budgets::default()).handle(&change, &model);
            assert_eq!(served.status, status);
            assert_eq!(model.calls(), 0, "nothing was spent");
        }
    }

    #[test]
    fn a_refusal_is_decided_before_any_token_is_spent() {
        let budgets = Budgets {
            device_requests_per_minute: 1,
            ..Budgets::default()
        };
        let gateway = gateway(budgets);
        let model = Model::new();
        assert_eq!(gateway.handle(&incoming(), &model).status, 200);

        let refused = gateway.handle(&incoming(), &model);
        assert_eq!(refused.status, 429);
        assert_eq!(model.calls(), 1, "the second request never reached it");
        assert_eq!(
            refused.body["error"]["budget"],
            json!("device_requests_per_minute")
        );
        assert_eq!(
            refused.log.refused_budget.as_deref(),
            Some("device_requests_per_minute")
        );
    }

    #[test]
    fn a_rate_limit_carries_everything_fire_reads() {
        let budgets = Budgets {
            device_requests_per_minute: 0,
            ..Budgets::default()
        };
        let served = gateway(budgets).handle(&incoming(), &Model::new());
        assert_eq!(served.status, 429);

        let header = |name: &str| {
            served
                .headers
                .iter()
                .find(|(held, _)| held == name)
                .map(|(_, value)| value.clone())
        };
        let retry_after = header("retry-after").expect("always present");
        assert!(retry_after.parse::<u64>().unwrap() >= 1, "never zero");
        assert!(header("ratelimit-policy").is_some());
        assert!(header("ratelimit").is_some());
        assert_eq!(served.body["error"]["type"], json!("rate_limited"));
        assert!(served.body["error"]["resets_at"].is_string());
    }

    #[test]
    fn nothing_from_the_request_reaches_the_log() {
        let served = gateway(Budgets::default()).handle(&incoming(), &Model::new());
        let written = serde_json::to_string(&served.log).unwrap();
        assert!(!written.contains("a distinctive sentence"));
        assert!(!written.contains("an-account"));
        assert!(!written.contains("a-device"));
    }

    #[test]
    fn a_model_that_fails_is_a_status_and_not_its_own_words() {
        let served = gateway(Budgets::default()).handle(&incoming(), &Model::failing());
        assert_eq!(served.status, 502);
        assert_eq!(served.body["error"]["type"], json!("upstream_failed"));
        assert_eq!(
            UpstreamError.to_string(),
            "the model behind the gateway did not answer"
        );
    }
}
