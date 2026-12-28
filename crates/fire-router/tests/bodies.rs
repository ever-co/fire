// SPDX-License-Identifier: Apache-2.0
//! `rewrite`, `response_fill` and the media helpers, against the stand-in engine (spec F11
//! §11.9, A-F11-23, A-F11-24, A-F11-25; D-F11-90 … D-F11-97).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::io;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fire_router::{
    Backend, BackendState, Backends, ClientStream, DataRequest, Limits, Router, Target,
};
use fire_standin_engine::{KEY_ENV, Listening, SERVED_PNG, SERVED_PREFIX, binary};
use fire_state::SecretValue;
use fire_types::endpoint::{ActiveConfig, ActiveSlot, RouteMethod};
use fire_types::ids::KbRef;
use fire_types::service::Route;
use fire_types::{MachineId, RunId, SCHEMA_VERSION, ServiceId, Timestamp};
use serde_json::{Value, json};

const SECRET: &str = "the-engines-own-secret-of-this-test";
const BOUNDARY: &str = "fire-test-boundary-0123456789";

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

#[derive(Default)]
struct Client {
    status: Option<u16>,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
    pieces: usize,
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
        self.pieces += 1;
        self.body.extend_from_slice(bytes);
        Ok(())
    }

    fn is_gone(&mut self) -> bool {
        false
    }
}

impl Client {
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    fn document(&self) -> Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|_| panic!("the answer is not JSON: {}", self.text()))
    }

    fn refused(&self, reason: &str, status: u16) {
        assert_eq!(self.status, Some(status), "{}", self.text());
        assert_eq!(self.headers["fire-source"], "router");
        assert_eq!(self.document()["error"]["reason"], reason);
    }

    /// What the stand-in engine said it was sent, with `--echo`.
    fn echoed(&self) -> Vec<u8> {
        let hex = self.document()["body_hex"].as_str().unwrap().to_owned();
        (0..hex.len())
            .step_by(2)
            .map(|at| u8::from_str_radix(&hex[at..at + 2], 16).unwrap())
            .collect()
    }
}

#[derive(Default)]
struct Fixed(Mutex<BTreeMap<ServiceId, Backend>>);

impl Backends for Fixed {
    fn lookup(&self, service: ServiceId) -> Option<Backend> {
        self.0.lock().unwrap().get(&service).cloned()
    }
}

/// A router over one model of `slot`, whose engine's adapter is `adapter` with its routes and
/// the stand-in engine's prefix added.
fn router(port: u16, slot: &str, routes: &[Route], mut adapter: Value) -> Router {
    let routes: Vec<&str> = routes.iter().map(|route| route.as_str()).collect();
    adapter["routes"] = json!(routes);
    adapter["path_prefix"] = json!(SERVED_PREFIX);
    let kind = adapter["kind"].clone();
    let backend = Backend {
        state: BackendState::Ready,
        target: Some(Target {
            port,
            secret: Some(SecretValue::new(SECRET)),
        }),
        api: serde_json::from_value(json!({ "adapter": kind, "routes": routes, "auth": "bearer" }))
            .unwrap(),
        adapter: Some(serde_json::from_value(adapter).unwrap()),
    };
    let service = ServiceId::generate();
    let backends = Fixed::default();
    backends.0.lock().unwrap().insert(service, backend);
    let active = ActiveConfig {
        schema_version: SCHEMA_VERSION,
        machine_id: MachineId::generate(),
        run_id: RunId::generate(),
        kb_release: 7,
        at: Timestamp::now(),
        slots: vec![ActiveSlot {
            slot: slot.to_owned(),
            engine: KbRef::from("engine.standin"),
            model: KbRef::from("model.one"),
            artifact: KbRef::from("artifact.standin-model"),
            service_id: service,
            context: None,
            sequences: 1,
            resident: true,
            knobs: fire_types::tuning::Configuration::new(),
        }],
        devices: Vec::new(),
        residency: None,
    };
    let limits = Limits {
        client_poll: Duration::from_millis(40),
        ..Limits::default()
    };
    Router::new(Some(active), Arc::new(backends), limits)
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

/// A form whose file part, named `part`, comes first.
fn form(part: &str, file: &[u8], more: &[(&str, &str)]) -> Vec<u8> {
    let mut body = Vec::new();
    body.extend_from_slice(
        format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{part}\"; filename=\"f.bin\"\r\n\
             Content-Type: application/octet-stream\r\n\r\n"
        )
        .as_bytes(),
    );
    body.extend_from_slice(file);
    for (name, value) in [("model", "model.one")].iter().chain(more) {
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

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures/media")
            .join(name),
    )
    .unwrap()
}

