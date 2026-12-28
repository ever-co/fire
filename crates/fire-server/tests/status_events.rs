// SPDX-License-Identifier: Apache-2.0
//! `Status.alerts` and the server's own `status` and `services` events (spec F12, `AR-F12-F14-2`,
//! `AR-F12-F14-3`, D-F12-142, D-F12-143; spec F14, D-F14-7, D-F14-10), over real sockets.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::io::Write as _;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::ThreadId;

use fire_server::{Accepted, Command, Host, Refusal, Rerun, RerunReason, SetupState, UndoList};
use serde_json::Value;
use support::{STREAM_WAIT, admin_token, connect, read_until, request, state_root};

/// A `Host` whose setup a test changes.
///
/// It can also be what a crowded machine or a faulty `Host` makes of the server's own threads —
/// those that are not the test's: a call from one of them may wait until the test lets it go
/// (`held`), or panic the first time (`fails_once`). Or its very first call, from whichever
/// thread, panics (`fails_first`).
struct Changing {
    setup: Mutex<SetupState>,
    test: ThreadId,
    held: Mutex<bool>,
    let_go: Condvar,
    fails_once: AtomicBool,
    fails_first: AtomicBool,
}

impl Changing {
    fn new() -> Self {
        Self {
            setup: Mutex::default(),
            test: std::thread::current().id(),
            held: Mutex::new(false),
            let_go: Condvar::new(),
            fails_once: AtomicBool::new(false),
            fails_first: AtomicBool::new(false),
        }
    }

    /// Every call from the server's own threads waits until [`Changing::release`].
    fn holding(self) -> Self {
        *self.held.lock().unwrap() = true;
        self
    }

    /// The first call from the server's own threads panics.
    fn failing_once(self) -> Self {
        self.fails_once.store(true, Ordering::SeqCst);
        self
    }

    /// The very first call panics, whichever thread makes it.
    fn failing_first(self) -> Self {
        self.fails_first.store(true, Ordering::SeqCst);
        self
    }

    fn release(&self) {
        *self.held.lock().unwrap() = false;
        self.let_go.notify_all();
    }

    /// The hardware changed since the configuration was planned: the setup offers a rerun.
    fn change(&self) {
        self.setup.lock().unwrap().rerun = Some(Rerun {
            reason: RerunReason::ProfileChanged,
            planned_for: "a".repeat(64),
            now: "b".repeat(64),
        });
    }
}

impl Host for Changing {
    fn command(&self, _command: Command) -> Result<Accepted, Refusal> {
        Err(fire_server::ApiError::not_found())
    }
    fn operation(&self) -> Option<fire_server::Operation> {
        None
    }
    fn setup(&self) -> SetupState {
        assert!(
            !self.fails_first.swap(false, Ordering::SeqCst),
            "the Host fails its first call"
        );
        if std::thread::current().id() != self.test {
            let held = self.held.lock().unwrap();
            // Bounded, so that a test that fails before it lets go leaves no thread behind.
            drop(
                self.let_go
                    .wait_timeout_while(held, STREAM_WAIT, |held| *held)
                    .unwrap(),
            );
            assert!(
                !self.fails_once.swap(false, Ordering::SeqCst),
                "the Host fails, once"
            );
        }
        self.setup.lock().unwrap().clone()
    }
    fn undoable(&self) -> Result<UndoList, Refusal> {
        Ok(UndoList { runs: Vec::new() })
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

/// Opens the event stream and returns it once `hello` has arrived: subscribed from there on.
fn open_events(port: u16, token: &str) -> std::net::TcpStream {
    let mut stream = connect(port);
    let bearer = format!("Bearer {token}");
    stream
        .write_all(&request(
            "GET",
            port,
            "/fire/v1/events",
            &[("Authorization", &bearer)],
        ))
        .unwrap();
    let opened = read_until(&mut stream, "event: hello\n");
    assert!(opened.starts_with("HTTP/1.1 200 OK\r\n"), "{opened}");
    stream
}

/// The data of the next event named `name` on the stream, waited for at most [`STREAM_WAIT`].
fn next_event(stream: &mut std::net::TcpStream, name: &str) -> Value {
    let marker = format!("event: {name}\n");
    let before = read_until(stream, &marker);
    assert!(
        before.ends_with(&marker),
        "the stream ended before a `{name}` event; it said: {before:?}"
    );
    let line = read_until(stream, "\n");
    let data = line
        .trim_end()
        .strip_prefix("data: ")
        .unwrap_or_else(|| panic!("a `{name}` event without its data line: {line:?}"));
    serde_json::from_str(data).unwrap_or_else(|error| panic!("`{name}` data ({error}): {data}"))
}

#[test]
fn the_status_names_its_alerts_and_its_events() {
    let root = state_root();
    let admin = admin_token(root.path());
    let server = serve_with(root.path(), Arc::new(Changing::new()));
    let status = support::get(server.port(), "/fire/v1/status", &admin).json();
    let features: Vec<&str> = status["api_features"]
        .as_array()
        .unwrap()
        .iter()
        .map(|feature| feature.as_str().unwrap())
        .collect();
    assert!(
        features.contains(&"alerts") && features.contains(&"status_events"),
        "{features:?}"
    );
    // Nothing is wrong: the field is absent, which a client reads as none.
    assert!(status.get("alerts").is_none(), "{status}");
    server.stop();
}

#[test]
fn a_change_of_the_status_is_told_whole_on_the_stream_with_its_alert() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Changing::new());
    let server = serve_with(root.path(), Arc::clone(&host) as Arc<dyn Host>);
    let mut stream = open_events(server.port(), &admin);

