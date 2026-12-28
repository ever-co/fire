// SPDX-License-Identifier: Apache-2.0
//! How a request leaves this crate — in principle (spec F07, D-F07-14).
//!
//! No HTTP client and no TLS stack is linked into Fire today. The release is cross-built for six
//! targets from Linux with no vendor kit, and every pure-Rust TLS provider available is either
//! C-backed or immature; which one to use is one decision for the whole workspace, not one per
//! crate (the same open question as the knowledge-base client's).
//!
//! So the adapters are written against this trait and tested against [`RecordedTransport`], which
//! replays captured responses and keeps the requests it was given. Their request shaping, response
//! reading, error mapping, limits, streaming and loop detection are real; only the socket is not.
//! Until it exists, [`NoTransport`] answers every call with a sentence that says so.

use std::collections::VecDeque;
use std::fmt;
use std::future::Future;
use std::pin::Pin;
use std::sync::Mutex;
use std::time::Duration;

use fire_state::SecretValue;

use crate::error::BrainError;

/// One request.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    /// The method, upper case.
    pub method: String,
    /// The whole address.
    pub url: String,
    /// The headers, in the order they were set.
    pub headers: Vec<(String, String)>,
    /// The body, when there is one.
    pub body: Option<Vec<u8>>,
    /// Whether the answer is expected as server-sent events.
    pub stream: bool,
    /// How long the whole exchange may take.
    pub deadline: Duration,
}

impl HttpRequest {
    /// A `POST` with a JSON body.
    pub fn post_json(url: impl Into<String>, body: &serde_json::Value) -> Self {
        Self {
            method: "POST".to_owned(),
            url: url.into(),
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: Some(body.to_string().into_bytes()),
            stream: false,
            deadline: Duration::from_secs(60),
        }
    }

    /// A `GET`.
    pub fn get(url: impl Into<String>) -> Self {
        Self {
            method: "GET".to_owned(),
            url: url.into(),
            headers: Vec::new(),
            body: None,
            stream: false,
            deadline: Duration::from_secs(30),
        }
    }

    /// The same request with one more header.
    #[must_use]
    pub fn with_header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_lowercase(), value.into()));
        self
    }

    /// The same request with a bearer token. The value is never written anywhere by this crate.
    #[must_use]
    pub fn with_bearer(self, token: &SecretValue) -> Self {
        self.with_header("authorization", format!("Bearer {}", token.expose()))
    }

    /// The same request, asking for server-sent events.
    #[must_use]
    pub fn streaming(mut self) -> Self {
        self.stream = true;
        self.headers
            .push(("accept".to_owned(), "text/event-stream".to_owned()));
        self
    }

    /// The same request with this deadline.
    #[must_use]
    pub const fn with_deadline(mut self, deadline: Duration) -> Self {
        self.deadline = deadline;
        self
    }

    /// The body read back as JSON, for a test that checks what an adapter built.
    pub fn json(&self) -> Option<serde_json::Value> {
        serde_json::from_slice(self.body.as_deref()?).ok()
    }

    /// The value of a header, if it is set.
    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_lowercase();
        self.headers
            .iter()
            .find(|(held, _)| held.eq_ignore_ascii_case(&name))
            .map(|(_, value)| value.as_str())
    }
}

/// What came back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Body {
    /// One complete body.
    Bytes(Vec<u8>),
    /// A sequence of server-sent event payloads, in order.
    ///
    /// A recorded transport has them all at once; a real one will deliver them as they arrive and
    /// the same collector consumes either (spec F07, D-F07-9).
    Events(Vec<String>),
}

impl Body {
    /// A complete body from text.
    pub fn text(text: impl Into<String>) -> Self {
        Self::Bytes(text.into().into_bytes())
    }

    /// A complete body from JSON.
    pub fn json(value: &serde_json::Value) -> Self {
        Self::text(value.to_string())
    }

    /// The body as text, for a complete body.
    pub fn as_text(&self) -> String {
        match self {
            Self::Bytes(bytes) => String::from_utf8_lossy(bytes).into_owned(),
            Self::Events(events) => events.join("\n"),
        }
    }
}

