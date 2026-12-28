// SPDX-License-Identifier: Apache-2.0
//! What the socket tests share: a state root that `fire-state` made, a server on a port the
//! operating system chose, and a client that writes exactly the bytes a test gives it.
//!
//! Nothing here is a stand-in for another crate: the state root is created by `fire_state::init`,
//! the admin token is the one that call wrote, and the knowledge base is a bundle the
//! knowledge-base client's own builder made and its own `sync` accepted.

#![allow(
    dead_code,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::missing_panics_doc
)]

use std::fmt::Write as _;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpStream};
use std::path::Path;
use std::time::Duration;

use fire_server::{BuildInfo, Limits, RequestLog, Server, ServerConfig, ServerHandle};
use fire_state::{InitOptions, StateDir, StateLock};
use fire_types::{Channel, InstallScope};
use serde_json::Value;

/// The version the tests say the binary is.
pub(crate) const VERSION: &str = "0.0.0-test";

/// A state root as `fire state init` leaves it.
pub(crate) fn state_root() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    fire_state::init(
        root.path(),
        &InitOptions {
            scope: InstallScope::User,
            version: VERSION.to_owned(),
            channel: Channel::Edge,
        },
    )
    .unwrap();
    root
}

/// The admin token `fire-state` wrote into `root`.
pub(crate) fn admin_token(root: &Path) -> String {
    fire_state::token::read(&StateDir::new(root))
        .unwrap()
        .expose()
        .to_owned()
}

/// Syncs a bundle from the knowledge-base client's own builder into `root`, through the
/// client's own `sync`.
pub(crate) fn sync_knowledge_base(root: &Path) {
    // In date by the real clock, which is the clock the server judges expiry by.
    let bundle = fire_kb::test_support::BundleBuilder::in_date().build();
    let source = tempfile::tempdir().unwrap();
    bundle.write_to(source.path()).unwrap();

    let lock = StateLock::acquire(root, "test", VERSION).unwrap();
    let mut kb = fire_kb::Kb::open(root).unwrap();
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let options =
        fire_kb::SyncOptions::new(Channel::Edge, i64::try_from(now).unwrap(), &bundle.keys);
    let dir = fire_kb::DirSource::open(source.path()).unwrap();
    let outcome = kb.sync(&lock, &dir, &options).unwrap();
    assert!(outcome.changed);
}

/// What the tests say the binary is.
pub(crate) fn build() -> BuildInfo {
    BuildInfo {
        version: VERSION.to_owned(),
        commit: "0123456789ab".to_owned(),
        target: "test-target".to_owned(),
        profile: "debug".to_owned(),
        channel: Channel::Edge,
    }
}

/// The limits most tests run with: the defaults, with more patience while a request arrives,
/// while an answer is written and after a refusal.
///
/// The machines these tests run on are busy, and a test's client thread can be kept waiting
/// for longer than a production deadline between connecting and sending: on a crowded shared
/// runner a ranking test's request once took more than the five seconds of the production header
/// deadline to arrive, and was answered `408`. A test that is about a deadline sets that deadline
/// itself (`t14`, `t15`); every other test gets time it will not use, because the server stops
/// waiting as soon as its client is done.
pub(crate) fn quick() -> Limits {
    Limits {
        header_deadline: Duration::from_secs(120),
        write_deadline: Duration::from_secs(120),
        drain_deadline: Duration::from_secs(5),
        ..Limits::default()
    }
}

/// Starts a server on `root` with `limits`, on a port the operating system chose.
pub(crate) fn serve(root: &Path, limits: Limits) -> ServerHandle {
    serve_logged(root, limits, None)
}

/// Whether the servers of this test target serve the model endpoint too.
///
/// One target does: `security_mounted`, which is the threat-model suite of `security.rs`
/// compiled a second time. The name of the target is the switch, read when it is compiled,
/// so that the suite's own file holds no second copy of itself and no test chooses.
pub(crate) fn mounted() -> bool {
    env!("CARGO_CRATE_NAME") == "security_mounted"
}

/// A server that knows no instance: every lookup finds nothing.
struct NoBackends;

impl fire_router::Backends for NoBackends {
    fn lookup(&self, _service: fire_types::ServiceId) -> Option<fire_router::Backend> {
        None
    }
}