    host.change();
    let told = next_event(&mut stream, "status");
    assert_eq!(told["alerts"][0]["code"], "PROFILE_CHANGED", "{told}");
    assert!(told["alerts"][0]["since"].is_string());
    assert!(told["api_features"].is_array(), "the whole status is told");
    // What the resource answers is what was told, the moment of the alert included.
    let read = support::get(server.port(), "/fire/v1/status", &admin).json();
    assert_eq!(read["alerts"], told["alerts"]);
    assert_eq!(read["setup"], told["setup"]);
    server.stop();
}

/// D-F12-142: a change is told against the status the server started with, however late its own
/// thread first looks. Here that thread's looks wait until the change has been made, as a crowded
/// machine can make it wait: a thread that took the changed status for where it started would never
/// tell the change.
#[test]
fn a_change_is_told_however_late_the_servers_own_thread_first_looks() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Changing::new().holding());
    let server = serve_with(root.path(), Arc::clone(&host) as Arc<dyn Host>);
    let mut stream = open_events(server.port(), &admin);

    host.change();
    host.release();
    let told = next_event(&mut stream, "status");
    assert_eq!(told["alerts"][0]["code"], "PROFILE_CHANGED", "{told}");
    server.stop();
}

/// D-F12-143: a look that fails is that look's failure only. Here the `Host` panics the first time
/// the server's own thread asks it for the setup; were that thread to end there, every stream would
/// go without the status, the services and the runs' events until the server stopped.
#[test]
fn a_look_that_fails_does_not_silence_the_stream() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Changing::new().failing_once());
    let server = serve_with(root.path(), Arc::clone(&host) as Arc<dyn Host>);
    let mut stream = open_events(server.port(), &admin);

    host.change();
    let told = next_event(&mut stream, "status");
    assert_eq!(told["alerts"][0]["code"], "PROFILE_CHANGED", "{told}");
    assert!(
        !host.fails_once.load(Ordering::SeqCst),
        "the Host was asked by the server's own thread and failed"
    );
    server.stop();
}

/// D-F12-142, D-F12-143: a status that cannot be read as the server starts — the `Host` panics
/// at its first call, which is that read — neither stops the server starting nor the publisher:
/// the first look that reads the status tells it, and a change after it is told.
#[test]
fn a_status_that_cannot_be_read_as_the_server_starts_is_told_once_it_can() {
    let root = state_root();
    let admin = admin_token(root.path());
    let host = Arc::new(Changing::new().failing_first());
    let server = serve_with(root.path(), Arc::clone(&host) as Arc<dyn Host>);
    assert!(
        !host.fails_first.load(Ordering::SeqCst),
        "the server read the status as it started"
    );
    let mut stream = open_events(server.port(), &admin);

    host.change();
    // The first look tells the status, from nothing to what it reads, which may be from before
    // the change; the change is told then, or at the next look.
    let told = (0..2)
        .map(|_| next_event(&mut stream, "status"))
        .find(|told| !told["alerts"].is_null())
        .expect("the change was told");
    assert_eq!(told["alerts"][0]["code"], "PROFILE_CHANGED", "{told}");
    server.stop();
}
