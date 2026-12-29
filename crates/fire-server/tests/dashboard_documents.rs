// SPDX-License-Identifier: Apache-2.0
//! The documents the dashboard reads, and the settings it changes (spec F12, `AR-F12-F14-1`,
//! `AR-F12-F14-6`, `AR-F12-F14-8`; spec F11, `AR-F11-F14-1`; spec F14, D-F14-10, D-F14-11,
//! D-F14-17, D-F14-18), over real sockets.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::path::Path;
use std::sync::{Arc, Mutex};

use fire_server::{Accepted, Command, Host, NoEngines, Refusal, SetupState, UndoList};
use serde_json::json;
use support::{Reply, admin_token, request, send, state_root};

#[derive(Default)]
struct Recording {
    handed: Mutex<Vec<Command>>,
}

impl Host for Recording {
    fn command(&self, command: Command) -> Result<Accepted, Refusal> {
        self.handed.lock().unwrap().push(command);
        Ok(Accepted::Settings)
    }
    fn operation(&self) -> Option<fire_server::Operation> {
        None
    }
    fn setup(&self) -> SetupState {
        SetupState::default()
    }
    fn undoable(&self) -> Result<UndoList, Refusal> {
        Ok(UndoList { runs: Vec::new() })
    }
}

struct NoBackends;

impl fire_router::Backends for NoBackends {
    fn lookup(&self, _service: fire_types::ServiceId) -> Option<fire_router::Backend> {
        None
    }
}

fn serve(root: &Path, host: Arc<dyn Host>) -> fire_server::ServerHandle {
    fire_server::Server::bind(fire_server::ServerConfig {
        root: root.to_path_buf(),
        port: 0,
        build: support::build(),
        limits: support::quick(),
        log: None,
    })
    .unwrap()
    .with_data_plane(fire_server::DataPlane {
        router: Arc::new(fire_router::Router::new(
            None,
            Arc::new(NoBackends),
            fire_router::Limits::default(),
        )),
        run_key: None,
        engines: Arc::new(NoEngines),
    })
    .with_host(host)
    .spawn()
    .unwrap()
}

fn post(port: u16, path: &str, token: &str, body: &str) -> Reply {
    let bearer = format!("Bearer {token}");
    let length = body.len().to_string();
    let mut headers = vec![
        ("Authorization", bearer.as_str()),
        ("Content-Length", length.as_str()),
    ];
    if !body.is_empty() {
        headers.push(("Content-Type", "application/json"));
    }
    let mut bytes = request("POST", port, path, &headers);
    bytes.extend_from_slice(body.as_bytes());
    send(port, &bytes)
}

#[test]
fn nothing_set_up_is_an_empty_list_of_capabilities_and_an_empty_store() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), Arc::new(Recording::default()));
    let capabilities = support::get(server.port(), "/fire/v1/capabilities", &admin);
    assert_eq!(capabilities.status, 200, "{}", capabilities.body);
    assert_eq!(capabilities.json(), json!({ "models": [] }));
    let store = support::get(server.port(), "/fire/v1/models", &admin);
    assert_eq!(store.json(), json!({ "files": [], "total_bytes": 0 }));
    server.stop();
}

#[test]
fn the_store_lists_each_file_with_the_slots_that_serve_it() {
    let root = state_root();
    let admin = admin_token(root.path());
    let sha = "a".repeat(64);
    let refs = root.path().join("store").join("refs");
    std::fs::create_dir_all(&refs).unwrap();
    std::fs::write(
        refs.join(format!("{sha}.json")),
        serde_json::to_vec(&json!({
            "schema_version": 1, "sha256": sha, "bytes": 1234,
            "artifacts": ["example-9b.q4"], "source": "network",
        }))
        .unwrap(),
    )
    .unwrap();
    std::fs::write(
        root.path().join("active.json"),
        serde_json::to_vec(&json!({
            "schema_version": 1, "machine_id": "mch_01JD3W5N8Q0000000000000001",
            "run_id": "run_01JD3W5N8Q0000000000000002", "kb_release": 1, "at": "2026-11-18T00:00:00.000Z",
            "slots": [{ "slot": "text", "engine": "engine.example", "model": "model.example-9b",
                        "artifact": "example-9b.q4", "service_id": "svc_01JD3W5N8Q0000000000000009",
                        "context": 8192, "sequences": 1, "resident": true, "knobs": {} }],
        }))
        .unwrap(),
    )
    .unwrap();
    let server = serve(root.path(), Arc::new(Recording::default()));
    let store = support::get(server.port(), "/fire/v1/models", &admin).json();
    assert_eq!(store["total_bytes"], 1234);
    assert_eq!(store["files"][0]["sha256"], sha.as_str());
    assert_eq!(store["files"][0]["served_by"], json!(["text"]));
    assert_eq!(store["files"][0]["kept_by"], json!([]));
    let capabilities = support::get(server.port(), "/fire/v1/capabilities", &admin).json();
    assert_eq!(capabilities["models"][0]["slot"], "text");
    assert_eq!(capabilities["models"][0]["context"], 8192);
    assert_eq!(capabilities["models"][0]["residency"], "resident");
    assert_eq!(capabilities["models"][0]["serving"], false);
    assert!(capabilities["models"][0].get("measured").is_none());
    // A newer line for the same service on another machine cannot replace the local
    // measurement. The server still recognises a local line from before PAIR-2.
    let sample: serde_json::Value = serde_json::from_str(include_str!(
        "../../../apps/web/testdata/measured/bench.json"
    ))
    .unwrap();
    let mut local = sample["records"][0].clone();
    local["service_id"] = json!("svc_01JD3W5N8Q0000000000000009");
    local.as_object_mut().unwrap().remove("machine_id");
    let mut other = local.clone();
    other["machine_id"] = json!(fire_types::MachineId::generate());
    let folder = root.path().join("bench");
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("results.jsonl"), format!("{local}\n{other}\n")).unwrap();
    let capabilities = support::get(server.port(), "/fire/v1/capabilities", &admin).json();
    assert_eq!(capabilities["models"][0]["measured"]["line"], 1);
    server.stop();
}

