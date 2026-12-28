// SPDX-License-Identifier: Apache-2.0
//! The writing routes over real sockets, with a recording `Host` (spec F12 §9: A-F12-33,
//! A-F12-34, and A-F12-14 as D-F12-56 amends it).
//!
//! The `Host` here records each command it is handed and answers as the route's row says. Every
//! check of D-F12-56 is made to fail on its own, and each time the `Host` must have been handed
//! nothing.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

mod support;

use std::io::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use fire_brain::{BrainKind, BrainSelection};
use fire_server::{
    Accepted, Command, Host, Limits, NoHost, Offer, Operation, OperationKind, OperationState,
    Refusal, SetupState, SignedOut, UndoList, UndoableRun, Waiting,
};
use fire_state::{RunStore, StateDir, StateLock};
use fire_types::endpoint::ResidencyView;
use fire_types::{
    KeyId, KeyShown, MachineId, NewKey, OperationId, RunId, RunKind, RunRecord, RunState, Timestamp,
};
use serde_json::{Value, json};
use support::{Reply, admin_token, call, connect, read_reply, request, send, state_root};

/// A `Host` that records what it is handed.
#[derive(Default)]
struct Recording {
    handed: Mutex<Vec<Command>>,
    /// The run every command on a run answers with.
    run: Mutex<Option<RunId>>,
    /// The answer every command gets instead, when set.
    refuse: Mutex<Option<Refusal>>,
    /// The run it says it carries (D-F12-90).
    carried: Mutex<Option<RunId>>,
    /// What its setup says the run waits for. `None`: an approval, as before M6.
    waiting: Mutex<Option<Waiting>>,
}

impl Recording {
    fn handed(&self) -> Vec<Command> {
        self.handed.lock().unwrap().clone()
    }

    fn operation(kind: OperationKind, state: OperationState) -> Operation {
        Operation {
            op_id: OperationId::generate(),
            kind,
            state,
            run_id: None,
            started: Timestamp::now(),
            finished: None,
            progress: None,
            error: None,
            result: None,
        }
    }
}

/// An update document as a `Host` would answer it (spec F17, D-F17-46).
fn update_document() -> fire_types::UpdateStatus {
    serde_json::from_value(json!({
        "mode": "ask", "channel": "edge", "checks": true,
        "running": { "version": "0.7.0-edge.10" },
        "install": { "method": "script", "scope": "user", "writable": true },
        "helper": { "placed": false, "current": false },
        "offers": ["check", "channel"]
    }))
    .unwrap()
}

impl Host for Recording {
    fn command(&self, command: Command) -> Result<Accepted, Refusal> {
        self.handed.lock().unwrap().push(command.clone());
        if let Some(refusal) = self.refuse.lock().unwrap().clone() {
            return Err(refusal);
        }
        let run_id = self.run.lock().unwrap().unwrap_or_else(RunId::generate);
        Ok(match command {
            Command::KbSync => Accepted::Operation(Self::operation(
                OperationKind::KbSync,
                OperationState::Running,
            )),
            Command::KbCandidates => Accepted::Operation(Self::operation(
                OperationKind::KbCandidates,
                OperationState::Running,
            )),
            // An operation that had ended already: `200`.
            Command::SaveProfile => Accepted::Operation(Self::operation(
                OperationKind::ProfileSave,
                OperationState::Succeeded,
            )),
            Command::SignIn => Accepted::Operation(Self::operation(
                OperationKind::SignIn,
                OperationState::Running,
            )),
            Command::Undo { .. } => Accepted::Operation(Self::operation(
                OperationKind::Undo,
                OperationState::Running,
            )),
            Command::SelectBrain { kind, .. } => Accepted::Brain(BrainSelection {
                kind,
                ..BrainSelection::default()
            }),
            Command::SignOut => Accepted::SignedOut(SignedOut {
                signed_out: true,
                revocation_failed: None,
            }),
            Command::Cancel { .. } | Command::Answer { .. } => Accepted::Run {
                run_id,
                started: false,
            },
            Command::CreateRun { .. }
            | Command::Pick { .. }
            | Command::Approve { .. }
            | Command::Resume { .. }
            | Command::Restart { .. } => Accepted::Run {
                run_id,
                started: true,
            },
            Command::CreateKey { name, .. } => Accepted::Key(NewKey {
                key_id: KeyId::generate(),
                name: name.to_string(),
                key: "fire_key_shown_once".to_owned(),
            }),
            Command::RevokeKey { key_id } => Accepted::KeyRow(KeyShown {
                key_id,
                name: "laptop".to_owned(),
                created: Timestamp::now(),
                revoked: Some(Timestamp::now()),
                offers: Vec::new(),
            }),
            Command::ChangeSettings(_) => Accepted::Settings,
            Command::LoadModel { .. }
            | Command::UnloadModel { .. }
            | Command::StartService { .. }
            | Command::StopService { .. }
            | Command::RestartService { .. } => Accepted::Residency(Box::new(ResidencyView {
                idle_unload_s: None,
                devices: Vec::new(),
                instances: Vec::new(),
            })),
            Command::UpdateCheck => Accepted::Operation(Self::operation(
                OperationKind::UpdateCheck,
                OperationState::Running,
            )),
            Command::UpdateApply { .. } => Accepted::Operation(Self::operation(
                OperationKind::Update,
                OperationState::Running,
            )),
            Command::UpdateChannel { .. } | Command::UpdateCommit { .. } => {
                Accepted::Update(Box::new(update_document()))
            }
            Command::SendShares => Accepted::Operation(Self::operation(
                OperationKind::Share,
                OperationState::Running,
            )),
            Command::SetSharing { results } => {
                Accepted::Sharing(Box::new(fire_types::telemetry::SharingStatus {
                    results,
                    managed: false,
                    shown_at: None,
                    on_since: None,
                    decided_by: None,
                    endpoint: None,
                    queued: 0,
                    last_exchange: None,
                    last_failure: None,
                    next_attempt: None,
                    what: String::new(),
                    offers: Vec::new(),
                }))
            }
            // The attachment's routes are proven through `fire serve` by the fake controller
            // (spec F19, `tests/controller`); this stand-in records what it was asked.
            Command::Attach { .. }
            | Command::ChangeAttachment { .. }
            | Command::RotateControllerToken { .. }
            | Command::Detach { .. } => Accepted::Attachment(Box::new(
                fire_types::AttachmentView::of(&fire_types::Config::default(), None, None),
            )),
        })
    }

