// SPDX-License-Identifier: Apache-2.0
//! What may be asked of the engines, and their logs (spec F12, `AR-F12-F14-4`, `AR-F12-F14-5`,
//! `AR-F12-F14-12`; spec F14, D-F14-8, D-F14-12), over real sockets: an engine instance's
//! `offers`, the three acts handed to the `Host` as commands, and the newest lines of its log.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::path::Path;
use std::sync::{Arc, Mutex};

use fire_server::{Accepted, Command, Engines, Host, Refusal, ServedModel, SetupState, UndoList};
use fire_types::endpoint::ResidencyView;
use fire_types::service::ServiceStatus;
use serde_json::{Value, json};
use support::{Reply, admin_token, request, send, state_root};

const SERVICE: &str = "svc_01JD3W5N8Q0000000000000009";
const LOG: &str = "services/svc_01JD3W5N8Q0000000000000009/logs/engine.log";

/// One engine instance in the state `state`, whose log is `LOG`.
struct OneEngine {
    state: &'static str,
}

impl Engines for OneEngine {
    fn services(&self) -> Vec<ServiceStatus> {
        vec![
            serde_json::from_value(json!({
                "service_id": SERVICE,
                "definition": "example-server",
                "engine": "engine.example",
                "slot": "text",
                "model": "model.example",
                "state": self.state,
                "since": "2026-11-18T00:00:00.000Z",
                "restarts": 0,
                "upstream_auth": "bearer",
                "log": LOG,
            }))
            .unwrap(),
        ]
    }

    fn models(&self) -> Vec<ServedModel> {
        Vec::new()
    }
}

/// A `Host` that records what it is handed and answers a residency act with an empty view.
#[derive(Default)]
struct Recording {
    handed: Mutex<Vec<Command>>,
}

impl Host for Recording {
    fn command(&self, command: Command) -> Result<Accepted, Refusal> {
        self.handed.lock().unwrap().push(command);
        Ok(Accepted::Residency(Box::new(ResidencyView {
            idle_unload_s: None,
            devices: Vec::new(),
            instances: Vec::new(),
        })))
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

fn serve(
    root: &Path,
    engines: Arc<dyn Engines>,
    host: Option<Arc<dyn Host>>,
) -> fire_server::ServerHandle {
    let server = fire_server::Server::bind(fire_server::ServerConfig {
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
        engines,
    });
    let server = match host {
        Some(host) => server.with_host(host),
        None => server,
    };
    server.spawn().unwrap()
}

fn post(port: u16, path: &str, token: &str) -> Reply {
    let bearer = format!("Bearer {token}");
    send(
        port,
        &request(
            "POST",
            port,
            path,
            &[("Authorization", &bearer), ("Content-Length", "0")],
        ),
    )
}

fn features(port: u16, admin: &str) -> Vec<String> {
    support::get(port, "/fire/v1/status", admin).json()["api_features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|one| one.as_str().unwrap().to_owned())
        .collect()
}

#[test]
fn an_instance_offers_what_its_state_takes_and_each_act_is_one_command() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Recording::default());
    let server = serve(
        root.path(),
        Arc::new(OneEngine { state: "ready" }),
        Some(Arc::clone(&host) as Arc<dyn Host>),
    );
    let port = server.port();
    let features = features(port, &admin);
    assert!(
        features.iter().any(|one| one == "services_write"),
        "{features:?}"
    );
    assert!(
        features.iter().any(|one| one == "service_logs"),
        "{features:?}"
    );

    let services = support::get(port, "/fire/v1/services", &admin).json();
    assert_eq!(
        services["services"][0]["offers"],
        json!(["stop", "restart"])
    );

    for (act, command) in [
        (
            "start",
            Command::StartService {
                service_id: SERVICE.parse().unwrap(),
            },
        ),
        (
            "stop",
            Command::StopService {
                service_id: SERVICE.parse().unwrap(),
            },
        ),
        (
            "restart",
            Command::RestartService {
                service_id: SERVICE.parse().unwrap(),
            },
        ),
    ] {
        let reply = post(port, &format!("/fire/v1/services/{SERVICE}/{act}"), &admin);
        assert_eq!(reply.status, 202, "{act}: {}", reply.body);
        assert_eq!(host.handed.lock().unwrap().last(), Some(&command));
    }
    // An id spelt another way, or that is not an instance's: nothing is handed.
    for path in [
        "/fire/v1/services/svc_01jd3w5n8q0000000000000009/stop",
        "/fire/v1/services/run_01JD3W5N8Q0000000000000009/stop",
        "/fire/v1/services//stop",
    ] {
        assert_eq!(post(port, path, &admin).status, 404, "{path}");
    }
    assert_eq!(host.handed.lock().unwrap().len(), 3);
    server.stop();

    // A stopped instance offers a start, and nothing is offered by a server with no `Host`.
    let stopped = serve(
        root.path(),
        Arc::new(OneEngine { state: "exited" }),
        Some(Arc::new(Recording::default())),
    );
    let services = support::get(stopped.port(), "/fire/v1/services", &admin).json();
    assert_eq!(services["services"][0]["offers"], json!(["start"]));
    stopped.stop();
    let reading = serve(root.path(), Arc::new(OneEngine { state: "ready" }), None);
    let services = support::get(reading.port(), "/fire/v1/services", &admin).json();
    assert!(
        services["services"][0].get("offers").is_none(),
        "{services}"
    );
    reading.stop();
}

#[test]
fn the_log_is_its_newest_lines_as_they_are_and_only_an_owned_instance_has_one() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), Arc::new(OneEngine { state: "ready" }), None);
    let port = server.port();

    // Before the instance printed anything: an empty log.
    let empty = support::get(port, &format!("/fire/v1/services/{SERVICE}/logs"), &admin);
    assert_eq!(empty.status, 200, "{}", empty.body);
    assert_eq!(empty.json(), json!({ "lines": [], "truncated": false }));

    let path = root
        .path()
        .join(LOG.replace('/', std::path::MAIN_SEPARATOR_STR));
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let text = (1..=250)
        .map(|n| format!("line {n} <b>as written</b>"))
        .collect::<Vec<_>>()
        .join("\n");
    std::fs::write(&path, text).unwrap();
    let log: Value =
        support::get(port, &format!("/fire/v1/services/{SERVICE}/logs"), &admin).json();
    let lines = log["lines"].as_array().unwrap();
    assert_eq!(lines.len(), 200);
    assert_eq!(lines[0], "line 51 <b>as written</b>");
    assert_eq!(lines[199], "line 250 <b>as written</b>");
    assert_eq!(log["truncated"], true);

    let other = support::get(
        port,
        "/fire/v1/services/svc_01JD3W5N8Q000000000000000A/logs",
        &admin,
    );
    assert_eq!(other.status, 404);
    server.stop();
}
