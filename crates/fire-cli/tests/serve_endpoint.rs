// SPDX-License-Identifier: Apache-2.0
//! `fire serve` with a model set up, through the built binary (spec F12, D-F12-39 to
//! D-F12-45; spec F11, A-F11-1 and A-F11-16).
//!
//! The engine is the stand-in engine, **started by the server's own supervisor**: the test
//! registers an instance and writes the configuration that names it, starts `fire serve`, and
//! asks the model endpoint over a real connection to `127.0.0.1`. The engine's end is seen as
//! the end of a connection the engine opened to the test — no process is looked up by name.

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/standin.rs"]
mod standin;

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

use fire_kb::test_support::{BundleBuilder, TestKey};
use fire_router::keys;
use fire_standin_engine::{
    JOB_ID_AT, JOB_STATE_AT, JOBS_PATH, KEY_ENV, SERVED_ANSWER, SERVED_PREFIX, read_report,
};
use fire_state::{StateDir, StateLock};
use fire_types::kb::IndexName;
use serde_json::{Value, json};

const RELEASE: u64 = 7;
const WORKFLOW: &str = "files/engines/standin/workflows/video.json";

fn fire() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fire"));
    command
        .env_remove("FIRE_STATE_DIR")
        .env_remove("FIRE_SCOPE")
        .stdin(Stdio::null());
    command
}

fn run(args: &[&str], root: &Path) -> Output {
    fire()
        .args(args)
        .arg("--state-dir")
        .arg(root)
        .output()
        .unwrap()
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("the process exited by itself")
}

/// A state root the binary initialised, with a release synced that knows the stand-in
/// engine: its adapter, and the body its proof is asked with.
struct Root {
    temp: tempfile::TempDir,
    path: PathBuf,
}

impl Root {
    fn new() -> Self {
        Self::with_adapter(
            &json!({
                "kind": "passthrough",
                "routes": ["chat", "completions"],
                "path_prefix": SERVED_PREFIX
            }),
            None,
        )
    }

    fn with_adapter(adapter: &Value, document: Option<&[u8]>) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state");
        assert_eq!(code(&run(&["state", "init"], &path)), 0);
        let bundle = temp.path().join("bundle");
        let trusted = temp.path().join("keys");
        let mut builder = BundleBuilder::in_date().release(RELEASE).with_file(
            standin::PROOF_BODY,
            br#"{"prompt":"say something"}"#.to_vec(),
        );
        if let Some(bytes) = document {
            builder = builder.with_file(WORKFLOW, bytes.to_vec());
        }
        builder
            .with_index(
                IndexName::Adapters,
                &json!({
                    "schema": fire_types::kb::KB_SCHEMA,
                    "index": "adapters",
                    "items": [{
                        "engine": standin::ENGINE,
                        "adapter": adapter
                    }]
                }),
            )
            .build()
            .write_to(&bundle)
            .unwrap();
        std::fs::create_dir_all(&trusted).unwrap();
        std::fs::write(
            trusted.join("dev-local.pub"),
            TestKey::from_seed(11).public_file(),
        )
        .unwrap();
        let synced = run(
            &[
                "kb",
                "sync",
                "--json",
                "--channel",
                "edge",
                "--kb-source",
                bundle.to_str().unwrap(),
                "--kb-keys",
                trusted.to_str().unwrap(),
            ],
            &path,
        );
        assert_eq!(
            code(&synced),
            0,
            "{}",
            String::from_utf8_lossy(&synced.stdout)
        );
        Self { temp, path }
    }

    fn token(&self) -> String {
        std::fs::read_to_string(self.path.join("admin.token"))
            .unwrap()
            .trim()
            .to_owned()
    }
}

/// A running `fire serve`. Ended when dropped, through the handle the test holds.
struct Serving {
    child: Child,
    port: u16,
    line: Value,
}

