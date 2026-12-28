// SPDX-License-Identifier: Apache-2.0
//! The threat model of spec F12 §3, one line at a time, over real sockets.
//!
//! Every test starts a real server on a port the operating system chose, against a state root
//! `fire-state` created, and speaks to it through a TCP connection carrying exactly the bytes
//! the test wrote. The names say which line of the threat model a test holds; if a control is
//! removed, the test named for it fails.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::io::{Read, Write};
use std::net::Ipv4Addr;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fire_server::{Limits, Server, ServerConfig};
use support::{
    Reply, admin_token, call, connect, get, quick, read_reply, read_until, request, send,
    send_while_reading, serve, serve_logged, snapshot, state_root, try_send,
};

const STATUS: &str = "/fire/v1/status";
const LAUNCH: &str = "/fire/v1/launch-tokens";
const SESSIONS: &str = "/fire/v1/sessions";

/// Every route of the server, with the method it answers.
const ROUTES: [(&str, &str); 12] = [
    ("GET", "/fire/v1/status"),
    ("GET", "/fire/v1/machine"),
    ("GET", "/fire/v1/machine/class"),
    ("GET", "/fire/v1/kb"),
    ("GET", "/fire/v1/brain"),
    ("GET", "/fire/v1/catalog"),
    ("GET", "/fire/v1/catalog/models"),
    ("GET", "/fire/v1/runs"),
    ("GET", "/fire/v1/events"),
    ("GET", "/fire/v1/openapi.json"),
    ("POST", "/fire/v1/launch-tokens"),
    ("POST", "/fire/v1/sessions"),
];

fn field(reply: &Reply, name: &str) -> String {
    reply.json()[name].as_str().unwrap().to_owned()
}

/// Mints a launch token with the admin token.
fn launch_token(port: u16, admin: &str) -> String {
    let reply = call("POST", port, LAUNCH, admin, &[]);
    assert_eq!(reply.status, 201, "{}", reply.body);
    field(&reply, "launch_token")
}

/// Opens a session the way a page would: admin mints, launch opens.
fn session_token(port: u16, admin: &str) -> String {
    let launch = launch_token(port, admin);
    let reply = call("POST", port, SESSIONS, &launch, &[]);
    assert_eq!(reply.status, 201, "{}", reply.body);
    field(&reply, "session_token")
}

// ── T1: a machine on the network connects to the port ───────────────────────────────────────

#[test]
fn t1_the_server_listens_on_the_loopback_address_and_nowhere_else() {
    let root = state_root();
    let server = serve(root.path(), quick());
    assert_eq!(server.address().ip(), Ipv4Addr::LOCALHOST);
    assert!(server.address().ip().is_loopback());

    // The same port on this machine's other addresses has nobody behind it. The address a
    // socket would use to reach the outside is found without sending anything.
    let probe = std::net::UdpSocket::bind("0.0.0.0:0").unwrap();
    if probe.connect("192.0.2.1:9").is_ok()
        && let Ok(local) = probe.local_addr()
        && !local.ip().is_loopback()
        && !local.ip().is_unspecified()
    {
        let outside = std::net::SocketAddr::new(local.ip(), server.port());
        let reached = std::net::TcpStream::connect_timeout(&outside, Duration::from_millis(500));
        assert!(
            reached.is_err(),
            "the server answered on {outside}, which is not the loopback address"
        );
    }
    server.stop();
}

#[test]
fn t1_a_server_cannot_be_built_with_an_address() {
    // The configuration has a port and no address: this is the whole of what a caller can say
    // about where the server listens. The destructuring fails to compile if a field is added,
    // so adding an address means coming here first.
    let root = state_root();
    let ServerConfig {
        root: _,
        port: _,
        build: _,
        limits: _,
        log: _,
    } = ServerConfig {
        root: root.path().to_path_buf(),
        port: 0,
        build: support::build(),
        limits: Limits::default(),
        log: None,
    };
    for listen in [
        "0.0.0.0:3473",
        "192.168.1.20:3473",
        "[::]:3473",
        "fire.example:3473",
    ] {
        let error = fire_server::port_from_settings(listen).unwrap_err();
        assert_eq!(error.class().name(), "listen_failed");
        assert_eq!(error.class().number(), 46);
        assert_eq!(error.reason(), Some("NOT_LOOPBACK"));
    }
}

#[test]
fn t1_a_taken_port_is_a_named_failure_and_not_another_port() {
    let root = state_root();
    let first = serve(root.path(), quick());
    let second = Server::bind(ServerConfig {
        root: root.path().to_path_buf(),
        port: first.port(),
        build: support::build(),
        limits: quick(),
        log: None,
    });
    let error = second.unwrap_err();
    assert_eq!(error.class().name(), "listen_failed");
    assert_eq!(error.reason(), Some("ADDRESS_IN_USE"));
    first.stop();
}

// ── T2: a local process without the token ───────────────────────────────────────────────────

#[test]
fn t2_no_route_answers_without_a_token() {
    let root = state_root();
    let server = serve(root.path(), quick());
    for (method, path) in ROUTES {
        let reply = send(server.port(), &request(method, server.port(), path, &[]));
        assert_eq!(reply.status, 401, "{method} {path}");
        assert_eq!(reply.code(), "unauthorised");
        assert_eq!(reply.json()["error"]["exit_code"], 41);
        assert_eq!(reply.header("www-authenticate"), Some("Bearer"));
    }
    server.stop();
}

