// SPDX-License-Identifier: Apache-2.0
//! The stand-in engine does what the tests of other crates rely on: it listens on the loopback
//! address where it is told, is not ready while it loads, answers its routes, and refuses a
//! request without its credential.
//!
//! Every process started here is ended through the handle this test holds, and every read
//! of an answer is bounded.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::process::{Command, Stdio};
use std::time::Duration;

use fire_standin_engine::{
    COMPLETE_ROUTE, KEY_ENV, Listening, READY_ROUTE, STARTED_ROUTE, TOKENS, binary,
};

fn start(more: &[&str], key: Option<&str>) -> Listening {
    let mut command = Command::new(binary());
    command.args(more).stderr(Stdio::null());
    if let Some(key) = key {
        command.env(KEY_ENV, key);
    }
    Listening::start(command)
}

/// How long one request may take, connecting, writing or reading: every read is bounded, so a
/// program that never answers fails the test instead of holding it for ever.
const REQUEST_WITHIN: Duration = Duration::from_secs(10);

/// One request; the status line's code and the body. `None`: nothing answered.
fn ask(
    port: u16,
    method: &str,
    route: &str,
    key: Option<&str>,
    body: &str,
) -> Option<(u16, String)> {
    let address = SocketAddr::from((Ipv4Addr::LOCALHOST, port));
    let mut stream = TcpStream::connect_timeout(&address, REQUEST_WITHIN).ok()?;
    stream.set_read_timeout(Some(REQUEST_WITHIN)).ok()?;
    stream.set_write_timeout(Some(REQUEST_WITHIN)).ok()?;
    let credential = key.map_or_else(String::new, |key| {
        format!("authorization: Bearer {key}\r\n")
    });
    write!(
        stream,
        "{method} {route} HTTP/1.1\r\nhost: localhost\r\n{credential}content-length: {}\r\n\r\n{body}",
        body.len()
    )
    .ok()?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok()?;
    let status = answer.split_whitespace().nth(1)?.parse().ok()?;
    let body = answer.split_once("\r\n\r\n")?.1.to_owned();
    Some((status, body))
}

#[test]
fn it_becomes_ready_and_answers_its_routes() {
    let engine = start(&["--sequences", "1", "--model", "a model.bin"], None);
    let port = engine.port();

    assert_eq!(ask(port, "GET", READY_ROUTE, None, "").unwrap().0, 200);

    let (status, body) = ask(port, "POST", COMPLETE_ROUTE, None, "{}").unwrap();
    assert_eq!(status, 200);
    for token in TOKENS {
        assert!(body.contains(token), "{body}");
    }

    let (status, body) = ask(port, "POST", COMPLETE_ROUTE, None, r#"{"stream": true}"#).unwrap();
    assert_eq!(status, 200);
    assert!(body.ends_with("data: [DONE]\n\n"), "{body}");

    let (status, body) = ask(port, "GET", STARTED_ROUTE, None, "").unwrap();
    assert_eq!(status, 200);
    assert!(body.contains(r#""sequences":1"#), "{body}");
    assert!(body.contains(r#""model":"a model.bin""#), "{body}");
    assert!(
        body.contains(r#""context":null"#),
        "what it was not told is absent, not nought: {body}"
    );

    assert_eq!(ask(port, "GET", "/elsewhere", None, "").unwrap().0, 404);
}

#[test]
fn it_is_not_ready_while_it_loads_and_fails_its_proof_when_told() {
    let engine = start(&["--never-ready"], None);
    assert_eq!(
        ask(engine.port(), "GET", READY_ROUTE, None, "").unwrap().0,
        503
    );

    let engine = start(&["--fail-proof"], None);
    let port = engine.port();
    assert_eq!(ask(port, "GET", READY_ROUTE, None, "").unwrap().0, 200);
    assert_eq!(
        ask(port, "POST", COMPLETE_ROUTE, None, "{}").unwrap().0,
        500
    );
}

#[test]
fn a_request_without_its_credential_is_refused() {
    let engine = start(&[], Some("a-credential-of-this-test"));
    let port = engine.port();
    assert_eq!(ask(port, "GET", READY_ROUTE, None, "").unwrap().0, 401);
    assert_eq!(
        ask(port, "GET", READY_ROUTE, Some("another"), "")
            .unwrap()
            .0,
        401
    );
    assert_eq!(
        ask(
            port,
            "GET",
            READY_ROUTE,
            Some("a-credential-of-this-test"),
            ""
        )
        .unwrap()
        .0,
        200
    );
}

#[test]
fn it_ends_with_the_code_it_was_told_before_it_is_ready() {
    let mut command = Command::new(binary());
    let status = command
        .args(["--exit-while-loading", "7", "--print", "loading"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .status()
        .unwrap();
    assert_eq!(status.code(), Some(7));
}
