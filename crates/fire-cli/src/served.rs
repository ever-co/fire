// SPDX-License-Identifier: Apache-2.0
//! A command that asks the server of its state root instead of being refused (spec F15,
//! D-F15-45; spec F12, D-F12-60).
//!
//! Once the setup page has written, `fire serve` holds the state root's lock until it ends, and
//! a command that writes is refused with 4. `fire setup`, `fire undo` and `fire keys` ask that
//! server instead, when the lock's holder is a `fire serve` of this root that names a port,
//! proves on it that it holds this root's admin token (D-F12-75), and serves the command's
//! writing routes. Anything less and nothing is sent: the command's refusal stands as it was.
//!
//! The admin token goes to that port and nowhere else, and is in no line the command prints.

use std::path::Path;
use std::time::Duration;

use fire_net::loopback::{self, LoopbackLimits, LoopbackMethod, LoopbackRequest};
use fire_state::{LockStatus, SecretValue, StateDir, StateLock};
use serde_json::Value;

use crate::exit::{CliError, ExitCode};

/// How long one request may take. A long piece of work is accepted at once and followed.
const LIMITS: LoopbackLimits = LoopbackLimits {
    connect: Duration::from_secs(2),
    total: Duration::from_secs(30),
    body_bytes: 4 << 20,
};

/// How often a command that follows the server reads it again (D-F15-45).
pub(crate) const FOLLOW: Duration = Duration::from_millis(200);

/// The server of this root, which proved itself and serves what the command needs.
pub(crate) struct Served {
    port: u16,
    token: SecretValue,
}

/// The port of the `fire serve` that holds `root`, when one does.
fn holder_port(root: &Path) -> Option<u16> {
    match StateLock::status(root).ok()? {
        LockStatus::Held(Some(holder))
            if holder.purpose == "serve" && holder.pid != std::process::id() =>
        {
            holder.listening
        }
        _ => None,
    }
}

/// The server a command asks instead of being refused, when the lock's holder is a `fire serve`
/// of this root that proves itself on its port and names `feature` (D-F15-45). `None`: nothing
/// was sent beyond a challenge, and the command's own refusal stands.
pub(crate) fn of_root(root: &Path, feature: &str) -> Option<Served> {
    at_port(root, holder_port(root)?, feature)
}

/// The port the update's watchdog asks the root's server on (spec F17, D-F17-79): the port of
/// the `fire serve` that holds the root, or — when none does, as a server that has not written
/// yet does not (D-F12-60) — `listening`, the port the root's settings name, which a registered
/// service serves on.
pub(crate) fn watched_port(root: &Path, listening: u16) -> u16 {
    holder_port(root).unwrap_or(listening)
}

/// The port a command asks the root's server on when it is to end (spec F17, D-F17-84): the
/// holder's, or — a server that has not written holds no lock (D-F12-60) — the port the root's
/// settings name, as the watchdog asks (D-F17-79).
pub(crate) fn asked_port(root: &Path) -> u16 {
    watched_port(root, crate::commands::service::port(root))
}

/// Whether a server of `root` still runs, as far as a command can tell (spec F17, D-F17-84): a
/// `fire serve` holds the root, or what listens on `port` proves that it is this root's. A root
/// with no admin token asks nobody, and a port nothing listens on is answered at once, with no
/// request sent.
pub(crate) fn serves(root: &Path, port: u16) -> bool {
    let holds = matches!(
        StateLock::status(root),
        Ok(LockStatus::Held(Some(ref holder)))
            if holder.purpose == "serve" && holder.pid != std::process::id()
    );
    holds || proves(root, port)
}

/// Whether anything accepts a connection on the loopback `port`. Asked before a server is
/// sent a challenge, so a port nothing listens on costs a fraction of a second, not the whole
/// wait for a connection.
pub(crate) fn listens(port: u16) -> bool {
    std::net::TcpStream::connect_timeout(
        &std::net::SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, port)),
        Duration::from_millis(200),
    )
    .is_ok()
}

/// Whether what listens on `port` proves that it holds the admin token of `root` (D-F12-75).
/// It is sent a challenge and nothing else; a root with no token has no server to ask for.
fn proves(root: &Path, port: u16) -> bool {
    fire_state::token::read(&StateDir::new(root))
        .is_ok_and(|token| listens(port) && crate::commands::open::proven(port, token.expose()))
}

