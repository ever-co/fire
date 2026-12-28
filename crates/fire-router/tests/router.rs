// SPDX-License-Identifier: Apache-2.0
//! The router, against the stand-in engine and a client of the test's own (spec F11, A-F11-3,
//! A-F11-6 to A-F11-13, A-F11-17 to A-F11-19 as far as the library alone can show them).
//!
//! The stand-in engine is started by the test, listens on `127.0.0.1` at a port the system
//! chose, and is ended through the handle the test holds. The key, the socket and the checks
//! in front of the router are the server's, and are tested where the router is mounted.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::io;
use std::net::{Ipv4Addr, TcpListener};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

use fire_router::{
    Backend, BackendState, Backends, ClientStream, DataRequest, Limits, Router, Target,
};
use fire_standin_engine::{KEY_ENV, Listening, SERVED_ANSWER, SERVED_PREFIX, binary};
use fire_state::SecretValue;
use fire_types::endpoint::{ActiveConfig, ActiveSlot, AnswerSource, RouteMethod};
use fire_types::ids::KbRef;
use fire_types::service::Route;
use fire_types::{MachineId, RunId, SCHEMA_VERSION, ServiceId, Timestamp};
use serde_json::{Value, json};

const SECRET: &str = "the-engines-own-secret-of-this-test";
const MODEL: &str = "model.one";

// ── the stand-in engine, started by the test ─────────────────────────────────

/// A stand-in engine of this test, on a port it bound itself, ended when it is dropped.
struct Engine {
    _process: Listening,
    port: u16,
}

/// Starts the stand-in engine. Its readiness is an event the test waits for: the line in
/// which it names the port it holds (`Listening`), never a port the test chose and gave up.
fn engine(more: &[&str]) -> Engine {
    let mut command = Command::new(binary());
    command
        .args(["--lifetime-s", "120"])
        .args(more)
        .env(KEY_ENV, SECRET)
        .stderr(Stdio::null());
    let process = Listening::start(command);
    let port = process.port();
    Engine {
        _process: process,
        port,
    }
}

// ── a client of the test's own ───────────────────────────────────────────────

#[derive(Default)]
struct Client {
    status: Option<u16>,
    headers: BTreeMap<String, String>,
    length: Option<u64>,
    body: Vec<u8>,
    /// When each piece of the body was written.
    pieces: Vec<Instant>,
    gone: Arc<AtomicBool>,
    /// Told when the first piece of the body has been written: the event a test waits for
    /// before it does something in the middle of an answer.
    first: Option<mpsc::Sender<()>>,
}

impl ClientStream for Client {
    fn begin(
        &mut self,
        status: u16,
        headers: &[(&str, &str)],
        content_length: Option<u64>,
    ) -> io::Result<()> {
        assert!(self.status.is_none(), "an answer has one status");
        self.status = Some(status);
        self.length = content_length;
        for (name, value) in headers {
            self.headers.insert((*name).to_owned(), (*value).to_owned());
        }
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        if self.gone.load(Ordering::Relaxed) {
            return Err(io::Error::from(io::ErrorKind::BrokenPipe));
        }
        self.pieces.push(Instant::now());
        self.body.extend_from_slice(bytes);
        if let Some(first) = self.first.take() {
            let _ = first.send(());
        }
        Ok(())
    }

    fn is_gone(&mut self) -> bool {
        self.gone.load(Ordering::Relaxed)
    }
}

impl Client {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn document(&self) -> Value {
        serde_json::from_slice(&self.body).expect("the answer is JSON")
    }

    /// Asserts that this is one of Fire's own answers for `reason`.
    fn is_refusal(&self, reason: &str, status: u16) {
        assert_eq!(self.status, Some(status), "{}", self.text());
        assert_eq!(self.headers["fire-source"], "router");
        assert_eq!(self.headers["content-type"], "application/json");
        assert_eq!(self.length, Some(self.body.len() as u64));
        assert_eq!(
            self.document()["error"]["reason"],
            reason,
            "{}",
            self.text()
        );
    }
}