/// One answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    /// The status.
    pub status: u16,
    /// The headers, lower-cased.
    pub headers: Vec<(String, String)>,
    /// What came back.
    pub body: Body,
}

impl HttpResponse {
    /// A `200` with a JSON body.
    pub fn ok_json(value: &serde_json::Value) -> Self {
        Self {
            status: 200,
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            body: Body::json(value),
        }
    }

    /// A status with a body.
    pub fn new(status: u16, body: Body) -> Self {
        Self {
            status,
            headers: Vec::new(),
            body,
        }
    }

    /// The same answer with one more header.
    #[must_use]
    pub fn with_header(mut self, name: &str, value: impl Into<String>) -> Self {
        self.headers.push((name.to_lowercase(), value.into()));
        self
    }

    /// The value of a header, if it is set.
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(held, _)| held.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    }
}

/// Why a request did not get an answer. Never a provider's words, only what happened.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TransportError {
    /// Nothing answered.
    #[error("the address could not be reached: {0}")]
    Unreachable(String),
    /// The deadline passed.
    #[error("the request passed its deadline")]
    Timeout,
    /// The answer stopped in the middle.
    #[error("the answer stopped before it was complete")]
    Closed,
    /// This build has no transport at all.
    #[error("no network transport is built into this binary yet")]
    NotBuilt,
}

impl From<TransportError> for BrainError {
    fn from(error: TransportError) -> Self {
        match error {
            TransportError::Timeout => Self::Timeout {
                after: Duration::from_secs(0),
            },
            other => Self::unavailable(other.to_string()),
        }
    }
}

/// The future a [`Transport`] returns.
pub type TransportFuture<'a> =
    Pin<Box<dyn Future<Output = Result<HttpResponse, TransportError>> + Send + 'a>>;

/// Something that can send a request and bring back an answer.
pub trait Transport: Send + Sync {
    /// Sends one request.
    fn send(&self, request: HttpRequest) -> TransportFuture<'_>;
}

/// The transport this binary has: none (spec F07, D-F07-14).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoTransport;

impl Transport for NoTransport {
    fn send(&self, _request: HttpRequest) -> TransportFuture<'_> {
        Box::pin(std::future::ready(Err(TransportError::NotBuilt)))
    }
}

/// A transport that replays recorded answers and keeps the requests it was given.
///
/// Every test of every adapter uses this. No test opens a socket.
#[derive(Debug, Default)]
pub struct RecordedTransport {
    answers: Mutex<VecDeque<Result<HttpResponse, TransportError>>>,
    requests: Mutex<Vec<HttpRequest>>,
}

impl RecordedTransport {
    /// A transport with nothing recorded yet.
    pub fn new() -> Self {
        Self::default()
    }

    /// A transport that answers once with this.
    pub fn answering(response: HttpResponse) -> Self {
        let transport = Self::new();
        transport.push(Ok(response));
        transport
    }

    /// Adds one answer to the end of the queue.
    pub fn push(&self, answer: Result<HttpResponse, TransportError>) {
        if let Ok(mut answers) = self.answers.lock() {
            answers.push_back(answer);
        }
    }

    /// The requests it was given, in order.
    pub fn requests(&self) -> Vec<HttpRequest> {
        self.requests
            .lock()
            .map_or_else(|_| Vec::new(), |held| held.clone())
    }

    /// The last request it was given.
    pub fn last_request(&self) -> Option<HttpRequest> {
        self.requests().pop()
    }

    /// How many answers are still queued.
    pub fn remaining(&self) -> usize {
        self.answers.lock().map_or(0, |held| held.len())
    }
}

impl Transport for RecordedTransport {
    fn send(&self, request: HttpRequest) -> TransportFuture<'_> {
        if let Ok(mut requests) = self.requests.lock() {
            requests.push(request);
        }
        let answer = self
            .answers
            .lock()
            .ok()
            .and_then(|mut answers| answers.pop_front())
            .unwrap_or(Err(TransportError::Unreachable(
                "nothing was recorded for this request".to_owned(),
            )));
        Box::pin(std::future::ready(answer))
    }
}

