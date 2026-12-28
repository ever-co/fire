// SPDX-License-Identifier: Apache-2.0
//! What the control plane says of the engines and of what is set up (spec F12, D-F12-47 to
//! D-F12-49; `AR-F12-2`, `AR-F12-5`, `AR-F12-8`, `AR-F12-9`), over real connections.
//!
//! The engines are a list the test states: this crate starts none, and is told of them by
//! whoever does. That the list is true of real processes is tested where they are started.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::sync::{Arc, Mutex};

use fire_router::Router;
use fire_router::{Backend, Backends};
use fire_server::{DataPlane, Engines, NoEngines, ServedModel, Server, ServerConfig, ServerHandle};
use fire_types::ServiceId;
use fire_types::service::ServiceStatus;
use serde_json::{Value, json};
use support::{admin_token, build, call, get, quick, request, send, serve, state_root};

const STATUS: &str = "/fire/v1/status";
const SERVICES: &str = "/fire/v1/services";
const ACTIVE: &str = "/fire/v1/active";

struct Unknown;

impl Backends for Unknown {
    fn lookup(&self, _service: ServiceId) -> Option<Backend> {
        None
    }
}

/// The engines, as the test says their owner last saw them.
#[derive(Default)]
struct Told {
    services: Mutex<Vec<ServiceStatus>>,
    models: Mutex<Vec<ServedModel>>,
}

impl Engines for Told {
    fn services(&self) -> Vec<ServiceStatus> {
        self.services.lock().unwrap().clone()
    }

    fn models(&self) -> Vec<ServedModel> {
        self.models.lock().unwrap().clone()
    }
}

fn mounted(root: &std::path::Path, engines: Arc<dyn Engines>) -> ServerHandle {
    Server::bind(ServerConfig {
        root: root.to_path_buf(),
        port: 0,
        build: build(),
        limits: quick(),
        log: None,
    })
    .unwrap()
    .with_data_plane(DataPlane {
        router: Arc::new(Router::new(
            None,
            Arc::new(Unknown),
            fire_router::Limits::default(),
        )),
        run_key: None,
        engines,
    })
    .spawn()
    .unwrap()
}

fn model(name: &str, id: ServiceId, resident: bool, reason: Option<&str>) -> ServedModel {
    ServedModel {
        slot: "text".to_owned(),
        model: name.to_owned(),
        service_id: id,
        resident,
        serving: reason.is_none(),
        reason: reason.map(str::to_owned),
        untested: None,
    }
}

/// `GET path` with no credential at all.
fn bare(port: u16, path: &str) -> support::Reply {
    send(port, &request("GET", port, path, &[]))
}

#[test]
fn with_nothing_set_up_every_resource_says_so() {
    let root = state_root();
    let admin = admin_token(root.path());

    // A server that serves no endpoint: M2's status, and nothing owned.
    let plain = serve(root.path(), quick());
    let status = get(plain.port(), STATUS, &admin).json();
    assert_eq!(status["state"], "new");
    assert_eq!(status["read_only"], true);
    assert!(status.get("endpoint").is_none(), "{status}");
    for feature in ["active", "health", "ready", "services"] {
        assert!(
            status["api_features"]
                .as_array()
                .unwrap()
                .contains(&json!(feature)),
            "{feature}"
        );
    }
    assert_eq!(
        get(plain.port(), SERVICES, &admin).json(),
        json!({ "services": [] })
    );
    let active = get(plain.port(), ACTIVE, &admin);
    assert_eq!((active.status, active.code().as_str()), (404, "not_found"));
    assert_eq!(bare(plain.port(), "/health").status, 200);
    assert_eq!(bare(plain.port(), "/ready").status, 200);
    plain.stop();

    // A server that serves the endpoint with nothing set up: it says where the endpoint is,
    // and that no model is.
    let server = mounted(root.path(), Arc::new(NoEngines));
    let port = server.port();
    let status = get(port, STATUS, &admin).json();
    assert_eq!(status["state"], "new");
    assert_eq!(
        status["endpoint"],
        json!({ "base_url": format!("http://127.0.0.1:{port}/v1"), "models": [] })
    );
    assert_eq!(
        get(port, SERVICES, &admin).json(),
        json!({ "services": [] })
    );
    assert_eq!(get(port, ACTIVE, &admin).status, 404);
    assert_eq!(bare(port, "/ready").status, 200);
    server.stop();
}