// ── the instances, as the test says they are ─────────────────────────────────

#[derive(Default)]
struct Fixed(Mutex<BTreeMap<ServiceId, Backend>>);

impl Backends for Fixed {
    fn lookup(&self, service: ServiceId) -> Option<Backend> {
        self.0.lock().unwrap().get(&service).cloned()
    }
}

fn backend(state: BackendState, port: Option<u16>) -> Backend {
    Backend {
        state,
        target: port.map(|port| Target {
            port,
            secret: Some(SecretValue::new(SECRET)),
        }),
        api: serde_json::from_value(
            json!({ "adapter": "passthrough", "routes": ["chat", "completions"], "auth": "bearer" }),
        )
        .unwrap(),
        adapter: Some(
            serde_json::from_value(json!({
                "kind": "passthrough", "routes": ["chat", "completions"],
                "path_prefix": SERVED_PREFIX
            }))
            .unwrap(),
        ),
    }
}

fn active(service: ServiceId, sequences: u32) -> ActiveConfig {
    ActiveConfig {
        schema_version: SCHEMA_VERSION,
        machine_id: MachineId::generate(),
        run_id: RunId::generate(),
        kb_release: 7,
        at: Timestamp::now(),
        slots: vec![ActiveSlot {
            slot: "text".to_owned(),
            engine: KbRef::from("engine.standin"),
            model: KbRef::from(MODEL),
            artifact: KbRef::from("artifact.standin-model"),
            service_id: service,
            context: Some(4096),
            sequences,
            resident: true,
            knobs: fire_types::tuning::Configuration::new(),
        }],
        devices: Vec::new(),
        residency: None,
    }
}

fn limits() -> Limits {
    Limits {
        client_poll: Duration::from_millis(40),
        ..Limits::default()
    }
}

/// A router over one configured model whose instance is `backend`.
fn router_over(backend: Backend, sequences: u32, limits: Limits) -> Router {
    let service = ServiceId::generate();
    let backends = Fixed::default();
    backends.0.lock().unwrap().insert(service, backend);
    Router::new(Some(active(service, sequences)), Arc::new(backends), limits)
}

fn ready_router(engine: &Engine, sequences: u32, limits: Limits) -> Router {
    router_over(
        backend(BackendState::Ready, Some(engine.port)),
        sequences,
        limits,
    )
}

fn ask(router: &Router, route: Route, body: &[u8], client: &mut Client) {
    router.handle(
        &DataRequest {
            route,
            method: RouteMethod::Post,
            job: None,
            content: false,
            key_id: None,
            content_type: Some("application/json"),
            accept: Some("application/json, text/event-stream"),
            body,
        },
        client,
    );
}

fn chat(router: &Router, body: &str) -> Client {
    let mut client = Client::default();
    ask(router, Route::Chat, body.as_bytes(), &mut client);
    client
}

/// Sends a streamed chat request on a thread of `scope`, and returns once its first event has
/// been written to the client: from then on the request holds its sequence. The event a test
/// waits for, in place of a length of time it hopes is enough.
fn holding<'scope>(
    scope: &'scope std::thread::Scope<'scope, '_>,
    router: &'scope Router,
) -> std::thread::ScopedJoinHandle<'scope, Client> {
    let (arrived, first) = mpsc::channel();
    let handle = scope.spawn(move || {
        let mut client = Client {
            first: Some(arrived),
            ..Client::default()
        };
        ask(router, Route::Chat, streamed().as_bytes(), &mut client);
        client
    });
    first
        .recv_timeout(Duration::from_secs(60))
        .expect("the stream's first event came");
    handle
}