/// The same, with every request summary handed to `log`.
pub(crate) fn serve_logged(root: &Path, limits: Limits, log: Option<RequestLog>) -> ServerHandle {
    let server = Server::bind(ServerConfig {
        root: root.to_path_buf(),
        port: 0,
        build: build(),
        limits,
        log,
    })
    .unwrap();
    let server = if mounted() {
        server.with_data_plane(fire_server::DataPlane {
            router: std::sync::Arc::new(fire_router::Router::new(
                None,
                std::sync::Arc::new(NoBackends),
                fire_router::Limits::default(),
            )),
            run_key: None,
            engines: std::sync::Arc::new(fire_server::NoEngines),
        })
    } else {
        server
    };
    server.spawn().unwrap()
}

/// One response, as it came off the wire.
#[derive(Debug, Clone)]
pub(crate) struct Reply {
    /// Every byte the server sent.
    pub(crate) raw: Vec<u8>,
    /// The status code.
    pub(crate) status: u16,
    /// The status line and the headers, as sent.
    pub(crate) head: String,
    /// The body.
    pub(crate) body: String,
}

impl Reply {
    fn parse(raw: Vec<u8>) -> Self {
        let text = String::from_utf8_lossy(&raw).into_owned();
        let (head, body) = text
            .split_once("\r\n\r\n")
            .unwrap_or_else(|| panic!("not an HTTP response: {text:?}"));
        let status = head
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .unwrap_or_else(|| panic!("no status in {head:?}"));
        Self {
            status,
            head: head.to_owned(),
            body: body.to_owned(),
            raw,
        }
    }

