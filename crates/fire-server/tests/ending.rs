// SPDX-License-Identifier: Apache-2.0
//! The server's id and its orderly end through the local API (spec F12, `AR-F12-F16-1`,
//! `AR-F12-F16-2`; spec F16, D-F16-5, D-F16-19), over real sockets.
//!
//! A `Host` here records whether it was asked to end. Only the admin token's holder may ask; a
//! page's session, a launch token, no token, another method or a body is refused, and the `Host`
//! is not asked.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::path::Path;
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

use fire_server::{Accepted, Command, Host, Refusal, SetupState, UndoList};
use support::{Reply, admin_token, call, get, request, send, state_root};

/// A `Host` that counts how often it was asked to end, says whether it can, and tells a waiting
/// test the moment it is asked.
struct Ends {
    can: bool,
    asked: Mutex<usize>,
    told: Condvar,
}

impl Ends {
    fn new(can: bool) -> Self {
        Self {
            can,
            asked: Mutex::new(0),
            told: Condvar::new(),
        }
    }

    /// How often it was asked, now.
    fn asked(&self) -> usize {
        *self.asked.lock().unwrap()
    }

    /// How often it was asked, once it was asked at least once or `bound` has passed.
    fn asked_within(&self, bound: Duration) -> usize {
        let asked = self.asked.lock().unwrap();
        *self
            .told
            .wait_timeout_while(asked, bound, |asked| *asked == 0)
            .unwrap()
            .0
    }
}

impl Host for Ends {
    fn command(&self, _command: Command) -> Result<Accepted, Refusal> {
        Err(fire_server::ApiError::not_found())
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

    fn ends(&self) -> bool {
        self.can
    }

    fn end(&self) {
        *self.asked.lock().unwrap() += 1;
        self.told.notify_all();
    }
}

fn serve_with(root: &Path, host: Arc<dyn Host>) -> fire_server::ServerHandle {
    fire_server::Server::bind(fire_server::ServerConfig {
        root: root.to_path_buf(),
        port: 0,
        build: support::build(),
        limits: support::quick(),
        log: None,
    })
    .unwrap()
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

/// A session, opened as a page opens one: a launch token from the admin token, presented once.
fn session(port: u16, admin: &str) -> String {
    let launch = post(port, "/fire/v1/launch-tokens", admin, "").json();
    let launch = launch["launch_token"].as_str().unwrap().to_owned();
    let opened = post(port, "/fire/v1/sessions", &launch, "").json();
    opened["session_token"].as_str().unwrap().to_owned()
}

#[test]
fn a_server_names_itself_in_its_status_and_in_every_launch_token() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Ends::new(true));
    let server = serve_with(root.path(), host);
    let status = get(server.port(), "/fire/v1/status", &admin).json();
    let id = status["server_id"].as_str().unwrap().to_owned();
    assert!(id.parse::<fire_types::ServerId>().is_ok(), "{id}");
    let launch = post(server.port(), "/fire/v1/launch-tokens", &admin, "").json();
    assert_eq!(launch["server_id"], id.as_str());
    // The token the process mints for itself names the same server (`fire serve --open`).
    assert_eq!(
        server
            .launch_token()
            .unwrap()
            .server_id
            .unwrap()
            .to_string(),
        id
    );
    assert!(
        status["api_features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|feature| feature == "shutdown")
    );
    server.stop();

    // Another start of a server is another id, on the same root.
    let again = serve_with(root.path(), Arc::new(Ends::new(true)));
    let other = get(again.port(), "/fire/v1/status", &admin).json();
    assert_ne!(other["server_id"].as_str().unwrap(), id);
    again.stop();
}

#[test]
fn only_the_admin_token_ends_the_server_and_the_answer_comes_first() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Ends::new(true));
    let server = serve_with(root.path(), Arc::clone(&host) as Arc<dyn Host>);
    let port = server.port();
    let id = get(port, "/fire/v1/status", &admin).json()["server_id"].clone();

    // A page's session cannot end the server it talks to; nor a launch token, nor no token.
    let page = session(port, &admin);
    assert_eq!(post(port, "/fire/v1/shutdown", &page, "").status, 401);
    let launch = post(port, "/fire/v1/launch-tokens", &admin, "").json();
    let launch = launch["launch_token"].as_str().unwrap();
    assert_eq!(post(port, "/fire/v1/shutdown", launch, "").status, 401);
    let bare = send(
        port,
        &request(
            "POST",
            port,
            "/fire/v1/shutdown",
            &[("Content-Length", "0")],
        ),
    );
    assert_eq!(bare.status, 401);
    // Another method, or a body: refused, and nothing ends.
    let read = call("GET", port, "/fire/v1/shutdown", &admin, &[]);
    assert_eq!(read.status, 405);
    assert_eq!(read.header("allow"), Some("POST"));
    assert_ne!(post(port, "/fire/v1/shutdown", &admin, "{}").status, 202);
    assert_eq!(host.asked(), 0);

    let ending = post(port, "/fire/v1/shutdown", &admin, "");
    assert_eq!(ending.status, 202, "{}", ending.body);
    assert_eq!(ending.json()["server_id"], id);
    // The answer is sent before the end begins, so the `Host` is asked just after it: the test
    // waits for that moment as the `Host` tells it, bounded only so a failure cannot hang.
    assert_eq!(host.asked_within(Duration::from_secs(60)), 1);
    server.stop();
}

#[test]
fn a_host_that_cannot_end_is_not_offered_the_route() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Ends::new(false));
    let server = serve_with(root.path(), Arc::clone(&host) as Arc<dyn Host>);
    let status = get(server.port(), "/fire/v1/status", &admin).json();
    assert!(
        !status["api_features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|feature| feature == "shutdown")
    );
    assert_eq!(
        post(server.port(), "/fire/v1/shutdown", &admin, "").status,
        404
    );
    assert_eq!(host.asked(), 0);
    server.stop();

    // A server with no `Host` at all is M4's: no such route.
    let plain = support::serve(root.path(), support::quick());
    assert_eq!(
        post(plain.port(), "/fire/v1/shutdown", &admin, "").status,
        404
    );
    plain.stop();
}