impl Serving {
    fn start(root: &Path, json: bool) -> Self {
        let mut command = fire();
        // The leader of a process group of its own, so that it can be asked to end alone:
        // a break event on Windows goes to a group, and must not go to this test's.
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            command.creation_flags(CREATE_NEW_PROCESS_GROUP);
        }
        command.args(["serve", "--port", "0", "--log-requests"]);
        if json {
            command.arg("--json");
        }
        let mut child = command
            .arg("--state-dir")
            .arg(root)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut first = String::new();
        BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut first)
            .unwrap();
        let line: Value = if json {
            serde_json::from_str(&first).unwrap_or_else(|error| {
                let _ = child.kill();
                panic!("`fire serve --json` did not print its line ({error}): {first:?}")
            })
        } else {
            Value::String(first.trim_end().to_owned())
        };
        let port = line["port"].as_u64().map_or_else(
            || {
                // The plain line names the port in the address it listens on.
                let text = line.as_str().unwrap();
                let after = text.split("http://127.0.0.1:").nth(1).unwrap();
                after.split('/').next().unwrap().parse().unwrap()
            },
            |port| u16::try_from(port).unwrap(),
        );
        Self { child, port, line }
    }

    /// Ends the server's process and returns what it wrote on standard error.
    fn stop(mut self) -> String {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let mut text = String::new();
        if let Some(mut stderr) = self.child.stderr.take() {
            let _ = stderr.read_to_string(&mut text);
        }
        text
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

struct Answer {
    status: u16,
    head: String,
    body: String,
}

/// One request with exactly these headers and this body, and the answer to its end.
fn ask(port: u16, method: &str, path: &str, headers: &[(&str, &str)], body: &str) -> Answer {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut request = format!("{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n");
    for (name, value) in headers {
        let _ = write!(request, "{name}: {value}\r\n");
    }
    if !body.is_empty() {
        let _ = write!(request, "Content-Length: {}\r\n", body.len());
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).unwrap();
    let mut text = String::new();
    let _ = stream.read_to_string(&mut text);
    let (head, body) = text.split_once("\r\n\r\n").expect("an HTTP response");
    Answer {
        status: head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        head: head.to_owned(),
        body: body.to_owned(),
    }
}

fn complete(port: u16, credential: &str, body: &str) -> Answer {
    ask(
        port,
        "POST",
        "/v1/chat/completions",
        &[
            ("Authorization", &format!("Bearer {credential}")),
            ("Content-Type", "application/json"),
        ],
        body,
    )
}

/// A sentence that is in the prompt of this file's requests and nowhere else.
const PROMPT: &str = "the heron of this one test stood in the reeds";

fn plain() -> String {
    format!(
        r#"{{"model":"{}","messages":[{{"role":"user","content":"{PROMPT}"}}]}}"#,
        standin::MODEL
    )
}

/// Every file under `dir`, with its bytes as text.
fn files_under(dir: &Path, found: &mut Vec<(PathBuf, String)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_under(&path, found);
        } else {
            let bytes = std::fs::read(&path).unwrap();
            found.push((path, String::from_utf8_lossy(&bytes).into_owned()));
        }
    }
}