fn golden(name: &str) -> String {
    std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/golden")
            .join(name),
    )
    .unwrap()
    .replace("\r\n", "\n")
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

// ── A-F11-23 ─────────────────────────────────────────────────────────────────

#[test]
fn under_rewrite_the_engine_gets_the_mapped_body_and_every_other_byte() {
    let echo = engine(&["--echo"]);
    let rewriting = router(
        echo.port,
        "text",
        &[Route::Chat],
        json!({ "kind": "rewrite", "request_map": { "prompt": "input.text", "options.seed": "seed" } }),
    );
    let body = br#"{"model":"model.one", "prompt":"hello", "options":{"seed":7}, "temperature":0.10000000000000000555, "big":12345678901234567}"#;
    let client = ask(&rewriting, Route::Chat, body, "application/json");
    assert_eq!(client.status, Some(200), "{}", client.text());
    let sent = String::from_utf8(client.echoed()).unwrap();
    assert_eq!(
        sent,
        r#"{"model":"model.one","options":{},"temperature":0.10000000000000000555,"big":12345678901234567,"seed":7,"input":{"text":"hello"}}"#
    );
    // Seventeen digits stay seventeen digits.
    assert!(sent.contains("12345678901234567") && sent.contains("0.10000000000000000555"));
    // The answer is the engine's, rearranged: still said to be the engine's.
    assert_eq!(client.headers["fire-source"], "engine");
}

#[test]
fn strip_unknown_fields_keeps_the_accepted_members_and_without_a_list_is_adapter_invalid() {
    let echo = engine(&["--echo"]);
    let body = br#"{"model":"model.one","prompt":"hello","unknown":{"x":1}}"#;
    let without = router(
        echo.port,
        "text",
        &[Route::Chat],
        json!({ "kind": "rewrite", "request_pre": ["strip_unknown_fields"] }),
    );
    ask(&without, Route::Chat, body, "application/json").refused("ADAPTER_INVALID", 503);
    let with = router(
        echo.port,
        "text",
        &[Route::Chat],
        json!({ "kind": "rewrite", "request_pre": ["strip_unknown_fields"],
                "accepted_fields": { "chat": ["model", "prompt"] } }),
    );
    let client = ask(&with, Route::Chat, body, "application/json");
    assert_eq!(
        client.echoed(),
        br#"{"model":"model.one","prompt":"hello"}"#
    );
    // Asked of another shape, removing members is not this adapter's to do.
    let other = router(
        echo.port,
        "text",
        &[Route::Chat],
        json!({ "kind": "passthrough", "request_pre": ["strip_unknown_fields"] }),
    );
    ask(&other, Route::Chat, body, "application/json").refused("ADAPTER_INVALID", 503);
}

