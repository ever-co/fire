// SPDX-License-Identifier: Apache-2.0
//! The model endpoint mounted on the server's socket (spec F12, D-F12-32 to D-F12-37; spec
//! F11, A-F11-1, A-F11-2, A-F11-5, A-F11-16), over real connections carrying exactly the
//! bytes the test wrote.
//!
//! The engine is the stand-in engine, started by the test on `127.0.0.1` at a port the system
//! chose and ended through the handle the test holds; the router reaches it through a
//! `Backends` of the test's own. What `fire serve` adds — the supervisor that starts and
//! watches the engine — is tested where it lives, in the command.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fire_router::keys::{self, RunKey};
use fire_router::{Backend, BackendState, Backends, Router, Target};
use fire_server::{DataPlane, RequestLog, RequestSummary, Server, ServerConfig, ServerHandle};
use fire_standin_engine::{KEY_ENV, Listening, SERVED_ANSWER, SERVED_PREFIX, binary};
use fire_state::{SecretValue, StateDir, StateLock};
use fire_types::endpoint::{ActiveConfig, ActiveSlot};
use fire_types::ids::KbRef;
use fire_types::{MachineId, RunId, SCHEMA_VERSION, ServiceId, Timestamp};
use serde_json::json;
use support::{
    Reply, admin_token, build, call, connect, quick, read_reply, request, send, state_root,
};

const CHAT: &str = "/v1/chat/completions";
const MODELS: &str = "/v1/models";
const STATUS: &str = "/fire/v1/status";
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

/// A router over one configured model whose instance is `backend`; `None`: nothing is set up.
fn router(backend: Option<Backend>, limits: fire_router::Limits) -> Arc<Router> {
    let Some(backend) = backend else {
        return Arc::new(Router::new(None, Arc::new(Fixed::default()), limits));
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
            slot: "text".to_owned(),
            engine: KbRef::from("engine.standin"),
            model: KbRef::from(MODEL),
            artifact: KbRef::from("artifact.standin-model"),
            service_id: service,
            context: Some(4096),
            sequences: 1,
            resident: true,
            knobs: fire_types::tuning::Configuration::new(),
        }],
        devices: Vec::new(),
        residency: None,
    };
    Arc::new(Router::new(Some(active), Arc::new(backends), limits))
}

fn endpoint_limits() -> fire_router::Limits {
    fire_router::Limits {
        client_poll: Duration::from_millis(40),
        ..fire_router::Limits::default()
    }
}

// ── a server with the endpoint mounted ───────────────────────────────────────

struct Mounted {
    root: tempfile::TempDir,
    server: ServerHandle,
    router: Arc<Router>,
    /// A live key of this state root.
    key: String,
    lines: Arc<Mutex<Vec<String>>>,
}

fn mount(router: Arc<Router>, run_key: Option<RunKey>) -> Mounted {
    let root = state_root();
    let key = {
        let lock = StateLock::acquire(root.path(), "test", "0.0.0").unwrap();
        keys::create(&StateDir::new(root.path()), &lock, "a client of this test")
            .unwrap()
            .key
    };
    let lines = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&lines);
    let log: RequestLog = Box::new(move |summary: &RequestSummary| {
        sink.lock().unwrap().push(summary.to_string());
    });
    let server = Server::bind(ServerConfig {
        root: root.path().to_path_buf(),
        port: 0,
        build: build(),
        limits: quick(),
        log: Some(log),
    })
    .unwrap()
    .with_data_plane(DataPlane {
        router: Arc::clone(&router),
        run_key,
        engines: Arc::new(fire_server::NoEngines),
    })
    .spawn()
    .unwrap();
    Mounted {
        root,
        server,
        router,
        key,
        lines,
    }
}