#[test]
fn the_status_says_what_is_served_and_what_is_not_and_ready_follows_it() {
    let root = state_root();
    let admin = admin_token(root.path());
    let told = Arc::new(Told::default());
    let server = mounted(root.path(), Arc::clone(&told) as Arc<dyn Engines>);
    let port = server.port();
    let (one, two, three) = (
        ServiceId::generate(),
        ServiceId::generate(),
        ServiceId::generate(),
    );

    // Every model that is set up is served.
    *told.models.lock().unwrap() = vec![model("model.one", one, true, None)];
    let status = get(port, STATUS, &admin).json();
    assert_eq!(status["state"], "ready");
    assert_eq!(
        status["endpoint"]["models"],
        json!([{ "slot": "text", "model": "model.one", "service_id": one.to_string(),
                 "resident": true, "serving": true }])
    );
    assert_eq!(bare(port, "/ready").status, 200);

    // One that is kept loaded is not: the status says which and why, and `/ready` says no.
    *told.models.lock().unwrap() = vec![
        model("model.one", one, true, None),
        model("model.two", two, true, Some("EXITED_BEFORE_READY")),
    ];
    let status = get(port, STATUS, &admin).json();
    assert_eq!(status["state"], "degraded");
    assert_eq!(status["endpoint"]["models"][1]["serving"], false);
    assert_eq!(
        status["endpoint"]["models"][1]["reason"],
        "EXITED_BEFORE_READY"
    );
    let ready = bare(port, "/ready");
    assert_eq!(ready.status, 503);
    assert!(ready.body.is_empty(), "{:?}", ready.body);

    // One that is loaded on demand and not loaded does not make the server unready, and is no
    // fault: it waits, cold, for its first request (D-F12-103).
    *told.models.lock().unwrap() = vec![
        model("model.one", one, true, None),
        model("model.three", three, false, Some("ON_DEMAND")),
    ];
    assert_eq!(bare(port, "/ready").status, 200);
    assert_eq!(get(port, STATUS, &admin).json()["state"], "ready");
    server.stop();
}

#[test]
fn health_and_ready_need_no_token_and_say_nothing_else() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = mounted(root.path(), Arc::new(NoEngines));
    let port = server.port();
    for path in ["/health", "/ready"] {
        let reply = bare(port, path);
        assert_eq!(reply.status, 200, "{path}");
        // A status, the fixed headers, and nothing: no body, no media type, no grant.
        assert!(reply.body.is_empty(), "{path}: {:?}", reply.body);
        assert_eq!(reply.header("Content-Length"), Some("0"));
        assert_eq!(reply.header("Content-Type"), None);
        assert_eq!(reply.header("Cache-Control"), Some("no-store"));
        assert!(!reply.has_header_starting("access-control-"));
        // With a token, or a wrong one, it is the same answer.
        assert_eq!(get(port, path, &admin).raw, reply.raw);
        assert_eq!(get(port, path, "fire_adm_wrong").raw, reply.raw);

        // The checks before the token still hold.
        let foreign = send(
            port,
            &request(
                "GET",
                port,
                path,
                &[("Origin", "https://elsewhere.example")],
            ),
        );
        assert_eq!(foreign.reason(), "ORIGIN_NOT_ALLOWED");
        let host = send(
            port,
            &request("GET", port, path, &[("Host", "elsewhere.example")]),
        );
        assert_eq!(host.reason(), "HOST_NOT_ALLOWED");
        // One method, no query, and the path exactly.
        let wrong_method = send(port, &request("POST", port, path, &[]));
        assert_eq!(
            (wrong_method.status, wrong_method.header("Allow")),
            (405, Some("GET"))
        );
        let query = bare(port, &format!("{path}?verbose=1"));
        assert_eq!(query.reason(), "QUERY_NOT_ALLOWED");
        assert_eq!(bare(port, &format!("{path}/")).status, 401);
    }
    // Nothing else is served without a token.
    for path in [STATUS, SERVICES, ACTIVE, "/fire/v1/health", "/"] {
        assert_eq!(bare(port, path).status, 401, "{path}");
    }
    server.stop();
}

