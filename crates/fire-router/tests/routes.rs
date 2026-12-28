// SPDX-License-Identifier: Apache-2.0
//! Every route of the table, against the stand-in engine (spec F11 §11.9, A-F11-21, A-F11-22;
//! D-F11-80 … D-F11-87).
//!
//! One configuration holds a model of each slot a forwarded route belongs to, each served by an
//! instance of the stand-in engine the test started. The key, the socket and the checks in
//! front of the router are the server's, and are tested where the router is mounted.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fire_router::{
    Backend, BackendState, Backends, ClientStream, DataRequest, Limits, Router, Target,
};
use fire_standin_engine::{
    KEY_ENV, Listening, SERVED_ANSWER, SERVED_EMBEDDING, SERVED_IMAGES, SERVED_PNG, SERVED_PREFIX,
    SERVED_RERANK, SERVED_TRANSCRIPTION, binary, served_audio,
};
use fire_state::SecretValue;
use fire_types::endpoint::{ActiveConfig, ActiveSlot, AnswerSource, BodyKind, RouteMethod};
use fire_types::ids::KbRef;
use fire_types::service::Route;
use fire_types::{MachineId, RunId, SCHEMA_VERSION, ServiceId, Timestamp};
use serde_json::{Value, json};

const SECRET: &str = "the-engines-own-secret-of-this-test";
const BOUNDARY: &str = "fire-test-boundary-0123456789";

/// The routes whose requests are forwarded in phase 2, with the slot of each.
const FORWARDED: [(Route, &str); 11] = [
    (Route::Chat, "text"),
    (Route::Completions, "text"),
    (Route::Responses, "text"),
    (Route::Messages, "text"),
    (Route::Embeddings, "embeddings"),
    (Route::Rerank, "rerank"),
    (Route::AudioTranscriptions, "stt"),
    (Route::AudioTranslations, "stt"),
    (Route::AudioSpeech, "tts"),
    (Route::ImagesGenerations, "image"),
    (Route::ImagesEdits, "image"),
];

// ── the stand-in engine, started by the test ─────────────────────────────────

struct Engine {
    _process: Listening,
    port: u16,
}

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
    body: Vec<u8>,
}

impl ClientStream for Client {
    fn begin(
        &mut self,
        status: u16,
        headers: &[(&str, &str)],
        _content_length: Option<u64>,
    ) -> io::Result<()> {
        self.status = Some(status);
        for (name, value) in headers {
            self.headers.insert((*name).to_owned(), (*value).to_owned());
        }
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.body.extend_from_slice(bytes);
        Ok(())
    }

    fn is_gone(&mut self) -> bool {
        false
    }
}