    fn update_status(&self) -> Result<fire_types::UpdateStatus, Refusal> {
        Ok(update_document())
    }

    fn operation(&self) -> Option<Operation> {
        Some(Self::operation(
            OperationKind::KbSync,
            OperationState::Succeeded,
        ))
    }

    fn setup(&self) -> SetupState {
        SetupState {
            run_id: *self.run.lock().unwrap(),
            waiting: Some(self.waiting.lock().unwrap().unwrap_or(Waiting::Approval)),
            offers: vec![Offer::Undo, Offer::Approve, Offer::Plan],
            ..SetupState::default()
        }
    }

    fn undoable(&self) -> Result<UndoList, Refusal> {
        Ok(UndoList {
            runs: self
                .run
                .lock()
                .unwrap()
                .iter()
                .map(|run_id| UndoableRun {
                    run_id: *run_id,
                    open: 3,
                    kept: 1,
                    kept_bytes: 1024,
                    may_undo: true,
                })
                .collect(),
        })
    }

    fn carried(&self) -> Option<RunId> {
        *self.carried.lock().unwrap()
    }
}

/// A run of the state root, as F01's store writes it.
fn a_run(root: &Path) -> RunId {
    a_run_in(root, RunState::Review)
}

/// A setup run of the state root in `state`.
fn a_run_in(root: &Path, state: RunState) -> RunId {
    let dir = StateDir::new(root);
    let lock = StateLock::acquire(root, "test", support::VERSION).unwrap();
    let machine_id = fire_state::inspect(root)
        .unwrap()
        .install
        .map_or_else(MachineId::generate, |install| install.machine_id);
    let run = RunRecord::new(machine_id, RunKind::Setup, state);
    RunStore::new(&dir).create(&lock, &run).unwrap();
    run.run_id
}

fn serve_with(root: &Path, limits: Limits, host: Arc<dyn Host>) -> fire_server::ServerHandle {
    fire_server::Server::bind(fire_server::ServerConfig {
        root: root.to_path_buf(),
        port: 0,
        build: support::build(),
        limits,
        log: None,
    })
    .unwrap()
    .with_host(host)
    .spawn()
    .unwrap()
}

/// `POST path` with the admin token, a JSON body and extra headers.
fn post(port: u16, path: &str, token: &str, body: &str, headers: &[(&str, &str)]) -> Reply {
    let bearer = format!("Bearer {token}");
    let length = body.len().to_string();
    let mut all = vec![
        ("Authorization", bearer.as_str()),
        ("Content-Length", length.as_str()),
    ];
    if !body.is_empty() {
        all.push(("Content-Type", "application/json"));
    }
    all.extend_from_slice(headers);
    let mut bytes = request("POST", port, path, &all);
    bytes.extend_from_slice(body.as_bytes());
    send(port, &bytes)
}

const KEY: (&str, &str) = ("Idempotency-Key", "abcdefghijklmnop-1");