// ── T3 and T4: guessing, and learning from a refusal ────────────────────────────────────────

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one list of every way a token can be wrong, each compared with the same answer"
)]
fn t4_every_kind_of_wrong_token_gets_the_same_bytes() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();

    let session = session_token(port, &admin);
    let spent = {
        let launch = launch_token(port, &admin);
        assert_eq!(call("POST", port, SESSIONS, &launch, &[]).status, 201);
        launch
    };
    let unused_launch = launch_token(port, &admin);
    let first_differs = admin.replacen("fire_adm_", "fire_adn_", 1);
    let mut last_differs = admin.clone();
    let last = last_differs.pop().unwrap();
    last_differs.push(if last == '0' { '1' } else { '0' });
    let unknown_session = format!("fire_ses_{}", "0".repeat(64));

    let none = send(port, &request("GET", port, STATUS, &[]));
    assert_eq!(none.status, 401);

    let mut replies = vec![
        (
            "an empty header",
            send(
                port,
                &request("GET", port, STATUS, &[("Authorization", "")]),
            ),
        ),
        (
            "another scheme",
            send(
                port,
                &request(
                    "GET",
                    port,
                    STATUS,
                    &[("Authorization", &format!("Basic {admin}"))],
                ),
            ),
        ),
        (
            "no scheme",
            send(
                port,
                &request("GET", port, STATUS, &[("Authorization", &admin)]),
            ),
        ),
        (
            "a bearer with nothing",
            send(
                port,
                &request("GET", port, STATUS, &[("Authorization", "Bearer ")]),
            ),
        ),
        (
            "two headers",
            send(
                port,
                &request(
                    "GET",
                    port,
                    STATUS,
                    &[
                        ("Authorization", &format!("Bearer {admin}")),
                        ("Authorization", &format!("Bearer {admin}")),
                    ],
                ),
            ),
        ),
        ("a first character", get(port, STATUS, &first_differs)),
        ("a last character", get(port, STATUS, &last_differs)),
        (
            "a token one short",
            get(port, STATUS, &admin[..admin.len() - 1]),
        ),
        ("an unknown session", get(port, STATUS, &unknown_session)),
        (
            "a spent launch token",
            call("POST", port, SESSIONS, &spent, &[]),
        ),
        (
            "a launch token at a resource",
            get(port, STATUS, &unused_launch),
        ),
        (
            "a session at the launch-token route",
            call("POST", port, LAUNCH, &session, &[]),
        ),
        (
            "a session at the session route",
            call("POST", port, SESSIONS, &session, &[]),
        ),
        (
            "the admin token at the session route",
            call("POST", port, SESSIONS, &admin, &[]),
        ),
        // The path does not matter: one that exists and one that does not answer alike.
        (
            "no token, no such path",
            send(port, &request("GET", port, "/fire/v1/nothing", &[])),
        ),
        (
            "no token, another method",
            send(port, &request("DELETE", port, STATUS, &[])),
        ),
        ("a wrong token, the root", get(port, "/", &first_differs)),
    ];
    // … and the launch token that was shown at a resource is spent by that.
    replies.push((
        "a launch token after the wrong door",
        call("POST", port, SESSIONS, &unused_launch, &[]),
    ));

    for (what, reply) in &replies {
        assert_eq!(
            reply.raw, none.raw,
            "{what} is told apart from a missing token"
        );
    }
    // The one sentence says nothing about which of these it was.
    let message = none.json()["error"]["message"].as_str().unwrap().to_owned();
    assert_eq!(message, "this request is not authorised");
    assert!(none.json()["error"].get("reason").is_none());
    server.stop();
}

#[test]
fn t3_the_right_token_is_accepted_and_a_near_miss_is_not() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();
    assert_eq!(get(port, STATUS, &admin).status, 200);
    // Every single-character change of the token is refused, wherever the character sits: the
    // comparison has no position at which a wrong token starts to look right.
    for index in [0, 4, 9, 10, 40, admin.len() - 1] {
        let mut bytes = admin.clone().into_bytes();
        bytes[index] = if bytes[index] == b'0' { b'1' } else { b'0' };
        let near = String::from_utf8(bytes).unwrap();
        assert_eq!(get(port, STATUS, &near).status, 401, "changed at {index}");
    }
    // Longer and shorter than a token: the length is not what is compared.
    assert_eq!(get(port, STATUS, &format!("{admin}00")).status, 401);
    assert_eq!(get(port, STATUS, &"a".repeat(4000)).status, 401);
    server.stop();
}

// ── T6: DNS rebinding ───────────────────────────────────────────────────────────────────────

#[test]
fn t6_an_unexpected_host_is_refused_whatever_the_token_says() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();
    let other_port = if port == 3473 { 3474 } else { 3473 };

    for host in [
        "attacker.example".to_owned(),
        format!("attacker.example:{port}"),
        "127.0.0.1".to_owned(),
        "localhost".to_owned(),
        format!("127.0.0.1:{other_port}"),
        format!("localhost.:{port}"),
        format!("127.0.0.1:{port}.attacker.example"),
        format!("[::1]:{port}"),
        format!("0.0.0.0:{port}"),
    ] {
        let reply = call("GET", port, STATUS, &admin, &[("Host", &host)]);
        assert_eq!(reply.status, 403, "Host: {host}");
        assert_eq!(reply.code(), "forbidden");
        assert_eq!(reply.reason(), "HOST_NOT_ALLOWED");
        assert_eq!(reply.json()["error"]["exit_code"], 42);
    }

    // Two `Host` headers, and none at all.
    let bearer = format!("Bearer {admin}");
    let own = format!("127.0.0.1:{port}");
    let two = send(
        port,
        &request(
            "GET",
            port,
            STATUS,
            &[
                ("Host", &own),
                ("Host", "attacker.example"),
                ("Authorization", &bearer),
            ],
        ),
    );
    assert_eq!(two.reason(), "HOST_NOT_ALLOWED");
    let none = send(
        port,
        format!("GET {STATUS} HTTP/1.1\r\nAuthorization: {bearer}\r\n\r\n").as_bytes(),
    );
    assert_eq!(none.reason(), "HOST_NOT_ALLOWED");
    // An absolute address in the request line cannot name a second host.
    let absolute = send(
        port,
        format!("GET http://attacker.example{STATUS} HTTP/1.1\r\nHost: {own}\r\nAuthorization: {bearer}\r\n\r\n").as_bytes(),
    );
    assert_eq!(absolute.reason(), "MALFORMED_REQUEST");

    // The three spellings of this server's own name pass.
    for host in [
        format!("127.0.0.1:{port}"),
        format!("localhost:{port}"),
        format!("LOCALHOST:{port}"),
    ] {
        let reply = call("GET", port, STATUS, &admin, &[("Host", &host)]);
        assert_eq!(reply.status, 200, "Host: {host}");
    }
    server.stop();
}

