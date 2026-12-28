// SPDX-License-Identifier: Apache-2.0
//! One request of a download and the stream of its body, against real sockets (spec F05,
//! A-F05-10).
//!
//! Every test talks to a server inside the test, bound to the loopback address. Nothing here
//! contacts a host, and nothing needs a route out of the machine.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use fire_net::NetError;
use fire_net::download::{
    HttpsTransport, Opened, Pace, Request, Sink, StreamError, Transport, stream,
};
use fire_net::test_support::{Route, Seen, Server};

fn transport() -> HttpsTransport {
    HttpsTransport::plain_loopback(
        "fire-net-test/0",
        Duration::from_secs(5),
        Duration::from_secs(5),
    )
}

fn pace() -> Pace {
    Pace {
        idle: Duration::from_secs(5),
        rate: None,
        block_bytes: 16,
    }
}

fn file(length: u8) -> Vec<u8> {
    (0..length).collect()
}

fn whole(url: &str) -> Request<'_> {
    Request {
        url,
        offset: 0,
        if_range: None,
    }
}

/// A sink that counts the blocks it is given.
#[derive(Default)]
struct Blocks {
    bytes: Vec<u8>,
    blocks: usize,
}

impl Sink for Blocks {
    fn write(&mut self, block: &[u8]) -> std::io::Result<()> {
        self.bytes.extend_from_slice(block);
        self.blocks += 1;
        Ok(())
    }
}

#[test]
fn a_redirect_is_handed_back_and_not_followed() {
    let server = Server::start();
    server.route(
        "/asked",
        Route {
            redirect: Some("/elsewhere?signature=secret".to_owned()),
            ..Route::default()
        },
    );
    server.route(
        "/elsewhere?signature=secret",
        Route {
            body: file(10),
            ..Route::default()
        },
    );
    let opened = transport().open(&whole(&server.url("/asked"))).unwrap();
    let Opened::Redirect { to } = &opened else {
        panic!("a redirect is handed back: {opened:?}");
    };
    assert_eq!(to, &server.url("/elsewhere?signature=secret"));
    // The address it names was not asked: only the caller may decide that it is.
    let paths: Vec<String> = server.seen().into_iter().map(|seen| seen.path).collect();
    assert_eq!(paths, ["/asked"]);
    // And it is not shown: an address a redirect names may carry a signature.
    assert!(!format!("{opened:?}").contains("secret"));
}

#[test]
fn a_range_is_asked_with_its_condition() {
    let server = Server::start();
    server.route(
        "/file",
        Route {
            body: file(100),
            etag: Some("\"v1\"".to_owned()),
            ..Route::default()
        },
    );
    let url = server.url("/file");

    // The whole file: no range is sent, and the answer says how long it is and what to
    // resume against.
    let Opened::Body {
        from,
        total,
        validator,
        ..
    } = transport().open(&whole(&url)).unwrap()
    else {
        panic!("a body");
    };
    assert_eq!(
        (from, total, validator.as_deref()),
        (0, Some(100), Some("\"v1\""))
    );

    // The rest of it, if it is still that file.
    let Opened::Body {
        from, total, body, ..
    } = transport()
        .open(&Request {
            url: &url,
            offset: 40,
            if_range: Some("\"v1\""),
        })
        .unwrap()
    else {
        panic!("a body");
    };
    assert_eq!((from, total), (40, Some(100)));
    let mut rest = Vec::new();
    assert_eq!(
        stream(&url, body, &mut rest, &pace(), &AtomicBool::new(false)).unwrap(),
        60
    );
    assert_eq!(rest, file(100)[40..]);

    // It is another file now: the server sends the whole of it, from its first byte.
    let Opened::Body { from, total, .. } = transport()
        .open(&Request {
            url: &url,
            offset: 40,
            if_range: Some("\"v0\""),
        })
        .unwrap()
    else {
        panic!("a body");
    };
    assert_eq!((from, total), (0, Some(100)));

    let seen = server.seen();
    assert_eq!(
        seen,
        [
            Seen {
                path: "/file".to_owned(),
                range: None,
                if_range: None
            },
            Seen {
                path: "/file".to_owned(),
                range: Some("bytes=40-".to_owned()),
                if_range: Some("\"v1\"".to_owned())
            },
            Seen {
                path: "/file".to_owned(),
                range: Some("bytes=40-".to_owned()),
                if_range: Some("\"v0\"".to_owned())
            },
        ]
    );
}

#[test]
fn a_body_is_streamed_block_by_block() {
    let server = Server::start();
    server.route(
        "/file",
        Route {
            body: file(100),
            // No length is declared: the end of the connection is the end of the body.
            no_length: true,
            ..Route::default()
        },
    );
    let url = server.url("/file");
    let Opened::Body { total, body, .. } = transport().open(&whole(&url)).unwrap() else {
        panic!("a body");
    };
    assert_eq!(
        total, None,
        "a length that was not declared is absent, not nought"
    );
    let mut sink = Blocks::default();
    let moved = stream(&url, body, &mut sink, &pace(), &AtomicBool::new(false)).unwrap();
    assert_eq!(moved, 100);
    assert_eq!(sink.bytes, file(100));
    assert!(
        sink.blocks >= 7,
        "{} blocks of at most sixteen bytes",
        sink.blocks
    );
}