#[test]
fn a_stream_is_rewritten_event_by_event() {
    let streaming = engine(&["--stream-gap-ms", "50"]);
    let rewriting = router(
        streaming.port,
        "text",
        &[Route::Chat],
        json!({ "kind": "rewrite", "response_map": { "token": "delta.content" } }),
    );
    let body = br#"{"model":"model.one","stream":true,"stream_options":{"include_usage":true}}"#;
    let client = ask(&rewriting, Route::Chat, body, "application/json");
    assert_eq!(client.status, Some(200));
    let text = client.text();
    for token in ["one", "two", "three"] {
        assert!(
            text.contains(&format!(r#"data: {{"delta":{{"content":"{token}"}}}}"#)),
            "{text}"
        );
    }
    // The end marker and the engine's own counts cross as they came.
    assert!(text.contains("data: [DONE]"), "{text}");
    assert!(!text.contains(r#""token""#), "{text}");
    // Each event was written as it came, not held for the next.
    assert!(client.pieces >= 4, "{} pieces", client.pieces);
    assert_eq!(rewriting.timings()[0].prompt_tokens, Some(4));
}

// ── A-F11-24 ─────────────────────────────────────────────────────────────────

#[test]
fn a_transcription_is_filled_in_every_timed_text_format() {
    let plain = engine(&[]);
    let filling = router(
        plain.port,
        "stt",
        &[Route::AudioTranscriptions],
        json!({ "kind": "passthrough", "response_fill": ["text", "srt", "vtt", "verbose_json"] }),
    );
    for (format, file, kind) in [
        ("srt", "transcription.srt", "text/plain; charset=utf-8"),
        ("vtt", "transcription.vtt", "text/vtt; charset=utf-8"),
        ("text", "transcription.txt", "text/plain; charset=utf-8"),
    ] {
        let body = form("file", b"RIFF", &[("response_format", format)]);
        let client = ask(&filling, Route::AudioTranscriptions, &body, &form_type());
        assert_eq!(client.status, Some(200), "{format}: {}", client.text());
        assert_eq!(client.text(), golden(file), "{format}");
        assert_eq!(client.headers["content-type"], kind, "{format}");
    }
    let body = form("file", b"RIFF", &[("response_format", "verbose_json")]);
    let verbose = ask(&filling, Route::AudioTranscriptions, &body, &form_type()).document();
    assert_eq!(verbose["text"], "one two three");
    assert_eq!(verbose["segments"][2]["end"], 3725.5);
    assert_eq!(verbose["segments"][1]["id"], 1);
    // No figure the engine did not state: no language, no duration, no usage.
    for absent in ["language", "duration", "usage"] {
        assert!(verbose.get(absent).is_none(), "{absent}");
    }
    assert!(
        filling
            .timings()
            .iter()
            .all(|timing| timing.prompt_tokens.is_none())
    );
    // A format the adapter does not fill is the engine's own answer.
    let body = form("file", b"RIFF", &[("response_format", "json")]);
    let own = ask(&filling, Route::AudioTranscriptions, &body, &form_type());
    assert_eq!(own.document()["segments"].as_array().unwrap().len(), 3);
}

#[test]
fn segments_asked_of_an_answer_without_them_is_upstream_invalid() {
    // The engine's answer to a speech route has no segments: chat-shaped answers do not.
    let plain = engine(&[]);
    let filling = router(
        plain.port,
        "text",
        &[Route::Chat],
        json!({ "kind": "passthrough", "response_fill": ["srt"] }),
    );
    // A fill is a speech route's: on a chat route the answer crosses as it came.
    let client = ask(
        &filling,
        Route::Chat,
        br#"{"model":"model.one","response_format":"srt"}"#,
        "application/json",
    );
    assert_eq!(client.status, Some(200));
    // On a speech route with an engine that answers without segments: UPSTREAM_INVALID.
    let unsegmented = engine(&["--echo"]);
    let filling = router(
        unsegmented.port,
        "stt",
        &[Route::AudioTranscriptions],
        json!({ "kind": "passthrough", "response_fill": ["srt"] }),
    );
    let body = form("file", b"RIFF", &[("response_format", "srt")]);
    ask(&filling, Route::AudioTranscriptions, &body, &form_type()).refused("UPSTREAM_INVALID", 502);
}

#[test]
fn an_image_answered_as_its_bytes_is_handed_as_b64_json() {
    let bytes = engine(&["--image-bytes"]);
    let filling = router(
        bytes.port,
        "image",
        &[Route::ImagesGenerations],
        json!({ "kind": "passthrough", "response_fill": ["b64_json"] }),
    );
    let client = ask(
        &filling,
        Route::ImagesGenerations,
        br#"{"model":"model.one","prompt":"a square"}"#,
        "application/json",
    );
    assert_eq!(client.status, Some(200), "{}", client.text());
    assert_eq!(client.headers["content-type"], "application/json");
    let document = client.document();
    let encoded = document["data"][0]["b64_json"].as_str().unwrap();
    assert_eq!(encoded.len(), SERVED_PNG.len().div_ceil(3) * 4);
    assert!(encoded.starts_with("iVBORw0KGgo"), "{encoded}");
    assert!(document["created"].as_i64().unwrap() > 1_700_000_000);
    assert!(document.get("usage").is_none());
}

// ── A-F11-25 ─────────────────────────────────────────────────────────────────

#[test]
fn a_recording_is_converted_in_the_form_the_engine_gets() {
    let echo = engine(&["--echo"]);
    let converting = router(
        echo.port,
        "stt",
        &[Route::AudioTranscriptions],
        json!({ "kind": "passthrough", "request_pre": ["audio_to_wav_16k"] }),
    );
    for name in [
        "silence-mono-44100.mp3",
        "tone-stereo-22050.flac",
        "silence-mono-16000.ogg",
    ] {
        let body = form("file", &fixture(name), &[("response_format", "json")]);
        let client = ask(&converting, Route::AudioTranscriptions, &body, &form_type());
        assert_eq!(client.status, Some(200), "{name}: {}", client.text());
        let sent = client.echoed();
        // The one part replaced, the others as they came, in their order.
        let wav = find(&sent, b"RIFF").expect("a WAV in the form");
        assert_eq!(&sent[wav + 8..wav + 12], b"WAVE");
        assert_eq!(
            u32::from_le_bytes(sent[wav + 24..wav + 28].try_into().unwrap()),
            16_000
        );
        assert!(find(&sent, b"Content-Type: audio/wav").is_some());
        let model = find(&sent, b"name=\"model\"").unwrap();
        let format = find(&sent, b"name=\"response_format\"").unwrap();
        assert!(wav < model && model < format);
    }
    let converted = converting.timings();
    assert!(converted.iter().all(|timing| timing.convert_ms.is_some()));

    // A format with no decoder is refused, and the next request is answered.
    let body = form("file", &fixture("not-converted.aac"), &[]);
    ask(&converting, Route::AudioTranscriptions, &body, &form_type())
        .refused("MEDIA_FORMAT_NOT_SUPPORTED", 415);
    let body = form("file", &fixture("ten-hours.wav"), &[]);
    ask(&converting, Route::AudioTranscriptions, &body, &form_type())
        .refused("MEDIA_TOO_LARGE", 413);
    let cut = fixture("tone-stereo-22050.flac");
    let body = form("file", &cut[..60], &[]);
    ask(&converting, Route::AudioTranscriptions, &body, &form_type())
        .refused("MEDIA_NOT_DECODABLE", 400);
    let body = form("file", &fixture("tone-float32-mono-48000.wav"), &[]);
    assert_eq!(
        ask(&converting, Route::AudioTranscriptions, &body, &form_type()).status,
        Some(200)
    );
}

#[test]
fn an_image_to_edit_is_converted_in_its_own_part() {
    let echo = engine(&["--echo"]);
    let converting = router(
        echo.port,
        "image",
        &[Route::ImagesEdits],
        json!({ "kind": "passthrough", "request_pre": ["image_to_png"] }),
    );
    let body = form("image", &fixture("gradient.jpg"), &[("prompt", "warmer")]);
    let client = ask(&converting, Route::ImagesEdits, &body, &form_type());
    assert_eq!(client.status, Some(200), "{}", client.text());
    let sent = client.echoed();
    assert!(find(&sent, b"\x89PNG\r\n\x1a\n").is_some());
    assert!(find(&sent, b"Content-Type: image/png").is_some());
    // The part the adapter names, where it names one.
    let named = router(
        echo.port,
        "image",
        &[Route::ImagesEdits],
        json!({ "kind": "passthrough", "request_pre": ["image_to_png"],
                "media_parts": { "images_edits": { "image_to_png": "mask" } } }),
    );
    let body = form("mask", &fixture("gradient.bmp"), &[]);
    let sent = ask(&named, Route::ImagesEdits, &body, &form_type()).echoed();
    assert!(find(&sent, b"\x89PNG\r\n\x1a\n").is_some());
}