/// One request of a writing route: its path, its body, its extra headers, the status it is
/// answered with and the command the `Host` must be handed.
type Case = (
    String,
    String,
    Vec<(&'static str, &'static str)>,
    u16,
    Command,
);

/// A-F12-34: every route of D-F12-63 hands the `Host` exactly one command with the body's typed
/// values, and answers as its row says.
#[test]
fn every_writing_route_hands_the_host_exactly_its_command() {
    let root = state_root();
    let admin = admin_token(root.path());
    let run_id = a_run(root.path());
    let host = Arc::new(Recording::default());
    *host.run.lock().unwrap() = Some(run_id);
    let server = serve_with(root.path(), support::quick(), host.clone());
    let port = server.port();
    let key_id = KeyId::generate();
    let digest = "c".repeat(64);
    let on_run = |tail: &str| format!("/fire/v1/runs/{run_id}/{tail}");

    let cases: Vec<Case> = vec![
        (
            "/fire/v1/kb/sync".into(),
            String::new(),
            vec![],
            202,
            Command::KbSync,
        ),
        (
            "/fire/v1/kb/candidates".into(),
            String::new(),
            vec![],
            202,
            Command::KbCandidates,
        ),
        (
            "/fire/v1/machine/profile".into(),
            String::new(),
            vec![],
            200,
            Command::SaveProfile,
        ),
        (
            "/fire/v1/brain/selection".into(),
            r#"{"kind":"local","id":"brain-small"}"#.into(),
            vec![],
            200,
            Command::SelectBrain {
                kind: BrainKind::Local,
                id: fire_server::writers::BrainId::new("brain-small"),
            },
        ),
        (
            "/fire/v1/auth/device".into(),
            String::new(),
            vec![],
            202,
            Command::SignIn,
        ),
        (
            "/fire/v1/auth/sign-out".into(),
            String::new(),
            vec![],
            200,
            Command::SignOut,
        ),
        (
            on_run("picks"),
            r#"{"slot":"text","model":"model-a"}"#.into(),
            vec![],
            202,
            Command::Pick {
                run_id,
                slot: fire_types::kb::Slot::Text,
                model: fire_server::writers::ModelName::new("model-a").unwrap(),
            },
        ),
        (
            on_run("approval"),
            format!(r#"{{"actions_sha256":"{digest}","consent":["licence"]}}"#),
            vec![],
            202,
            Command::Approve {
                run_id,
                actions_sha256: digest.parse().unwrap(),
                consent: vec![fire_types::kb::ConsentFlag::Licence],
                reboot: fire_server::Reboot::Later,
            },
        ),
        (
            on_run("cancel"),
            String::new(),
            vec![],
            200,
            Command::Cancel { run_id },
        ),
        (
            on_run("resume"),
            String::new(),
            vec![],
            202,
            Command::Resume { run_id },
        ),
        (
            on_run("restart"),
            String::new(),
            vec![],
            202,
            Command::Restart { run_id },
        ),
        (
            on_run("undo"),
            r#"{"models":false}"#.into(),
            vec![],
            202,
            Command::Undo {
                run_id,
                models: false,
            },
        ),
        (
            "/fire/v1/keys".into(),
            r#"{"name":"laptop"}"#.into(),
            vec![KEY],
            201,
            Command::CreateKey {
                name: fire_server::writers::KeyName::new("laptop").unwrap(),
                idempotency_key: KEY.1.to_owned(),
                by: Some(fire_types::ActedBy::Admin),
            },
        ),
        (
            format!("/fire/v1/keys/{key_id}/revoke"),
            String::new(),
            vec![],
            200,
            Command::RevokeKey { key_id },
        ),
        // Spec F17, D-F17-46: Fire's own update.
        (
            "/fire/v1/update/check".into(),
            String::new(),
            vec![],
            202,
            Command::UpdateCheck,
        ),
        (
            "/fire/v1/update/apply".into(),
            r#"{"sequence":12,"allow_layout":true}"#.into(),
            vec![],
            202,
            Command::UpdateApply {
                sequence: 12,
                allow_layout: true,
                downgrade: false,
            },
        ),
        (
            "/fire/v1/update/channel".into(),
            r#"{"channel":"beta"}"#.into(),
            vec![],
            200,
            Command::UpdateChannel {
                channel: fire_types::Channel::Beta,
            },
        ),
        (
            "/fire/v1/update/commit".into(),
            r#"{"sequence":12}"#.into(),
            vec![],
            200,
            Command::UpdateCommit { sequence: 12 },
        ),
    ];
    for (path, body, headers, status, command) in &cases {
        let before = host.handed().len();
        let reply = post(port, path, &admin, body, headers);
        assert_eq!(reply.status, *status, "{path}: {}", reply.body);
        let handed = host.handed();
        assert_eq!(handed.len(), before + 1, "{path}");
        assert_eq!(handed.last(), Some(command), "{path}");
    }

    // A run: the key and the digest of the request are handed with it, and the answer is the
    // run's record as stored.
    let reply = post(
        port,
        "/fire/v1/runs",
        &admin,
        r#"{"kind":"setup","intent":"balanced","workload":"chat","max_class":"S4","device":"cpu"}"#,
        &[KEY],
    );
    assert_eq!(reply.status, 202, "{}", reply.body);
    assert_eq!(reply.json()["run_id"], run_id.to_string());
    let Some(Command::CreateRun {
        request,
        idempotency_key,
        request_sha256,
    }) = host.handed().last().cloned()
    else {
        panic!("no run was asked for");
    };
    assert_eq!(idempotency_key, KEY.1);
    assert_eq!(request.max_class, Some(fire_types::SafetyClass::S4));
    assert_eq!(request.workload.unwrap().as_str(), "chat");
    assert_eq!(request.device.unwrap().as_str(), "cpu");
    assert_eq!(request_sha256.as_str().len(), 64);

    // One key, shown once: the answer holds it, and nothing else ever does.
    let made = post(port, "/fire/v1/keys", &admin, r#"{"name":"phone"}"#, &[KEY]);
    assert_eq!(made.status, 201);
    assert_eq!(made.json()["key"], "fire_key_shown_once");
    server.stop();
}

/// A-F12-34: a server without a `Host`, or with `NoHost`, has no writing route — each is a path
/// that is not there — and says it is read-only.
#[test]
fn without_a_host_every_writing_route_is_not_there_and_the_server_is_read_only() {
    let root = state_root();
    let admin = admin_token(root.path());
    let run_id = RunId::generate();
    let key_id = KeyId::generate();
    let plain = support::serve(root.path(), support::quick());
    let no_host = serve_with(root.path(), support::quick(), Arc::new(NoHost));
    for server in [&plain, &no_host] {
        let port = server.port();
        for path in [
            "/fire/v1/kb/sync".to_owned(),
            "/fire/v1/machine/profile".to_owned(),
            "/fire/v1/brain/selection".to_owned(),
            "/fire/v1/auth/device".to_owned(),
            "/fire/v1/auth/sign-out".to_owned(),
            format!("/fire/v1/runs/{run_id}/approval"),
            format!("/fire/v1/runs/{run_id}/undo"),
            format!("/fire/v1/keys/{key_id}/revoke"),
            "/fire/v1/keys".to_owned(),
            "/fire/v1/undo".to_owned(),
            "/fire/v1/workloads".to_owned(),
            "/fire/v1/machine/calibration".to_owned(),
        ] {
            let reply = call("POST", port, &path, &admin, &[("Content-Length", "0")]);
            assert_eq!(reply.status, 404, "POST {path}");
            assert_eq!(support::get(port, &path, &admin).status, 404, "GET {path}");
        }
        // `/fire/v1/runs` reads, as in M4, and takes no `POST`.
        let reply = call(
            "POST",
            port,
            "/fire/v1/runs",
            &admin,
            &[("Content-Length", "0")],
        );
        assert_eq!(reply.status, 405);
        assert_eq!(reply.header("allow"), Some("GET"));
        let status = support::get(port, "/fire/v1/status", &admin).json();
        assert_eq!(status["read_only"], true);
        assert!(status.get("setup").is_none());
        assert!(status.get("operation").is_none());
        let features = status["api_features"].as_array().unwrap();
        assert!(!features.iter().any(|feature| feature == "runs_write"));
    }
    plain.stop();
    no_host.stop();
}

/// D-F12-65: with a `Host`, `Status` says the API writes, what the page may do in the fixed
/// order, and the operation in hand; `api_features` names the routes of D-F12-63.
#[test]
fn with_a_host_the_status_says_what_the_page_may_do() {
    let root = state_root();
    let admin = admin_token(root.path());
    let run_id = a_run(root.path());
    let host = Arc::new(Recording::default());
    *host.run.lock().unwrap() = Some(run_id);
    let server = serve_with(root.path(), support::quick(), host);
    let status = support::get(server.port(), "/fire/v1/status", &admin).json();
    assert_eq!(status["read_only"], false);
    assert_eq!(status["setup"]["run_id"], run_id.to_string());
    assert_eq!(status["setup"]["waiting"], "approval");
    assert_eq!(
        status["setup"]["offers"],
        json!(["plan", "approve", "undo"])
    );
    assert_eq!(status["operation"]["kind"], "kb_sync");
    let features: Vec<&str> = status["api_features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|feature| feature.as_str().unwrap())
        .collect();
    for feature in [
        "kb_sync",
        "profile_save",
        "calibration",
        "workloads",
        "brain_select",
        "sign_in",
        "runs_write",
        "undo",
        "keys",
    ] {
        assert!(features.contains(&feature), "{feature}");
    }
    let undo = support::get(server.port(), "/fire/v1/undo", &admin);
    assert_eq!(undo.status, 200);
    assert_eq!(undo.json()["runs"][0]["may_undo"], true);
    let keys = support::get(server.port(), "/fire/v1/keys", &admin);
    assert_eq!(keys.json(), json!({ "keys": [] }));
    assert_eq!(
        support::get(server.port(), "/fire/v1/machine/calibration", &admin).status,
        404
    );
    // No release synced yet: the command's own refusal.
    let workloads = support::get(server.port(), "/fire/v1/workloads", &admin);
    assert_eq!(workloads.status, 409);
    assert_eq!(workloads.code(), "kb_not_synced");
    server.stop();
}

/// The release's workloads, in its order, once one is synced.
#[test]
fn the_workloads_are_the_releases() {
    let root = state_root();
    support::sync_knowledge_base(root.path());
    let admin = admin_token(root.path());
    let server = serve_with(
        root.path(),
        support::quick(),
        Arc::new(Recording::default()),
    );
    let reply = support::get(server.port(), "/fire/v1/workloads", &admin);
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert!(reply.json()["workloads"].is_array());
    server.stop();
}

/// A-F12-33: each of checks 9 to 13w refuses as its row says, with the right token, and the
/// `Host` is handed nothing. No `BODY_INVALID` message holds a byte of the body.
#[test]
fn each_check_after_the_route_refuses_and_the_host_is_handed_nothing() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Recording::default());
    let limits = Limits {
        body_deadline: Duration::from_millis(400),
        ..support::quick()
    };
    let server = serve_with(root.path(), limits, host.clone());
    let port = server.port();
    let bearer = format!("Bearer {admin}");
    let auth = ("Authorization", bearer.as_str());

    // 9: a reader is sent no body.
    let mut bytes = request(
        "GET",
        port,
        "/fire/v1/status",
        &[auth, ("Content-Length", "2")],
    );
    bytes.extend_from_slice(b"{}");
    let reply = send(port, &bytes);
    assert_eq!(
        (reply.status, reply.reason()),
        (413, "BODY_TOO_LARGE".into())
    );
    // …nor a token route.
    let mut bytes = request(
        "POST",
        port,
        "/fire/v1/launch-tokens",
        &[auth, ("Content-Length", "2")],
    );
    bytes.extend_from_slice(b"{}");
    assert_eq!(send(port, &bytes).status, 413);

    // 9w: a length is stated, and nought where the route takes no body.
    let reply = send(port, &request("POST", port, "/fire/v1/kb/sync", &[auth]));
    assert_eq!(
        (reply.status, reply.reason()),
        (400, "LENGTH_REQUIRED".into())
    );
    let reply = post(port, "/fire/v1/kb/sync", &admin, "{}", &[]);
    assert_eq!(
        (reply.status, reply.reason()),
        (413, "BODY_TOO_LARGE".into())
    );

    // 10w: the body arrives in time.
    let mut slow = connect(port);
    let head = request(
        "POST",
        port,
        "/fire/v1/brain/selection",
        &[
            auth,
            ("Content-Length", "40"),
            ("Content-Type", "application/json"),
        ],
    );
    slow.write_all(&head).unwrap();
    slow.write_all(br#"{"kind":"#).unwrap();
    let reply = read_reply(&mut slow);
    assert_eq!(
        (reply.status, reply.reason()),
        (408, "REQUEST_TIMEOUT".into())
    );
    assert_eq!(reply.code(), "overloaded");

    // 11w: the media type.
    for media in ["text/plain", "application/x-www-form-urlencoded"] {
        let reply = post(
            port,
            "/fire/v1/brain/selection",
            &admin,
            "",
            &[("Content-Type", media)],
        );
        // An empty body with a media type that is not JSON: 11w before 13w.
        assert_eq!(reply.status, 415, "{media}");
        assert_eq!(reply.reason(), "MEDIA_TYPE_NOT_ALLOWED");
    }
    let body = r#"{"kind":"local"}"#;
    let length = body.len().to_string();
    let mut bytes = request(
        "POST",
        port,
        "/fire/v1/brain/selection",
        &[auth, ("Content-Length", &length)],
    );
    bytes.extend_from_slice(body.as_bytes());
    assert_eq!(send(port, &bytes).reason(), "MEDIA_TYPE_NOT_ALLOWED");

    // 12w: a browser's write comes from the page itself; a typed address never sends one.
    for site in ["none", "cross-site", "same-site"] {
        let reply = post(
            port,
            "/fire/v1/brain/selection",
            &admin,
            body,
            &[("Sec-Fetch-Site", site)],
        );
        assert_eq!(reply.status, 403, "{site}");
        assert_eq!(reply.reason(), "ORIGIN_NOT_ALLOWED");
    }

    // The idempotency key of a route that creates something.
    let run = r#"{"kind":"setup","intent":"balanced"}"#;
    let reply = post(port, "/fire/v1/runs", &admin, run, &[]);
    assert_eq!(reply.reason(), "IDEMPOTENCY_KEY_REQUIRED");
    for bad in ["short", "has a space in it ok", &"x".repeat(65)] {
        let reply = post(
            port,
            "/fire/v1/runs",
            &admin,
            run,
            &[("Idempotency-Key", bad)],
        );
        assert_eq!(reply.reason(), "IDEMPOTENCY_KEY_INVALID", "{bad}");
    }
    let reply = post(port, "/fire/v1/runs", &admin, run, &[KEY, KEY]);
    assert_eq!(reply.reason(), "IDEMPOTENCY_KEY_INVALID");

    // 13w: the closed type. The sentence is the route's and names nothing that was sent.
    for refused in [
        // A slot named twice (F09 D-F09-121); the list itself joined in M6.
        r#"{"kind":"setup","intent":"balanced","slots":["text","text"]}"#,
        r#"{"kind":"setup","intent":"marker-word-in-the-body"}"#,
        r#"{"kind":"setup"}"#,
        "not json at all",
    ] {
        let reply = post(port, "/fire/v1/runs", &admin, refused, &[KEY]);
        assert_eq!(reply.status, 400, "{refused}");
        assert_eq!(reply.reason(), "BODY_INVALID");
        assert!(!reply.body.contains("marker-word"));
        assert!(!reply.body.contains("slots\":["));
    }
    assert_eq!(host.handed(), Vec::<Command>::new());

    // A wrong method names the one the path answers.
    let reply = call("GET", port, "/fire/v1/kb/sync", &admin, &[]);
    assert_eq!(reply.status, 405);
    assert_eq!(reply.header("allow"), Some("POST"));
    let reply = call("PUT", port, "/fire/v1/runs", &admin, &[]);
    assert_eq!(reply.header("allow"), Some("GET, POST"));
    assert_eq!(host.handed(), Vec::<Command>::new());
    server.stop();
}

/// D-F12-56 and A-F12-14 as amended: with a `Host`, a body of 16 KiB and one byte is `413`
/// before the token; a small body without a token is the one `401`.
#[test]
fn check_three_holds_a_body_to_the_most_a_writer_takes_before_the_token() {
    let root = state_root();
    let host = Arc::new(Recording::default());
    let server = serve_with(root.path(), support::quick(), host.clone());
    let port = server.port();
    let most = Limits::default().max_command_bytes;

    let over = (most + 1).to_string();
    let mut large = request(
        "POST",
        port,
        "/fire/v1/brain/selection",
        &[
            ("Content-Length", &over),
            ("Content-Type", "application/json"),
        ],
    );
    large.resize(large.len() + usize::try_from(most + 1).unwrap(), b' ');
    let reply = support::send_while_reading(port, large);
    assert_eq!(
        (reply.status, reply.reason()),
        (413, "BODY_TOO_LARGE".into())
    );

    let mut chunked = request(
        "POST",
        port,
        "/fire/v1/brain/selection",
        &[("Transfer-Encoding", "chunked")],
    );
    chunked.extend_from_slice(b"2\r\n{}\r\n0\r\n\r\n");
    assert_eq!(send(port, &chunked).reason(), "BODY_TOO_LARGE");

    let mut small = request(
        "POST",
        port,
        "/fire/v1/brain/selection",
        &[("Content-Length", "1")],
    );
    small.push(b'x');
    let reply = send(port, &small);
    assert_eq!(reply.status, 401);
    assert_eq!(reply.code(), "unauthorised");
    assert_eq!(host.handed(), Vec::<Command>::new());
    server.stop();
}

/// D-F12-62, D-F12-70: a refusal of the `Host` reaches the client as the command's own document:
/// a conflict is 47 and names what holds the machine.
#[test]
fn a_refusal_of_the_host_is_the_commands_document() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Recording::default());
    let holder = OperationId::generate();
    *host.refuse.lock().unwrap() = Some(
        fire_server::ApiError::refused(fire_server::Reason::OperationInProgress)
            .with_holder(holder),
    );
    let server = serve_with(root.path(), support::quick(), host.clone());
    let reply = post(server.port(), "/fire/v1/kb/sync", &admin, "", &[]);
    assert_eq!(reply.status, 409);
    let document: Value = reply.json();
    assert_eq!(document["error"]["code"], "conflict");
    assert_eq!(document["error"]["exit_code"], 47);
    assert_eq!(document["error"]["reason"], "OPERATION_IN_PROGRESS");
    assert_eq!(document["error"]["holder"], holder.to_string());
    assert_eq!(host.handed(), [Command::KbSync]);
    server.stop();
}