/// The server on `port`, when it proves itself to be this root's — with the root's admin token
/// — and names `feature`.
pub(crate) fn at_port(root: &Path, port: u16, feature: &str) -> Option<Served> {
    let token = fire_state::token::read(&StateDir::new(root)).ok()?;
    if !crate::commands::open::proven(port, token.expose()) {
        return None;
    }
    let served = Served { port, token };
    let status = served.get("/fire/v1/status").ok()?;
    let names = status["api_features"]
        .as_array()?
        .iter()
        .any(|named| named == feature);
    names.then_some(served)
}

/// `of_root`, for a command its lock refused: only a refusal for a held lock is asked about.
pub(crate) fn instead_of(root: &Path, refused: &CliError, feature: &str) -> Option<Served> {
    (refused.code == ExitCode::StateLocked)
        .then(|| of_root(root, feature))
        .flatten()
}

impl Served {
    /// The port the server listens on.
    pub(crate) const fn port(&self) -> u16 {
        self.port
    }

    /// `GET path`: the document, or the server's refusal as the command's error.
    pub(crate) fn get(&self, path: &str) -> Result<Value, CliError> {
        self.ask(LoopbackMethod::Get, path, None, None)
            .map(|(_, document)| document)
    }

    /// `POST path` with `body`, under an idempotency key drawn now when `keyed`: the status and
    /// the document, or the server's refusal as the command's error.
    pub(crate) fn post(
        &self,
        path: &str,
        body: Option<&Value>,
        keyed: bool,
    ) -> Result<(u16, Value), CliError> {
        self.post_as(path, body, keyed, None)
    }

    /// `post`, presenting `bearer` instead of the admin token: the controller token of an
    /// attached machine, for a command run as the controller (spec F19, D-F19-10).
    pub(crate) fn post_as(
        &self,
        path: &str,
        body: Option<&Value>,
        keyed: bool,
        bearer: Option<&SecretValue>,
    ) -> Result<(u16, Value), CliError> {
        let key = if keyed {
            Some(
                fire_server::identity::challenge()
                    .map_err(CliError::from)?
                    .chars()
                    .take(32)
                    .collect::<String>(),
            )
        } else {
            None
        };
        self.ask_as(LoopbackMethod::Post, path, body, key.as_deref(), bearer)
    }

    fn ask(
        &self,
        method: LoopbackMethod,
        path: &str,
        body: Option<&Value>,
        key: Option<&str>,
    ) -> Result<(u16, Value), CliError> {
        self.ask_as(method, path, body, key, None)
    }

    fn ask_as(
        &self,
        method: LoopbackMethod,
        path: &str,
        body: Option<&Value>,
        key: Option<&str>,
        bearer: Option<&SecretValue>,
    ) -> Result<(u16, Value), CliError> {
        let bytes = body.map(Value::to_string).unwrap_or_default();
        let headers: Vec<(&str, &str)> = key
            .map(|key| ("Idempotency-Key", key))
            .into_iter()
            .collect();
        let request = LoopbackRequest {
            method,
            path,
            bearer: Some(bearer.unwrap_or(&self.token).expose()),
            content_type: body.is_some().then_some("application/json"),
            accept: Some("application/json"),
            body: bytes.as_bytes(),
        };
        // A `GET`, and a `POST` under its key, are safe to send twice (D-F15-60).
        let safe = method == LoopbackMethod::Get || key.is_some();
        let answer = once_more_if_late(
            safe,
            |answer: &loopback::LoopbackResponse| answer.status,
            || loopback::ask_with(self.port, &request, &headers, &LIMITS),
        )
        .map_err(|_| gone(self.port))?;
        let document: Value = serde_json::from_slice(&answer.body).unwrap_or(Value::Null);
        if answer.status >= 400 {
            return Err(refused_by(&document, answer.status));
        }
        Ok((answer.status, document))
    }
}

/// `ask`, and once more at once when the server answered `408`: the request did not arrive whole
/// inside its header deadline, so the server read none of it (spec F12, D-F12-16). Only a request
/// that is `safe` to send twice is sent again, and only once: a second `408` is the answer
/// (D-F15-60).
pub(crate) fn once_more_if_late<T, E>(
    safe: bool,
    status: impl Fn(&T) -> u16,
    mut ask: impl FnMut() -> Result<T, E>,
) -> Result<T, E> {
    match ask() {
        Ok(answer) if safe && status(&answer) == 408 => ask(),
        other => other,
    }
}