    /// The body as JSON.
    pub(crate) fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|error| panic!("not JSON ({error}): {:?}", self.body))
    }

    /// `error.code` of a refusal.
    pub(crate) fn code(&self) -> String {
        self.json()["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    /// `error.reason` of a refusal, or the empty string.
    pub(crate) fn reason(&self) -> String {
        self.json()["error"]["reason"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    /// The value of a header, by its name in any letter case.
    pub(crate) fn header(&self, name: &str) -> Option<&str> {
        self.head.lines().skip(1).find_map(|line| {
            let (found, value) = line.split_once(':')?;
            found.eq_ignore_ascii_case(name).then_some(value.trim())
        })
    }

    /// Whether any header's name starts with `prefix`, in any letter case.
    pub(crate) fn has_header_starting(&self, prefix: &str) -> bool {
        self.head.lines().skip(1).any(|line| {
            line.split_once(':')
                .is_some_and(|(name, _)| name.to_ascii_lowercase().starts_with(prefix))
        })
    }
}

/// Connects to the server on `port`.
pub(crate) fn connect(port: u16) -> TcpStream {
    let stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(20)))
        .unwrap();
    stream
}

/// How long a test waits on an event stream for what it expects.
///
/// A stream's reads never time out by themselves: its heartbeat comes every 15 seconds, sooner
/// than any read timeout of these tests, so a wait for an event that is never told would last
/// until the stream's lifetime, 15 minutes (seen once on a crowded pod: `status_events`, 900 s).
/// A minute is far longer than any machine takes to tell what these tests wait for — the server
/// looks once a second — and is the bound.
pub(crate) const STREAM_WAIT: Duration = Duration::from_mins(1);

/// Reads an event stream one byte at a time — never past `marker` — until `marker` has been seen
/// or the server has closed the stream, and returns what was read. Panics, saying what it waited
/// for and what came instead, once [`STREAM_WAIT`] has passed.
pub(crate) fn read_until(stream: &mut TcpStream, marker: &str) -> String {
    let deadline = std::time::Instant::now() + STREAM_WAIT;
    let mut raw = Vec::new();
    let mut byte = [0_u8; 1];
    while !raw.ends_with(marker.as_bytes()) {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(
            !left.is_zero(),
            "neither {marker:?} nor the stream's end came within {STREAM_WAIT:?}; the stream \
             said: {:?}",
            String::from_utf8_lossy(&raw)
        );
        stream.set_read_timeout(Some(left)).unwrap();
        match stream.read(&mut byte) {
            Ok(0) => break,
            Ok(_) => raw.push(byte[0]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            // A read that timed out is the deadline, which the top of the loop says.
            Err(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) => {}
            Err(_) => break,
        }
    }
    String::from_utf8_lossy(&raw).into_owned()
}

/// Sends exactly `request` and returns everything the server answered before it closed.
pub(crate) fn send(port: u16, request: &[u8]) -> Reply {
    let mut stream = connect(port);
    // The server may answer and close before a large request has been written; what matters
    // then is the answer, so a failed write is not the test's failure.
    let _ = stream.write_all(request);
    let _ = stream.flush();
    read_reply(&mut stream)
}

/// Sends `request` from one thread while another reads, as a real client does: the answer to a
/// request the server refuses part-way is read as it arrives, not after the last byte has been
/// pushed at a server that stopped listening.
pub(crate) fn send_while_reading(port: u16, request: Vec<u8>) -> Reply {
    let mut stream = connect(port);
    let mut writer = stream.try_clone().unwrap();
    let writing = std::thread::spawn(move || {
        let _ = writer.write_all(&request);
        let _ = writer.flush();
    });
    let reply = read_reply(&mut stream);
    let _ = writing.join();
    reply
}

/// Sends exactly `request` and returns the answer, or `None` when the connection ended before a
/// whole answer arrived: what a client sees of a refusal the server closed at once.
pub(crate) fn try_send(port: u16, request: &[u8]) -> Option<Reply> {
    let mut stream = connect(port);
    let _ = stream.write_all(request);
    let _ = stream.flush();
    let mut raw = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(read) => raw.extend_from_slice(&chunk[..read]),
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
    // A reset after the whole answer arrived still leaves the answer. Every answer of this
    // server states its length, which is how one cut short is told from a whole one.
    let text = String::from_utf8_lossy(&raw).into_owned();
    let (head, body) = text.split_once("\r\n\r\n")?;
    let length: usize = head.lines().find_map(|line| {
        let (name, value) = line.split_once(':')?;
        if name.eq_ignore_ascii_case("content-length") {
            value.trim().parse().ok()
        } else {
            None
        }
    })?;
    (body.len() >= length).then(|| Reply::parse(raw))
}

/// Reads until the server closes the connection.
pub(crate) fn read_reply(stream: &mut TcpStream) -> Reply {
    let mut raw = Vec::new();
    let mut chunk = [0_u8; 4096];
    loop {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(read) => raw.extend_from_slice(&chunk[..read]),
            // A reset after the answer has arrived still leaves the answer.
            Err(_) if !raw.is_empty() => break,
            Err(error) => panic!("the server sent nothing: {error}"),
        }
    }
    let _ = stream.shutdown(Shutdown::Both);
    Reply::parse(raw)
}

/// A request line and headers, as text. `Host` is the server's own unless the test names one.
pub(crate) fn request(method: &str, port: u16, path: &str, headers: &[(&str, &str)]) -> Vec<u8> {
    let mut text = format!("{method} {path} HTTP/1.1\r\n");
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        let _ = write!(text, "Host: 127.0.0.1:{port}\r\n");
    }
    for (name, value) in headers {
        let _ = write!(text, "{name}: {value}\r\n");
    }
    text.push_str("\r\n");
    text.into_bytes()
}

/// `GET path` with a bearer token and nothing unusual.
pub(crate) fn get(port: u16, path: &str, token: &str) -> Reply {
    call("GET", port, path, token, &[])
}

/// `method path` with a bearer token and extra headers.
pub(crate) fn call(
    method: &str,
    port: u16,
    path: &str,
    token: &str,
    headers: &[(&str, &str)],
) -> Reply {
    let bearer = format!("Bearer {token}");
    let mut all = vec![("Authorization", bearer.as_str())];
    all.extend_from_slice(headers);
    send(port, &request(method, port, path, &all))
}

/// Every file under `root` with its bytes, for "nothing changed" assertions.
pub(crate) fn snapshot(root: &Path) -> std::collections::BTreeMap<String, Vec<u8>> {
    fn walk(base: &Path, dir: &Path, found: &mut std::collections::BTreeMap<String, Vec<u8>>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(base, &path, found);
            } else {
                let name = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                found.insert(name, std::fs::read(&path).unwrap());
            }
        }
    }
    let mut found = std::collections::BTreeMap::new();
    walk(root, root, &mut found);
    found
}