/// D-F12-64: the `operation` and `setup` events reach every stream, in the order published.
#[test]
fn the_operation_and_setup_events_reach_the_stream() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve_with(
        root.path(),
        support::quick(),
        Arc::new(Recording::default()),
    );
    let mut stream = connect(server.port());
    stream
        .write_all(&request(
            "GET",
            server.port(),
            "/fire/v1/events",
            &[("Authorization", &format!("Bearer {admin}"))],
        ))
        .unwrap();
    // Wait for `hello`, so the stream is subscribed before anything is published.
    let mut seen = support::read_until(&mut stream, "event: hello\n");
    assert!(seen.ends_with("event: hello\n"), "{seen}");
    let events = server.events();
    let operation = Recording::operation(OperationKind::Undo, OperationState::Running);
    assert!(events.operation(&operation).is_some());
    assert!(
        events
            .setup(&SetupState {
                offers: vec![Offer::Resume, Offer::Plan],
                ..SetupState::default()
            })
            .is_some()
    );
    seen.push_str(&support::read_until(&mut stream, "event: setup\n"));
    seen.push_str(&support::read_until(&mut stream, "\n\n"));
    let operation_at = seen.find("event: operation").unwrap();
    let setup_at = seen.find("event: setup").unwrap();
    assert!(operation_at < setup_at);
    assert!(seen.contains(r#""offers":["plan","resume"]"#));
    server.stop();
}

/// Spec F12 A-F12-46 (D-F12-90), the server's half: `Status.state` follows the run the `Host`
/// carries — `setting_up` from `EXECUTE` to `PUBLISH`, `tuning` in `TUNE` — and is D-F12-48's word
/// for any other state, for no run carried, and for a carried run that has no record.
#[test]
fn the_state_follows_the_run_the_host_carries() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Recording::default());
    let server = serve_with(root.path(), support::quick(), host.clone());
    let state = || support::get(server.port(), "/fire/v1/status", &admin).json()["state"].clone();
    // Nothing is set up here: D-F12-48's word is `new`.
    assert_eq!(state(), "new", "no run carried");
    for (run_state, word) in [
        (RunState::Execute, "setting_up"),
        (RunState::Bench, "setting_up"),
        (RunState::Tune, "tuning"),
        (RunState::Verify, "setting_up"),
        (RunState::Publish, "setting_up"),
        (RunState::Plan, "new"),
        (RunState::Review, "new"),
        (RunState::WaitingReboot, "new"),
        (RunState::RollingBack, "new"),
        (RunState::Done, "new"),
        (RunState::Failed, "new"),
        (RunState::Cancelled, "new"),
    ] {
        *host.carried.lock().unwrap() = Some(a_run_in(root.path(), run_state));
        assert_eq!(state(), word, "{run_state:?}");
    }
    // A run with no record says nothing: the status does not fail for it.
    *host.carried.lock().unwrap() = Some(RunId::generate());
    let status = support::get(server.port(), "/fire/v1/status", &admin);
    assert_eq!(status.status, 200);
    assert_eq!(status.json()["state"], "new");
    server.stop();
}

