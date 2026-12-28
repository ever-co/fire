// SPDX-License-Identifier: Apache-2.0
//! A-F10-56 (spec F10, D-F10-130), the supervisor's half: an instance of an install Fire did
//! not make is asked whether it answers, and never started, stopped, restarted or ended.
//!
//! A small server on a loopback port stands for the install's: it answers every request with
//! the status its test sets, and counts what it was asked. Nothing here starts a process. Who
//! listens on its port is read from the system where that is built (Linux and Windows: the
//! test's own account), and from a recording reader where a test needs another account.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::cell::RefCell;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, TcpListener};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16, AtomicUsize, Ordering};
use std::time::Duration;

use fire_engines::sockets::{SocketOwners, own_account};
use fire_engines::{Limits, Purpose, ReleaseFiles, Supervisor, SupervisorError};
use fire_state::{StateDir, StateLock};
use fire_types::ids::{KbRef, RunId};
use fire_types::measure::SampleScope;
use fire_types::service::{ServiceSpec, ServiceState, StartError};
use serde_json::json;

static NEVER: AtomicBool = AtomicBool::new(false);

struct Release;

impl ReleaseFiles for Release {
    fn body(&self, _release: u64, path: &str) -> io::Result<Vec<u8>> {
        Err(io::Error::new(io::ErrorKind::NotFound, path.to_owned()))
    }

    fn fixes(&self, _release: u64, _exit_code: Option<i64>, _output_end: &str) -> Vec<KbRef> {
        Vec::new()
    }
}

/// The install's server: every request is answered with `status`, and counted.
struct Install {
    port: u16,
    status: Arc<AtomicU16>,
    asked: Arc<AtomicUsize>,
}

impl Install {
    fn answering() -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let status = Arc::new(AtomicU16::new(200));
        let asked = Arc::new(AtomicUsize::new(0));
        let (answer, count) = (Arc::clone(&status), Arc::clone(&asked));
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { continue };
                let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                let mut request = Vec::new();
                let mut byte = [0_u8; 1];
                while !request.ends_with(b"\r\n\r\n") && request.len() < 64 * 1024 {
                    match stream.read(&mut byte) {
                        Ok(1) => request.push(byte[0]),
                        _ => break,
                    }
                }
                count.fetch_add(1, Ordering::SeqCst);
                let body = br#"{"version":"0.0.1"}"#;
                let head = format!(
                    "HTTP/1.1 {} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    answer.load(Ordering::SeqCst),
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
            }
        });
        Self {
            port,
            status,
            asked,
        }
    }

    /// Whether it still answers, as anyone on the machine would ask it.
    fn still_answers(&self) -> bool {
        std::net::TcpStream::connect((Ipv4Addr::LOCALHOST, self.port)).is_ok()
    }
}

