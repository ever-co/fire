// SPDX-License-Identifier: Apache-2.0
//! The `Host` of `fire serve`, through the built binary (spec F12, A-F12-35 and the parts of
//! A-F12-37 a release built by the knowledge base's own builder can carry).
//!
//! The server is started with `--kb-source` and `--kb-keys`, and everything after is asked of
//! it by requests alone: the sync, the profile, a run, a key. A test waits for the stream's
//! events, never for a length of time.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

use fire_kb::test_support::{BundleBuilder, TestKey};
use serde_json::Value;

fn fire() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fire"));
    command
        .env_remove("FIRE_STATE_DIR")
        .env_remove("FIRE_SCOPE")
        .env_remove("FIRE_TEST_OPENER")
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

/// A state root `fire state init` made, with a bundle and its key beside it.
struct Root {
    _temp: tempfile::TempDir,
    path: PathBuf,
    bundle: PathBuf,
    keys: PathBuf,
}

impl Root {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state");
        assert_eq!(run(&["state", "init"], &path).status.code(), Some(0));
        let bundle = temp.path().join("bundle");
        BundleBuilder::in_date().build().write_to(&bundle).unwrap();
        let keys = temp.path().join("keys");
        std::fs::create_dir_all(&keys).unwrap();
        std::fs::write(
            keys.join("dev-local.pub"),
            TestKey::from_seed(11).public_file(),
        )
        .unwrap();
        Self {
            _temp: temp,
            path,
            bundle,
            keys,
        }
    }

    fn token(&self) -> String {
        std::fs::read_to_string(self.path.join("admin.token"))
            .unwrap()
            .trim()
            .to_owned()
    }
}

/// A running `fire serve`, with the knowledge base's development flags.
struct Serving {
    child: Child,
    port: u16,
}

impl Serving {
    fn start(root: &Root) -> Self {
        let mut child = fire()
            .args(["serve", "--port", "0", "--json", "--kb-source"])
            .arg(&root.bundle)
            .arg("--kb-keys")
            .arg(&root.keys)
            .arg("--state-dir")
            .arg(&root.path)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut first = String::new();
        BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut first)
            .unwrap();
        let line: Value = serde_json::from_str(&first)
            .unwrap_or_else(|error| panic!("no first line ({error}): {first:?}"));
        assert_eq!(line["read_only"], false);
        let port = u16::try_from(line["port"].as_u64().unwrap()).unwrap();
        Self { child, port }
    }
}

impl Drop for Serving {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// One answer: its status and its body as JSON.
struct Answer {
    status: u16,
    json: Value,
}

fn ask(
    port: u16,
    method: &str,
    path: &str,
    token: &str,
    body: &str,
    extra: &[(&str, &str)],
) -> Answer {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n"
    );
    if method == "POST" {
        let _ = write!(request, "Content-Length: {}\r\n", body.len());
        if !body.is_empty() {
            request.push_str("Content-Type: application/json\r\n");
        }
    }
    for (name, value) in extra {
        let _ = write!(request, "{name}: {value}\r\n");
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).unwrap();
    let mut text = String::new();
    let _ = stream.read_to_string(&mut text);
    let (head, rest) = text.split_once("\r\n\r\n").expect("an HTTP answer");
    Answer {
        status: head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        json: serde_json::from_str(rest.trim()).unwrap_or(Value::Null),
    }
}

/// The event stream, read until `wanted` says an event is the one.
struct Stream(BufReader<TcpStream>);

/// How long one wait on the stream may last, as a whole. The stream's heartbeat comes sooner
/// than any read timeout, so a read timeout alone would let a wait for an event never told last
/// the stream's fifteen-minute lifetime.
const STREAM_WAIT: Duration = Duration::from_mins(5);