/// Spec F12 A-F12-57 (D-F12-103): while the setup run waits for a restart part-way through,
/// `Status.state` is `setting_up`, whether or not a run is carried; the carried run's own word says
/// first; any other wait is D-F12-48's word.
#[test]
fn a_setup_that_waits_for_a_restart_is_setting_up() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Recording::default());
    let server = serve_with(root.path(), support::quick(), host.clone());
    let state = || support::get(server.port(), "/fire/v1/status", &admin).json()["state"].clone();
    *host.run.lock().unwrap() = Some(a_run_in(root.path(), RunState::WaitingReboot));
    // Waiting for an approval: D-F12-48's word, as before.
    assert_eq!(state(), "new");
    // Waiting for a restart, nobody carrying it — after the restart nobody does.
    *host.waiting.lock().unwrap() = Some(Waiting::Reboot);
    assert_eq!(state(), "setting_up");
    let status = support::get(server.port(), "/fire/v1/status", &admin).json();
    assert_eq!(status["setup"]["waiting"], "reboot");
    // The carried run's own word says first.
    *host.carried.lock().unwrap() = Some(a_run_in(root.path(), RunState::Tune));
    assert_eq!(state(), "tuning");
    // A carried run with no word of its own leaves the wait's.
    *host.carried.lock().unwrap() = Some(a_run_in(root.path(), RunState::WaitingReboot));
    assert_eq!(state(), "setting_up");
    // Once nothing waits for a restart, D-F12-48's word again.
    *host.carried.lock().unwrap() = None;
    *host.waiting.lock().unwrap() = Some(Waiting::Question);
    assert_eq!(state(), "new");
    server.stop();
}