/// A port nothing listens on: bound, read, and let go.
fn closed_port() -> u16 {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

fn external(port: u16) -> ServiceSpec {
    owned_by(port, "user", &[&own_account().unwrap()])
}

fn owned_by(port: u16, scope: &str, owners: &[&str]) -> ServiceSpec {
    serde_json::from_value(json!({
        "definition": "service.example-external",
        "engine": "engine.example-external",
        "slot": "text",
        "model": "model.example",
        "artifact": "artifact.example",
        "exec": { "bin": "", "args": [], "env": {} },
        "ready": [{ "http": { "method": "GET", "path": "/api/version" },
                    "expect": { "status": 200 }, "timeout_s": 30 }],
        "stop": { "signal": "term", "grace_s": 2 },
        "restart": { "policy": "on-failure", "max_in_10_min": 2 },
        "serve": { "context": 4096, "sequences": 1 },
        "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "none" },
        "external": { "port": port, "scope": scope,
                      "install": "~/AppData/Local/Programs/Example",
                      "found_by": "scan.example", "owners": owners }
    }))
    .unwrap()
}

fn start_error(error: &SupervisorError) -> StartError {
    error.start_failure().map_or_else(
        || panic!("not a start failure: {error}"),
        |failure| failure.code,
    )
}

struct Root {
    _temp: tempfile::TempDir,
    dir: StateDir,
    lock: StateLock,
}

fn root() -> Root {
    let temp = tempfile::tempdir().unwrap();
    let dir = StateDir::new(temp.path());
    let lock = StateLock::acquire(temp.path(), "test", "0").unwrap();
    Root {
        _temp: temp,
        dir,
        lock,
    }
}

fn limits() -> Limits {
    Limits {
        ready_ask: Duration::from_millis(500),
        ..Limits::default()
    }
}

/// Registered and started, the instance is asked once whether it answers, and is ready at the
/// port the scan found: no process, no confinement, no secret, and it says it is not Fire's.
#[test]
fn an_external_instance_is_asked_and_never_started() {
    let root = root();
    let install = Install::answering();
    let mut supervisor =
        Supervisor::open(&root.dir, &root.lock, &Release, Purpose::Serve, limits());
    let id = supervisor
        .register(external(install.port), RunId::generate(), 7)
        .unwrap();
    let started = supervisor.start(id, &NEVER).unwrap();
    assert_eq!(started.port, install.port);
    assert_eq!(started.port_attempts, 0, "no port of Fire's was tried");
    assert_eq!(started.load.process.scope, SampleScope::External);
    assert!(install.asked.load(Ordering::SeqCst) >= 1);
    let status = supervisor.status(id).unwrap();
    assert_eq!(status.state, ServiceState::Ready);
    assert_eq!(status.pid, None, "no process of Fire's");
    assert_eq!(status.port, Some(install.port));
    assert_eq!(status.confinement, None, "Fire confined nothing of it");
    let shown = status.external.expect("it says it is not Fire's");
    assert_eq!(shown.port, install.port);
    assert_eq!(shown.found_by, KbRef::from("scan.example"));
    let upstream = supervisor.upstream(id).unwrap();
    assert_eq!(upstream.port, install.port);
    assert!(
        upstream.secret.is_none(),
        "it takes no credential of Fire's"
    );
}

/// A proof the definition states is asked after `ready` and has to hold, but what answers it is
/// the install's program, which Fire did not start: the start is never shown as proven
/// (D-F10-130).
#[test]
fn an_external_instance_is_asked_its_proof_and_is_never_a_proven_start() {
    let root = root();
    let install = Install::answering();
    let mut supervisor =
        Supervisor::open(&root.dir, &root.lock, &Release, Purpose::Serve, limits());
    let mut spec = external(install.port);
    spec.proof.clone_from(&spec.ready);
    let id = supervisor.register(spec, RunId::generate(), 7).unwrap();
    let asked_before = install.asked.load(Ordering::SeqCst);
    let started = supervisor.start(id, &NEVER).unwrap();
    assert!(started.load.proof_ms.is_some(), "its proof was asked");
    assert!(
        install.asked.load(Ordering::SeqCst) >= asked_before + 2,
        "`ready`, then the proof"
    );
    assert!(
        !started.proven,
        "an answer of a program Fire did not start proves no start of Fire's"
    );
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Ready);
}

/// Not answering is `EXTERNAL_NOT_RUNNING`, and nothing is started in its place.
#[test]
fn an_external_instance_that_does_not_answer_is_not_started() {
    let root = root();
    let mut supervisor =
        Supervisor::open(&root.dir, &root.lock, &Release, Purpose::Serve, limits());
    let id = supervisor
        .register(external(closed_port()), RunId::generate(), 7)
        .unwrap();
    let refused = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&refused), StartError::ExternalNotRunning);
    let status = supervisor.status(id).unwrap();
    assert_eq!((status.pid, status.port), (None, None));

    // An answer that is not the expected one is no answer either.
    let install = Install::answering();
    install.status.store(503, Ordering::SeqCst);
    let id = supervisor
        .register(external(install.port), RunId::generate(), 7)
        .unwrap();
    let refused = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&refused), StartError::ExternalNotRunning);
}

/// Stop, restart and unload are refused with `EXTERNAL_NOT_FIRES`, and the install answers
/// after each; unregistering and shutting down forget it and touch nothing.
#[test]
fn an_external_instance_is_never_stopped_and_is_forgotten_whole() {
    let root = root();
    let install = Install::answering();
    let mut supervisor =
        Supervisor::open(&root.dir, &root.lock, &Release, Purpose::Serve, limits());
    let id = supervisor
        .register(external(install.port), RunId::generate(), 7)
        .unwrap();
    supervisor.start(id, &NEVER).unwrap();
    let refused = supervisor.stop(id).unwrap_err();
    assert_eq!(start_error(&refused), StartError::ExternalNotFires);
    let refused = supervisor.restart(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&refused), StartError::ExternalNotFires);
    let refused = supervisor.unload(id).unwrap_err();
    assert_eq!(start_error(&refused), StartError::ExternalNotFires);
    assert!(install.still_answers());
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Ready);

    // Looking at it changes nothing: it is never seen to end.
    supervisor.tend();
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Ready);

    supervisor.unregister(id).unwrap();
    assert!(supervisor.status(id).is_none());
    assert!(install.still_answers());

    let other = supervisor
        .register(external(install.port), RunId::generate(), 7)
        .unwrap();
    supervisor.start(other, &NEVER).unwrap();
    supervisor.shutdown();
    assert!(install.still_answers());
}