#[test]
fn the_settings_say_what_may_change_and_a_change_is_one_command() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Recording::default());
    let server = serve(root.path(), Arc::clone(&host) as Arc<dyn Host>);
    let port = server.port();
    let settings = support::get(port, "/fire/v1/settings", &admin).json();
    assert_eq!(
        settings["keyless_loopback"],
        json!({ "value": false, "writable": true })
    );
    assert_eq!(
        settings["cors_origins"],
        json!({ "value": [], "writable": false })
    );
    assert_eq!(settings["models_dir"]["writable"], false);
    assert_eq!(settings["updates_mode"]["value"], "ask");
    assert!(
        settings.get("listen").is_none(),
        "the listening port is not a setting here"
    );

    let changed = post(
        port,
        "/fire/v1/settings",
        &admin,
        r#"{"keyless_loopback":true}"#,
    );
    assert_eq!(changed.status, 200, "{}", changed.body);
    assert_eq!(changed.json()["keyless_loopback"]["writable"], true);
    assert_eq!(host.handed.lock().unwrap().len(), 1);
    let mode = post(
        port,
        "/fire/v1/settings",
        &admin,
        r#"{"updates_mode":"auto_patch"}"#,
    );
    assert_eq!(mode.status, 200, "{}", mode.body);
    assert_eq!(host.handed.lock().unwrap().len(), 2);
    // Nothing named, a name it does not know, the listening port, or a mode the contract does
    // not name: refused with the words it takes, nothing handed.
    for body in [
        "{}",
        r#"{"listen":"0.0.0.0:80"}"#,
        r#"{"cors_origins":["https://example.com"]}"#,
        r#"{"updates_mode":"notify"}"#,
    ] {
        let refused = post(port, "/fire/v1/settings", &admin, body);
        assert_eq!(refused.status, 400, "{body}: {}", refused.body);
        let message = refused.json()["error"]["message"]
            .as_str()
            .unwrap()
            .to_owned();
        assert!(
            message.contains("`ask`, `auto_patch` or `managed`"),
            "{message}"
        );
    }
    assert_eq!(host.handed.lock().unwrap().len(), 2);
    server.stop();
}

#[test]
fn a_program_without_a_key_is_let_through_only_when_the_setting_is_on_and_never_a_browser() {
    let root = state_root();
    let server = serve(root.path(), Arc::new(Recording::default()));
    let port = server.port();
    let bare = || send(port, &request("GET", port, "/v1/models", &[]));
    let browser = || {
        let origin = format!("http://127.0.0.1:{port}");
        send(
            port,
            &request("GET", port, "/v1/models", &[("Origin", origin.as_str())]),
        )
    };
    let config = |value: serde_json::Value| {
        std::fs::write(
            root.path().join("config.json"),
            serde_json::to_vec(&value).unwrap(),
        )
        .unwrap();
    };
    // Off by default: no `config.json`, one that says nothing of the endpoint, one that says off.
    assert_eq!(bare().status, 401);
    config(json!({ "schema_version": 1 }));
    assert_eq!(bare().status, 401);
    config(json!({ "schema_version": 1, "endpoint": { "keyless_loopback": false } }));
    assert_eq!(bare().status, 401);
    // A person turned it on: a program on this machine is let through, a page never.
    config(json!({ "schema_version": 1, "endpoint": { "keyless_loopback": true } }));
    assert_eq!(bare().status, 200, "{}", bare().body);
    assert_eq!(browser().status, 401);
    let fetching = send(
        port,
        &request("GET", port, "/v1/models", &[("Sec-Fetch-Site", "none")]),
    );
    assert_eq!(fetching.status, 401);
    // Turned off again: refused from the next request on.
    config(json!({ "schema_version": 1, "endpoint": { "keyless_loopback": false } }));
    assert_eq!(bare().status, 401);
    server.stop();
}