/// The server stopped answering while the command asked it: exit 40.
fn gone(port: u16) -> CliError {
    CliError {
        code: ExitCode::ServerUnreachable,
        message: format!(
            "the Fire server on 127.0.0.1:{port} stopped answering; what it was asked to do is \
             in the run's files"
        ),
        holder_pid: None,
        reason: Some("SERVER_NOT_ANSWERING"),
    }
}

/// The server's error document as the command's error: its code's number, its sentence, its
/// reason and the holder of the lock it names.
pub(crate) fn refused_by(document: &Value, status: u16) -> CliError {
    let error = &document["error"];
    CliError {
        code: error["exit_code"]
            .as_u64()
            .and_then(|number| u8::try_from(number).ok())
            .map_or(ExitCode::Failed, ExitCode::of_number),
        message: error["message"].as_str().map_or_else(
            || format!("the Fire server refused the request ({status})"),
            str::to_owned,
        ),
        holder_pid: error["holder_pid"]
            .as_u64()
            .and_then(|pid| u32::try_from(pid).ok()),
        reason: error["reason"].as_str().map(word),
    }
}

/// A reason the server gave, as the error's own word. The error document holds a word of a
/// closed vocabulary; one this build does not know is kept as it was sent. The command ends
/// after printing it, so the few bytes are given to the process for its life.
fn word(reason: &str) -> &'static str {
    fire_server::Reason::ALL
        .iter()
        .map(|known| known.code())
        .find(|known| *known == reason)
        .unwrap_or_else(|| Box::leak(reason.to_owned().into_boxed_str()))
}

/// The operation `started` names, followed until it ended (D-F15-45): its last state.
pub(crate) fn followed(served: &Served, started: &Value) -> Result<Value, CliError> {
    let op_id = started["op_id"].clone();
    let mut now = started.clone();
    while now["state"] == "running" {
        std::thread::sleep(FOLLOW);
        let status = served.get("/fire/v1/status")?;
        if status["operation"]["op_id"] == op_id {
            now = status["operation"].clone();
        }
    }
    Ok(now)
}

