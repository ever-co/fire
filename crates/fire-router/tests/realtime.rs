// SPDX-License-Identifier: Apache-2.0
//! A realtime session through the stand-in engine (spec F11 §11.9, A-F11-27; D-F11-48,
//! D-F11-108 … D-F11-114).
//!
//! The client is the test's: its frames are queued before the session and handed to the router
//! as it reads, and everything the router writes to it is kept.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use fire_router::{
    Backend, BackendState, Backends, ClientSocket, ClientStream, Limits, RealtimeClient,
    RealtimeRequest, Router, Target,
};
use fire_standin_engine::{KEY_ENV, Listening, SERVED_PREFIX, binary};
use fire_state::SecretValue;
use fire_types::endpoint::{ActiveConfig, ActiveSlot, AnswerSource};
use fire_types::ids::KbRef;
use fire_types::{MachineId, RunId, SCHEMA_VERSION, ServiceId, Timestamp};
use serde_json::{Value, json};

const SECRET: &str = "the-engines-own-secret-of-this-test";
/// RFC 6455's own example key, and its accept.
const KEY: &str = "dGhlIHNhbXBsZSBub25jZQ==";
const ACCEPT: &str = "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=";

struct Engine {
    _process: Listening,
    port: u16,
}

fn engine() -> Engine {
    let mut command = Command::new(binary());
    command
        .args(["--lifetime-s", "120"])
        .env(KEY_ENV, SECRET)
        .stderr(Stdio::null());
    let process = Listening::start(command);
    let port = process.port();
    Engine {
        _process: process,
        port,
    }
}

/// A client of the test's own: the frames it sends, then — when told — its close.
#[derive(Default)]
struct Client {
    status: Option<u16>,
    opened: Option<(String, Option<String>)>,
    body: Vec<u8>,
    /// What it sends, a piece at a time.
    sends: VecDeque<Vec<u8>>,
    /// What it got after the opening.
    got: Vec<u8>,
    /// Told when the opening was answered.
    opened_tx: Option<mpsc::Sender<()>>,
    /// Once its sends are out, it waits for this many bytes before it goes on.
    wait_for: usize,
    /// It goes away once its sends are out and what it waited for came.
    leaves: bool,
}