fn over(engine: &Engine) -> Mounted {
    mount(
        router(
            Some(backend(BackendState::Ready, Some(engine.port))),
            endpoint_limits(),
        ),
        None,
    )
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

/// `POST path` with a body, a credential and extra headers.
fn post(
    port: u16,
    path: &str,
    credential: Option<&str>,
    body: &str,
    more: &[(&str, &str)],
) -> Reply {
    send(port, &posting(port, path, credential, body, more))
}

fn posting(
    port: u16,
    path: &str,
    credential: Option<&str>,
    body: &str,
    more: &[(&str, &str)],
) -> Vec<u8> {
    let bearer = credential.map(|credential| format!("Bearer {credential}"));
    let length = body.len().to_string();
    let mut headers = vec![
        ("Content-Type", "application/json"),
        ("Content-Length", length.as_str()),
    ];
    if let Some(bearer) = &bearer {
        headers.push(("Authorization", bearer.as_str()));
    }
    headers.extend_from_slice(more);
    let mut bytes = request("POST", port, path, &headers);
    bytes.extend_from_slice(body.as_bytes());
    bytes
}

// ── serving ──────────────────────────────────────────────────────────────────

#[test]
fn a_completion_answers_with_a_key_as_json_and_as_a_stream() {
    let engine = engine(&[]);
    let mounted = over(&engine);
    let port = mounted.server.port();

    let reply = post(port, CHAT, Some(&mounted.key), &plain(), &[]);
    assert_eq!(reply.status, 200, "{}", reply.head);
    // The engine's bytes, unchanged: the numbers in them are written as no printer would.
    assert_eq!(reply.body, SERVED_ANSWER);
    assert_eq!(reply.header("Fire-Source"), Some("engine"));
    assert_eq!(reply.header("Content-Type"), Some("application/json"));
    assert_eq!(
        reply.header("Content-Length"),
        Some(SERVED_ANSWER.len().to_string().as_str())
    );
    // This server's fixed headers, and nothing of the engine's that was not to cross.
    assert_eq!(reply.header("Cache-Control"), Some("no-store"));
    assert_eq!(reply.header("Connection"), Some("close"));
    assert_eq!(reply.header("X-Content-Type-Options"), Some("nosniff"));
    assert!(
        !reply.has_header_starting("access-control-"),
        "{}",
        reply.head
    );
    assert!(reply.header("Set-Cookie").is_none() && reply.header("Server").is_none());

    let reply = post(port, CHAT, Some(&mounted.key), &streamed(), &[]);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("Content-Type"), Some("text/event-stream"));
    assert_eq!(
        reply.header("Content-Length"),
        None,
        "a stream states no length"
    );
    assert!(
        reply.body.starts_with("data: {\"token\":\"one\"}\n\n"),
        "{}",
        reply.body
    );
    assert!(reply.body.ends_with("data: [DONE]\n\n"), "{}", reply.body);

    let reply = call("GET", port, MODELS, &mounted.key, &[]);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.header("Fire-Source"), Some("router"));
    assert_eq!(reply.json()["data"][0]["id"], MODEL);
    assert_eq!(reply.json()["data"][0]["fire"]["state"], "ready");

    // The key that opened each request is in its timing, and the words are not.
    let timings = mounted.router.timings();
    assert_eq!(timings.len(), 3);
    assert!(timings.iter().all(|timing| timing.key_id.is_some()));
}

#[test]
fn the_data_plane_is_opened_by_a_key_and_nothing_else() {
    let engine = engine(&[]);
    let mounted = over(&engine);
    let port = mounted.server.port();
    let admin = admin_token(mounted.root.path());
    let launch = |admin: &str| {
        call("POST", port, "/fire/v1/launch-tokens", admin, &[]).json()["launch_token"]
            .as_str()
            .unwrap()
            .to_owned()
    };
    let session =
        call("POST", port, "/fire/v1/sessions", &launch(&admin), &[]).json()["session_token"]
            .as_str()
            .unwrap()
            .to_owned();
    // A key that was live and is not any more, and one of the right shape that never was.
    let revoked = {
        let lock = StateLock::acquire(mounted.root.path(), "test", "0.0.0").unwrap();
        let dir = StateDir::new(mounted.root.path());
        let made = keys::create(&dir, &lock, "soon revoked").unwrap();
        assert_eq!(post(port, CHAT, Some(&made.key), &plain(), &[]).status, 200);
        keys::revoke(&dir, &lock, made.key_id).unwrap();
        made.key
    };
    let never = format!("fire_key_{}", "0123456789abcdef".repeat(4));
    let spent = launch(&admin);

    // The control plane's own answer to a credential it does not know.
    let one_answer = call("GET", port, STATUS, "fire_adm_not-the-token", &[]);
    assert_eq!(one_answer.status, 401);
    assert_eq!(one_answer.header("WWW-Authenticate"), Some("Bearer"));

    let refused: Vec<(&str, Option<&str>)> = vec![
        ("the admin token", Some(admin.as_str())),
        ("a session", Some(session.as_str())),
        ("a launch token", Some(spent.as_str())),
        ("a revoked key", Some(revoked.as_str())),
        ("a key that never was", Some(never.as_str())),
        ("an empty credential", Some("")),
        ("no credential", None),
    ];
    for (what, credential) in &refused {
        for reply in [
            post(port, CHAT, *credential, &plain(), &[]),
            match credential {
                Some(credential) => call("GET", port, MODELS, credential, &[]),
                None => send(port, &request("GET", port, MODELS, &[])),
            },
            // A path that does not exist is refused the same way: nothing about the paths of
            // this plane is told to a caller without a key.
            post(port, "/v1/no-such-route", *credential, &plain(), &[]),
        ] {
            assert_eq!(
                reply.raw,
                one_answer.raw,
                "{what}: not the one answer, byte for byte:\n{}",
                String::from_utf8_lossy(&reply.raw)
            );
        }
    }
    // A launch token shown at this plane is spent, as it is wherever it is shown.
    assert_eq!(
        call("POST", port, "/fire/v1/sessions", &spent, &[]).status,
        401
    );

    // And a key opens this plane only: on the control plane it is the same one answer.
    for path in [STATUS, "/fire/v1/launch-tokens", "/fire/v1/events"] {
        assert_eq!(
            call("GET", port, path, &mounted.key, &[]).raw,
            one_answer.raw,
            "{path}"
        );
    }
    // The admin token still opens its own plane, and the key its own.
    assert_eq!(call("GET", port, STATUS, &admin, &[]).status, 200);
    assert_eq!(call("GET", port, MODELS, &mounted.key, &[]).status, 200);
    // Nothing that was refused reached the router: it has the timings of what was served.
    assert!(
        mounted
            .router
            .timings()
            .iter()
            .all(|timing| timing.status == 200)
    );
}