/// Waits for a process the test started to exit by itself, and returns its exit code.
fn exit_of(child: &mut Child, within: Duration) -> Option<i32> {
    let deadline = std::time::Instant::now() + within;
    loop {
        if let Some(status) = child.try_wait().unwrap() {
            return status.code();
        }
        assert!(
            std::time::Instant::now() < deadline,
            "the process did not exit by itself"
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Waits for a connection to end. `true`: it ended; `false`: it was still open at the bound.
fn ended(connection: &mut TcpStream, within: Duration) -> bool {
    connection.set_read_timeout(Some(within)).unwrap();
    let mut rest = Vec::new();
    match connection.read_to_end(&mut rest) {
        Ok(_) => true,
        Err(error) => !matches!(
            error.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ),
    }
}

/// A release nobody reads: opening a supervisor to reconcile needs none.
#[cfg(target_os = "macos")]
struct Unread;

#[cfg(target_os = "macos")]
impl fire_engines::ReleaseFiles for Unread {
    fn body(&self, _release: u64, path: &str) -> std::io::Result<Vec<u8>> {
        Err(std::io::Error::new(
            std::io::ErrorKind::NotFound,
            path.to_owned(),
        ))
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn serve_starts_what_is_configured_answers_with_a_key_and_takes_the_engine_with_it() {
    let root = Root::new();
    // The engine holds a connection to this listener for as long as it lives.
    let watch = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let hold = watch.local_addr().unwrap().to_string();
    let report = root.temp.path().join("standin-report");
    let (key, service) = {
        let lock = StateLock::acquire(&root.path, "test", "0.0.0").unwrap();
        let active = standin::configure(
            &root.path,
            &lock,
            RELEASE,
            &["--hold", &hold],
            true,
            true,
            Some(&report),
        );
        let key = keys::create(&StateDir::new(&root.path), &lock, "a client of this test")
            .unwrap()
            .key;
        (key, active.slots[0].service_id)
    };

    let serving = Serving::start(&root.path, true);
    let port = serving.port;

    // The first line says what is serving, and where: never the engine's own port.
    let line = &serving.line;
    assert_eq!(line["listening"], true);
    assert_eq!(line["endpoint"], format!("http://127.0.0.1:{port}/v1"));
    assert_eq!(line["engines"][0]["model"], standin::MODEL);
    assert_eq!(line["engines"][0]["serving"], true, "{line}");
    assert_eq!(line["engines"][0]["service_id"], service.to_string());
    assert!(line["engines"][0].get("reason").is_none());
    let (mut engine, _) = watch.accept().unwrap();
    // What the engine was started with, as the engine itself wrote it down: the secret of
    // this start, and its port. The start read the release for the body of the proof.
    let started = read_report(&report).expect("the engine wrote its report");
    let secret = started.environment[KEY_ENV].clone();
    let engine_port = started
        .arguments
        .iter()
        .skip_while(|argument| *argument != "--port")
        .nth(1)
        .unwrap()
        .clone();
    assert!(secret.len() >= 32 && engine_port != port.to_string());
    assert!(!line.to_string().contains(&engine_port), "{line}");

    // A completion answers with a key: the engine's bytes, and as a stream.
    let answer = complete(port, &key, &plain());
    assert_eq!(answer.status, 200, "{}\n{}", answer.head, answer.body);
    assert_eq!(answer.body, SERVED_ANSWER);
    let stream = format!(
        r#"{{"model":"{}","stream":true,"stream_options":{{"include_usage":true}},"messages":[]}}"#,
        standin::MODEL
    );
    let answer = complete(port, &key, &stream);
    assert_eq!(answer.status, 200);
    assert!(
        answer
            .head
            .to_ascii_lowercase()
            .contains("content-type: text/event-stream")
    );
    assert!(answer.body.ends_with("data: [DONE]\n\n"), "{}", answer.body);
    let models = ask(
        port,
        "GET",
        "/v1/models",
        &[("Authorization", &format!("Bearer {key}"))],
        "",
    );
    let models: Value = serde_json::from_str(&models.body).unwrap();
    assert_eq!(models["data"][0]["id"], standin::MODEL);
    assert_eq!(models["data"][0]["fire"]["state"], "ready");

    // The admin token opens the control plane and not this one.
    let admin = root.token();
    assert_eq!(complete(port, &admin, &plain()).status, 401);
    let status = ask(
        port,
        "GET",
        "/fire/v1/status",
        &[("Authorization", &format!("Bearer {admin}"))],
        "",
    );
    assert_eq!(status.status, 200);

    // The control plane says what is served, to the person who runs the machine: the
    // instance with its process and its port, never its secret.
    let bearer = format!("Bearer {admin}");
    let read = |path: &str| ask(port, "GET", path, &[("Authorization", &bearer)], "");
    let services = read("/fire/v1/services");
    assert_eq!(services.status, 200);
    let listed: Value = serde_json::from_str(&services.body).unwrap();
    assert_eq!(listed["services"][0]["service_id"], service.to_string());
    assert_eq!(listed["services"][0]["state"], "ready");
    assert_eq!(listed["services"][0]["port"].to_string(), engine_port);
    assert!(!services.body.contains(&secret));
    let status: Value = serde_json::from_str(&read("/fire/v1/status").body).unwrap();
    assert_eq!(status["state"], "ready");
    assert_eq!(
        status["endpoint"]["base_url"],
        format!("http://127.0.0.1:{port}/v1")
    );
    assert_eq!(status["endpoint"]["models"][0]["model"], standin::MODEL);
    assert_eq!(status["endpoint"]["models"][0]["serving"], true);
    assert!(!status.to_string().contains(&engine_port), "{status}");
    let active: Value = serde_json::from_str(&read("/fire/v1/active").body).unwrap();
    // The view's fixtures of a server that serves an engine, when asked: the bodies exactly as
    // this server sent them (`FIRE_UPDATE_VIEW_FIXTURES=1`).
    if std::env::var_os("FIRE_UPDATE_VIEW_FIXTURES").is_some() {
        let folder =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/web/testdata/measured");
        std::fs::create_dir_all(&folder).unwrap();
        for (name, path) in [
            ("status", "/fire/v1/status"),
            ("services", "/fire/v1/services"),
            ("active", "/fire/v1/active"),
        ] {
            std::fs::write(folder.join(format!("{name}.json")), read(path).body).unwrap();
        }
    }
    assert_eq!(active["slots"][0]["service_id"], service.to_string());
    // Without a token: that a server is there and that what is set up is served.
    assert_eq!(ask(port, "GET", "/health", &[], "").status, 200);
    assert_eq!(ask(port, "GET", "/ready", &[], "").status, 200);

    // While it serves, the state root's lock is the server's.
    let state: Value =
        serde_json::from_slice(&run(&["state", "--json"], &root.path).stdout).unwrap();
    assert_eq!(state["lock"]["state"], "held", "{state}");
    assert_eq!(state["lock"]["holder"]["purpose"], "serve", "{state}");

    // The server's process ends. Nothing told it to stop its engine: the engine is contained
    // by the server and ends with it.
    let stderr = serving.stop();
    #[cfg(not(target_os = "macos"))]
    assert!(
        ended(&mut engine, Duration::from_secs(15)),
        "the engine outlived the server that started it"
    );
    // macOS has no containment that ends a child with its parent (spec F10, §5): there the
    // engine is ended by the next command that opens the supervisor, which finds the record
    // the server left and ends the process it names after checking it is the same one.
    #[cfg(target_os = "macos")]
    {
        let lock = StateLock::acquire(&root.path, "test", "0.0.0").unwrap();
        let dir = StateDir::new(&root.path);
        let supervisor = fire_engines::Supervisor::open(
            &dir,
            &lock,
            &Unread,
            fire_engines::Purpose::Run,
            fire_engines::Limits::default(),
        );
        assert_eq!(supervisor.reconciled().len(), 1);
        assert!(ended(&mut engine, Duration::from_secs(15)));
    }
    // And the lock is free again for the next command.
    drop(StateLock::acquire(&root.path, "test", "0.0.0").unwrap());

    // What was written down: the request log on standard error, the engine's captured
    // output, and what the supervisor noted. None of it holds the key, the key's digest, the
    // admin token or the engine's secret; the request log and the supervisor's notes do not
    // hold the engine's port either.
    let digest = keys::digest(&key)
        .iter()
        .fold(String::new(), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        });
    let logs = root
        .path
        .join("services")
        .join(service.to_string())
        .join("logs");
    let engine_log = std::fs::read_to_string(logs.join("engine.log")).unwrap_or_default();
    let supervisor_log = std::fs::read_to_string(logs.join("supervisor.log")).unwrap();
    assert!(supervisor_log.contains("ready"), "{supervisor_log}");
    assert!(
        stderr.contains("fire: POST /v1/chat/completions 200"),
        "{stderr}"
    );
    assert!(stderr.contains("fire: POST - 401 unauthorised"), "{stderr}");
    for (name, text) in [
        ("the request log", &stderr),
        ("the engine's captured output", &engine_log),
        ("the supervisor's notes", &supervisor_log),
    ] {
        for hidden in [
            key.as_str(),
            key.trim_start_matches("fire_key_"),
            digest.as_str(),
            admin.as_str(),
            secret.as_str(),
        ] {
            assert!(!text.contains(hidden), "{name} holds `{hidden}`:\n{text}");
        }
    }
    for (name, text) in [
        ("the request log", &stderr),
        ("the supervisor's notes", &supervisor_log),
    ] {
        assert!(
            !text.contains(&engine_port),
            "{name} holds the engine's port:\n{text}"
        );
    }

    // And every file under the state root, whatever it is (spec F11, A-F11-17): none holds a
    // word of the prompt or of the answer, the key, the engine's secret — nor the key's
    // digest outside the one file that is made of digests, nor the answer outside the
    // engine's own program, where the stand-in engine keeps the text it answers with.
    let mut files = Vec::new();
    files_under(&root.path, &mut files);
    assert!(files.len() > 10, "{}", files.len());
    for (path, text) in &files {
        let name = path
            .strip_prefix(&root.path)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        let mut hidden = vec![
            PROMPT,
            key.as_str(),
            key.trim_start_matches("fire_key_"),
            secret.as_str(),
        ];
        if name != "keys.json" {
            hidden.push(digest.as_str());
        }
        if !name.starts_with("engines/") {
            hidden.push(SERVED_ANSWER);
        }
        for hidden in hidden {
            assert!(!text.contains(hidden), "`{name}` holds `{hidden}`");
        }
    }
    assert!(stderr.is_empty() || !stderr.contains(PROMPT));
}

#[test]
fn serve_says_what_it_does_not_serve_and_the_endpoint_says_why() {
    let root = Root::new();
    let key = {
        let lock = StateLock::acquire(&root.path, "test", "0.0.0").unwrap();
        // An engine that ends while it loads: the start fails, and the server still serves.
        standin::configure(
            &root.path,
            &lock,
            RELEASE,
            &["--load-ms", "200", "--exit-while-loading", "7"],
            true,
            false,
            None,
        );
        keys::create(&StateDir::new(&root.path), &lock, "a client of this test")
            .unwrap()
            .key
    };
    let serving = Serving::start(&root.path, false);
    let line = serving.line.as_str().unwrap().to_owned();
    assert!(
        line.ends_with(&format!(
            "the model endpoint at http://127.0.0.1:{}/v1 does not serve {} (EXITED_BEFORE_READY)",
            serving.port,
            standin::MODEL
        )),
        "{line}"
    );
    let answer = complete(serving.port, &key, &plain());
    assert_eq!(answer.status, 503, "{}", answer.body);
    let document: Value = serde_json::from_str(&answer.body).unwrap();
    assert_eq!(document["error"]["reason"], "NOT_RUNNING");
    assert_eq!(document["error"]["code"], "engine_unavailable");
}

#[test]
fn serve_with_nothing_set_up_takes_no_lock_and_the_endpoint_says_so() {
    let root = Root::new();
    let key = {
        let lock = StateLock::acquire(&root.path, "test", "0.0.0").unwrap();
        keys::create(&StateDir::new(&root.path), &lock, "a client of this test")
            .unwrap()
            .key
    };
    let serving = Serving::start(&root.path, false);
    let line = serving.line.as_str().unwrap().to_owned();
    assert!(
        line.ends_with(&format!(
            "the model endpoint at http://127.0.0.1:{}/v1 has no model set up and says so to \
             every request",
            serving.port
        )),
        "{line}"
    );
    let answer = complete(serving.port, &key, &plain());
    assert_eq!(answer.status, 503);
    let document: Value = serde_json::from_str(&answer.body).unwrap();
    assert_eq!(document["error"]["reason"], "NOT_CONFIGURED");
    // Without a key it is the one refusal, whatever is or is not set up.
    assert_eq!(
        complete(serving.port, "fire_key_wrong", &plain()).status,
        401
    );

    // The lock is free: a key is made while the server runs, and works at once.
    let made = {
        let lock = StateLock::acquire(&root.path, "test", "0.0.0").unwrap();
        keys::create(&StateDir::new(&root.path), &lock, "made while serving").unwrap()
    };
    assert_eq!(complete(serving.port, &made.key, &plain()).status, 503);
    // And revoked, it stops working at once.
    {
        let lock = StateLock::acquire(&root.path, "test", "0.0.0").unwrap();
        keys::revoke(&StateDir::new(&root.path), &lock, made.key_id).unwrap();
    }
    assert_eq!(complete(serving.port, &made.key, &plain()).status, 401);
}

/// The state `GET /v1/models` gives for the one model that is set up.
fn model_state(port: u16, key: &str) -> String {
    let models = ask(
        port,
        "GET",
        "/v1/models",
        &[("Authorization", &format!("Bearer {key}"))],
        "",
    );
    let models: Value = serde_json::from_str(&models.body).unwrap();
    models["data"][0]["fire"]["state"]
        .as_str()
        .unwrap()
        .to_owned()
}

/// Asks until `wanted` says the answer is the one waited for.
fn until<T>(what: &str, mut asked: impl FnMut() -> T, wanted: impl Fn(&T) -> bool) -> T {
    let deadline = std::time::Instant::now() + Duration::from_secs(30);
    loop {
        let seen = asked();
        if wanted(&seen) {
            return seen;
        }
        assert!(std::time::Instant::now() < deadline, "never {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn workflow_uses_only_the_file_in_the_registered_release() {
    let graph: &[u8] = br#"{"node":{"input":{"prompt":"default"}}}"#;
    for (document, declared, registered, expected) in [
        (Some(graph), true, RELEASE, 200),
        (None, true, RELEASE, 503),
        (Some(graph), true, RELEASE - 1, 503),
        (None, false, RELEASE - 1, 503),
    ] {
        let mut adapter = json!({
            "kind": "submit_poll_fetch",
            "routes": ["videos"],
            "request_map": {"prompt": "node.input.prompt"},
            "jobs": {
                "submit": JOBS_PATH,
                "status": format!("{JOBS_PATH}/{{id}}"),
                "result": format!("{JOBS_PATH}/{{id}}/result"),
                "cancel": format!("{JOBS_PATH}/{{id}}/cancel"),
                "id_at": JOB_ID_AT,
                "done_when": { "path": JOB_STATE_AT, "eq": "done" },
                "failed_when": { "path": JOB_STATE_AT, "eq": "failed" }
            }
        });
        if declared {
            adapter["workflow"] = json!(WORKFLOW);
        }
        let root = Root::with_adapter(&adapter, document);
        let key = {
            let lock = StateLock::acquire(&root.path, "test", "0.0.0").unwrap();
            standin::configure(
                &root.path,
                &lock,
                registered,
                &[
                    "--expect-job-body",
                    r#"{"node":{"input":{"prompt":"fox"}}}"#,
                ],
                true,
                false,
                None,
            );
            keys::create(&StateDir::new(&root.path), &lock, "test")
                .unwrap()
                .key
        };
        let serving = Serving::start(&root.path, true);
        let auth = format!("Bearer {key}");
        let headers = [
            ("Authorization", auth.as_str()),
            ("Content-Type", "application/json"),
        ];
        let answer = ask(
            serving.port,
            "POST",
            "/v1/videos",
            &headers,
            &json!({"model":standin::MODEL,"prompt":"fox","graph":"ignored"}).to_string(),
        );
        assert_eq!(
            answer.status, expected,
            "registration {registered}: {}",
            answer.body
        );
        let body: Value = serde_json::from_str(&answer.body).unwrap();
        if expected == 503 {
            assert_eq!(body["error"]["reason"], "ADAPTER_INVALID", "{body}");
            assert!(body.get("id").is_none());
            continue;
        }
        let path = format!("/v1/videos/{}", body["id"].as_str().unwrap());
        let result: Value = until(
            "the video job ends",
            || {
                let answer = ask(serving.port, "GET", &path, &headers, "");
                assert_eq!(answer.status, 200, "{}", answer.body);
                serde_json::from_str::<Value>(&answer.body).unwrap()
            },
            |job| job["status"] == "done" || job["status"] == "failed",
        );
        assert_eq!(result["status"], "done", "{result}");
    }
}

#[test]
fn an_engine_that_ends_by_itself_comes_back_and_then_is_degraded() {
    let root = Root::new();
    let (key, service) = {
        let lock = StateLock::acquire(&root.path, "test", "0.0.0").unwrap();
        // An engine that ends by itself a second after it started, every time; its
        // definition allows two such ends in ten minutes.
        let active = standin::configure(
            &root.path,
            &lock,
            RELEASE,
            &["--lifetime-s", "1"],
            true,
            false,
            None,
        );
        let key = keys::create(&StateDir::new(&root.path), &lock, "a client of this test")
            .unwrap()
            .key;
        (key, active.slots[0].service_id)
    };
    let serving = Serving::start(&root.path, true);
    let port = serving.port;
    // It was started, became ready and was proven: the first line says so. (Asking the
    // endpoint now would race with the engine's own second.)
    assert_eq!(serving.line["engines"][0]["serving"], true);

    // It ends, is started again by the server's own clock with nobody asking, ends a second
    // time — its limit — and is not started again: a request is told so instead of waiting.
    let answer = until(
        "degraded",
        || complete(port, &key, &plain()),
        |answer| answer.status == 503 && answer.body.contains("DEGRADED"),
    );
    let document: Value = serde_json::from_str(&answer.body).unwrap();
    assert_eq!(document["error"]["code"], "engine_degraded");
    assert_ne!(model_state(port, &key), "ready");
    // What the supervisor noted: it came back once in between, and then was degraded.
    let notes = std::fs::read_to_string(
        root.path
            .join("services")
            .join(service.to_string())
            .join("logs")
            .join("supervisor.log"),
    )
    .unwrap();
    let again = notes
        .lines()
        .filter(|line| line.contains("started again after ending by itself"))
        .count();
    assert_eq!(again, 1, "{notes}");
    assert!(notes.contains("degraded"), "{notes}");
}

/// A slot loaded on demand is not started with the server; under a configuration that gives no
/// budget (one published before M6) a request does not load it either (spec F11, D-F11-52).
#[test]
fn a_slot_that_is_loaded_on_demand_is_not_started() {
    let root = Root::new();
    let key = {
        let lock = StateLock::acquire(&root.path, "test", "0.0.0").unwrap();
        standin::configure(&root.path, &lock, RELEASE, &[], false, false, None);
        keys::create(&StateDir::new(&root.path), &lock, "a client of this test")
            .unwrap()
            .key
    };
    let serving = Serving::start(&root.path, true);
    assert_eq!(serving.line["engines"][0]["serving"], false);
    assert_eq!(serving.line["engines"][0]["reason"], "ON_DEMAND");
    // Without a budget nothing is loaded on demand: the answer is given at once, and says so.
    let answer = complete(serving.port, &key, &plain());
    assert_eq!(answer.status, 503);
    let document: Value = serde_json::from_str(&answer.body).unwrap();
    assert_eq!(document["error"]["reason"], "MEMORY_NOT_AVAILABLE");
}

/// Starts `fire serve` over an engine with `more` arguments, asks the server to end as the
/// system would, and returns its exit code, how long it took to exit, and what the
/// supervisor noted of the instance.
fn asked_to_end(more: &[&str]) -> (Option<i32>, Duration, String) {
    let root = Root::new();
    let watch = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let hold = watch.local_addr().unwrap().to_string();
    let mut args = vec!["--hold", hold.as_str()];
    args.extend_from_slice(more);
    let service = {
        let lock = StateLock::acquire(&root.path, "test", "0.0.0").unwrap();
        standin::configure(&root.path, &lock, RELEASE, &args, true, false, None).slots[0].service_id
    };
    let mut serving = Serving::start(&root.path, true);
    assert_eq!(serving.line["engines"][0]["serving"], true);
    let (mut engine, _) = watch.accept().unwrap();
    let folder = root.path.join("services").join(service.to_string());
    assert!(folder.join("pid.json").is_file());

    // The server is asked to end, through the handle the test holds: a break event to the
    // process group it leads on Windows, the termination signal elsewhere.
    let began = std::time::Instant::now();
    fire_engines::interrupt::ask(&serving.child).unwrap();
    let code = exit_of(&mut serving.child, Duration::from_secs(60));
    let took = began.elapsed();

    // It exited by itself, and its engine had ended before it did: the connection the
    // engine held is closed, the record of its process is gone, the lock is free.
    assert!(ended(&mut engine, Duration::from_secs(2)));
    assert!(!folder.join("pid.json").exists());
    drop(StateLock::acquire(&root.path, "test", "0.0.0").unwrap());
    let noted = std::fs::read_to_string(folder.join("logs").join("supervisor.log")).unwrap();
    (code, took, noted)
}

#[test]
fn asked_to_end_serve_stops_its_engine_in_order_and_exits_by_itself() {
    // An engine that ends when it is asked: the supervisor stopped it, and said so.
    let (code, _, noted) = asked_to_end(&[]);
    assert_eq!(code, Some(0));
    assert!(
        noted.lines().any(|line| line.ends_with("stopped")),
        "{noted}"
    );

    // An engine that ignores the request: it is given its grace — two seconds, by its
    // definition — and then ended for certain; the server still exits by itself, in order.
    let (code, took, noted) = asked_to_end(&["--ignore-stop"]);
    assert_eq!(code, Some(0));
    assert!(took >= Duration::from_secs(2), "{took:?}");
    assert!(
        noted.lines().any(|line| line.ends_with("stopped")),
        "{noted}"
    );
}