fn plain() -> String {
    format!(r#"{{"model":"{MODEL}","messages":[{{"role":"user","content":"hello"}}]}}"#)
}

fn streamed() -> String {
    // A client that wants the engine's counts in a stream asks for them, as with a real
    // engine.
    format!(
        r#"{{"model":"{MODEL}","stream":true,"stream_options":{{"include_usage":true}},"messages":[]}}"#
    )
}

// ── forwarding and relaying ──────────────────────────────────────────────────

#[test]
fn the_client_gets_the_engines_bytes() {
    let engine = engine(&[]);
    let router = ready_router(&engine, 1, limits());
    for route in [Route::Chat, Route::Completions] {
        let mut client = Client::default();
        ask(&router, route, plain().as_bytes(), &mut client);
        assert_eq!(client.status, Some(200));
        // Byte for byte: the numbers in it are written as no printer would write them.
        assert_eq!(client.text(), SERVED_ANSWER);
        assert_eq!(client.length, Some(SERVED_ANSWER.len() as u64));
        // Two headers cross, and `Fire-Source` says who wrote the answer. The permission for
        // other origins, the cookie and the server's name the engine sent are not among them.
        let names: Vec<&str> = client.headers.keys().map(String::as_str).collect();
        assert_eq!(names, ["content-type", "fire-source"]);
        assert_eq!(client.headers["fire-source"], "engine");
        assert_eq!(client.headers["content-type"], "application/json");
    }
    let timings = router.timings();
    assert_eq!(timings.len(), 2);
    assert_eq!(timings[0].route, Some(Route::Chat));
    assert_eq!(timings[1].route, Some(Route::Completions));
    let timing = &timings[0];
    assert_eq!((timing.status, timing.source), (200, AnswerSource::Engine));
    assert_eq!(timing.model, Some(KbRef::from(MODEL)));
    assert_eq!((timing.in_flight, timing.stream), (0, false));
    assert_eq!(timing.request_bytes, plain().len() as u64);
    assert_eq!(timing.response_bytes, SERVED_ANSWER.len() as u64);
    assert!(timing.upstream_first_byte_ms.is_some());
    // The engine's own counts, read from its answer; Fire counts no token itself.
    assert_eq!(
        (timing.prompt_tokens, timing.completion_tokens),
        (Some(4), Some(3))
    );
}

/// Spec F12 A-F12-48 (D-F12-94): what Windows PowerShell pipes into `curl.exe` — a UTF-8 byte
/// order mark, the text, a carriage return and a line feed — is served as the text is, and the
/// engine is sent it without the mark, with the length of what it is sent.
#[test]
fn a_leading_byte_order_mark_is_skipped_and_not_sent_to_the_engine() {
    let engine = engine(&["--echo"]);
    let router = ready_router(&engine, 1, limits());
    let text = plain();
    let piped = [&b"\xEF\xBB\xBF"[..], text.as_bytes(), b"\r\n"].concat();
    let mut client = Client::default();
    ask(&router, Route::Chat, &piped, &mut client);
    assert_eq!(client.status, Some(200), "{}", client.text());
    let echo = client.document();
    let sent = [text.as_bytes(), b"\r\n"].concat();
    let hex = sent.iter().fold(String::new(), |mut hex, byte| {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
        hex
    });
    assert_eq!(echo["body_hex"], hex, "the engine was sent the mark");
    assert_eq!(echo["headers"]["content-length"], sent.len().to_string());

    // Two marks, or UTF-16's, are no JSON text: refused by Fire, and nothing reaches the engine.
    for refused in [
        [&b"\xEF\xBB\xBF\xEF\xBB\xBF"[..], text.as_bytes()].concat(),
        [&b"\xFF\xFE"[..], text.as_bytes()].concat(),
    ] {
        let mut client = Client::default();
        ask(&router, Route::Chat, &refused, &mut client);
        assert_eq!(client.status, Some(400));
        assert_eq!(client.document()["error"]["reason"], "BODY_NOT_JSON");
    }
}

#[test]
fn the_engine_gets_the_clients_bytes_and_its_own_secret_and_nothing_of_the_clients() {
    let engine = engine(&["--echo"]);
    let router = ready_router(&engine, 1, limits());
    // Odd spacing, a number with more digits than a float holds, an escape: bytes a parser
    // that printed them again would change.
    let body = format!(
        "{{ \"model\" : \"{MODEL}\",\n\t\"temperature\":0.10000000000000000555, \"n\": 1.0,\n \"text\":\"caf\\u00e9\" }}"
    );
    let client = chat(&router, &body);
    assert_eq!(client.status, Some(200));
    let echo = client.document();
    let hex = body.bytes().fold(String::new(), |mut hex, byte| {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
        hex
    });
    assert_eq!(
        echo["body_hex"], hex,
        "the engine got other bytes than the client sent"
    );

    let received = echo["headers"].as_object().unwrap();
    assert_eq!(received["authorization"], format!("Bearer {SECRET}"));
    assert_eq!(received["content-type"], "application/json");
    assert_eq!(received["accept"], "application/json, text/event-stream");
    assert_eq!(received["content-length"], body.len().to_string());
    assert!(received["host"].as_str().unwrap().starts_with("127.0.0.1:"));
    let names: Vec<&str> = received.keys().map(String::as_str).collect();
    assert_eq!(
        names,
        [
            "accept",
            "authorization",
            "connection",
            "content-length",
            "content-type",
            "host"
        ],
        "a closed list: no cookie, no origin, nothing else of the client's"
    );
    // The echo states no usage, so the timing has no counts: absent, not nought.
    let timing = &router.timings()[0];
    assert_eq!(
        (timing.prompt_tokens, timing.completion_tokens),
        (None, None)
    );
}

#[test]
fn the_first_event_arrives_before_the_last_is_made() {
    let engine = engine(&["--stream-gap-ms", "1000"]);
    let router = ready_router(&engine, 1, limits());
    let client = chat(&router, &streamed());
    assert_eq!(client.status, Some(200));
    assert_eq!(client.headers["content-type"], "text/event-stream");
    assert_eq!(client.length, None, "a stream has no stated length");
    assert_eq!(
        client.text(),
        "data: {\"token\":\"one\"}\n\ndata: {\"token\":\"two\"}\n\ndata: {\"token\":\"three\"}\n\n\
         data: {\"usage\":{\"prompt_tokens\":4,\"completion_tokens\":3}}\n\ndata: [DONE]\n\n",
        "the engine's events, and its own end, as it sent them"
    );
    // Five events, a second apart: the first was handed on about four seconds before the
    // last was made. A router that kept the answer until its end would hand both on at once.
    // How long the first took to come is not asked: on a crowded machine connecting can take
    // longer than any figure this test would choose, and it says nothing of streaming. Half of
    // the engine's time between them leaves room for a router kept waiting when the first came.
    assert!(client.pieces.len() >= 5, "{} pieces", client.pieces.len());
    let (first, last) = (client.pieces[0], client.pieces[client.pieces.len() - 1]);
    assert!(
        last.duration_since(first) >= Duration::from_secs(2),
        "the first event was handed on {:?} before the last",
        last.duration_since(first)
    );

    let timing = &router.timings()[0];
    assert!(timing.stream);
    assert_eq!(
        (timing.prompt_tokens, timing.completion_tokens),
        (Some(4), Some(3))
    );
    assert!(timing.total_ms >= 900);
    assert!(timing.upstream_first_byte_ms.unwrap() < 600);
}

#[test]
fn an_engine_that_closes_mid_stream_ends_without_the_marker() {
    let engine = engine(&["--close-mid-stream"]);
    let router = ready_router(&engine, 1, limits());
    let client = chat(&router, &streamed());
    // The status had gone out as the engine's; what follows is Fire's last event.
    assert_eq!(client.status, Some(200));
    assert_eq!(client.headers["fire-source"], "engine");
    let text = client.text();
    let (first, last) = text.split_once("\n\n").unwrap();
    assert_eq!(first, "data: {\"token\":\"one\"}");
    let document: Value =
        serde_json::from_str(last.trim_end().strip_prefix("data: ").unwrap()).unwrap();
    assert_eq!(document["error"]["reason"], "UPSTREAM_CLOSED");
    assert!(
        !text.contains("[DONE]"),
        "a cut answer ends as a whole one would: {text}"
    );
    assert!(text.ends_with("\n\n"));
}

#[test]
fn an_engine_that_closes_before_a_byte_is_502_and_one_that_sends_nothing_is_504() {
    let engine = engine(&["--close-before-answer"]);
    let router = ready_router(&engine, 1, limits());
    chat(&router, &plain()).is_refusal("UPSTREAM_CLOSED", 502);

    let silent = self::engine(&["--silent"]);
    let short = Limits {
        upstream_first_byte: Duration::from_millis(300),
        ..limits()
    };
    let router = ready_router(&silent, 1, short);
    let began = Instant::now();
    chat(&router, &plain()).is_refusal("UPSTREAM_TIMEOUT", 504);
    // It gave up at its own deadline, not at the default's ten minutes nor the engine's two.
    assert!(began.elapsed() < Duration::from_secs(60));
    let timing = &router.timings()[0];
    assert_eq!(timing.source, AnswerSource::Router);
    assert_eq!(
        timing.upstream_first_byte_ms, None,
        "no byte of an answer ever came"
    );

    // An engine that is not there at all: the instance was said to be ready and is not.
    let nobody = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let router = router_over(backend(BackendState::Ready, Some(nobody)), 1, limits());
    chat(&router, &plain()).is_refusal("UPSTREAM_CLOSED", 502);
}

#[test]
fn the_engines_own_refusal_is_forwarded_unaltered() {
    let engine = engine(&["--status", "422"]);
    let router = ready_router(&engine, 1, limits());
    let client = chat(&router, &plain());
    assert_eq!(client.status, Some(422));
    assert_eq!(client.headers["fire-source"], "engine");
    assert_eq!(
        client.text(),
        r#"{"error":"the stand-in engine was told to refuse","limit":4096.0}"#
    );
    assert_eq!(router.timings()[0].status, 422);
}

// ── honest answers ───────────────────────────────────────────────────────────

#[test]
fn a_request_that_cannot_be_read_says_how() {
    let engine = engine(&[]);
    let router = ready_router(&engine, 1, limits());
    chat(&router, "[1, 2]").is_refusal("BODY_NOT_JSON", 400);
    chat(&router, "not json").is_refusal("BODY_NOT_JSON", 400);
    let nested = format!(
        r#"{{"model":"{MODEL}","x":{}{}}}"#,
        "[".repeat(64),
        "]".repeat(64)
    );
    chat(&router, &nested).is_refusal("BODY_NOT_JSON", 400);

    let missing = chat(&router, r#"{"messages":[]}"#);
    missing.is_refusal("MODEL_MISSING", 400);
    assert_eq!(missing.document()["error"]["param"], "model");
    assert_eq!(missing.document()["error"]["type"], "invalid_request_error");

    // No alias, no default, no matching by part of a name.
    for model in ["model.two", "model", "one", "MODEL.ONE"] {
        let other = chat(&router, &format!(r#"{{"model":"{model}"}}"#));
        other.is_refusal("MODEL_NOT_CONFIGURED", 404);
        assert_eq!(other.document()["error"]["type"], "not_found_error");
    }
    // What a client sent stays out of the record: a model that is not configured is not in it.
    for timing in router.timings() {
        assert_eq!(timing.model, None);
        assert_eq!(timing.source, AnswerSource::Router);
        assert_eq!(timing.upstream_first_byte_ms, None);
    }

    // A route of another slot: the model does not serve it (D-F11-39).
    let mut client = Client::default();
    ask(&router, Route::Embeddings, plain().as_bytes(), &mut client);
    client.is_refusal("MODEL_DOES_NOT_SERVE_ROUTE", 404);
    assert_eq!(client.document()["error"]["param"], "model");
}

#[test]
fn when_no_engine_can_serve_the_answer_says_which_reason_it_is_at_once() {
    // Nothing is set up at all.
    let nothing = Router::new(None, Arc::new(Fixed::default()), limits());
    let answer = chat(&nothing, &plain());
    answer.is_refusal("NOT_CONFIGURED", 503);
    assert_eq!(answer.document()["error"]["code"], "engine_unavailable");
    assert!(!answer.headers.contains_key("retry-after"));

    for (state, reason, code, retry) in [
        (
            BackendState::NotRunning,
            "NOT_RUNNING",
            "engine_unavailable",
            false,
        ),
        (
            BackendState::Starting,
            "STARTING",
            "engine_unavailable",
            true,
        ),
        (
            BackendState::Restarting,
            "RESTARTING",
            "engine_unavailable",
            true,
        ),
        (BackendState::Degraded, "DEGRADED", "engine_degraded", false),
    ] {
        let router = router_over(backend(state, None), 1, limits());
        let began = Instant::now();
        let answer = chat(&router, &plain());
        answer.is_refusal(reason, 503);
        // Refused, not waited for: a request that waited would wait the queue's whole minute
        // (`queue_wait`). Half of it is a bound no crowded machine reaches by being slow.
        assert!(
            began.elapsed() < limits().queue_wait / 2,
            "{reason} was waited for"
        );
        assert_eq!(answer.document()["error"]["code"], code);
        assert_eq!(
            answer.document()["error"]["type"],
            "service_unavailable_error"
        );
        assert_eq!(
            answer.headers.get("retry-after").map(String::as_str),
            retry.then_some("5"),
            "{reason}"
        );
    }

    // A model that is configured and whose instance nobody knows.
    let unknown = Router::new(
        Some(active(ServiceId::generate(), 1)),
        Arc::new(Fixed::default()),
        limits(),
    );
    chat(&unknown, &plain()).is_refusal("NOT_RUNNING", 503);
}

#[test]
fn the_adapter_decides_what_is_served() {
    let engine = engine(&[]);
    let ready = || backend(BackendState::Ready, Some(engine.port));

    // Two statements that differ are not served.
    let mut two = ready();
    two.adapter.as_mut().unwrap().routes.pop();
    chat(&router_over(two, 1, limits()), &plain()).is_refusal("ADAPTER_CONFLICT", 503);

    // A shape that is not built is not served.
    let mut other = ready();
    other.adapter = None;
    other.api = serde_json::from_value(
        json!({ "adapter": "submit_poll_fetch", "routes": ["chat"], "auth": "bearer" }),
    )
    .unwrap();
    chat(&router_over(other, 1, limits()), &plain()).is_refusal("ADAPTER_NOT_BUILT", 503);

    // A route the adapter does not list is not served.
    let mut chat_only = ready();
    chat_only.api.routes.retain(|route| *route == Route::Chat);
    chat_only
        .adapter
        .as_mut()
        .unwrap()
        .routes
        .retain(|route| *route == Route::Chat);
    let router = router_over(chat_only, 1, limits());
    assert_eq!(chat(&router, &plain()).status, Some(200));
    let mut client = Client::default();
    ask(&router, Route::Completions, plain().as_bytes(), &mut client);
    client.is_refusal("MODEL_DOES_NOT_SERVE_ROUTE", 404);

    // With no adapter in the release, the instance's own statement is the one, and the
    // engine is asked at the router's own path: which the stand-in engine does not serve.
    let mut bare = ready();
    bare.adapter = None;
    assert_eq!(
        chat(&router_over(bare, 1, limits()), &plain()).status,
        Some(404)
    );
}

#[test]
fn the_list_answers_in_every_state_and_nothing_set_up_is_an_empty_list() {
    let list = |router: &Router| {
        let mut client = Client::default();
        ask(router, Route::Models, b"", &mut client);
        assert_eq!(client.status, Some(200));
        assert_eq!(client.headers["fire-source"], "router");
        client.document()
    };
    let nothing = Router::new(None, Arc::new(Fixed::default()), limits());
    assert_eq!(list(&nothing), json!({ "object": "list", "data": [] }));

    for (state, word) in [
        (BackendState::Ready, "ready"),
        (BackendState::Starting, "starting"),
        (BackendState::Restarting, "starting"),
        (BackendState::NotRunning, "unavailable"),
        (BackendState::Degraded, "unavailable"),
    ] {
        let router = router_over(backend(state, None), 2, limits());
        let listed = list(&router);
        let card = &listed["data"][0];
        assert_eq!(card["id"], MODEL);
        assert_eq!(card["object"], "model");
        assert_eq!(card["fire"]["state"], word, "{state:?}");
        assert_eq!(card["fire"]["slot"], "text");
        assert_eq!(card["fire"]["context"], 4096);
        assert_eq!(card["fire"]["sequences"], 2);
        assert!(card["created"].as_i64().unwrap() > 1_600_000_000);
        // No answer of this plane says where the engine is.
        assert!(!listed.to_string().contains("port"));
    }
    let timing = &nothing.timings()[0];
    assert_eq!((timing.route, timing.status), (Some(Route::Models), 200));
}

// ── admission ────────────────────────────────────────────────────────────────

#[test]
fn a_second_request_waits_and_says_so_and_a_full_wait_is_refused_with_retry_after() {
    let engine = engine(&["--stream-gap-ms", "1000"]);
    // One sequence, and room for one request to wait.
    let waiting = Limits {
        queue_len: 1,
        ..limits()
    };
    let router = ready_router(&engine, 1, waiting);
    std::thread::scope(|scope| {
        // A stream of five events, a second apart, holds the one sequence from its first
        // event on.
        let first = holding(scope, &router);
        // Two more: the one that reaches the router first waits for the sequence, and the other
        // finds the wait full and is refused at once. Which is which is the order in which
        // they arrive, which this test does not choose; a pause meant to choose it is a length
        // of time a crowded machine can outlast.
        let more: Vec<_> = (0..2)
            .map(|_| {
                scope.spawn(|| {
                    let began = Instant::now();
                    let answer = chat(&router, &plain());
                    (answer, began.elapsed())
                })
            })
            .collect();
        let mut answers: Vec<(Client, Duration)> = more
            .into_iter()
            .map(|asked| asked.join().unwrap())
            .collect();
        answers.sort_by_key(|(answer, _)| answer.status);
        let [(second, _), (third, took)] = &answers[..] else {
            panic!("two answers");
        };
        assert_eq!(second.text(), SERVED_ANSWER);
        third.is_refusal("QUEUE_FULL", 503);
        assert_eq!(third.headers["retry-after"], "5");
        assert_eq!(third.document()["error"]["code"], "overloaded");
        // At once, not after the wait's whole minute.
        assert!(*took < limits().queue_wait / 2, "refused after {took:?}");

        assert_eq!(first.join().unwrap().status, Some(200));
    });
    let timings = router.timings();
    let refused = timings.iter().find(|timing| timing.status == 503).unwrap();
    assert_eq!(refused.in_flight, 1);
    let waited = timings
        .iter()
        .find(|timing| timing.status == 200 && !timing.stream)
        .unwrap();
    assert_eq!(
        waited.in_flight, 1,
        "it arrived while another was being served"
    );
    assert!(waited.queued_ms >= 300, "it waited {} ms", waited.queued_ms);
    // The stream found the sequence free and did not wait: it was let through before any
    // other request arrived, so whatever its count of milliseconds, nothing was ahead of it.
    let stream = timings.iter().find(|timing| timing.stream).unwrap();
    let half_a_wait = u64::try_from(limits().queue_wait.as_millis() / 2).unwrap();
    assert_eq!(
        (stream.in_flight, stream.queued_ms < half_a_wait),
        (0, true)
    );

    // A wait that runs out is the same answer.
    let short = Limits {
        queue_len: 4,
        queue_wait: Duration::from_millis(150),
        ..limits()
    };
    let router = ready_router(&engine, 1, short);
    std::thread::scope(|scope| {
        let first = holding(scope, &router);
        chat(&router, &plain()).is_refusal("QUEUE_FULL", 503);
        first.join().unwrap();
    });
}

#[test]
fn a_client_that_leaves_frees_the_engine() {
    // An engine whose stream would take two minutes: its second event comes half a minute
    // after its first. A request that ends well before then was ended by its client leaving,
    // however slowly a crowded machine ran everything else.
    let engine = engine(&["--stream-gap-ms", "30000"]);
    let router = ready_router(&engine, 1, limits());
    let gone = Arc::new(AtomicBool::new(false));
    let (arrived, first) = mpsc::channel();
    std::thread::scope(|scope| {
        let leaving = scope.spawn(|| {
            let mut client = Client {
                gone: Arc::clone(&gone),
                first: Some(arrived),
                ..Client::default()
            };
            ask(&router, Route::Chat, streamed().as_bytes(), &mut client);
            (client, Instant::now())
        });
        // The first event has come; then the client goes away.
        first
            .recv_timeout(Duration::from_secs(60))
            .expect("the first event came");
        gone.store(true, Ordering::Relaxed);
        let (left, ended) = leaving.join().unwrap();
        assert_eq!(left.status, Some(200));
        assert!(left.text().starts_with("data: {\"token\":\"one\"}"));
        let after = ended.duration_since(left.pieces[0]);
        assert!(
            after < Duration::from_secs(20),
            "the request went on for {after:?} after its first event, and its client left then"
        );
    });
    // Its sequence is free: the next request is let through and finds nobody there. One that
    // had to wait for the sequence would wait for the stream's two minutes.
    let next = chat(&router, &plain());
    assert_eq!(next.status, Some(200));
    let timings = router.timings();
    assert_eq!(
        timings.len(),
        2,
        "a client that left mid-answer leaves a timing too"
    );
    assert_eq!(
        (timings[1].in_flight, timings[1].queued_ms < 20_000),
        (0, true)
    );

    // A client that is gone before anything was answered leaves no timing: no status was sent.
    let silent = self::engine(&["--silent"]);
    let router = ready_router(&silent, 1, limits());
    let mut client = Client::default();
    client.gone.store(true, Ordering::Relaxed);
    ask(&router, Route::Chat, plain().as_bytes(), &mut client);
    assert_eq!(client.status, None);
    assert_eq!(router.timings().len(), 0);
}

// ── what a request leaves behind ─────────────────────────────────────────────

#[test]
fn a_prompt_is_in_no_record() {
    const WORDS: &str = "a sentence nobody else would write, 7c1f9d";
    let engine = engine(&[]);
    let router = ready_router(&engine, 1, limits());
    let body = format!(r#"{{"model":"{MODEL}","prompt":"{WORDS}","stream":false}}"#);
    assert_eq!(chat(&router, &body).status, Some(200));
    // And once to a model whose name is the words themselves.
    chat(&router, &format!(r#"{{"model":"{WORDS}"}}"#)).is_refusal("MODEL_NOT_CONFIGURED", 404);

    let timings = router.timings();
    assert_eq!(timings.len(), 2);
    let written = serde_json::to_string(&timings).unwrap();
    let shown = format!("{timings:?}");
    for record in [&written, &shown] {
        assert!(!record.contains("nobody else"), "{record}");
        assert!(
            !record.contains(SECRET),
            "the engine's secret is in a record"
        );
        assert!(
            !record.contains(&engine.port.to_string()),
            "the engine's port is in a record"
        );
    }
    assert_eq!(timings[0].request_bytes, body.len() as u64);
}

#[test]
fn the_engines_port_and_secret_are_in_no_answer() {
    let engine = engine(&["--close-before-answer"]);
    let port = engine.port.to_string();
    let router = ready_router(&engine, 1, limits());
    let mut answers = vec![chat(&router, &plain())];
    let healthy = self::engine(&[]);
    let router = ready_router(&healthy, 1, limits());
    answers.push(chat(&router, &plain()));
    answers.push(chat(&router, &streamed()));
    let mut list = Client::default();
    ask(&router, Route::Models, b"", &mut list);
    answers.push(list);
    for answer in &answers {
        let headers = format!("{:?}", answer.headers);
        for hidden in [port.as_str(), &healthy.port.to_string(), SECRET] {
            assert!(!answer.text().contains(hidden), "{}", answer.text());
            assert!(!headers.contains(hidden), "{headers}");
        }
    }
}