/// A failed operation's error document as the command's error.
pub(crate) fn failed_with(operation: &Value) -> CliError {
    refused_by(&serde_json::json!({ "error": operation["error"] }), 500)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_servers_refusal_is_the_commands_error() {
        let error = refused_by(
            &json!({ "error": { "code": "conflict", "exit_code": 47, "message": "busy",
                                "reason": "OPERATION_IN_PROGRESS", "holder_pid": 7 } }),
            409,
        );
        assert_eq!(error.code, ExitCode::Conflict);
        assert_eq!(error.message, "busy");
        assert_eq!(error.reason, Some("OPERATION_IN_PROGRESS"));
        assert_eq!(error.holder_pid, Some(7));
        let bare = refused_by(&Value::Null, 500);
        assert_eq!(bare.code, ExitCode::Failed);
        assert!(bare.message.contains("500"));
    }

    const LATE: &str = r#"{"error":{"code":"overloaded","exit_code":45,"message":"the request did not arrive in time","reason":"REQUEST_TIMEOUT"}}"#;

    /// A server of the test's on the loopback address: each connection it accepts is answered
    /// with the next of `answers`, and what each one sent is handed back with the listener once
    /// they are all answered.
    fn answering(
        answers: Vec<(u16, &'static str)>,
    ) -> (
        u16,
        std::thread::JoinHandle<(std::net::TcpListener, Vec<String>)>,
    ) {
        use std::io::{Read as _, Write as _};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let serving = std::thread::spawn(move || {
            let mut asked = Vec::new();
            for (status, body) in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut sent = Vec::new();
                let mut byte = [0_u8; 1];
                while !sent.ends_with(b"\r\n\r\n") {
                    assert_eq!(
                        stream.read(&mut byte).unwrap(),
                        1,
                        "the request ended early"
                    );
                    sent.push(byte[0]);
                }
                let head = String::from_utf8(sent).unwrap();
                let length: usize = head
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .map_or(0, |length| length.parse().unwrap());
                let mut body_sent = vec![0_u8; length];
                stream.read_exact(&mut body_sent).unwrap();
                asked.push(head + &String::from_utf8(body_sent).unwrap());
                let answer = format!(
                    "HTTP/1.1 {status} X\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                    body.len()
                );
                stream.write_all(answer.as_bytes()).unwrap();
            }
            (listener, asked)
        });
        (port, serving)
    }

    fn served(port: u16) -> Served {
        Served {
            port,
            token: SecretValue::new("fire_adm_test"),
        }
    }

    /// Nothing connected after the answers the server was given.
    fn asked_no_more(listener: &std::net::TcpListener) {
        listener.set_nonblocking(true).unwrap();
        assert!(
            listener
                .accept()
                .is_err_and(|error| error.kind() == std::io::ErrorKind::WouldBlock),
            "the command asked again"
        );
    }

    /// A-F15-35 (D-F15-60).
    #[test]
    fn a_get_that_came_too_late_is_asked_once_more_at_once() {
        let (port, serving) = answering(vec![(408, LATE), (200, r#"{"api_version":"v1"}"#)]);
        let status = served(port).get("/fire/v1/status").unwrap();
        assert_eq!(status["api_version"], "v1");
        let (listener, asked) = serving.join().unwrap();
        assert_eq!(asked.len(), 2);
        assert!(
            asked
                .iter()
                .all(|sent| sent.starts_with("GET /fire/v1/status "))
        );
        asked_no_more(&listener);
    }

    #[test]
    fn a_post_under_its_key_is_sent_again_under_the_same_key() {
        let (port, serving) = answering(vec![(408, LATE), (202, r#"{"run_id":"run_x"}"#)]);
        let (status, made) = served(port)
            .post("/fire/v1/runs", Some(&json!({ "kind": "setup" })), true)
            .unwrap();
        assert_eq!((status, &made["run_id"]), (202, &json!("run_x")));
        let (listener, asked) = serving.join().unwrap();
        let keys: Vec<&str> = asked
            .iter()
            .map(|sent| {
                assert!(sent.ends_with(r#"{"kind":"setup"}"#), "{sent}");
                sent.lines()
                    .find_map(|line| line.strip_prefix("Idempotency-Key: "))
                    .unwrap()
            })
            .collect();
        assert_eq!(keys.len(), 2);
        assert_eq!(keys[0], keys[1]);
        asked_no_more(&listener);
    }

    #[test]
    fn a_post_without_a_key_is_not_sent_again_and_its_408_is_the_commands_error() {
        let (port, serving) = answering(vec![(408, LATE)]);
        let error = served(port)
            .post("/fire/v1/runs/run_x/resume", None, false)
            .unwrap_err();
        assert_eq!(error.code, ExitCode::Overloaded);
        assert_eq!(error.reason, Some("REQUEST_TIMEOUT"));
        let (listener, asked) = serving.join().unwrap();
        assert_eq!(asked.len(), 1);
        asked_no_more(&listener);
    }

    #[test]
    fn a_second_408_is_the_answer() {
        let (port, serving) = answering(vec![(408, LATE), (408, LATE)]);
        let error = served(port).get("/fire/v1/status").unwrap_err();
        assert_eq!(error.code, ExitCode::Overloaded);
        let (listener, asked) = serving.join().unwrap();
        assert_eq!(asked.len(), 2);
        asked_no_more(&listener);
    }

    #[test]
    fn only_a_408_is_asked_again() {
        let mut calls = 0;
        let answer: Result<u16, ()> = once_more_if_late(
            true,
            |status| *status,
            || {
                calls += 1;
                Ok(503)
            },
        );
        assert_eq!((answer, calls), (Ok(503), 1));
        let mut calls = 0;
        let answer: Result<u16, ()> = once_more_if_late(
            true,
            |status| *status,
            || {
                calls += 1;
                Err(())
            },
        );
        assert_eq!((answer, calls), (Err(()), 1));
    }

    #[test]
    fn a_root_nobody_serves_is_asked_nothing() {
        let work = tempfile::tempdir().unwrap();
        assert!(of_root(work.path(), "keys").is_none());
        let locked = CliError {
            code: ExitCode::StateLocked,
            message: String::new(),
            holder_pid: None,
            reason: None,
        };
        assert!(instead_of(work.path(), &locked, "keys").is_none());
    }

    /// D-F17-79: a server that has not written holds no lock (D-F12-60), so with nobody holding
    /// the root the watchdog asks on the port the settings name; a lock this process holds, or
    /// one that is not a server's, names no port.
    #[test]
    fn the_watchdog_asks_on_the_settings_port_while_no_server_holds_the_root() {
        let work = tempfile::tempdir().unwrap();
        assert_eq!(watched_port(work.path(), 4555), 4555);
        let setup = StateLock::acquire(work.path(), "setup", "0.2.0").unwrap();
        assert_eq!(watched_port(work.path(), 4555), 4555);
        drop(setup);
        let own = StateLock::acquire_listening(work.path(), "serve", "0.2.0", 3999).unwrap();
        assert_eq!(
            watched_port(work.path(), 4555),
            4555,
            "this process's own lock"
        );
        drop(own);
    }

    /// D-F17-84: with nobody holding the root, a command that ends the server asks on the port
    /// the settings name; a port nothing listens on, and a listener that is not Fire's — which
    /// is sent the challenge alone — serve nothing.
    #[test]
    fn a_root_nobody_holds_is_served_only_by_what_proves_itself_on_its_port() {
        let work = tempfile::tempdir().unwrap();
        let dir = StateDir::new(work.path());
        let lock = StateLock::acquire(work.path(), "test", "0.2.0").unwrap();
        fire_state::token::create(&dir, &lock).unwrap();
        drop(lock);
        assert_eq!(asked_port(work.path()), 3473, "the settings' default");

        let free = std::net::TcpListener::bind("127.0.0.1:0")
            .unwrap()
            .local_addr()
            .unwrap()
            .port();
        assert!(!serves(work.path(), free), "nothing listens there");

        // A listener that is not Fire's: the first connection only asks whether anything
        // listens and sends nothing; the second is the challenge, answered without a proof.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let serving = std::thread::spawn(move || {
            use std::io::{Read as _, Write as _};
            let mut asked = Vec::new();
            for _ in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut sent = Vec::new();
                let mut byte = [0_u8; 1];
                while !sent.ends_with(b"\r\n\r\n") && stream.read(&mut byte).unwrap_or(0) == 1 {
                    sent.push(byte[0]);
                }
                if sent.is_empty() {
                    continue;
                }
                asked.push(String::from_utf8(sent).unwrap());
                stream
                    .write_all(b"HTTP/1.1 200 X\r\ncontent-length: 0\r\nconnection: close\r\n\r\n")
                    .unwrap();
            }
            asked
        });
        assert!(!serves(work.path(), port), "a listener that is not Fire's");
        let asked = serving.join().unwrap();
        assert_eq!(asked.len(), 1, "{asked:?}");
        let request = asked[0].to_ascii_lowercase();
        assert!(request.starts_with("get /health "), "{request}");
        assert!(!request.contains("authorization"), "{request}");
    }

    /// D-F17-79: anything may listen on the settings' port. What listens there is sent a
    /// challenge (D-F12-75) and nothing else — never the admin token — and is believed only when
    /// its answer proves the token; a listener that is not Fire's is not.
    #[test]
    fn a_listener_that_is_not_fire_gets_no_token_and_is_not_believed() {
        let work = tempfile::tempdir().unwrap();
        let dir = StateDir::new(work.path());
        let lock = StateLock::acquire(work.path(), "test", "0.2.0").unwrap();
        fire_state::token::create(&dir, &lock).unwrap();
        drop(lock);
        let token = fire_state::token::read(&dir).unwrap();
        let (port, serving) = answering(vec![(200, r#"{"status":"ok"}"#)]);
        assert!(at_port(work.path(), port, "update").is_none());
        let (listener, asked) = serving.join().unwrap();
        assert_eq!(asked.len(), 1, "{asked:?}");
        let request = asked[0].to_ascii_lowercase();
        assert!(request.starts_with("get /health "), "{request}");
        assert!(!request.contains("authorization"), "{request}");
        assert!(
            !asked[0].contains(token.expose()),
            "the admin token was sent"
        );
        asked_no_more(&listener);
    }
}