#[test]
fn t6_the_host_is_checked_before_the_token() {
    // Without a token, a wrong host is still the host's refusal: the check that protects
    // against a relayed request does not wait for the one that could be satisfied by theft.
    let root = state_root();
    let server = serve(root.path(), quick());
    let port = server.port();
    let reply = send(
        port,
        &request("GET", port, STATUS, &[("Host", "attacker.example")]),
    );
    assert_eq!(reply.status, 403);
    assert_eq!(reply.reason(), "HOST_NOT_ALLOWED");
    server.stop();
}

// ── T5: cross-site requests ─────────────────────────────────────────────────────────────────

#[test]
fn t5_a_request_from_another_origin_is_refused_whatever_the_token_says() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();

    for origin in [
        "http://attacker.example".to_owned(),
        "https://attacker.example".to_owned(),
        "null".to_owned(),
        "http://127.0.0.1:5173".to_owned(),
        "http://localhost:5173".to_owned(),
        format!("https://127.0.0.1:{port}"),
        format!("http://127.0.0.1:{port}.attacker.example"),
        format!("http://127.0.0.1:{port}/"),
    ] {
        let reply = call("GET", port, STATUS, &admin, &[("Origin", &origin)]);
        assert_eq!(reply.status, 403, "Origin: {origin}");
        assert_eq!(reply.reason(), "ORIGIN_NOT_ALLOWED", "Origin: {origin}");
    }
    for site in ["cross-site", "same-site"] {
        let reply = call("GET", port, STATUS, &admin, &[("Sec-Fetch-Site", site)]);
        assert_eq!(reply.status, 403, "Sec-Fetch-Site: {site}");
        assert_eq!(reply.reason(), "ORIGIN_NOT_ALLOWED");
    }

    // The server's own origin, and a request the browser says is same-origin, pass.
    for origin in [
        format!("http://127.0.0.1:{port}"),
        format!("http://localhost:{port}"),
    ] {
        let reply = call(
            "GET",
            port,
            STATUS,
            &admin,
            &[("Origin", &origin), ("Sec-Fetch-Site", "same-origin")],
        );
        assert_eq!(reply.status, 200, "Origin: {origin}");
    }
    server.stop();
}

#[test]
fn t5_a_preflight_is_refused_and_no_response_ever_grants_cross_origin_access() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();

    // What a browser sends before a cross-origin request with an `Authorization` header.
    let preflight = send(
        port,
        &request(
            "OPTIONS",
            port,
            STATUS,
            &[
                ("Origin", "http://attacker.example"),
                ("Access-Control-Request-Method", "GET"),
                ("Access-Control-Request-Headers", "authorization"),
            ],
        ),
    );
    assert_eq!(preflight.status, 403);
    assert_eq!(preflight.reason(), "ORIGIN_NOT_ALLOWED");
    // … and one from the server's own origin has nothing to be granted either.
    let own = send(
        port,
        &request(
            "OPTIONS",
            port,
            STATUS,
            &[
                ("Origin", &format!("http://127.0.0.1:{port}")),
                ("Authorization", &format!("Bearer {admin}")),
            ],
        ),
    );
    assert_eq!(own.status, 405);

    let mut replies = vec![preflight, own];
    replies.push(get(port, STATUS, &admin));
    replies.push(get(port, "/fire/v1/openapi.json", &admin));
    replies.push(get(port, "/fire/v1/nothing", &admin));
    replies.push(send(port, &request("GET", port, STATUS, &[])));
    replies.push(call(
        "GET",
        port,
        STATUS,
        &admin,
        &[("Origin", "http://attacker.example")],
    ));
    replies.push(call(
        "GET",
        port,
        STATUS,
        &admin,
        &[("Host", "attacker.example")],
    ));
    replies.push(call(
        "POST",
        port,
        LAUNCH,
        &admin,
        &[("Origin", &format!("http://127.0.0.1:{port}"))],
    ));
    replies.push(send(port, b"nonsense\r\n\r\n"));
    for reply in &replies {
        assert!(
            !reply.head.contains("access-control-"),
            "a response carries a cross-origin grant:\n{}",
            reply.head
        );
        // T17: and none of them can be cached, sniffed, embedded or framed.
        assert_eq!(reply.header("cache-control"), Some("no-store"));
        assert_eq!(reply.header("x-content-type-options"), Some("nosniff"));
        assert_eq!(
            reply.header("cross-origin-resource-policy"),
            Some("same-origin")
        );
        assert_eq!(
            reply.header("content-security-policy"),
            Some("default-src 'none'; frame-ancestors 'none'")
        );
        assert_eq!(reply.header("referrer-policy"), Some("no-referrer"));
        assert_eq!(reply.header("connection"), Some("close"));
    }
    server.stop();
}