#[test]
fn a_run_opens_the_plane_with_a_key_of_its_own_that_is_in_no_file() {
    let engine = engine(&[]);
    let run = RunKey::new().unwrap();
    let text = run.text().expose().to_owned();
    let mounted = mount(
        router(
            Some(backend(BackendState::Ready, Some(engine.port))),
            endpoint_limits(),
        ),
        Some(run),
    );
    let port = mounted.server.port();
    assert_eq!(post(port, CHAT, Some(&text), &plain(), &[]).status, 200);
    // It has no id, because it is never stored; a stored key beside it has one.
    assert_eq!(mounted.router.timings()[0].key_id, None);
    assert_eq!(
        post(port, CHAT, Some(&mounted.key), &plain(), &[]).status,
        200
    );
    assert!(mounted.router.timings()[1].key_id.is_some());
    let stored = std::fs::read_to_string(mounted.root.path().join("keys.json")).unwrap();
    assert!(!stored.contains(&text) && !stored.contains(text.trim_start_matches("fire_key_")));
}

#[test]
fn a_body_is_never_read_for_a_wrong_key_and_is_read_last_for_a_right_one() {
    let engine = engine(&[]);
    let mounted = over(&engine);
    let port = mounted.server.port();

    // Headers that promise four mebibytes, and no body at all. Without a key the answer
    // comes at once: the server did not wait for a byte of it.
    let promise = |credential: &str| {
        request(
            "POST",
            port,
            CHAT,
            &[
                ("Authorization", &format!("Bearer {credential}")),
                ("Content-Type", "application/json"),
                ("Content-Length", "4194304"),
            ],
        )
    };
    let began = Instant::now();
    let mut stream = connect(port);
    stream.write_all(&promise("fire_key_wrong")).unwrap();
    let reply = read_reply(&mut stream);
    assert_eq!(reply.status, 401);
    // A server that waited for the body would answer at its deadline, half a minute on: half
    // of that is "at once" with room for a crowded machine.
    assert!(
        began.elapsed() < endpoint_limits().body_deadline / 2,
        "{:?}",
        began.elapsed()
    );

    // With a key the server waits for the body it was promised, and gives up at its deadline.
    let short = fire_router::Limits {
        body_deadline: Duration::from_millis(400),
        ..endpoint_limits()
    };
    let waiting = mount(
        router(Some(backend(BackendState::Ready, Some(engine.port))), short),
        None,
    );
    let port = waiting.server.port();
    let began = Instant::now();
    let mut stream = connect(port);
    stream
        .write_all(&request(
            "POST",
            port,
            CHAT,
            &[
                ("Authorization", &format!("Bearer {}", waiting.key)),
                ("Content-Length", "4194304"),
            ],
        ))
        .unwrap();
    let reply = read_reply(&mut stream);
    assert_eq!(
        (reply.status, reply.reason().as_str()),
        (408, "REQUEST_TIMEOUT")
    );
    assert!(began.elapsed() >= Duration::from_millis(400));

    // A body that arrives in two pieces, the first with the headers, is put together.
    let body = plain();
    let (first, second) = body.split_at(10);
    let mut bytes = request(
        "POST",
        port,
        CHAT,
        &[
            ("Authorization", &format!("Bearer {}", waiting.key)),
            ("Content-Type", "application/json"),
            ("Content-Length", &body.len().to_string()),
        ],
    );
    bytes.extend_from_slice(first.as_bytes());
    let mut stream = connect(port);
    stream.write_all(&bytes).unwrap();
    std::thread::sleep(Duration::from_millis(100));
    stream.write_all(second.as_bytes()).unwrap();
    assert_eq!(read_reply(&mut stream).body, SERVED_ANSWER);
}

// ── every route of the table (spec F11 §11, A-F11-21, A-F11-22) ─────────────