/// Where the `ever` brain gets its bearer token and its device key (spec F08).
///
/// Declared here so `fire-brain` does not depend on `fire-auth`: sign-in is needed by one brain
/// and must not be on any other path.
pub trait TokenProvider: Send + Sync {
    /// A token to put in the `Authorization` header. Read for one request and not stored.
    fn bearer(&self) -> Result<SecretValue, BrainError>;

    /// The per-device key the gateway keys its limits on, when there is one.
    fn device_key(&self) -> Option<SecretValue> {
        None
    }
}

/// A token provider that is not signed in.
#[derive(Debug, Clone, Copy, Default)]
pub struct NotSignedIn;

impl TokenProvider for NotSignedIn {
    fn bearer(&self) -> Result<SecretValue, BrainError> {
        Err(BrainError::Auth {
            reason: "this machine is not signed in to Ever".to_owned(),
        })
    }
}

impl fmt::Display for Body {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.as_text())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::block_on;
    use serde_json::json;

    #[test]
    fn a_request_is_built_the_way_an_adapter_wants_it() {
        let request = HttpRequest::post_json("https://example.invalid/v1/x", &json!({ "a": 1 }))
            .with_header("x-fire-device", "device")
            .with_bearer(&SecretValue::new("a-token"))
            .streaming()
            .with_deadline(Duration::from_secs(5));
        assert_eq!(request.method, "POST");
        assert_eq!(request.header("Authorization"), Some("Bearer a-token"));
        assert_eq!(request.header("x-fire-device"), Some("device"));
        assert_eq!(request.header("accept"), Some("text/event-stream"));
        assert!(request.stream);
        assert_eq!(request.json(), Some(json!({ "a": 1 })));
        assert_eq!(request.deadline, Duration::from_secs(5));
    }

    #[test]
    fn a_recorded_transport_replays_and_remembers() {
        let transport = RecordedTransport::answering(HttpResponse::ok_json(&json!({ "ok": true })));
        let answer =
            block_on(transport.send(HttpRequest::get("https://example.invalid/"))).unwrap();
        assert_eq!(answer.status, 200);
        assert_eq!(answer.body.as_text(), json!({ "ok": true }).to_string());
        assert_eq!(transport.requests().len(), 1);
        assert_eq!(
            transport.last_request().unwrap().url,
            "https://example.invalid/"
        );
        assert_eq!(transport.remaining(), 0);
    }

    #[test]
    fn a_transport_with_nothing_recorded_says_so_rather_than_hanging() {
        let transport = RecordedTransport::new();
        let answer = block_on(transport.send(HttpRequest::get("https://example.invalid/")));
        assert!(matches!(answer, Err(TransportError::Unreachable(_))));
    }

    #[test]
    fn this_build_has_no_transport_and_says_which() {
        let answer = block_on(NoTransport.send(HttpRequest::get("https://example.invalid/")));
        assert_eq!(answer, Err(TransportError::NotBuilt));
        let as_brain_error = BrainError::from(TransportError::NotBuilt);
        assert_eq!(as_brain_error.code(), "brain_unavailable");
        assert!(as_brain_error.to_string().contains("no network transport"));
    }

    #[test]
    fn not_signed_in_is_an_auth_error_and_never_a_blank_token() {
        assert_eq!(
            NotSignedIn.bearer().unwrap_err().code(),
            "brain_auth",
            "an empty token would be sent and rejected far away"
        );
        assert!(NotSignedIn.device_key().is_none());
    }

    #[test]
    fn events_and_bodies_both_read_back_as_text() {
        assert_eq!(Body::text("hello").as_text(), "hello");
        assert_eq!(
            Body::Events(vec!["one".to_owned(), "two".to_owned()]).as_text(),
            "one\ntwo"
        );
    }
}