impl Stream {
    fn open(port: u16, token: &str) -> Self {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            stream,
            "GET /fire/v1/events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\r\n"
        )
        .unwrap();
        let mut opened = Self(BufReader::new(stream));
        // Up to `hello`: subscribed from here on.
        let deadline = std::time::Instant::now() + STREAM_WAIT;
        let mut line = String::new();
        while !line.starts_with("event: hello") {
            line = opened.line(deadline, "hello");
        }
        opened
    }

    /// The next line, which must come before `deadline`.
    fn line(&mut self, deadline: std::time::Instant, waiting_for: &str) -> String {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(
            !left.is_zero(),
            "no `{waiting_for}` event as wanted within {STREAM_WAIT:?}"
        );
        self.0.get_ref().set_read_timeout(Some(left)).unwrap();
        let mut line = String::new();
        let read = self.0.read_line(&mut line).unwrap_or_else(|error| {
            panic!("no `{waiting_for}` event as wanted within {STREAM_WAIT:?}: {error}")
        });
        assert_ne!(
            read, 0,
            "the stream ended while waiting for `{waiting_for}`"
        );
        line
    }

    /// The data of the next event named `name` for which `wanted` holds.
    fn until(&mut self, name: &str, wanted: impl Fn(&Value) -> bool) -> Value {
        let deadline = std::time::Instant::now() + STREAM_WAIT;
        let mut event = String::new();
        loop {
            let line = self.line(deadline, name);
            let line = line.trim_end();
            if let Some(found) = line.strip_prefix("event: ") {
                found.clone_into(&mut event);
            } else if let Some(data) = line.strip_prefix("data: ")
                && event == name
            {
                let value: Value = serde_json::from_str(data).unwrap();
                if wanted(&value) {
                    return value;
                }
            }
        }
    }
}

const KEY: (&str, &str) = ("Idempotency-Key", "m5-host-test-run-0001");