/// Every path of the table, with every method it takes, is the one `401` without a key — the
/// bytes of M3's answer — and a form is judged from its header before a byte of it is read.
#[test]
fn every_route_without_a_key_is_the_one_401_and_a_form_is_judged_from_its_header() {
    let engine = engine(&[]);
    let mounted = over(&engine);
    let port = mounted.server.port();
    let one = post(port, CHAT, None, &plain(), &[]);
    assert_eq!(one.status, 401);
    let job = "job_01JD3W5N8Q0000000000000009";
    for route in fire_types::endpoint::Route::ALL {
        for row in route.paths() {
            let path = row.path.replace("{job_id}", job);
            let reply = send(
                port,
                &request(row.method.as_str(), port, &path, &[("Content-Length", "0")]),
            );
            assert_eq!(reply.status, 401, "{} {path}", row.method.as_str());
            assert_eq!(reply.body, one.body, "{} {path}", row.method.as_str());
        }
    }

    let key = format!("Bearer {}", mounted.key);
    let promise = |path: &str, kind: &str, length: &str| {
        let began = Instant::now();
        let mut stream = connect(port);
        stream
            .write_all(&request(
                "POST",
                port,
                path,
                &[
                    ("Authorization", key.as_str()),
                    ("Content-Type", kind),
                    ("Content-Length", length),
                ],
            ))
            .unwrap();
        let reply = read_reply(&mut stream);
        // Answered from the header: a server that waited for the body would answer at its
        // deadline.
        assert!(began.elapsed() < endpoint_limits().body_deadline / 2);
        reply
    };
    let form = "multipart/form-data; boundary=fire-test-boundary";
    let transcriptions = "/v1/audio/transcriptions";
    // A JSON body on a form route.
    let reply = promise(transcriptions, "application/json", "4194304");
    assert_eq!(
        (reply.status, reply.reason()),
        (415, "MEDIA_TYPE_NOT_ALLOWED".to_owned())
    );
    // A boundary the standard does not allow.
    let long = format!("multipart/form-data; boundary={}", "b".repeat(71));
    let reply = promise(transcriptions, &long, "4194304");
    assert_eq!(
        (reply.status, reply.reason()),
        (400, "MULTIPART_INVALID".to_owned())
    );
    // A form one byte over its bound, and one byte under is waited for.
    let most = endpoint_limits().max_upload_bytes;
    let reply = promise(transcriptions, form, &(most + 1).to_string());
    assert_eq!(
        (reply.status, reply.reason()),
        (413, "BODY_TOO_LARGE".to_owned())
    );
    // A JSON route keeps its own bound.
    let reply = promise(
        "/v1/embeddings",
        "application/json",
        &(endpoint_limits().max_body_bytes + 1).to_string(),
    );
    assert_eq!(
        (reply.status, reply.reason()),
        (413, "BODY_TOO_LARGE".to_owned())
    );

    // A path of the table with a method it does not take says which it does.
    let wrong = |method: &str, path: &str| {
        send(
            port,
            &request(
                method,
                port,
                path,
                &[("Authorization", key.as_str()), ("Content-Length", "0")],
            ),
        )
    };
    let reply = wrong("GET", "/v1/embeddings");
    assert_eq!((reply.status, reply.header("Allow")), (405, Some("POST")));
    let reply = wrong("POST", &format!("/v1/videos/{job}"));
    assert_eq!(
        (reply.status, reply.header("Allow")),
        (405, Some("GET, DELETE"))
    );
    // A job's path with a key: no job can have been made yet, for any key.
    let reply = wrong("GET", &format!("/v1/videos/{job}"));
    assert_eq!(
        (reply.status, reply.reason()),
        (404, "JOB_NOT_FOUND".to_owned())
    );
    // The log writes the table's path, never the client's: no job's id is in it.
    let lines = mounted.lines.lock().unwrap().clone();
    assert!(
        lines
            .iter()
            .any(|line| line.contains("/v1/videos/{job_id}")),
        "{lines:#?}"
    );
    assert!(lines.iter().all(|line| !line.contains(job)), "{lines:#?}");
}