// ── T7: the token in a URL ──────────────────────────────────────────────────────────────────

#[test]
fn t7_a_token_in_the_address_is_refused_even_beside_a_valid_header() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();

    for target in [
        format!("{STATUS}?token={admin}"),
        format!("{STATUS}?access_token={admin}"),
        format!("{STATUS}?x={admin}"),
        format!("{STATUS}?TOKEN=abc"),
        format!("{STATUS}/{admin}"),
    ] {
        // With the right header as well …
        let with_header = get(port, &target, &admin);
        assert_eq!(with_header.status, 400, "{target}");
        assert_eq!(with_header.code(), "bad_request");
        assert_eq!(with_header.reason(), "CREDENTIAL_IN_URL");
        // … and with the query alone.
        let alone = send(port, &request("GET", port, &target, &[]));
        assert_eq!(alone.reason(), "CREDENTIAL_IN_URL", "{target}");
        // The refusal does not repeat what was sent.
        assert!(!with_header.body.contains(&admin));
        assert!(!alone.body.contains(&admin));
    }
    server.stop();
}

// ── T8: the token in the server's own output ────────────────────────────────────────────────

#[test]
fn t8_no_log_line_and_no_refusal_ever_holds_a_token() {
    let root = state_root();
    let admin = admin_token(root.path());
    let lines: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&lines);
    let server = serve_logged(
        root.path(),
        quick(),
        Some(Box::new(move |summary| {
            sink.lock().unwrap().push(summary.to_string());
        })),
    );
    let port = server.port();

    let launch = launch_token(port, &admin);
    let session = {
        let reply = call("POST", port, SESSIONS, &launch, &[]);
        field(&reply, "session_token")
    };
    let secrets = [admin.clone(), launch.clone(), session.clone()];

    // The token in every place a client could put it.
    let bearer = format!("Bearer {admin}");
    let mut bodies = Vec::new();
    for raw in [
        request("GET", port, STATUS, &[("Authorization", &bearer)]),
        request("GET", port, &format!("{STATUS}?token={admin}"), &[]),
        request("GET", port, &format!("/{admin}"), &[("Authorization", &bearer)]),
        request("GET", port, &format!("/fire/v1/{session}"), &[]),
        request(&admin, port, STATUS, &[]),
        request("GET", port, STATUS, &[("Host", &admin)]),
        request("GET", port, STATUS, &[("Origin", &admin), ("Authorization", &bearer)]),
        request("GET", port, STATUS, &[("X-Token", &admin)]),
        request("GET", port, STATUS, &[("Cookie", &format!("token={session}"))]),
        request("GET", port, "/fire/v1/nothing", &[("Authorization", &format!("Bearer {session}"))]),
        request("POST", port, STATUS, &[("Authorization", &bearer)]),
        request("GET", port, "/fire/v1/kb", &[("Authorization", &bearer)]),
        request("GET", port, "/fire/v1/openapi.json", &[("Authorization", &bearer)]),
        format!("GET {STATUS} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: {bearer}\r\nContent-Length: 4\r\n\r\n{}", &admin[..4]).into_bytes(),
        format!("{admin}\r\n\r\n").into_bytes(),
    ] {
        bodies.push(send(port, &raw));
    }
    server.stop();

    for reply in &bodies {
        let text = String::from_utf8_lossy(&reply.raw);
        for secret in &secrets {
            assert!(
                !text.contains(secret.as_str()),
                "a response holds a token:\n{text}"
            );
        }
    }
    let lines = lines.lock().unwrap();
    assert!(lines.len() >= bodies.len(), "every request has a line");
    for line in lines.iter() {
        for secret in &secrets {
            assert!(
                !line.contains(secret.as_str()),
                "a log line holds a token: {line}"
            );
        }
        // A line is fixed words: nothing of a token's shape, and no query.
        assert!(!line.contains("fire_"), "{line}");
        assert!(!line.contains('?'), "{line}");
    }
    assert!(lines.iter().any(|line| line == "GET /fire/v1/status 200"));
    assert!(
        lines
            .iter()
            .any(|line| line == "GET - 400 bad_request CREDENTIAL_IN_URL")
    );
    assert!(lines.iter().any(|line| line == "- - 401 unauthorised"));
}

// ── T9 and T10: launch tokens and sessions ──────────────────────────────────────────────────

#[test]
fn t9_a_launch_token_opens_one_session_once_and_expires() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();

    let minted = call("POST", port, LAUNCH, &admin, &[]);
    assert_eq!(minted.status, 201);
    let launch = field(&minted, "launch_token");
    assert!(launch.starts_with("fire_lch_") && launch.len() == 9 + 64);

    // Once.
    let opened = call("POST", port, SESSIONS, &launch, &[]);
    assert_eq!(opened.status, 201);
    let session = field(&opened, "session_token");
    assert!(session.starts_with("fire_ses_") && session.len() == 9 + 64);
    assert_eq!(get(port, STATUS, &session).status, 200);
    // Not twice.
    assert_eq!(call("POST", port, SESSIONS, &launch, &[]).status, 401);

    // Shown first at a resource, it is refused there and spent.
    let stray = launch_token(port, &admin);
    assert_eq!(get(port, STATUS, &stray).status, 401);
    assert_eq!(call("POST", port, SESSIONS, &stray, &[]).status, 401);

    // The two routes take no other method and no query.
    let wrong_method = call("GET", port, LAUNCH, &admin, &[]);
    assert_eq!(wrong_method.status, 405);
    assert_eq!(wrong_method.header("allow"), Some("POST"));
    assert_eq!(
        call("POST", port, &format!("{LAUNCH}?n=2"), &admin, &[]).reason(),
        "QUERY_NOT_ALLOWED"
    );
    server.stop();

    // Past its lifetime it opens nothing. A server of its own with a short lifetime, and only
    // the refusal is asserted: on a busy machine a slow test makes the token older, never
    // younger.
    let brief = serve(
        root.path(),
        Limits {
            launch_ttl: Duration::from_millis(200),
            ..quick()
        },
    );
    let late = launch_token(brief.port(), &admin);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(call("POST", brief.port(), SESSIONS, &late, &[]).status, 401);
    brief.stop();
}

