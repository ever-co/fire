// SPDX-License-Identifier: Apache-2.0
//! The page in the binary, and the proof that a server is its root's (spec F12, A-F12-30,
//! A-F12-31's Rust half, A-F12-41's server half).

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::path::Path;
use std::sync::Arc;

use fire_server::{Accepted, Command, Host, Operation, Refusal, SetupState, UndoList, identity};
use support::{Reply, admin_token, request, send, state_root};

/// A `Host` that accepts nothing: the page is served with a `Host`, and needs none of it.
struct Idle;

impl Host for Idle {
    fn command(&self, _command: Command) -> Result<Accepted, Refusal> {
        Err(fire_server::ApiError::not_found())
    }
    fn operation(&self) -> Option<Operation> {
        None
    }
    fn setup(&self) -> SetupState {
        SetupState::default()
    }
    fn undoable(&self) -> Result<UndoList, Refusal> {
        Ok(UndoList::default())
    }
}

fn serve(root: &Path, host: bool) -> fire_server::ServerHandle {
    let server = fire_server::Server::bind(fire_server::ServerConfig {
        root: root.to_path_buf(),
        port: 0,
        build: support::build(),
        limits: support::quick(),
        log: None,
    })
    .unwrap();
    let server = if host {
        server.with_host(Arc::new(Idle))
    } else {
        server
    };
    server.spawn().unwrap()
}

/// The manifest the page was compiled from.
fn manifest() -> serde_json::Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("web")
        .join("manifest.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn get_page(port: u16, path: &str, headers: &[(&str, &str)]) -> Reply {
    send(port, &request("GET", port, path, headers))
}

/// A-F12-30: `/` and every file of the manifest are served without a token, with the manifest's
/// media type and the page's policy; nothing that only resembles them is.
#[test]
fn the_page_and_its_files_are_served_without_a_token_and_nothing_else_is() {
    let root = state_root();
    let server = serve(root.path(), true);
    let port = server.port();
    let manifest = manifest();
    let files = manifest["files"].as_array().unwrap();
    assert_ne!(files.len(), 0);
    for file in files {
        let path = file["path"].as_str().unwrap();
        let address = if path == "index.html" {
            "/".to_owned()
        } else {
            format!("/{path}")
        };
        let reply = get_page(port, &address, &[("Sec-Fetch-Site", "none")]);
        assert_eq!(reply.status, 200, "{address}");
        assert_eq!(reply.header("content-type"), file["media_type"].as_str());
        let raw_body = &reply.raw[reply.head.len() + 4..];
        assert_eq!(
            u64::try_from(raw_body.len()).unwrap(),
            file["bytes"].as_u64().unwrap(),
            "{address}"
        );
        let policy = reply.header("content-security-policy").unwrap();
        assert!(policy.contains("script-src 'self'"), "{policy}");
        assert!(!policy.contains("unsafe-inline"));
        assert_eq!(
            reply.header("cross-origin-opener-policy"),
            Some("same-origin")
        );
        assert!(!reply.has_header_starting("access-control-"));
        // From the page itself, too.
        let again = get_page(port, &address, &[("Sec-Fetch-Site", "same-origin")]);
        assert_eq!(again.status, 200);
    }

    // Each of these is no file of the page: without a token, the one 401.
    for path in [
        "/index.html",
        "/favicon.svg",
        "/assets/",
        "/assets/not-in-the-manifest.js",
        "/assets/../index.html",
        "/Assets/favicon.svg",
    ] {
        let reply = get_page(port, path, &[]);
        assert_eq!(reply.status, 401, "{path}");
    }
    // Their own checks: a query, another method.
    assert_eq!(get_page(port, "/?x=1", &[]).status, 400);
    let posted = send(
        port,
        &request("POST", port, "/", &[("Content-Length", "0")]),
    );
    assert_eq!(posted.status, 405);
    assert_eq!(posted.header("allow"), Some("GET"));
    // Another site linking to, framing or loading it, and a re-pointed host name.
    for site in ["cross-site", "same-site"] {
        let reply = get_page(port, "/", &[("Sec-Fetch-Site", site)]);
        assert_eq!(reply.status, 403, "{site}");
    }
    let foreign = get_page(port, "/", &[("Host", "attacker.example")]);
    assert_eq!(foreign.status, 403);
    assert_eq!(foreign.reason(), "HOST_NOT_ALLOWED");
    server.stop();
}

/// D-F12-73: without a `Host` the server is M4's, and serves no page.
#[test]
fn a_server_without_a_host_serves_no_page() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), false);
    assert_eq!(get_page(server.port(), "/", &[]).status, 401);
    let status = support::get(server.port(), "/fire/v1/status", &admin).json();
    assert!(
        !status["api_features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|feature| feature == "web")
    );
    server.stop();
}

/// With a `Host` and a page compiled in, `api_features` names `web`.
#[test]
fn the_status_names_the_page() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), true);
    let status = support::get(server.port(), "/fire/v1/status", &admin).json();
    assert!(
        status["api_features"]
            .as_array()
            .unwrap()
            .iter()
            .any(|feature| feature == "web")
    );
    server.stop();
}

/// A-F12-41, the server's half: `/health` with one challenge proves the port it is bound to with
/// the root's token; with none, two, or another shape, it answers as before, with no proof.
#[test]
fn health_proves_the_root_for_its_own_port_and_otherwise_answers_as_before() {
    let root = state_root();
    let admin = admin_token(root.path());
    for host in [false, true] {
        let server = serve(root.path(), host);
        let port = server.port();
        let challenge = identity::challenge().unwrap();
        let reply = get_page(port, "/health", &[(identity::CHALLENGE_HEADER, &challenge)]);
        assert_eq!(reply.status, 200);
        let proof = reply.header(identity::PROOF_HEADER).unwrap();
        assert!(identity::verify(&admin, port, &challenge, proof));
        assert!(!identity::verify(
            &admin,
            port.wrapping_add(1),
            &challenge,
            proof
        ));
        assert_eq!(reply.body, "");
        assert!(
            !reply
                .raw
                .windows(admin.len())
                .any(|window| window == admin.as_bytes())
        );

        let plain = get_page(port, "/health", &[]);
        assert_eq!(plain.status, 200);
        assert!(plain.header(identity::PROOF_HEADER).is_none());
        for refused in [
            vec![
                (identity::CHALLENGE_HEADER, challenge.as_str()),
                (identity::CHALLENGE_HEADER, challenge.as_str()),
            ],
            vec![(identity::CHALLENGE_HEADER, "short")],
        ] {
            let reply = get_page(port, "/health", &refused);
            assert_eq!(reply.status, 200);
            assert!(reply.header(identity::PROOF_HEADER).is_none());
        }
        let upper = challenge.to_uppercase();
        let reply = get_page(port, "/health", &[(identity::CHALLENGE_HEADER, &upper)]);
        assert!(reply.header(identity::PROOF_HEADER).is_none());
        server.stop();
    }
}