impl Client {
    fn document(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|_| {
            panic!(
                "the answer is not JSON: {}",
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    fn is_refusal(&self, reason: &str, status: u16) -> &Self {
        assert_eq!(
            self.status,
            Some(status),
            "{}",
            String::from_utf8_lossy(&self.body)
        );
        assert_eq!(self.headers["fire-source"], "router");
        assert_eq!(self.document()["error"]["reason"], reason);
        self
    }
}

// ── one model of each slot, each with an instance of the stand-in engine ─────

#[derive(Default)]
struct Fixed(Mutex<BTreeMap<ServiceId, Backend>>);

impl Backends for Fixed {
    fn lookup(&self, service: ServiceId) -> Option<Backend> {
        self.0.lock().unwrap().get(&service).cloned()
    }
}

/// An instance of the stand-in engine whose adapter lists `routes`.
fn backend(port: u16, routes: &[Route]) -> Backend {
    let routes: Vec<&str> = routes.iter().map(|route| route.as_str()).collect();
    Backend {
        state: BackendState::Ready,
        target: Some(Target {
            port,
            secret: Some(SecretValue::new(SECRET)),
        }),
        api: serde_json::from_value(
            json!({ "adapter": "passthrough", "routes": routes, "auth": "bearer" }),
        )
        .unwrap(),
        adapter: Some(
            serde_json::from_value(json!({
                "kind": "passthrough", "routes": routes, "path_prefix": SERVED_PREFIX
            }))
            .unwrap(),
        ),
    }
}

fn model_of(slot: &str) -> String {
    format!("model.{slot}")
}

/// A router over a model of every slot of [`FORWARDED`], each instance's adapter listing the
/// routes of its slot, all reached at `port`. `adjust` may change one instance.
fn router(port: u16, adjust: impl Fn(&str, &mut Backend)) -> Router {
    let backends = Fixed::default();
    let mut slots = Vec::new();
    let mut seen: Vec<&str> = Vec::new();
    for (_, slot) in FORWARDED {
        if seen.contains(&slot) {
            continue;
        }
        seen.push(slot);
        let routes: Vec<Route> = FORWARDED
            .iter()
            .filter(|(_, of)| *of == slot)
            .map(|(route, _)| *route)
            .collect();
        let service = ServiceId::generate();
        let mut instance = backend(port, &routes);
        adjust(slot, &mut instance);
        backends.0.lock().unwrap().insert(service, instance);
        slots.push(ActiveSlot {
            slot: slot.to_owned(),
            engine: KbRef::from("engine.standin"),
            model: KbRef::from(model_of(slot).as_str()),
            artifact: KbRef::from("artifact.standin-model"),
            service_id: service,
            context: None,
            sequences: 1,
            resident: true,
            knobs: fire_types::tuning::Configuration::new(),
        });
    }
    let active = ActiveConfig {
        schema_version: SCHEMA_VERSION,
        machine_id: MachineId::generate(),
        run_id: RunId::generate(),
        kb_release: 7,
        at: Timestamp::now(),
        slots,
        devices: Vec::new(),
        residency: None,
    };
    let limits = Limits {
        client_poll: Duration::from_millis(40),
        ..Limits::default()
    };
    Router::new(Some(active), Arc::new(backends), limits)
}

// ── requests ─────────────────────────────────────────────────────────────────

/// A form whose file part comes first and whose model comes after it.
fn form(model: &str, file: &[u8], more: &[(&str, &str)]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"clip.wav\"\r\n\
             Content-Type: audio/wav\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(file);
    for (name, value) in [("model", model)].iter().chain(more) {
        body.extend_from_slice(
            format!(
                "\r\n--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}"
            )
            .as_bytes(),
        );
    }
    body.extend_from_slice(format!("\r\n--{BOUNDARY}--\r\n").as_bytes());
    body
}

fn form_type() -> String {
    format!("multipart/form-data; boundary={BOUNDARY}")
}

/// The body a client sends on `route` for `model`, and its declared type.
fn request_for(route: Route, model: &str) -> (Vec<u8>, String) {
    match route.body_kind() {
        BodyKind::Multipart => (
            // Bytes valid in no format: a file part is never parsed (A-F11-22).
            form(model, b"\xFF\xFE\x00not audio\r\n--almost", &[]),
            form_type(),
        ),
        _ => (
            format!(r#"{{ "model" : "{model}", "input": "one two", "n":1.0 }}"#).into_bytes(),
            "application/json".to_owned(),
        ),
    }
}

fn ask(router: &Router, route: Route, body: &[u8], content_type: &str) -> Client {
    let mut client = Client::default();
    router.handle(
        &DataRequest {
            route,
            method: RouteMethod::Post,
            job: None,
            content: false,
            key_id: None,
            content_type: Some(content_type),
            accept: Some("*/*"),
            body,
        },
        &mut client,
    );
    client
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().fold(String::new(), |mut hex, byte| {
        let _ = write!(hex, "{byte:02x}");
        hex
    })
}

// ── A-F11-21 ─────────────────────────────────────────────────────────────────

#[test]
fn every_route_is_served_for_a_model_of_its_slot() {
    // The engine gets the client's bytes, whatever their kind.
    let echo = engine(&["--echo"]);
    let echoed = router(echo.port, |_, _| {});
    for (route, slot) in FORWARDED {
        let (body, kind) = request_for(route, &model_of(slot));
        let client = ask(&echoed, route, &body, &kind);
        assert_eq!(client.status, Some(200), "{route}");
        assert_eq!(client.headers["fire-source"], "engine", "{route}");
        let received = client.document();
        assert_eq!(received["body_hex"], hex(&body), "{route}: other bytes");
        assert_eq!(
            received["headers"]["content-type"],
            kind.as_str(),
            "{route}"
        );
    }

    // And the client gets the engine's, whatever their kind.
    let plain = engine(&[]);
    let answering = router(plain.port, |_, _| {});
    let audio = served_audio();
    let answers: [(Route, &[u8], &str); 11] = [
        (Route::Chat, SERVED_ANSWER.as_bytes(), "application/json"),
        (
            Route::Completions,
            SERVED_ANSWER.as_bytes(),
            "application/json",
        ),
        (
            Route::Responses,
            SERVED_ANSWER.as_bytes(),
            "application/json",
        ),
        (
            Route::Messages,
            SERVED_ANSWER.as_bytes(),
            "application/json",
        ),
        (
            Route::Embeddings,
            SERVED_EMBEDDING.as_bytes(),
            "application/json",
        ),
        (Route::Rerank, SERVED_RERANK.as_bytes(), "application/json"),
        (
            Route::AudioTranscriptions,
            SERVED_TRANSCRIPTION.as_bytes(),
            "application/json",
        ),
        (
            Route::AudioTranslations,
            SERVED_TRANSCRIPTION.as_bytes(),
            "application/json",
        ),
        (Route::AudioSpeech, &audio, "audio/wav"),
        (
            Route::ImagesGenerations,
            SERVED_IMAGES.as_bytes(),
            "application/json",
        ),
        (
            Route::ImagesEdits,
            SERVED_IMAGES.as_bytes(),
            "application/json",
        ),
    ];
    for (route, answer, kind) in answers {
        let slot = FORWARDED.iter().find(|(of, _)| *of == route).unwrap().1;
        let (body, content_type) = request_for(route, &model_of(slot));
        let client = ask(&answering, route, &body, &content_type);
        assert_eq!(client.status, Some(200), "{route}");
        assert_eq!(
            client.body, answer,
            "{route}: other bytes than the engine's"
        );
        assert_eq!(client.headers["content-type"], kind, "{route}");
        assert!(!client.headers.contains_key("set-cookie"), "{route}");
    }
    // `usage` is read from JSON only: an embedding's count is there, audio has none.
    let timings = answering.timings();
    let of = |route| {
        timings
            .iter()
            .find(|timing| timing.route == Some(route))
            .unwrap()
    };
    assert_eq!(of(Route::Embeddings).prompt_tokens, Some(4));
    assert_eq!(of(Route::AudioSpeech).prompt_tokens, None);
    assert_eq!(of(Route::AudioSpeech).source, AnswerSource::Engine);
    assert_eq!(
        of(Route::AudioSpeech).response_bytes,
        served_audio().len() as u64
    );

    // An image as its own bytes crosses as its bytes.
    let bytes = engine(&["--image-bytes"]);
    let router_of_bytes = router(bytes.port, |_, _| {});
    let (body, kind) = request_for(Route::ImagesGenerations, &model_of("image"));
    let client = ask(&router_of_bytes, Route::ImagesGenerations, &body, &kind);
    assert_eq!(client.body, SERVED_PNG);
    assert_eq!(client.headers["content-type"], "image/png");
}

#[test]
fn a_model_of_another_slot_does_not_serve_the_route() {
    // No engine is asked: said from the configuration, whatever the instance's state.
    let router = router(9, |_, instance| instance.state = BackendState::Starting);
    for (route, slot) in FORWARDED {
        let other = if slot == "text" { "tts" } else { "text" };
        let (body, kind) = request_for(route, &model_of(other));
        let client = ask(&router, route, &body, &kind);
        client.is_refusal("MODEL_DOES_NOT_SERVE_ROUTE", 404);
        assert_eq!(client.document()["error"]["param"], "model", "{route}");
        assert_eq!(client.document()["error"]["type"], "not_found_error");
    }
}

#[test]
fn a_route_the_adapter_does_not_list_is_not_served_by_that_model() {
    let engine = engine(&[]);
    // The text model's engine speaks chat and nothing else.
    let router = router(engine.port, |slot, instance| {
        if slot == "text" {
            instance.api.routes = vec![Route::Chat];
            instance.adapter.as_mut().unwrap().routes = vec![Route::Chat];
        }
    });
    let (body, kind) = request_for(Route::Chat, &model_of("text"));
    assert_eq!(ask(&router, Route::Chat, &body, &kind).status, Some(200));
    for route in [Route::Completions, Route::Responses, Route::Messages] {
        ask(&router, route, &body, &kind).is_refusal("MODEL_DOES_NOT_SERVE_ROUTE", 404);
    }
}

#[test]
fn what_is_not_built_is_said_and_not_skipped() {
    let engine = engine(&[]);
    let (body, kind) = request_for(Route::AudioTranscriptions, &model_of("stt"));
    // Jobs and realtime sessions are phase 4's; moving or removing members is `rewrite`'s
    // alone (D-F11-84, D-F11-88).
    for (stated, reason) in [
        (json!({ "kind": "submit_poll_fetch" }), "ADAPTER_NOT_BUILT"),
        (json!({ "kind": "ws_proxy" }), "ADAPTER_NOT_BUILT"),
        (
            json!({ "request_pre": ["strip_unknown_fields"] }),
            "ADAPTER_INVALID",
        ),
        (
            json!({ "request_map": { "model": "engine_model" } }),
            "ADAPTER_INVALID",
        ),
        (
            json!({ "response_map": { "text": "transcript" } }),
            "ADAPTER_INVALID",
        ),
    ] {
        let router = router(engine.port, |slot, instance| {
            if slot == "stt" {
                let mut adapter = serde_json::to_value(instance.adapter.as_ref().unwrap()).unwrap();
                for (key, value) in stated.as_object().unwrap() {
                    adapter[key] = value.clone();
                }
                if let Some(kind) = stated.get("kind") {
                    instance.api.adapter = serde_json::from_value(kind.clone()).unwrap();
                }
                instance.adapter = Some(serde_json::from_value(adapter).unwrap());
            }
        });
        ask(&router, Route::AudioTranscriptions, &body, &kind).is_refusal(reason, 503);
    }
    // A job's path names no job before the job store is built.
    let router = router(engine.port, |_, _| {});
    let mut client = Client::default();
    router.handle(
        &DataRequest {
            route: Route::Videos,
            method: RouteMethod::Get,
            job: Some("job_01JD3W5N8Q0000000000000009"),
            content: false,
            key_id: None,
            content_type: None,
            accept: None,
            body: b"",
        },
        &mut client,
    );
    client.is_refusal("JOB_NOT_FOUND", 404);
}

// ── A-F11-22 ─────────────────────────────────────────────────────────────────

#[test]
fn a_form_is_routed_by_its_field_and_refused_by_its_bounds() {
    let engine = engine(&["--echo"]);
    let router = router(engine.port, |_, _| {});
    let route = Route::AudioTranscriptions;

    // The model's field after the file part routes the request; `stream` and
    // `response_format` are read and the file is not.
    let body = form(
        &model_of("stt"),
        b"\x00\x01",
        &[("stream", "true"), ("response_format", "verbose_json")],
    );
    let client = ask(&router, route, &body, &form_type());
    assert_eq!(client.status, Some(200));
    assert!(router.timings().last().unwrap().stream);

    // A JSON body on a form route.
    let (json, _) = request_for(Route::Embeddings, &model_of("stt"));
    ask(&router, route, &json, "application/json").is_refusal("MEDIA_TYPE_NOT_ALLOWED", 415);
    // A form that cannot be read, and one past a bound.
    ask(&router, route, &body[..body.len() - 10], &form_type())
        .is_refusal("MULTIPART_INVALID", 400);
    let many: Vec<(&str, &str)> = (0..40).map(|_| ("other", "x")).collect();
    let crowded = form(&model_of("stt"), b"", &many);
    ask(&router, route, &crowded, &form_type()).is_refusal("MULTIPART_INVALID", 400);
    // A form that names no model.
    let nameless = form("", b"", &[]);
    let refused = ask(&router, route, &nameless, &form_type());
    refused.is_refusal("MODEL_MISSING", 400);
    assert_eq!(refused.document()["error"]["param"], "model");
}

#[test]
fn an_image_is_never_handed_by_an_address() {
    let engine = engine(&["--echo"]);
    let router = router(engine.port, |_, _| {});
    let json = format!(
        r#"{{"model":"{}","response_format":"url"}}"#,
        model_of("image")
    );
    let refused = ask(
        &router,
        Route::ImagesGenerations,
        json.as_bytes(),
        "application/json",
    );
    refused.is_refusal("FIELD_NOT_SUPPORTED", 400);
    assert_eq!(refused.document()["error"]["param"], "response_format");
    let edit = form(
        &model_of("image"),
        b"\x89PNG",
        &[("response_format", "url")],
    );
    ask(&router, Route::ImagesEdits, &edit, &form_type()).is_refusal("FIELD_NOT_SUPPORTED", 400);
    // `b64_json`, or another route's `url`, is the engine's to answer.
    let json = format!(
        r#"{{"model":"{}","response_format":"b64_json"}}"#,
        model_of("image")
    );
    let client = ask(
        &router,
        Route::ImagesGenerations,
        json.as_bytes(),
        "application/json",
    );
    assert_eq!(client.status, Some(200));
}