#[test]
fn t10_a_session_reads_but_cannot_mint_expires_and_dies_with_the_server() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();
    let session = session_token(port, &admin);

    assert_eq!(get(port, STATUS, &session).status, 200);
    assert_eq!(get(port, "/fire/v1/openapi.json", &session).status, 200);
    // It cannot make more of itself.
    assert_eq!(call("POST", port, LAUNCH, &session, &[]).status, 401);
    assert_eq!(call("POST", port, SESSIONS, &session, &[]).status, 401);

    server.stop();

    // Past its lifetime it reads nothing. A server of its own with a short lifetime, and only
    // the refusal is asserted: on a busy machine a slow test makes the session older, never
    // younger.
    let brief = serve(
        root.path(),
        Limits {
            session_ttl: Duration::from_millis(200),
            ..quick()
        },
    );
    let expiring = session_token(brief.port(), &admin);
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(get(brief.port(), STATUS, &expiring).status, 401);
    // The admin token does not expire.
    assert_eq!(get(brief.port(), STATUS, &admin).status, 200);
    brief.stop();

    // A new server on the same state root knows the admin token and no session of the old one.
    let again = serve(root.path(), quick());
    let fresh = session_token(port_of(&again), &admin);
    again.stop();
    let third = serve(root.path(), quick());
    assert_eq!(get(third.port(), STATUS, &fresh).status, 401);
    assert_eq!(get(third.port(), STATUS, &admin).status, 200);
    third.stop();
}

fn port_of(server: &fire_server::ServerHandle) -> u16 {
    server.port()
}

// ── T11: a request that would change the machine ────────────────────────────────────────────

#[test]
fn t11_no_resource_answers_a_writing_method_and_the_state_root_is_untouched() {
    let root = state_root();
    support::sync_knowledge_base(root.path());
    let admin = admin_token(root.path());
    let before = snapshot(root.path());

    let server = serve(root.path(), quick());
    let port = server.port();
    for (_, path) in ROUTES.iter().filter(|(method, _)| *method == "GET") {
        for method in [
            "POST", "PUT", "PATCH", "DELETE", "HEAD", "OPTIONS", "TRACE", "FETCH",
        ] {
            let reply = call(method, port, path, &admin, &[]);
            assert_eq!(reply.status, 405, "{method} {path}");
            assert_eq!(reply.code(), "bad_request");
            assert_eq!(reply.reason(), "METHOD_NOT_ALLOWED");
            assert_eq!(reply.header("allow"), Some("GET"));
        }
        // And reading it changes nothing either. (The stream is read by its own tests.)
        if *path == "/fire/v1/catalog/models" {
            // The one resource with a query: without it there is nothing to rank for.
            let read = get(port, &format!("{path}?slot=text&intent=balanced"), &admin);
            assert_eq!(read.status, 200, "GET {path}: {}", read.body);
        } else if *path != "/fire/v1/events" {
            let read = get(port, path, &admin);
            assert_eq!(read.status, 200, "GET {path}: {}", read.body);
        }
    }
    // The session and launch routes change the server's memory and nothing on disk.
    let _ = session_token(port, &admin);
    server.stop();

    assert_eq!(
        snapshot(root.path()),
        before,
        "serving changed a file under the state root"
    );
}

#[test]
fn t11_routing_is_exact_and_takes_no_query() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();
    for near in [
        "/fire/v1/status/",
        "/fire/v1/Status",
        "//fire/v1/status",
        "/fire/v1/../v1/status",
        "/fire/v1/%73tatus",
        "/fire/v1",
        "/healthz",
        "/ready/",
        "/",
    ] {
        let reply = get(port, near, &admin);
        assert_eq!(reply.status, 404, "{near}");
        assert_eq!(reply.code(), "not_found");
        assert_eq!(reply.json()["error"]["exit_code"], 44);
    }
    let query = get(port, &format!("{STATUS}?verbose=1"), &admin);
    assert_eq!(query.status, 400);
    assert_eq!(query.reason(), "QUERY_NOT_ALLOWED");
    // A path of the model endpoint: not found on a server that does not serve it, and on one
    // that does, refused for this token like any credential that is not a key (D-F12-33).
    let endpoint = get(port, "/v1/models", &admin);
    assert_eq!(endpoint.status, if support::mounted() { 401 } else { 404 });
    server.stop();
}

// ── T12: the header block ───────────────────────────────────────────────────────────────────

/// A valid request for the status whose header block is exactly `size` bytes.
fn padded(port: u16, admin: &str, size: usize) -> Vec<u8> {
    let start = format!(
        "GET {STATUS} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {admin}\r\nX-Pad: "
    );
    let fill = size - start.len() - 4;
    format!("{start}{}\r\n\r\n", "a".repeat(fill)).into_bytes()
}