/// A-F12-35 and D-F12-60 … D-F12-63: the sync and the profile are operations followed on the
/// stream; a run is made once per key, planned to its review, and its key holds after a restart;
/// a second long operation meanwhile is refused naming the first; after the first write `fire
/// plan` beside the server exits 4; a key is made once per idempotency key.
#[test]
fn the_page_syncs_measures_plans_and_makes_a_key_by_requests_alone() {
    let root = Root::new();
    let token = root.token();
    let serving = Serving::start(&root);
    let port = serving.port;
    let mut stream = Stream::open(port, &token);

    // Nothing written yet: no lock, and `plan` is not offered before a release is synced.
    let status = ask(port, "GET", "/fire/v1/status", &token, "", &[]).json;
    assert_eq!(status["read_only"], false);
    assert!(status["setup"].get("writer").is_none());
    assert!(
        !status["setup"]["offers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|offer| offer == "plan")
    );

    // The sync: an operation, followed to its end.
    let sync = ask(port, "POST", "/fire/v1/kb/sync", &token, "", &[]);
    assert_eq!(sync.status, 202, "{}", sync.json);
    assert_eq!(sync.json["kind"], "kb_sync");
    let op_id = sync.json["op_id"].as_str().unwrap().to_owned();
    let ended = stream.until("operation", |op| {
        op["op_id"] == op_id.as_str() && op["state"] != "running"
    });
    assert_eq!(ended["state"], "succeeded", "{ended}");
    let status = ask(port, "GET", "/fire/v1/status", &token, "", &[]).json;
    assert_eq!(status["setup"]["writer"], "self");
    assert!(
        status["setup"]["offers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|offer| offer == "plan")
    );

    // After the first write, a command beside the server is refused with 4.
    let beside = run(&["plan", "--intent", "balanced", "--json"], &root.path);
    assert_eq!(
        beside.status.code(),
        Some(4),
        "{}",
        String::from_utf8_lossy(&beside.stdout)
    );

    // The profile: measured and saved, as `fire probe --save` does.
    let save = ask(port, "POST", "/fire/v1/machine/profile", &token, "", &[]);
    assert_eq!(save.status, 202, "{}", save.json);
    let op_id = save.json["op_id"].as_str().unwrap().to_owned();
    let ended = stream.until("operation", |op| {
        op["op_id"] == op_id.as_str() && op["state"] != "running"
    });
    assert_eq!(ended["state"], "succeeded", "{ended}");
    assert!(root.path.join("machine").join("profile.json").exists());

    // A run, once per key.
    let body = r#"{"kind":"setup","intent":"balanced"}"#;
    let made = ask(port, "POST", "/fire/v1/runs", &token, body, &[KEY]);
    assert_eq!(made.status, 202, "{}", made.json);
    let run_id = made.json["run_id"].as_str().unwrap().to_owned();
    assert_eq!(made.json["idempotency_key"], KEY.1);
    assert_eq!(made.json["request_sha256"].as_str().unwrap().len(), 64);
    let again = ask(port, "POST", "/fire/v1/runs", &token, body, &[KEY]);
    assert!(matches!(again.status, 200 | 409), "{}", again.json);
    let other = ask(
        port,
        "POST",
        "/fire/v1/runs",
        &token,
        r#"{"kind":"setup","intent":"fastest"}"#,
        &[KEY],
    );
    assert_eq!(other.status, 409);
    assert!(
        ["IDEMPOTENCY_KEY_REUSED", "OPERATION_IN_PROGRESS"]
            .contains(&other.json["error"]["reason"].as_str().unwrap()),
        "{}",
        other.json
    );

    // The run is planned as far as it goes; the stream says when the page may plan again.
    let setup = stream.until("setup", |setup| {
        setup["run_id"] == run_id.as_str()
            && setup["offers"]
                .as_array()
                .is_some_and(|offers| offers.iter().any(|offer| offer == "plan"))
    });
    assert_eq!(setup["writer"], "self");
    let planned = ask(
        port,
        "GET",
        &format!("/fire/v1/runs/{run_id}"),
        &token,
        "",
        &[],
    )
    .json;
    assert_eq!(planned["state"], "REVIEW", "{planned}");

    // Once planned, the same key answers the run as it is, with `200`.
    let again = ask(port, "POST", "/fire/v1/runs", &token, body, &[KEY]);
    assert_eq!(again.status, 200, "{}", again.json);
    assert_eq!(again.json["run_id"], run_id.as_str());
    assert_eq!(again.json["state"], "REVIEW");

    // An approval that names another list is refused before anything is written.
    let wrong = format!(r#"{{"actions_sha256":"{}","consent":[]}}"#, "0".repeat(64));
    let refused = ask(
        port,
        "POST",
        &format!("/fire/v1/runs/{run_id}/approval"),
        &token,
        &wrong,
        &[],
    );
    assert_eq!(refused.status, 409, "{}", refused.json);
    assert!(
        ["approval_needed", "conflict"].contains(&refused.json["error"]["code"].as_str().unwrap()),
        "{}",
        refused.json
    );

    // A key, once per idempotency key; its text is in that answer and nowhere else.
    let key_header = ("Idempotency-Key", "m5-host-test-key-0001");
    let made = ask(
        port,
        "POST",
        "/fire/v1/keys",
        &token,
        r#"{"name":"laptop"}"#,
        &[key_header],
    );
    assert_eq!(made.status, 201, "{}", made.json);
    let key_id = made.json["key_id"].as_str().unwrap().to_owned();
    let text = made.json["key"].as_str().unwrap().to_owned();
    let retry = ask(
        port,
        "POST",
        "/fire/v1/keys",
        &token,
        r#"{"name":"laptop"}"#,
        &[key_header],
    );
    assert_eq!(retry.status, 409);
    assert_eq!(retry.json["error"]["reason"], "IDEMPOTENCY_KEY_REUSED");
    let listed = ask(port, "GET", "/fire/v1/keys", &token, "", &[]).json;
    assert_eq!(listed["keys"].as_array().unwrap().len(), 1);
    assert!(!listed.to_string().contains(&text));
    let revoked = ask(
        port,
        "POST",
        &format!("/fire/v1/keys/{key_id}/revoke"),
        &token,
        "",
        &[],
    );
    assert_eq!(revoked.status, 200, "{}", revoked.json);
    assert!(revoked.json.get("revoked").is_some());

    // The server restarts: the run's key is in its record, so the same request is still that run.
    drop(stream);
    drop(serving);
    let serving = Serving::start(&root);
    let again = ask(serving.port, "POST", "/fire/v1/runs", &token, body, &[KEY]);
    assert_eq!(again.status, 200, "{}", again.json);
    assert_eq!(again.json["run_id"], run_id.as_str());
}

/// Spec F17, D-F17-76 (A-F17-32): the server's update source is a flag of the command line, never
/// of the registered service, and its keys are only accepted beside it — refused as usage before
/// anything is read or served.
#[test]
fn the_update_source_is_the_command_lines_and_its_keys_need_it() {
    let root = Root::new();
    let releases = root.path.parent().unwrap().join("releases");
    std::fs::create_dir_all(&releases).unwrap();
    let keys_alone = fire()
        .args(["serve", "--port", "0", "--update-keys"])
        .arg(&root.keys)
        .arg("--state-dir")
        .arg(&root.path)
        .output()
        .unwrap();
    let said = String::from_utf8_lossy(&keys_alone.stderr).into_owned();
    assert_eq!(keys_alone.status.code(), Some(2), "{said}");
    assert!(said.contains("--update-source"), "{said}");
    for flag in ["--update-source", "--update-keys"] {
        let as_service = fire()
            .args(["serve", "--service", flag])
            .arg(&releases)
            .arg("--state-dir")
            .arg(&root.path)
            .output()
            .unwrap();
        assert_eq!(
            as_service.status.code(),
            Some(2),
            "{flag}: {}",
            String::from_utf8_lossy(&as_service.stderr)
        );
    }
}

/// D-F12-59: the development flags of a run are refused before the server binds on a root whose
/// release is not trusted for development, and on a root with no release unless `--kb-keys`.
#[test]
fn the_development_flags_need_a_development_release() {
    let root = Root::new();
    let standin = root.path.parent().unwrap().join("standin");
    let refused = fire()
        .args(["serve", "--port", "0", "--os-standin"])
        .arg(&standin)
        .arg("--state-dir")
        .arg(&root.path)
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(2));
    let without_source = fire()
        .args(["serve", "--port", "0", "--kb-keys"])
        .arg(&root.keys)
        .arg("--state-dir")
        .arg(&root.path)
        .output()
        .unwrap();
    assert_eq!(without_source.status.code(), Some(2));
    // A-F18-22 (spec F18, D-F18-48): recorded card readings, the same — refused before anything
    // is served, though the folder holds a reading.
    let recorded = root.path.parent().unwrap().join("recorded");
    std::fs::create_dir_all(&recorded).unwrap();
    std::fs::write(
        recorded.join("0001.txt"),
        "# sysfs 0000:03:00.0
gpu_busy_percent: 9
",
    )
    .unwrap();
    let replay = fire()
        .args(["serve", "--port", "0", "--telemetry-replay"])
        .arg(&recorded)
        .arg("--state-dir")
        .arg(&root.path)
        .output()
        .unwrap();
    assert_eq!(replay.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&replay.stderr).contains("--telemetry-replay"));
}

/// A-F12-43, its brain half (D-F12-83): a brain this machine cannot use is refused before the
/// settings change — the hosted brain without a sign-in, a key of one's own the page cannot take,
/// a local brain the release does not offer — and `none` is always ready.
#[test]
fn a_brain_the_machine_cannot_use_is_refused_and_nothing_changes() {
    let root = Root::new();
    let token = root.token();
    let serving = Serving::start(&root);
    let port = serving.port;
    let mut stream = Stream::open(port, &token);
    let sync = ask(port, "POST", "/fire/v1/kb/sync", &token, "", &[]);
    assert_eq!(sync.status, 202, "{}", sync.json);
    let op_id = sync.json["op_id"].as_str().unwrap().to_owned();
    stream.until("operation", |op| {
        op["op_id"] == op_id.as_str() && op["state"] != "running"
    });
    let settings = || std::fs::read(root.path.join("config.json")).unwrap_or_default();
    let before = settings();

    let select = |body: &str| ask(port, "POST", "/fire/v1/brain/selection", &token, body, &[]);
    for kind in ["ever", "byok"] {
        let refused = select(&format!(r#"{{"kind":"{kind}"}}"#));
        assert_eq!(refused.status, 409, "{kind}: {}", refused.json);
        assert_eq!(refused.json["error"]["code"], "conflict");
        assert_eq!(refused.json["error"]["exit_code"], 47);
        assert_eq!(refused.json["error"]["reason"], "BRAIN_NOT_READY");
    }
    let unknown = select(r#"{"kind":"local","id":"no-such-brain"}"#);
    assert_eq!(unknown.status, 400, "{}", unknown.json);
    assert_eq!(unknown.json["error"]["reason"], "BODY_INVALID");
    assert_eq!(settings(), before, "a refused brain changed the settings");

    let none = select(r#"{"kind":"none"}"#);
    assert_eq!(none.status, 200, "{}", none.json);
    assert_eq!(none.json["kind"], "none");
}

/// Spec F05 D-F05-43 through the local API, F12's `BODY_INVALID`: a licence word that is no
/// class of the release is the body's mistake, and the refusal never quotes it back.
#[test]
fn a_licence_word_that_is_no_class_is_refused_without_being_quoted() {
    let root = Root::new();
    let token = root.token();
    let serving = Serving::start(&root);
    let port = serving.port;
    let mut stream = Stream::open(port, &token);
    let sync = ask(port, "POST", "/fire/v1/kb/sync", &token, "", &[]);
    assert_eq!(sync.status, 202, "{}", sync.json);
    let op_id = sync.json["op_id"].as_str().unwrap().to_owned();
    stream.until("operation", |op| {
        op["op_id"] == op_id.as_str() && op["state"] != "running"
    });

    let refused = ask(
        port,
        "POST",
        "/fire/v1/runs",
        &token,
        r#"{"kind":"setup","intent":"balanced","licence_use":["qa-unknown-licence"]}"#,
        &[("Idempotency-Key", "licence-word-not-quoted")],
    );
    assert_eq!(refused.status, 400, "{}", refused.json);
    assert_eq!(refused.json["error"]["reason"], "BODY_INVALID");
    let message = refused.json["error"]["message"]
        .as_str()
        .unwrap_or_default();
    assert!(!message.contains("qa-unknown-licence"), "{message}");
    assert!(message.contains("not a licence class"), "{message}");
}

/// Spec F11's `AR-F11-F14-1`, through the built binary: access without a key is off
/// until a person turns it on through the settings route, which writes `config.json`; the
/// endpoint reads it at each request, lets through a program on this machine that sends no key,
/// and refuses it again from the moment the setting is off.
#[test]
fn access_without_a_key_is_off_until_a_person_turns_it_on() {
    let root = Root::new();
    let token = root.token();
    let serving = Serving::start(&root);
    let port = serving.port;
    let bare = || {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(60)))
            .unwrap();
        write!(
            stream,
            "GET /v1/models HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        )
        .unwrap();
        let mut text = String::new();
        let _ = stream.read_to_string(&mut text);
        text.split_whitespace()
            .nth(1)
            .unwrap()
            .parse::<u16>()
            .unwrap()
    };
    let keyless = || -> Value {
        let config: Value =
            serde_json::from_slice(&std::fs::read(root.path.join("config.json")).unwrap()).unwrap();
        config["endpoint"]["keyless_loopback"].clone()
    };

    let settings = ask(port, "GET", "/fire/v1/settings", &token, "", &[]);
    assert_eq!(settings.status, 200, "{}", settings.json);
    assert_eq!(
        settings.json["keyless_loopback"],
        serde_json::json!({ "value": false, "writable": true })
    );
    assert_eq!(bare(), 401);

    let on = ask(
        port,
        "POST",
        "/fire/v1/settings",
        &token,
        r#"{"keyless_loopback":true}"#,
        &[],
    );
    assert_eq!(on.status, 200, "{}", on.json);
    assert_eq!(on.json["keyless_loopback"]["value"], true);
    assert_eq!(keyless(), true);
    assert_eq!(bare(), 200);

    let off = ask(
        port,
        "POST",
        "/fire/v1/settings",
        &token,
        r#"{"keyless_loopback":false}"#,
        &[],
    );
    assert_eq!(off.status, 200, "{}", off.json);
    assert_eq!(bare(), 401);
}

/// A line of a tier of model candidates, as the knowledge base's generator writes one.
fn candidate(repo: &str, digest: char) -> Value {
    serde_json::json!({
        "repo": repo,
        "revision": "0123456789abcdef0123456789abcdef01234567",
        "slot": "text",
        "licence": { "tag": "apache-2.0", "spdx": "Apache-2.0", "class": "permissive",
                     "commercial": "yes", "restricted": "none" },
        "gated": false,
        "popularity": 5,
        "builds": [{ "format": "gguf", "quant": "Q4_K_M", "file": "model-Q4_K_M.gguf",
                     "bytes": 4_000_000_000_u64, "sha256": digest.to_string().repeat(64) }],
        "params": 7_000_000_000_u64,
        "context": 8192
    })
}

/// `method path` asked of the server, and the operation it starts followed on the stream to
/// its end.
fn operation(port: u16, token: &str, stream: &mut Stream, path: &str) -> Value {
    let started = ask(port, "POST", path, token, "", &[]);
    assert_eq!(started.status, 202, "{path}: {}", started.json);
    let op_id = started.json["op_id"].as_str().unwrap().to_owned();
    stream.until("operation", |op| {
        op["op_id"] == op_id.as_str() && op["state"] != "running"
    })
}

/// Spec F12 D-F12-145: `POST /fire/v1/kb/candidates` fetches the model candidates of the release in
/// use and syncs nothing. A newer release published beside it is not installed under a plan that
/// may wait in review, and the tier fetched is the one of the release in use. A release with no
/// tier is a failed operation, `CANDIDATES_NONE`.
#[test]
fn the_tier_is_fetched_for_the_release_in_use_and_no_newer_release_is_installed() {
    let root = Root::new();
    // Release 7, with a tier, is the one the server syncs.
    BundleBuilder::in_date()
        .with_candidates(vec![candidate("Maker/Seven-B-GGUF", 'a')])
        .build()
        .write_to(&root.bundle)
        .unwrap();
    let token = root.token();
    let serving = Serving::start(&root);
    let port = serving.port;
    let mut stream = Stream::open(port, &token);
    let synced = operation(port, &token, &mut stream, "/fire/v1/kb/sync");
    assert_eq!(synced["state"], "succeeded", "{synced}");
    let kb = ask(port, "GET", "/fire/v1/kb", &token, "", &[]);
    assert_eq!(kb.json["release"], 7);
    assert_eq!(kb.json["candidates"]["on_disk"], false, "{}", kb.json);

    // Release 8 is published beside it, with a tier of its own; release 7's files stay there.
    BundleBuilder::in_date()
        .release(8)
        .with_candidates(vec![candidate("Other/Eight-B-GGUF", 'b')])
        .build()
        .write_to(&root.bundle)
        .unwrap();
    let fetched = operation(port, &token, &mut stream, "/fire/v1/kb/candidates");
    assert_eq!(fetched["kind"], "kb_candidates");
    assert_eq!(fetched["state"], "succeeded", "{fetched}");
    let kb = ask(port, "GET", "/fire/v1/kb", &token, "", &[]);
    assert_eq!(kb.json["release"], 7, "a newer release was installed");
    assert_eq!(kb.json["candidates"]["on_disk"], true, "{}", kb.json);
    let listed = ask(port, "GET", "/fire/v1/catalog/untested", &token, "", &[]);
    assert_eq!(listed.status, 200, "{}", listed.json);
    assert_eq!(listed.json["lines"][0]["repo"], "Maker/Seven-B-GGUF");
    drop(serving);

    // A release with no tier: the fetch fails, and says why.
    let root = Root::new();
    let token = root.token();
    let serving = Serving::start(&root);
    let port = serving.port;
    let mut stream = Stream::open(port, &token);
    let synced = operation(port, &token, &mut stream, "/fire/v1/kb/sync");
    assert_eq!(synced["state"], "succeeded", "{synced}");
    let fetched = operation(port, &token, &mut stream, "/fire/v1/kb/candidates");
    assert_eq!(fetched["state"], "failed", "{fetched}");
    assert_eq!(fetched["error"]["reason"], "CANDIDATES_NONE", "{fetched}");
}

/// Every candidate a review shows for every slot — the chosen one, the others and those kept out
/// — each with the model it is of and its `untested`, `null` when it has none.
fn shown(review: &Value) -> Vec<(String, Value)> {
    let mut shown = Vec::new();
    for slot in review["slots"].as_array().unwrap() {
        let mut each = |one: &Value| {
            shown.push((
                one["candidate"]["model"].as_str().unwrap().to_owned(),
                one["untested"].clone(),
            ));
        };
        if !slot["chosen"].is_null() {
            each(&slot["chosen"]);
        }
        for key in ["others", "kept_out"] {
            slot[key]
                .as_array()
                .into_iter()
                .flatten()
                .for_each(&mut each);
        }
    }
    shown
}

/// Spec F12 D-F12-144 (A-F12-73 in part): a run asked for a tier candidate by its repository is
/// planned to a review that carries `untested` on that candidate and on nothing curated; then the
/// catalogue lists the candidate it took after every curated entry, with `untested` on its file,
/// and on no curated file.
#[test]
fn a_run_asked_for_a_tier_candidate_shows_it_untested_in_the_review_and_the_catalogue() {
    let root = Root::new();
    BundleBuilder::in_date()
        .with_candidates(vec![candidate("Maker/Seven-B-GGUF", 'a')])
        .build()
        .write_to(&root.bundle)
        .unwrap();
    let token = root.token();
    let serving = Serving::start(&root);
    let port = serving.port;
    let mut stream = Stream::open(port, &token);
    for path in [
        "/fire/v1/kb/sync",
        "/fire/v1/kb/candidates",
        "/fire/v1/machine/profile",
    ] {
        let ended = operation(port, &token, &mut stream, path);
        assert_eq!(ended["state"], "succeeded", "{path}: {ended}");
    }

    // Nothing taken yet: the catalogue is the release's own, and no file carries `untested`.
    let before = ask(port, "GET", "/fire/v1/catalog", &token, "", &[]);
    assert_eq!(before.status, 200, "{}", before.json);
    assert!(
        !before.json.to_string().contains("\"untested\""),
        "{}",
        before.json
    );
    let curated = before.json["entries"].as_array().unwrap().len();

    let made = ask(
        port,
        "POST",
        "/fire/v1/runs",
        &token,
        r#"{"kind":"setup","intent":"balanced","model":"Maker/Seven-B-GGUF"}"#,
        &[("Idempotency-Key", "f-cand-untested-run-0001")],
    );
    assert_eq!(made.status, 202, "{}", made.json);
    let run_id = made.json["run_id"].as_str().unwrap().to_owned();
    stream.until("setup", |setup| {
        setup["run_id"] == run_id.as_str()
            && setup["offers"]
                .as_array()
                .is_some_and(|offers| offers.iter().any(|offer| offer == "plan"))
    });
    let review = ask(
        port,
        "GET",
        &format!("/fire/v1/runs/{run_id}/review"),
        &token,
        "",
        &[],
    );
    assert_eq!(review.status, 200, "{}", review.json);
    let shown = shown(&review.json);
    let tier: Vec<&Value> = shown
        .iter()
        .filter(|(model, _)| fire_types::is_untested_model(model))
        .map(|(_, untested)| untested)
        .collect();
    assert!(
        !tier.is_empty(),
        "the review shows no tier candidate: {}",
        review.json
    );
    for untested in tier {
        assert_eq!(untested["repo"], "Maker/Seven-B-GGUF", "{}", review.json);
        assert_eq!(untested["file"], "model-Q4_K_M.gguf");
        assert_eq!(untested["sha256"], "a".repeat(64));
        assert_eq!(untested["licence"]["tag"], "apache-2.0");
    }
    for (model, untested) in &shown {
        if !fire_types::is_untested_model(model) {
            assert!(untested.is_null(), "{model} is curated: {untested}");
        }
    }

    // The catalogue: the release's entries as before, then the one taken.
    let after = ask(port, "GET", "/fire/v1/catalog", &token, "", &[]);
    assert_eq!(after.status, 200, "{}", after.json);
    let entries = after.json["entries"].as_array().unwrap();
    assert_eq!(entries.len(), curated + 1, "{}", after.json);
    let (one_taken, release) = entries.split_last().unwrap();
    assert!(fire_types::is_untested_model(
        one_taken["model"]["id"].as_str().unwrap()
    ));
    let file = &one_taken["artifacts"][0];
    assert_eq!(
        file["untested"]["repo"], "Maker/Seven-B-GGUF",
        "{one_taken}"
    );
    assert_eq!(file["untested"]["file"], "model-Q4_K_M.gguf");
    assert_eq!(file["untested"]["licence"]["tag"], "apache-2.0");
    assert_eq!(file["sha256"], file["untested"]["sha256"]);
    for entry in release {
        assert!(!entry.to_string().contains("\"untested\""), "{entry}");
    }
}