#[test]
fn a_status_that_is_not_a_success_is_its_code() {
    let server = Server::start();
    for status in [401, 403, 404, 416, 500, 503] {
        let path = format!("/{status}");
        server.route(
            &path,
            Route {
                status: Some(status),
                ..Route::default()
            },
        );
        let error = transport().open(&whole(&server.url(&path))).unwrap_err();
        assert!(
            matches!(error, NetError::Status { status: found, .. } if found == status),
            "{status}: {error:?}"
        );
    }
    // A range past the end of the file is refused by the server, and that is a status too.
    server.route(
        "/short",
        Route {
            body: file(10),
            ..Route::default()
        },
    );
    let error = transport()
        .open(&Request {
            url: &server.url("/short"),
            offset: 50,
            if_range: None,
        })
        .unwrap_err();
    assert!(
        matches!(error, NetError::Status { status: 416, .. }),
        "{error:?}"
    );
    // And an address nothing listens on is not reached.
    drop(server);
    let error = transport()
        .open(&whole("http://127.0.0.1:1/x"))
        .unwrap_err();
    assert_eq!(error.kind(), "unreachable");
}

#[test]
fn a_line_that_drops_keeps_what_arrived() {
    let server = Server::start();
    server.route(
        "/file",
        Route {
            body: file(100),
            cut_after: Some(30),
            ..Route::default()
        },
    );
    let url = server.url("/file");
    let Opened::Body { total, body, .. } = transport().open(&whole(&url)).unwrap() else {
        panic!("a body");
    };
    assert_eq!(total, Some(100));
    let mut sink = Vec::new();
    let ended = stream(&url, body, &mut sink, &pace(), &AtomicBool::new(false));
    assert_eq!(sink, file(100)[..30]);
    // The server declared a hundred bytes and sent thirty: that is not a body that ended.
    assert!(matches!(ended, Err(StreamError::Net(_))), "{ended:?}");
}

#[test]
fn a_stalled_body_ends_with_a_timeout() {
    let server = Server::start();
    server.route(
        "/file",
        Route {
            body: file(100),
            stall_after: Some(10),
            ..Route::default()
        },
    );
    let url = server.url("/file");
    let Opened::Body { body, .. } = transport().open(&whole(&url)).unwrap() else {
        panic!("a body");
    };
    let mut sink = Vec::new();
    let started = Instant::now();
    let ended = stream(
        &url,
        body,
        &mut sink,
        &Pace {
            idle: Duration::from_millis(400),
            ..pace()
        },
        &AtomicBool::new(false),
    );
    assert!(
        matches!(ended, Err(StreamError::Net(NetError::Timeout { .. }))),
        "{ended:?}"
    );
    assert_eq!(sink, file(100)[..10]);
    assert!(
        started.elapsed() < Duration::from_secs(4),
        "{:?}",
        started.elapsed()
    );
}

#[test]
fn a_cancel_ends_a_stream_that_is_stalled() {
    let server = Server::start();
    server.route(
        "/file",
        Route {
            body: file(100),
            stall_after: Some(10),
            ..Route::default()
        },
    );
    let url = server.url("/file");
    let Opened::Body { body, .. } = transport().open(&whole(&url)).unwrap() else {
        panic!("a body");
    };
    let cancel = Arc::new(AtomicBool::new(false));
    let setter = {
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            cancel.store(true, Ordering::SeqCst);
        })
    };
    let mut sink = Vec::new();
    let started = Instant::now();
    // Nothing would end this stream for a minute but the flag.
    let ended = stream(
        &url,
        body,
        &mut sink,
        &Pace {
            idle: Duration::from_secs(60),
            ..pace()
        },
        &cancel,
    );
    setter.join().unwrap();
    assert!(matches!(ended, Err(StreamError::Cancelled)), "{ended:?}");
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "{:?}",
        started.elapsed()
    );
    assert_eq!(sink.len(), 10);
}

#[test]
fn the_rate_cap_holds() {
    let server = Server::start();
    let bytes = vec![7_u8; 3000];
    server.route(
        "/file",
        Route {
            body: bytes.clone(),
            ..Route::default()
        },
    );
    let url = server.url("/file");
    let Opened::Body { body, .. } = transport().open(&whole(&url)).unwrap() else {
        panic!("a body");
    };
    let mut sink = Vec::new();
    let started = Instant::now();
    let moved = stream(
        &url,
        body,
        &mut sink,
        &Pace {
            idle: Duration::from_secs(5),
            rate: Some(2000),
            block_bytes: 250,
        },
        &AtomicBool::new(false),
    )
    .unwrap();
    assert_eq!(moved, 3000);
    assert_eq!(sink, bytes);
    // Three thousand bytes at two thousand a second take a second and a half. A machine
    // under load only makes it longer.
    assert!(
        started.elapsed() >= Duration::from_millis(1400),
        "{:?}",
        started.elapsed()
    );
}