#[test]
fn t12_a_header_block_at_the_limit_is_served_and_one_byte_over_is_refused() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();
    let limit = Limits::default().max_header_bytes;

    let at = padded(port, &admin, limit);
    assert_eq!(at.len(), limit);
    assert_eq!(send(port, &at).status, 200);

    let over = padded(port, &admin, limit + 1);
    let reply = send(port, &over);
    assert_eq!(reply.status, 431);
    assert_eq!(reply.code(), "bad_request");
    assert_eq!(reply.reason(), "HEADERS_TOO_LARGE");

    // A megabyte of header gets the same refusal, and the refusal arrives.
    let huge = padded(port, &admin, 1024 * 1024);
    assert_eq!(send_while_reading(port, huge).reason(), "HEADERS_TOO_LARGE");
    server.stop();
}

#[test]
fn t12_one_header_line_too_many_is_refused() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();
    let limit = Limits::default().max_headers;

    let with = |extra: usize| {
        let mut text = format!(
            "GET {STATUS} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {admin}\r\n"
        );
        for index in 0..extra {
            text.push_str("X-");
            text.push_str(&index.to_string());
            text.push_str(": v\r\n");
        }
        text.push_str("\r\n");
        text.into_bytes()
    };
    // Two of the lines are `Host` and `Authorization`.
    assert_eq!(send(port, &with(limit - 2)).status, 200);
    let reply = send(port, &with(limit - 1));
    assert_eq!(reply.status, 431);
    assert_eq!(reply.reason(), "HEADERS_TOO_LARGE");
    server.stop();
}

// ── T13: the body ───────────────────────────────────────────────────────────────────────────

#[test]
fn t13_a_declared_body_is_refused_from_its_headers_and_the_refusal_arrives() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve(root.path(), quick());
    let port = server.port();
    let head = |extra: &str| {
        format!(
            "POST {STATUS} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {admin}\r\n{extra}\r\n"
        )
    };

    // One byte.
    let mut one = head("Content-Length: 1\r\n").into_bytes();
    one.push(b'x');
    let reply = send(port, &one);
    assert_eq!(reply.status, 413);
    assert_eq!(reply.code(), "bad_request");
    assert_eq!(reply.reason(), "BODY_TOO_LARGE");

    // Ten mebibytes, declared and sent.
    let size = 10 * 1024 * 1024;
    let mut large = head(&format!("Content-Length: {size}\r\n")).into_bytes();
    large.resize(large.len() + size, b'x');
    let started = Instant::now();
    let reply = send_while_reading(port, large);
    assert_eq!(reply.status, 413);
    assert_eq!(reply.reason(), "BODY_TOO_LARGE");
    assert!(started.elapsed() < Duration::from_secs(15));

    // A chunked body, which has no declared length at all.
    let mut chunked = head("Transfer-Encoding: chunked\r\n").into_bytes();
    chunked.extend_from_slice(b"5\r\nhello\r\n0\r\n\r\n");
    assert_eq!(send(port, &chunked).reason(), "BODY_TOO_LARGE");

    // An empty body is no body: a bodiless POST from a browser says `Content-Length: 0`.
    let empty = format!(
        "POST {LAUNCH} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {admin}\r\nContent-Length: 0\r\n\r\n"
    );
    assert_eq!(send(port, empty.as_bytes()).status, 201);
    server.stop();
}

// ── T14 and T15: slow clients and too many of them ──────────────────────────────────────────

#[test]
fn t14_a_connection_that_never_finishes_its_headers_is_closed_on_time() {
    let root = state_root();
    let limits = Limits {
        header_deadline: Duration::from_millis(400),
        ..quick()
    };
    let server = serve(root.path(), limits);
    let port = server.port();

    let mut slow = connect(port);
    slow.write_all(b"GET /fire/v1/sta").unwrap();
    let started = Instant::now();
    let reply = read_reply(&mut slow);
    let waited = started.elapsed();
    assert_eq!(reply.status, 408);
    assert_eq!(reply.code(), "overloaded");
    assert_eq!(reply.reason(), "REQUEST_TIMEOUT");
    assert!(
        waited >= Duration::from_millis(300),
        "closed after {waited:?}"
    );
    assert!(waited < Duration::from_secs(5), "closed after {waited:?}");

    // A byte now and then does not buy more time: the deadline is for the whole block.
    let mut dripping = connect(port);
    let mut writer = dripping.try_clone().unwrap();
    let started = Instant::now();
    let drip = std::thread::spawn(move || {
        for byte in b"GET /fire/v1/status HTTP/1.1\r\nHost: x" {
            if writer.write_all(&[*byte]).is_err() {
                break;
            }
            std::thread::sleep(Duration::from_millis(40));
        }
    });
    let reply = read_reply(&mut dripping);
    let _ = drip.join();
    assert_eq!(reply.reason(), "REQUEST_TIMEOUT");
    assert!(started.elapsed() < Duration::from_secs(5));
    server.stop();
}