impl ClientStream for Client {
    fn begin(&mut self, status: u16, _: &[(&str, &str)], _: Option<u64>) -> io::Result<()> {
        self.status = Some(status);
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

impl ClientSocket for Client {
    fn read(&mut self, buffer: &mut [u8], _wait: Duration) -> io::Result<Option<usize>> {
        if self.got.len() < self.wait_for {
            std::thread::yield_now();
            return Ok(None);
        }
        match self.sends.pop_front() {
            Some(piece) => {
                buffer[..piece.len()].copy_from_slice(&piece);
                Ok(Some(piece.len()))
            }
            None if self.leaves => Ok(Some(0)),
            None => {
                std::thread::yield_now();
                Ok(None)
            }
        }
    }

    fn send(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.got.extend_from_slice(bytes);
        Ok(())
    }
}

impl RealtimeClient for Client {
    fn open(&mut self, accept: &str, protocol: Option<&str>) -> io::Result<()> {
        self.status = Some(101);
        self.opened = Some((accept.to_owned(), protocol.map(str::to_owned)));
        if let Some(opened) = self.opened_tx.take() {
            let _ = opened.send(());
        }
        Ok(())
    }
}

impl Client {
    fn document(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

#[derive(Default)]
struct Fixed(Mutex<BTreeMap<ServiceId, Backend>>);

impl Backends for Fixed {
    fn lookup(&self, service: ServiceId) -> Option<Backend> {
        self.0.lock().unwrap().get(&service).cloned()
    }
}

fn router(port: u16, max_sessions: Option<u32>, limits: Limits) -> Router {
    let mut adapter = json!({
        "kind": "ws_proxy", "routes": ["realtime"], "path_prefix": SERVED_PREFIX
    });
    if let Some(most) = max_sessions {
        adapter["max_sessions"] = json!(most);
    }
    let backend = Backend {
        state: BackendState::Ready,
        target: Some(Target {
            port,
            secret: Some(SecretValue::new(SECRET)),
        }),
        api: serde_json::from_value(
            json!({ "adapter": "ws_proxy", "routes": ["realtime"], "auth": "bearer" }),
        )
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
            slot: "realtime".to_owned(),
            engine: KbRef::from("engine.standin"),
            model: KbRef::from("model.voice"),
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
    Router::new(Some(active), Arc::new(backends), limits)
}

fn open(router: &Router, client: &mut Client, protocols: Option<&str>) {
    router.realtime(
        &RealtimeRequest {
            key_id: None,
            model: "model.voice",
            key: KEY,
            protocols,
        },
        client,
    );
}

/// A client's frame: masked, as every client's is.
fn masked(opcode: u8, payload: &[u8], mask: [u8; 4]) -> Vec<u8> {
    let mut frame = vec![0x80 | opcode];
    assert!(payload.len() < 126);
    #[allow(clippy::cast_possible_truncation)]
    frame.push(0x80 | payload.len() as u8);
    frame.extend_from_slice(&mask);
    frame.extend(
        payload
            .iter()
            .zip(mask.iter().cycle())
            .map(|(byte, key)| byte ^ key),
    );
    frame
}

/// The frames in `bytes`: each one's first byte and its payload, unmasked.
fn frames(mut bytes: &[u8]) -> Vec<(u8, Vec<u8>)> {
    let mut found = Vec::new();
    while bytes.len() >= 2 {
        let (first, second) = (bytes[0], bytes[1]);
        let (length, mut at) = match second & 0x7F {
            126 => (usize::from(u16::from_be_bytes([bytes[2], bytes[3]])), 4),
            short => (usize::from(short), 2),
        };
        let mask = (second & 0x80 != 0).then(|| {
            let mask = [bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]];
            at += 4;
            mask
        });
        let mut payload = bytes[at..at + length].to_vec();
        if let Some(mask) = mask {
            for (byte, key) in payload.iter_mut().zip(mask.iter().cycle()) {
                *byte ^= key;
            }
        }
        found.push((first, payload));
        bytes = &bytes[at + length..];
    }
    found
}

#[test]
fn frames_cross_both_ways_byte_for_byte() {
    let engine = engine();
    let sessions = router(engine.port, None, Limits::default());
    let first = masked(0x1, b"hello, engine", [1, 2, 3, 4]);
    let second = masked(0x2, &[0, 255, 7], [9, 8, 7, 6]);
    let close = masked(0x8, &1000_u16.to_be_bytes(), [5, 5, 5, 5]);
    let mut client = Client {
        sends: VecDeque::from([first.clone(), second.clone()]),
        ..Client::default()
    };
    // The session runs until both sides closed: the client's close goes once the two echoes
    // are back.
    client.sends.push_back(close);
    client.wait_for = 0;
    open(&sessions, &mut client, Some("one, two"));

    let (accept, protocol) = client.opened.clone().expect("the client got its 101");
    assert_eq!(accept, ACCEPT);
    assert_eq!(
        protocol.as_deref(),
        Some("one"),
        "the engine's choice of the offer"
    );
    let got = frames(&client.got);
    // A ping, two fragments of each echo, the engine's close.
    assert_eq!(got[0], (0x89, Vec::new()));
    let echoed: Vec<u8> = got[1..3]
        .iter()
        .flat_map(|(_, part)| part.clone())
        .collect();
    assert_eq!(
        echoed, first,
        "the engine got the client's frame byte for byte"
    );
    assert_eq!((got[1].0, got[2].0), (0x02, 0x80));
    let echoed: Vec<u8> = got[3..5]
        .iter()
        .flat_map(|(_, part)| part.clone())
        .collect();
    assert_eq!(echoed, second);
    assert_eq!(got.last().unwrap().0, 0x88);

    // One timing: its bytes each way, and no token count.
    let timing = sessions.timings().pop().unwrap();
    assert_eq!(timing.status, 101);
    assert_eq!(timing.source, AnswerSource::Engine);
    assert_eq!(
        timing.request_bytes,
        (first.len() + second.len() + 8) as u64
    );
    assert_eq!(timing.response_bytes, client.got.len() as u64);
    assert_eq!(
        (timing.prompt_tokens, timing.completion_tokens),
        (None, None)
    );
}

#[test]
fn an_extension_is_stripped_on_both_sides() {
    // The stand-in engine refuses an opening that offers an extension: the router offers none
    // (the server never hands it the client's), and answers the client with none.
    let engine = engine();
    let sessions = router(engine.port, None, Limits::default());
    let mut client = Client {
        sends: VecDeque::from([masked(0x8, &1000_u16.to_be_bytes(), [1, 1, 1, 1])]),
        ..Client::default()
    };
    open(&sessions, &mut client, None);
    assert_eq!(client.status, Some(101));
    assert_eq!(client.opened.unwrap().1, None);
}

#[test]
fn one_session_past_max_sessions_is_refused() {
    let engine = engine();
    // The first session idles out on its own: the test's bound is short.
    let limits = Limits {
        ws_idle: Duration::from_secs(1),
        ..Limits::default()
    };
    let sessions = router(engine.port, Some(1), limits);
    let (opened, is_open) = mpsc::channel();
    std::thread::scope(|scope| {
        let first = scope.spawn(|| {
            let mut client = Client {
                opened_tx: Some(opened),
                ..Client::default()
            };
            open(&sessions, &mut client, None);
            client
        });
        // The event: the first session's opening was answered.
        is_open.recv_timeout(Duration::from_secs(60)).unwrap();
        let mut second = Client::default();
        open(&sessions, &mut second, None);
        assert_eq!(second.status, Some(503));
        assert_eq!(second.document()["error"]["reason"], "TOO_MANY_SESSIONS");
        let first = first.join().unwrap();
        assert_eq!(first.status, Some(101));
    });
    // Once it ended, its place is free again.
    let mut third = Client {
        sends: VecDeque::from([masked(0x8, &1000_u16.to_be_bytes(), [1, 1, 1, 1])]),
        ..Client::default()
    };
    open(&sessions, &mut third, None);
    assert_eq!(third.status, Some(101));
}

#[test]
fn a_frame_too_large_closes_the_session_with_its_status() {
    let engine = engine();
    let limits = Limits {
        max_frame_bytes: 16,
        ..Limits::default()
    };
    let sessions = router(engine.port, None, limits);
    let mut client = Client {
        sends: VecDeque::from([masked(0x2, &[7; 40], [1, 2, 3, 4])]),
        ..Client::default()
    };
    open(&sessions, &mut client, None);
    let got = frames(&client.got);
    let close = got.last().unwrap();
    assert_eq!(close.0, 0x88);
    assert_eq!(close.1, 1009_u16.to_be_bytes());
}

#[test]
fn a_frame_too_large_sends_nothing_of_its_header_however_it_arrives() {
    // D-F11-117: a frame too large whose header arrives in two reads. Not one byte of it
    // crosses — so the close Fire sends the engine in its place is read as a close — and the
    // client is sent Fire's close and nothing else. (That a whole frame read with it crosses
    // is `ws`'s own test.)
    let engine = engine();
    let limits = Limits {
        max_frame_bytes: 16,
        ..Limits::default()
    };
    let sessions = router(engine.port, None, limits);
    let mut client = Client {
        // Masked, a 16-bit length (`0x7E`) of 40, its mask.
        sends: VecDeque::from([vec![0x82, 0x80 | 0x7E], vec![0, 40, 9, 9, 9, 9]]),
        ..Client::default()
    };
    open(&sessions, &mut client, None);
    assert_eq!(client.got, [0x88, 2, 0x03, 0xF1]);
    let timing = sessions.timings().pop().unwrap();
    assert_eq!(
        timing.request_bytes, 0,
        "nothing of the refused frame crossed"
    );
}

#[test]
fn an_idle_session_is_closed_with_its_status() {
    let engine = engine();
    let limits = Limits {
        ws_idle: Duration::from_millis(200),
        ..Limits::default()
    };
    let sessions = router(engine.port, None, limits);
    let mut client = Client::default();
    open(&sessions, &mut client, None);
    let close = frames(&client.got).pop().unwrap();
    assert_eq!((close.0, close.1), (0x88, 1001_u16.to_be_bytes().to_vec()));
}