#[test]
fn the_services_are_shown_to_the_admin_with_their_port_and_never_a_secret() {
    let root = state_root();
    let admin = admin_token(root.path());
    let told = Arc::new(Told::default());
    let server = mounted(root.path(), Arc::clone(&told) as Arc<dyn Engines>);
    let port = server.port();
    let id = ServiceId::generate();
    let status: ServiceStatus = serde_json::from_value(json!({
        "service_id": id.to_string(),
        "definition": "service.one",
        "engine": "engine.one",
        "slot": "text",
        "model": "model.one",
        "state": "ready",
        "since": "2026-11-14T10:00:00Z",
        "pid": 4242,
        "port": 51234,
        "restarts": 0,
        "upstream_auth": "bearer",
        "log": format!("services/{id}/logs/engine.log")
    }))
    .unwrap();
    *told.services.lock().unwrap() = vec![status];

    let reply = get(port, SERVICES, &admin);
    assert_eq!(reply.status, 200);
    let document = reply.json();
    let shown = &document["services"][0];
    assert_eq!(shown["service_id"], id.to_string());
    assert_eq!(shown["state"], "ready");
    // The person who runs the machine sees the process and the port (D-F11-22).
    assert_eq!(
        (shown["pid"].as_u64(), shown["port"].as_u64()),
        (Some(4242), Some(51234))
    );
    // No field of the document can hold the engine's secret.
    let names: Vec<&String> = shown.as_object().unwrap().keys().collect();
    assert!(
        names
            .iter()
            .all(|name| !name.contains("secret") && !name.contains("key")),
        "{names:?}"
    );
    // A session reads it as the admin token does; nothing reads it without one.
    let launch = call("POST", port, "/fire/v1/launch-tokens", &admin, &[]).json()["launch_token"]
        .as_str()
        .unwrap()
        .to_owned();
    let session = call("POST", port, "/fire/v1/sessions", &launch, &[]).json()["session_token"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(get(port, SERVICES, &session).json(), document);
    assert_eq!(bare(port, SERVICES).status, 401);
    assert_eq!(get(port, SERVICES, "fire_key_wrong").status, 401);
    server.stop();
}

#[test]
fn what_is_set_up_is_sent_as_it_was_written() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();
    assert_eq!(get(port, ACTIVE, &admin).status, 404);

    // Written with a number no printer of ours would write that way, and a field order of
    // its own: what comes back is that text, with its layout removed and nothing else done.
    let written = format!(
        "{{\n  \"schema_version\": 1,\n  \"machine_id\": \"{}\",\n  \"run_id\": \"{}\",\n  \
         \"kb_release\": 7,\n  \"at\": \"2026-11-14T10:00:00Z\",\n  \"slots\": [{{\"slot\": \
         \"text\", \"engine\": \"engine.one\", \"model\": \"model.one\", \"artifact\": \
         \"artifact.one\", \"service_id\": \"{}\", \"context\": 4096, \"sequences\": 1, \
         \"resident\": true}}]\n}}\n",
        fire_types::MachineId::generate(),
        fire_types::RunId::generate(),
        ServiceId::generate()
    );
    std::fs::write(root.path().join("active.json"), &written).unwrap();
    let reply = get(port, ACTIVE, &admin);
    assert_eq!(reply.status, 200, "{}", reply.body);
    let sent: Value = reply.json();
    assert_eq!(sent, serde_json::from_str::<Value>(&written).unwrap());
    assert_eq!(sent["slots"][0]["model"], "model.one");
    assert!(
        reply
            .body
            .starts_with("{\"schema_version\":1,\"machine_id\"")
    );

    // A file that does not read as what it is is refused, not sent.
    std::fs::write(root.path().join("active.json"), "{ not this }").unwrap();
    assert!(get(port, ACTIVE, &admin).status >= 500);
    server.stop();
}