#[test]
fn t15_one_connection_more_than_the_cap_is_refused_at_once_and_served_when_one_frees() {
    let root = state_root();
    let admin = admin_token(root.path());
    // The connections that say nothing are held for the header deadline, and it is long:
    // they must hold their slots for as long as this test runs on however crowded a machine.
    let limits = Limits {
        max_connections: 3,
        ..quick()
    };
    let header_deadline = limits.header_deadline;
    let server = serve(root.path(), limits);
    let port = server.port();

    // Three connections that say nothing hold the three slots.
    let mut held: Vec<_> = (0..3).map(|_| connect(port)).collect();
    // The accepting thread has counted them when a request is refused for want of a slot:
    // the event this waits for. Until then a request is served, and gives its slot back.
    let counted = Instant::now();
    loop {
        let probe = get(port, STATUS, &admin);
        if probe.status == 503 {
            assert_eq!(probe.reason(), "TOO_MANY_CONNECTIONS");
            break;
        }
        assert_eq!(probe.status, 200);
        assert!(
            counted.elapsed() < Duration::from_secs(60),
            "the three were never counted"
        );
    }

    let started = Instant::now();
    let mut fourth = connect(port);
    let reply = read_reply(&mut fourth);
    assert_eq!(reply.status, 503);
    assert_eq!(reply.code(), "overloaded");
    assert_eq!(reply.reason(), "TOO_MANY_CONNECTIONS");
    assert_eq!(reply.json()["error"]["exit_code"], 45);
    // At once: a connection let in would have been answered at the header deadline's end,
    // two minutes on, and by then this client has stopped reading.
    assert!(started.elapsed() < header_deadline / 2, "refused at once");

    // The same refusal reaches a client that had already sent its request.
    let eager = get(port, STATUS, &admin);
    assert_eq!(eager.reason(), "TOO_MANY_CONNECTIONS");

    // One of the three goes away, and the next request is served. The server sees it go when
    // it reads the connection's end, which a crowded machine can delay: asked again until it
    // is served, for as long as no slow machine takes. Until then each ask is refused, and a
    // refusal that finds eight others still waiting for their clients is closed at once
    // (D-F12-16): on a crowded machine those eight are slow to see their clients go, and the
    // close can reach this client before the answer does. Such an ask is asked again too.
    drop(held.pop());
    let freed = Instant::now();
    let mut answered = None;
    while freed.elapsed() < Duration::from_secs(60) {
        let ask = request(
            "GET",
            port,
            STATUS,
            &[("Authorization", &format!("Bearer {admin}"))],
        );
        match try_send(port, &ask) {
            Some(reply) if reply.status == 200 => {
                answered = Some(reply);
                break;
            }
            Some(reply) => assert_eq!(reply.reason(), "TOO_MANY_CONNECTIONS", "{}", reply.body),
            None => {}
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    assert!(
        answered.is_some(),
        "a freed slot was never given to a new connection"
    );
    drop(held);
    server.stop();
}

// ── T16: event streams ──────────────────────────────────────────────────────────────────────

/// Opens the event stream and returns the connection once the response head has arrived.
fn open_stream(port: u16, token: &str) -> (std::net::TcpStream, String) {
    let mut stream = connect(port);
    stream
        .write_all(&request(
            "GET",
            port,
            "/fire/v1/events",
            &[("Authorization", &format!("Bearer {token}"))],
        ))
        .unwrap();
    let mut text = String::new();
    let mut byte = [0_u8; 1];
    while !text.ends_with("\r\n\r\n") {
        assert_eq!(
            stream.read(&mut byte).unwrap(),
            1,
            "the stream closed in its head: {text}"
        );
        text.push(char::from(byte[0]));
    }
    (stream, text)
}

#[test]
fn t16_a_stream_says_hello_keeps_alive_carries_events_and_ends_after_its_lifetime() {
    let root = state_root();
    let admin = admin_token(root.path());
    let limits = Limits {
        heartbeat: Duration::from_millis(250),
        stream_lifetime: Duration::from_millis(1500),
        ..quick()
    };
    let server = serve(root.path(), limits);
    let port = server.port();
    let session = session_token(port, &admin);

    let started = Instant::now();
    let (mut stream, head) = open_stream(port, &session);
    let head = head.to_lowercase();
    assert!(head.starts_with("http/1.1 200 ok\r\n"));
    assert!(head.contains("content-type: text/event-stream"));
    assert!(head.contains("cache-control: no-store"));
    assert!(!head.contains("content-length"));
    assert!(!head.contains("access-control-"));

    // The first frame is `hello`, framed exactly, with no id.
    let first = read_until(&mut stream, "\n\n");
    assert_eq!(
        first,
        "event: hello\ndata: {\"api_version\":\"v1\",\"heartbeat_s\":0,\"lifetime_s\":1}\n\n"
    );

    // An event published by its owner arrives unchanged, with the next id — after a heartbeat,
    // if the machine is slow enough for one to come first.
    let id = server
        .events()
        .publish("example.event", &serde_json::json!({"n": 1}))
        .unwrap();
    let frame = read_until(&mut stream, "data: {\"n\":1}\n\n");
    assert!(
        frame.ends_with(&format!(
            "id: {id}\nevent: example.event\ndata: {{\"n\":1}}\n\n"
        )),
        "{frame:?}"
    );

    // Silence is broken by a comment, and the lifetime ends the stream.
    let rest = read_until(&mut stream, ": lifetime reached\n\n");
    assert!(rest.contains(": keep-alive\n\n"), "{rest:?}");
    assert!(rest.ends_with(": lifetime reached\n\n"), "{rest:?}");
    let lived = started.elapsed();
    assert!(
        lived >= Duration::from_millis(1400),
        "ended after {lived:?}"
    );
    assert!(lived < Duration::from_secs(6), "ended after {lived:?}");
    // And the server has closed it.
    let mut byte = [0_u8; 1];
    assert!(matches!(stream.read(&mut byte), Ok(0) | Err(_)));
    server.stop();
}

#[test]
fn t16_streams_have_their_own_cap_and_cannot_starve_ordinary_requests() {
    let root = state_root();
    let admin = admin_token(root.path());
    let limits = Limits {
        max_streams: 2,
        max_connections: 6,
        heartbeat: Duration::from_millis(200),
        ..quick()
    };
    let server = serve(root.path(), limits);
    let port = server.port();

    let mut open: Vec<_> = (0..2).map(|_| open_stream(port, &admin).0).collect();
    let third = get(port, "/fire/v1/events", &admin);
    assert_eq!(third.status, 503);
    assert_eq!(third.code(), "overloaded");
    assert_eq!(third.reason(), "TOO_MANY_STREAMS");
    // An ordinary resource is still served while every stream slot is held.
    assert_eq!(get(port, STATUS, &admin).status, 200);

    // A reader that goes away gives its slot back at the next write, a heartbeat on: asked
    // again until a stream opens, for as long as no slow machine takes.
    drop(open.pop());
    let mut reopened = false;
    let freed = Instant::now();
    while freed.elapsed() < Duration::from_secs(60) {
        std::thread::sleep(Duration::from_millis(100));
        let mut probe = connect(port);
        probe
            .write_all(&request(
                "GET",
                port,
                "/fire/v1/events",
                &[("Authorization", &format!("Bearer {admin}"))],
            ))
            .unwrap();
        let mut head = [0_u8; 12];
        probe.read_exact(&mut head).unwrap();
        if &head == b"HTTP/1.1 200" {
            reopened = true;
            break;
        }
    }
    assert!(reopened, "a closed stream never gave its slot back");

    // Stopping the server ends the streams that are still open.
    let mut last = open.pop().unwrap();
    server.stop();
    let rest = read_until(&mut last, "never sent");
    assert!(!rest.contains("never sent"));
}

#[test]
fn t16_the_stream_needs_a_token_like_everything_else() {
    let root = state_root();
    let server = serve(root.path(), quick());
    let port = server.port();
    let reply = send(port, &request("GET", port, "/fire/v1/events", &[]));
    assert_eq!(reply.status, 401);
    // A token in the address, which is what `EventSource` would need, is refused as such.
    let reply = send(port, &request("GET", port, "/fire/v1/events?token=x", &[]));
    assert_eq!(reply.reason(), "CREDENTIAL_IN_URL");
    server.stop();
}

#[test]
fn a_connection_that_closes_without_a_byte_is_not_a_request() {
    let root = state_root();
    let admin = admin_token(root.path());
    let lines: Arc<Mutex<Vec<String>>> = Arc::default();
    let sink = Arc::clone(&lines);
    let server = serve_logged(
        root.path(),
        quick(),
        Some(Box::new(move |summary| {
            sink.lock().unwrap().push(summary.to_string());
        })),
    );
    let port = server.port();
    // A browser opens connections it never uses. They cost a slot until they close, and leave
    // no line behind.
    for _ in 0..5 {
        drop(connect(port));
    }
    // Half a request and then nothing is a request that could not be read, and says so.
    let mut half = connect(port);
    half.write_all(b"GET /fire").unwrap();
    half.shutdown(std::net::Shutdown::Write).unwrap();
    assert_eq!(read_reply(&mut half).reason(), "MALFORMED_REQUEST");
    assert_eq!(get(port, STATUS, &admin).status, 200);
    server.stop();

    let lines = lines.lock().unwrap();
    assert_eq!(
        *lines,
        [
            "- - 400 bad_request MALFORMED_REQUEST",
            "GET /fire/v1/status 200"
        ]
    );
}

// ── Requests that are not HTTP/1.1 ──────────────────────────────────────────────────────────

#[test]
fn a_request_that_cannot_be_read_is_refused_by_name() {
    let root = state_root();
    let server = serve(root.path(), quick());
    let port = server.port();
    let cases: [(&[u8], u16, &str); 4] = [
        (b"nonsense\r\n\r\n", 400, "MALFORMED_REQUEST"),
        (
            b"GET / HTTP/2.0\r\nHost: x\r\n\r\n",
            505,
            "VERSION_NOT_SUPPORTED",
        ),
        (b"GET /\r\n\r\n", 400, "MALFORMED_REQUEST"),
        (
            b"GET / HTTP/1.1\r\nHost : x\r\n\r\n",
            400,
            "MALFORMED_REQUEST",
        ),
    ];
    for (raw, status, reason) in cases {
        let reply = send(port, raw);
        assert_eq!(reply.status, status, "{:?}", String::from_utf8_lossy(raw));
        assert_eq!(reply.reason(), reason);
        assert_eq!(reply.code(), "bad_request");
    }
    server.stop();
}

#[test]
fn a_server_needs_an_initialised_state_root_and_a_token_it_can_trust() {
    let empty = tempfile::tempdir().unwrap();
    let config = |root: &std::path::Path| ServerConfig {
        root: root.to_path_buf(),
        port: 0,
        build: support::build(),
        limits: quick(),
        log: None,
    };
    let error = Server::bind(config(empty.path())).unwrap_err();
    assert_eq!(error.class().name(), "state_not_initialised");
    assert_eq!(error.class().number(), 3);
    assert!(
        !empty.path().join("admin.token").exists(),
        "the server created nothing"
    );

    // A token file that does not hold a token stops the server; it does not start without one.
    let root = state_root();
    std::fs::write(root.path().join("admin.token"), "not a token\n").unwrap();
    let error = Server::bind(config(root.path())).unwrap_err();
    assert_eq!(error.class().name(), "state_unsupported");
    assert!(!error.message().contains("not a token"));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let root = state_root();
        let path = root.path().join("admin.token");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o644)).unwrap();
        let error = Server::bind(config(root.path())).unwrap_err();
        assert_eq!(error.class().name(), "permission_denied");
    }
}