/// Spec F12 A-F12-56 (D-F12-102), the server's half: the residency routes take no body and no
/// key, hand the `Host` exactly the model the path names, answer `202` with the view, and refuse
/// a path that names no model; without the model endpoint the view is `not_found`.
#[test]
fn the_residency_routes_hand_the_host_the_model_and_answer_with_the_view() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Recording::default());
    let server = serve_with(root.path(), support::quick(), host.clone());
    let port = server.port();
    let load = post(
        port,
        "/fire/v1/models/qwen2.5-0.5b-instruct/load",
        &admin,
        "",
        &[],
    );
    assert_eq!(load.status, 202, "{}", load.body);
    assert_eq!(load.json()["instances"], json!([]));
    let unload = post(
        port,
        "/fire/v1/models/qwen2.5-0.5b-instruct/unload",
        &admin,
        "",
        &[],
    );
    assert_eq!(unload.status, 202, "{}", unload.body);
    let model = fire_server::writers::ModelName::new("qwen2.5-0.5b-instruct").unwrap();
    assert_eq!(
        host.handed(),
        [
            Command::LoadModel {
                model: model.clone()
            },
            Command::UnloadModel { model }
        ]
    );
    // A body is refused before the `Host` is asked, and so is a path that is not one model.
    let with_body = post(
        port,
        "/fire/v1/models/qwen2.5-0.5b-instruct/load",
        &admin,
        "{}",
        &[],
    );
    assert_eq!(with_body.status, 413, "{}", with_body.body);
    for path in [
        "/fire/v1/models//load",
        "/fire/v1/models/a/b/load",
        "/fire/v1/models/a%2Fb/load",
    ] {
        let reply = post(port, path, &admin, "", &[]);
        assert_eq!(reply.status, 404, "{path}");
    }
    assert_eq!(host.handed().len(), 2);
    // Without a token, the one `401`.
    let anonymous = call(
        "POST",
        port,
        "/fire/v1/models/qwen2.5-0.5b-instruct/load",
        "",
        &[("Content-Length", "0")],
    );
    assert_eq!(anonymous.status, 401);
    // This server mounts no model endpoint: there is no ledger to show.
    assert_eq!(support::get(port, "/fire/v1/residency", &admin).status, 404);
    let status = support::get(port, "/fire/v1/status", &admin).json();
    assert!(
        status["api_features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|feature| feature == "residency")
    );
    server.stop();
}