/// Spec F11, A-F11-26 on the socket: a job is made at once, run on a thread the server gives
/// it, followed by its document, fetched, and deleted — by the key that made it.
#[test]
fn a_job_is_made_followed_fetched_and_deleted_over_the_socket() {
    use fire_standin_engine::{JOB_ID_AT, JOB_STATE_AT, JOBS_PATH};
    let engine = engine(&["--job-polls", "2", "--job-output-bytes", "300"]);
    let video = Backend {
        state: BackendState::Ready,
        target: Some(Target {
            port: engine.port,
            secret: Some(SecretValue::new(SECRET)),
        }),
        api: serde_json::from_value(
            json!({ "adapter": "submit_poll_fetch", "routes": ["videos"], "auth": "bearer" }),
        )
        .unwrap(),
        adapter: Some(
            serde_json::from_value(json!({
                "kind": "submit_poll_fetch", "routes": ["videos"],
                "jobs": {
                    "submit": JOBS_PATH,
                    "status": format!("{JOBS_PATH}/{{id}}"),
                    "result": format!("{JOBS_PATH}/{{id}}/result"),
                    "id_at": JOB_ID_AT,
                    "done_when": { "path": JOB_STATE_AT, "eq": "done" },
                    "failed_when": { "path": JOB_STATE_AT, "eq": "failed" }
                }
            }))
            .unwrap(),
        ),
    };
    let service = ServiceId::generate();
    let backends = Fixed::default();
    backends.0.lock().unwrap().insert(service, video);
    let active = ActiveConfig {
        schema_version: SCHEMA_VERSION,
        machine_id: MachineId::generate(),
        run_id: RunId::generate(),
        kb_release: 7,
        at: Timestamp::now(),
        slots: vec![ActiveSlot {
            slot: "video".to_owned(),
            engine: KbRef::from("engine.standin"),
            model: KbRef::from("model.video"),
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
    let jobs_root = tempfile::tempdir().unwrap();
    let limits = fire_router::Limits {
        job_poll: Duration::from_millis(10),
        job_poll_max: Duration::from_millis(20),
        ..endpoint_limits()
    };
    let router =
        Arc::new(Router::new(Some(active), Arc::new(backends), limits).with_jobs(jobs_root.path()));
    let mounted = mount(router, None);
    let port = mounted.server.port();
    let key = mounted.key.clone();

    let made = post(
        port,
        "/v1/videos",
        Some(&key),
        r#"{"model":"model.video","prompt":"a short clip"}"#,
        &[],
    );
    assert_eq!(made.status, 200, "{}", made.body);
    assert_eq!(made.json()["status"], "queued");
    let job = made.json()["id"].as_str().unwrap().to_owned();
    let path = format!("/v1/videos/{job}");

    // The event: its document says it is done. The server ran it on a thread of its own.
    let until = Instant::now() + Duration::from_secs(60);
    loop {
        let document = call("GET", port, &path, &key, &[]).json();
        if document["status"] == "done" {
            break;
        }
        assert_ne!(document["status"], "failed", "{document}");
        assert!(Instant::now() < until, "the job never ended: {document}");
    }
    let output = call("GET", port, &format!("{path}/content"), &key, &[]);
    assert_eq!(output.status, 200);
    assert_eq!(output.header("Content-Type"), Some("video/mp4"));
    assert_eq!(output.raw.len() - output.head.len() - 4, 300);

    assert_eq!(call("DELETE", port, &path, &key, &[]).status, 200);
    let gone = call("GET", port, &path, &key, &[]);
    assert_eq!(
        (gone.status, gone.reason()),
        (404, "JOB_NOT_FOUND".to_owned())
    );
}

/// Spec F11, A-F11-27 and F12 `AR-F12-M6-4` on the socket: an opening with a key and the model
/// as the query's one parameter becomes a session, its offered extension reaching nothing; a
/// page of another origin, a second parameter, a credential in the address or among the
/// sub-protocols offered (D-F11-116) and a request that is no opening are refused before
/// anything is opened.
#[test]
// One session, from its opening to its close, then the refusals: read in the order they happen.
#[allow(clippy::too_many_lines)]
fn a_realtime_session_opens_over_the_socket_and_a_page_is_refused() {
    let engine = engine(&[]);
    let voice = Backend {
        state: BackendState::Ready,
        target: Some(Target {
            port: engine.port,
            secret: Some(SecretValue::new(SECRET)),
        }),
        api: serde_json::from_value(
            json!({ "adapter": "ws_proxy", "routes": ["realtime"], "auth": "bearer" }),
        )
        .unwrap(),
        adapter: Some(
            serde_json::from_value(json!({
                "kind": "ws_proxy", "routes": ["realtime"], "path_prefix": SERVED_PREFIX
            }))
            .unwrap(),
        ),
    };
    let service = ServiceId::generate();
    let backends = Fixed::default();
    backends.0.lock().unwrap().insert(service, voice);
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
    let router = Arc::new(Router::new(
        Some(active),
        Arc::new(backends),
        endpoint_limits(),
    ));
    let mounted = mount(router, None);
    let port = mounted.server.port();
    let bearer = format!("Bearer {}", mounted.key);
    let opening = |query: &str, more: &[(&str, &str)]| {
        let mut headers = vec![
            ("Authorization", bearer.as_str()),
            ("Upgrade", "websocket"),
            ("Connection", "keep-alive, Upgrade"),
            ("Sec-WebSocket-Version", "13"),
            ("Sec-WebSocket-Key", "dGhlIHNhbXBsZSBub25jZQ=="),
        ];
        headers.extend_from_slice(more);
        request("GET", port, &format!("/v1/realtime{query}"), &headers)
    };

    // A session: the 101, the accept of the client's key, the engine's choice of sub-protocol,
    // and no extension — the stand-in engine refuses an opening that offers one.
    let mut stream = connect(port);
    stream
        .write_all(&opening(
            "?model=model.voice",
            &[
                ("Sec-WebSocket-Protocol", "one, two"),
                ("Sec-WebSocket-Extensions", "permessage-deflate"),
            ],
        ))
        .unwrap();
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        stream.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    let head = String::from_utf8(head).unwrap().to_ascii_lowercase();
    assert!(head.starts_with("http/1.1 101"), "{head}");
    assert!(
        head.contains("sec-websocket-accept: s3pplmbitxaq9kygzzhzrbk+xoo="),
        "{head}"
    );
    assert!(head.contains("sec-websocket-protocol: one"), "{head}");
    assert!(!head.contains("extensions"), "{head}");
    // A frame crosses and comes back: a ping, then the frame's own bytes in two fragments.
    let frame = [0x81, 0x82, 1, 2, 3, 4, b'h' ^ 1, b'i' ^ 2];
    stream.write_all(&frame).unwrap();
    let mut echoed = vec![0_u8; 2 + 2 + 4 + 2 + 4];
    stream.read_exact(&mut echoed).unwrap();
    assert_eq!(&echoed[..2], [0x89, 0]);
    assert_eq!([&echoed[4..8], &echoed[10..14]].concat(), frame);
    // The client's close, and the engine's.
    stream
        .write_all(&[0x88, 0x82, 0, 0, 0, 0, 0x03, 0xE8])
        .unwrap();
    let mut close = [0_u8; 4];
    stream.read_exact(&mut close).unwrap();
    assert_eq!(close, [0x88, 2, 0x03, 0xE8]);
    drop(stream);

    // Refused before anything is opened.
    for (refused, why) in [
        (
            send(
                port,
                &opening(
                    "?model=model.voice",
                    &[("Origin", "https://a-page.example")],
                ),
            ),
            "a page of another origin",
        ),
        (
            send(port, &opening("?model=model.voice&x=1", &[])),
            "a second parameter",
        ),
        (
            send(
                port,
                &opening(&format!("?model=model.voice&key={}", mounted.key), &[]),
            ),
            "a credential in the address",
        ),
        (
            send(
                port,
                &opening(
                    "?model=model.voice",
                    &[(
                        "Sec-WebSocket-Protocol",
                        &format!("realtime, {}", mounted.key),
                    )],
                ),
            ),
            "a credential among the sub-protocols, which would be handed to the engine",
        ),
        (
            send(
                port,
                &request(
                    "GET",
                    port,
                    "/v1/realtime?model=model.voice",
                    &[("Authorization", bearer.as_str())],
                ),
            ),
            "no opening",
        ),
    ] {
        assert_ne!(refused.status, 101, "{why}");
        assert!(refused.status >= 400, "{why}: {}", refused.status);
    }
}

// ── the control plane's refusals hold on this plane ──────────────────────────

#[test]
fn f12s_refusals_hold_on_this_plane() {
    let engine = engine(&[]);
    let mounted = over(&engine);
    let port = mounted.server.port();
    let key = mounted.key.as_str();
    let refusal = |reply: &Reply| (reply.status, reply.reason());

    // A request relayed by another page, whatever key it carries.
    let reply = post(
        port,
        CHAT,
        Some(key),
        &plain(),
        &[("Origin", "https://elsewhere.example")],
    );
    assert_eq!(refusal(&reply), (403, "ORIGIN_NOT_ALLOWED".to_owned()));
    let reply = post(
        port,
        CHAT,
        Some(key),
        &plain(),
        &[("Sec-Fetch-Site", "cross-site")],
    );
    assert_eq!(reply.status, 403);
    let reply = post(
        port,
        CHAT,
        Some(key),
        &plain(),
        &[("Host", "elsewhere.example")],
    );
    assert_eq!(refusal(&reply), (403, "HOST_NOT_ALLOWED".to_owned()));
    // A preflight gets no grant: there is no cross-origin access to this plane either.
    let reply = send(
        port,
        &request(
            "OPTIONS",
            port,
            CHAT,
            &[("Origin", "https://elsewhere.example")],
        ),
    );
    assert!(reply.status >= 400 && !reply.has_header_starting("access-control-"));

    // A credential in the address, a key included, beside a valid header.
    let address = format!("{MODELS}?key={key}");
    let reply = call("GET", port, &address, key, &[]);
    assert_eq!(refusal(&reply), (400, "CREDENTIAL_IN_URL".to_owned()));

    // A body that states no length, and one that comes in chunks.
    let reply = call(
        "POST",
        port,
        CHAT,
        key,
        &[("Content-Type", "application/json")],
    );
    assert_eq!(refusal(&reply), (400, "LENGTH_REQUIRED".to_owned()));
    assert_eq!(reply.json()["error"]["type"], "invalid_request_error");
    assert_eq!(reply.header("Fire-Source"), Some("router"));
    let reply = call("POST", port, CHAT, key, &[("Transfer-Encoding", "chunked")]);
    assert_eq!(refusal(&reply), (413, "BODY_TOO_LARGE".to_owned()));

    // A body that is too large, judged from the header alone: none of it was sent.
    let reply = call("POST", port, CHAT, key, &[("Content-Length", "8388609")]);
    assert_eq!(refusal(&reply), (413, "BODY_TOO_LARGE".to_owned()));
    assert_eq!(reply.json()["error"]["type"], "invalid_request_error");
    // A body where the route takes none is the control plane's refusal.
    let reply = call("GET", port, MODELS, key, &[("Content-Length", "2")]);
    assert_eq!(refusal(&reply), (413, "BODY_TOO_LARGE".to_owned()));

    // An over-long header block.
    let long = "x".repeat(16 * 1024);
    let reply = call("GET", port, MODELS, key, &[("X-Long", &long)]);
    assert_eq!(refusal(&reply), (431, "HEADERS_TOO_LARGE".to_owned()));

    // The method, with the one the path does answer; a query; a path that is not served.
    let reply = call("GET", port, CHAT, key, &[]);
    assert_eq!(refusal(&reply), (405, "METHOD_NOT_ALLOWED".to_owned()));
    assert_eq!(reply.header("Allow"), Some("POST"));
    let reply = post(port, MODELS, Some(key), "", &[]);
    assert_eq!(reply.header("Allow"), Some("GET"));
    let reply = call("GET", port, &format!("{MODELS}?page=2"), key, &[]);
    assert_eq!(refusal(&reply), (400, "QUERY_NOT_ALLOWED".to_owned()));
    // Every route of the table is a path of this plane now (spec F11, D-F11-80): one asked with
    // another method says which it takes, as M3's two did.
    let reply = call("GET", port, "/v1/embeddings", key, &[]);
    assert_eq!(reply.status, 405);
    assert_eq!(reply.header("Allow"), Some("POST"));
    for path in [
        "/v1",
        "/v1/",
        "/v1/embedding",
        "/v1/chat/completions/",
        "/v1/Models",
    ] {
        let reply = call("GET", port, path, key, &[]);
        assert_eq!(
            refusal(&reply),
            (404, "ROUTE_NOT_SERVED".to_owned()),
            "{path}"
        );
        assert_eq!(reply.json()["error"]["type"], "not_found_error");
    }
    // A path that only begins like this plane's is the control plane's, and not found there.
    assert_eq!(call("GET", port, "/v1x/models", key, &[]).status, 401);

    // No answer of any kind grants another origin access.
    for line in mounted.lines.lock().unwrap().iter() {
        assert!(!line.contains("access-control"), "{line}");
    }
}

// ── honest answers, over the socket ──────────────────────────────────────────

#[test]
fn when_no_engine_can_serve_the_answer_is_fires_own_document() {
    let nothing = mount(router(None, endpoint_limits()), None);
    let reply = post(
        nothing.server.port(),
        CHAT,
        Some(&nothing.key),
        &plain(),
        &[],
    );
    assert_eq!(
        (reply.status, reply.reason().as_str()),
        (503, "NOT_CONFIGURED")
    );
    assert_eq!(reply.header("Fire-Source"), Some("router"));
    assert_eq!(reply.header("Retry-After"), None);
    let list = call("GET", nothing.server.port(), MODELS, &nothing.key, &[]);
    assert_eq!(list.json(), json!({ "object": "list", "data": [] }));

    for (state, reason, code, retry) in [
        (
            BackendState::Starting,
            "STARTING",
            "engine_unavailable",
            Some("5"),
        ),
        (
            BackendState::Restarting,
            "RESTARTING",
            "engine_unavailable",
            Some("5"),
        ),
        (
            BackendState::NotRunning,
            "NOT_RUNNING",
            "engine_unavailable",
            None,
        ),
        (BackendState::Degraded, "DEGRADED", "engine_degraded", None),
    ] {
        let mounted = mount(router(Some(backend(state, None)), endpoint_limits()), None);
        let reply = post(
            mounted.server.port(),
            CHAT,
            Some(&mounted.key),
            &plain(),
            &[],
        );
        assert_eq!((reply.status, reply.reason().as_str()), (503, reason));
        assert_eq!(reply.code(), code);
        assert_eq!(reply.header("Retry-After"), retry, "{reason}");
        assert_eq!(reply.json()["error"]["type"], "service_unavailable_error");
    }

    // An engine that is said to be ready and is not there: Fire's document, not a reset.
    let nobody = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let mounted = mount(
        router(
            Some(backend(BackendState::Ready, Some(nobody))),
            endpoint_limits(),
        ),
        None,
    );
    let reply = post(
        mounted.server.port(),
        CHAT,
        Some(&mounted.key),
        &plain(),
        &[],
    );
    assert_eq!(
        (reply.status, reply.reason().as_str()),
        (502, "UPSTREAM_CLOSED")
    );
    // No answer of this plane says where the engine is.
    assert!(!String::from_utf8_lossy(&reply.raw).contains(&nobody.to_string()));
}

#[test]
fn an_engine_that_ends_in_the_middle_of_a_stream_ends_without_its_marker() {
    let engine = engine(&["--close-mid-stream"]);
    let mounted = over(&engine);
    let reply = post(
        mounted.server.port(),
        CHAT,
        Some(&mounted.key),
        &streamed(),
        &[],
    );
    assert_eq!(reply.status, 200);
    let (first, last) = reply.body.split_once("\n\n").unwrap();
    assert_eq!(first, "data: {\"token\":\"one\"}");
    let document: serde_json::Value =
        serde_json::from_str(last.trim_end().strip_prefix("data: ").unwrap()).unwrap();
    assert_eq!(document["error"]["reason"], "UPSTREAM_CLOSED");
    assert!(!reply.body.contains("[DONE]"));
}

#[test]
fn a_client_that_goes_away_ends_the_upstream_request_and_the_queue_is_bounded() {
    // A stream that would take two minutes, its events half a minute apart, on an engine with
    // one sequence and no room to wait.
    let engine = engine(&["--stream-gap-ms", "30000"]);
    let no_wait = fire_router::Limits {
        queue_len: 0,
        ..endpoint_limits()
    };
    let mounted = mount(
        router(
            Some(backend(BackendState::Ready, Some(engine.port))),
            no_wait,
        ),
        None,
    );
    let port = mounted.server.port();
    let mut stream = connect(port);
    stream
        .write_all(&posting(port, CHAT, Some(&mounted.key), &streamed(), &[]))
        .unwrap();
    let mut seen = Vec::new();
    let mut chunk = [0_u8; 1024];
    while !String::from_utf8_lossy(&seen).contains("\"one\"") {
        let read = stream.read(&mut chunk).unwrap();
        assert!(read > 0, "the stream ended before its first event");
        seen.extend_from_slice(&chunk[..read]);
    }

    // While it streams, the one sequence is busy and nothing may wait: the next request is
    // told so at once, with when to ask again.
    let busy = post(port, CHAT, Some(&mounted.key), &plain(), &[]);
    assert_eq!((busy.status, busy.reason().as_str()), (503, "QUEUE_FULL"));
    assert_eq!(busy.header("Retry-After"), Some("5"));
    assert_eq!(busy.code(), "overloaded");

    // The client goes away. Its request to the engine is closed, and the sequence is free
    // long before the stream would have ended.
    drop(stream);
    let began = Instant::now();
    // Asked again until it is served; the stream would end two minutes after it began, so a
    // sequence freed within one was freed by the client's going.
    let deadline = began + Duration::from_secs(60);
    loop {
        let next = post(port, CHAT, Some(&mounted.key), &plain(), &[]);
        if next.status == 200 {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the engine's sequence was never freed"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

// ── what is written down ─────────────────────────────────────────────────────

#[test]
fn no_log_line_holds_a_key_a_digest_the_engines_secret_or_its_port() {
    let engine = engine(&[]);
    let mounted = over(&engine);
    let port = mounted.server.port();
    let key = mounted.key.clone();
    let admin = admin_token(mounted.root.path());
    // Served, refused by the server, refused by the router, and refused for its credential.
    post(port, CHAT, Some(&key), &plain(), &[]);
    post(port, CHAT, Some(&key), &streamed(), &[]);
    call("GET", port, MODELS, &key, &[]);
    call("GET", port, &format!("{MODELS}?key={key}"), &key, &[]);
    call("GET", port, "/v1/not-a-route", &key, &[]);
    post(port, CHAT, Some(&admin), &plain(), &[]);
    post(port, CHAT, Some("fire_key_wrong"), &plain(), &[]);
    post(
        port,
        CHAT,
        Some(&key),
        r#"{"model":"a model nobody set up"}"#,
        &[],
    );
    post(port, CHAT, Some(&key), "not json", &[]);

    let lines = mounted.lines.lock().unwrap().clone();
    assert_eq!(lines.len(), 9, "{lines:#?}");
    let digest = keys::digest(&key)
        .iter()
        .fold(String::new(), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        });
    let stored = std::fs::read_to_string(mounted.root.path().join("keys.json")).unwrap();
    assert!(stored.contains(&digest), "the digest is what is stored");
    for line in &lines {
        for hidden in [
            key.as_str(),
            key.trim_start_matches("fire_key_"),
            digest.as_str(),
            admin.as_str(),
            SECRET,
            &engine.port.to_string(),
            "nobody set up",
            "hello",
        ] {
            assert!(
                !line.contains(hidden),
                "a log line holds `{hidden}`: {line}"
            );
        }
    }
    // A line is the method, the route as this server spells it, and the status: and for a
    // refusal of the server's own, its class and reason.
    assert!(
        lines.contains(&"POST /v1/chat/completions 200".to_owned()),
        "{lines:#?}"
    );
    assert!(lines.contains(&"GET /v1/models 200".to_owned()));
    assert!(lines.contains(&"GET - 400 bad_request CREDENTIAL_IN_URL".to_owned()));
    assert!(
        lines.contains(&"GET - 404".to_owned()),
        "a path not served is no route"
    );
    assert!(lines.contains(&"POST - 401 unauthorised".to_owned()));
    assert!(lines.contains(&"POST /v1/chat/completions 404".to_owned()));
    assert!(lines.contains(&"POST /v1/chat/completions 400".to_owned()));
}