/// An instance of an install Fire did not make has nothing of Fire's to start: one that names
/// a program is refused when it is registered.
#[test]
fn an_external_instance_that_names_a_program_is_not_registered() {
    let root = root();
    let mut supervisor =
        Supervisor::open(&root.dir, &root.lock, &Release, Purpose::Serve, limits());
    let mut spec = external(closed_port());
    spec.exec.bin = "engines/example/1/server.exe".to_owned();
    let refused = supervisor.register(spec, RunId::generate(), 7).unwrap_err();
    assert!(
        matches!(refused, SupervisorError::NotRegistrable(_)),
        "{refused}"
    );
}

/// A reader of who listens that answers what its test sets.
#[derive(Clone)]
struct Recorded(Rc<RefCell<Result<Vec<String>, String>>>);

impl Recorded {
    fn saying(owners: Result<Vec<String>, String>) -> Self {
        Self(Rc::new(RefCell::new(owners)))
    }

    fn now(&self, owners: Result<Vec<String>, String>) {
        *self.0.borrow_mut() = owners;
    }
}

impl SocketOwners for Recorded {
    fn listening(&self, _port: u16) -> Result<Vec<String>, String> {
        self.0.borrow().clone()
    }
}

/// Another account on the port, or one that cannot be told, is `EXTERNAL_NOT_ITS_OWNER`: at
/// the start nothing is asked of it, and once started no request is routed to it.
#[test]
fn a_port_another_account_listens_on_is_never_asked_or_routed_to() {
    let root = root();
    let install = Install::answering();
    let me = own_account().unwrap();
    let reader = Recorded::saying(Ok(vec!["uid:4242".to_owned()]));
    let mut supervisor =
        Supervisor::open(&root.dir, &root.lock, &Release, Purpose::Serve, limits());
    supervisor.read_socket_owners_with(reader.clone());
    let id = supervisor
        .register(external(install.port), RunId::generate(), 7)
        .unwrap();
    let refused = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&refused), StartError::ExternalNotItsOwner);
    assert_eq!(
        install.asked.load(Ordering::SeqCst),
        0,
        "nothing was sent to it"
    );

    // An owner that cannot be read is no owner.
    reader.now(Err("the table could not be read".to_owned()));
    let refused = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&refused), StartError::ExternalNotItsOwner);
    assert_eq!(install.asked.load(Ordering::SeqCst), 0);

    // Its own owner: started. Then another account takes the port: not routed to.
    reader.now(Ok(vec![me.clone()]));
    supervisor.start(id, &NEVER).unwrap();
    assert!(supervisor.upstream(id).is_some());
    reader.now(Ok(vec![me, "uid:4242".to_owned()]));
    assert!(
        supervisor.upstream(id).is_none(),
        "a second listener of another account"
    );
    reader.now(Err("gone".to_owned()));
    assert!(supervisor.upstream(id).is_none());
}

/// At `user` scope only the person Fire runs as may listen, whatever the record says; at
/// `system` scope an account the record names is let through.
#[test]
fn the_owners_a_scope_allows() {
    let root = root();
    let install = Install::answering();
    let service = "uid:4243".to_owned();
    let reader = Recorded::saying(Ok(vec![service.clone()]));
    let mut supervisor =
        Supervisor::open(&root.dir, &root.lock, &Release, Purpose::Serve, limits());
    supervisor.read_socket_owners_with(reader);
    let user = supervisor
        .register(
            owned_by(install.port, "user", &[&service]),
            RunId::generate(),
            7,
        )
        .unwrap();
    let refused = supervisor.start(user, &NEVER).unwrap_err();
    assert_eq!(start_error(&refused), StartError::ExternalNotItsOwner);
    let system = supervisor
        .register(
            owned_by(install.port, "system", &[&service]),
            RunId::generate(),
            7,
        )
        .unwrap();
    supervisor.start(system, &NEVER).unwrap();
    // A record that names no owner lets nobody through.
    let nobody = supervisor
        .register(owned_by(install.port, "system", &[]), RunId::generate(), 7)
        .unwrap();
    let refused = supervisor.start(nobody, &NEVER).unwrap_err();
    assert_eq!(start_error(&refused), StartError::ExternalNotItsOwner);
}