/// Spec F12 A-F12-48 (D-F12-94), the control plane's half: a writing route reads a body that
/// begins with a UTF-8 byte order mark — and ends with a carriage return and a line feed, as
/// Windows PowerShell pipes it — as the body without them; two marks, or one that does not lead,
/// are still `BODY_INVALID`, and the `Host` is handed nothing for them.
#[test]
fn a_writing_route_skips_one_leading_byte_order_mark() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Recording::default());
    let server = serve_with(root.path(), support::quick(), host.clone());
    let path = "/fire/v1/brain/selection";
    let piped = "\u{feff}{\"kind\":\"none\"}\r\n";
    assert_eq!(&piped.as_bytes()[..3], b"\xEF\xBB\xBF");
    let reply = post(server.port(), path, &admin, piped, &[]);
    assert_eq!(reply.status, 200, "{}", reply.body);
    assert_eq!(
        host.handed(),
        [Command::SelectBrain {
            kind: BrainKind::None,
            id: None
        }]
    );
    for refused in [
        "\u{feff}\u{feff}{\"kind\":\"none\"}",
        "{\"kind\":\"none\"}\u{feff}",
    ] {
        let reply = post(server.port(), path, &admin, refused, &[]);
        assert_eq!(reply.status, 400, "{}", reply.body);
        assert_eq!(reply.reason(), "BODY_INVALID");
    }
    assert_eq!(host.handed().len(), 1, "a refused body reached the host");
    server.stop();
}

/// D-F12-71: a server with a `Host` serves the checked-in description: the one with the writing
/// routes.
#[test]
fn a_server_with_a_host_serves_the_checked_in_description() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve_with(
        root.path(),
        Limits::default(),
        Arc::new(Recording::default()),
    );
    let reply = support::get(server.port(), "/fire/v1/openapi.json", &admin);
    assert_eq!(
        fire_server::openapi::render(&reply.json()),
        fire_server::openapi::render(&fire_server::openapi::document())
    );
    server.stop();
}
