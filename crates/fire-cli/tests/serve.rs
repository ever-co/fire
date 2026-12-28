// SPDX-License-Identifier: Apache-2.0
//! `fire serve`, through the built binary (spec F12, A-F12-17 and A-F12-21).
//!
//! Two things are proven here that no test of a library can prove. First, that the binary
//! really serves: it is started as a process against a temporary state root, and asked over a
//! real connection. Second, that **a resource returns the document its command prints** — the
//! same binary is run as a command on the same state root, and the two JSON documents are
//! compared. The server and the commands build some of these documents in two places today, and
//! this comparison is what keeps the two places saying one thing.
//!
//! Nothing is written by hand: the state root is `fire state init`'s, the knowledge base is a
//! bundle the knowledge-base client's builder made and `fire kb sync` accepted.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::Duration;

use fire_kb::test_support::{BundleBuilder, TestKey};
use serde_json::Value;

/// A `fire` command with the variables that could point at a real state root removed.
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

fn json(output: &Output) -> Value {
    let text = String::from_utf8(output.stdout.clone()).unwrap();
    serde_json::from_str(&text).unwrap_or_else(|error| panic!("not JSON ({error}): {text:?}"))
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("the process exited by itself")
}

/// A temporary state root, initialised by the binary.
struct Root {
    _temp: tempfile::TempDir,
    path: PathBuf,
    bundle: PathBuf,
    keys: PathBuf,
}

impl Root {
    fn new() -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("state");
        assert_eq!(code(&run(&["state", "init"], &root)), 0);
        Self {
            bundle: temp.path().join("bundle"),
            keys: temp.path().join("keys"),
            path: root,
            _temp: temp,
        }
    }

    /// The admin token `fire state init` wrote.
    fn token(&self) -> String {
        std::fs::read_to_string(self.path.join("admin.token"))
            .unwrap()
            .trim()
            .to_owned()
    }

    /// Syncs a bundle from the knowledge-base client's own builder, through `fire kb sync`.
    fn sync(&self) {
        // In date by the real clock, so that the release is in date whenever the test runs.
        let built = BundleBuilder::in_date().build();
        built.write_to(&self.bundle).unwrap();
        std::fs::create_dir_all(&self.keys).unwrap();
        std::fs::write(
            self.keys.join("dev-local.pub"),
            TestKey::from_seed(11).public_file(),
        )
        .unwrap();
        let output = run(
            &[
                "kb",
                "sync",
                "--json",
                // The bundle is an `edge` release, and the channel is named so that the test
                // means the same thing on a build for any channel: a build syncs its own
                // channel when none is named.
                "--channel",
                "edge",
                "--kb-source",
                self.bundle.to_str().unwrap(),
                "--kb-keys",
                self.keys.to_str().unwrap(),
            ],
            &self.path,
        );
        assert_eq!(
            code(&output),
            0,
            "{}",
            String::from_utf8_lossy(&output.stdout)
        );
    }
}

/// A running `fire serve`. Stopped when dropped, so no test leaves a server behind.
struct Serving {
    child: Child,
    port: u16,
    line: Value,
}

impl Serving {
    fn start(root: &Path, extra: &[&str]) -> Self {
        let mut child = fire()
            .args(["serve", "--port", "0", "--json"])
            .args(extra)
            .arg("--state-dir")
            .arg(root)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        // The one line the command prints once it listens.
        let mut first = String::new();
        BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut first)
            .unwrap();
        let line: Value = serde_json::from_str(&first).unwrap_or_else(|error| {
            let _ = child.kill();
            panic!("`fire serve --json` did not print its line ({error}): {first:?}")
        });
        let port = u16::try_from(line["port"].as_u64().unwrap()).unwrap();
        Self { child, port, line }
    }

    /// Stops the server and returns everything it wrote on standard error.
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

/// One answer of the server: its status and its body.
struct Answer {
    status: u16,
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|error| panic!("not JSON ({error}): {:?}", self.body))
    }
}

/// Sends one request with exactly these headers and reads the answer to its end.
fn ask(port: u16, method: &str, path: &str, headers: &[(&str, &str)]) -> Answer {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let mut request = format!("{method} {path} HTTP/1.1\r\n");
    if !headers
        .iter()
        .any(|(name, _)| name.eq_ignore_ascii_case("host"))
    {
        request.push_str("Host: 127.0.0.1:");
        request.push_str(&port.to_string());
        request.push_str("\r\n");
    }
    for (name, value) in headers {
        request.push_str(name);
        request.push_str(": ");
        request.push_str(value);
        request.push_str("\r\n");
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").expect("an HTTP response");
    let status = head.split_whitespace().nth(1).unwrap().parse().unwrap();
    Answer {
        status,
        body: body.to_owned(),
    }
}

fn get(port: u16, path: &str, token: &str) -> Answer {
    ask(
        port,
        "GET",
        path,
        &[("Authorization", &format!("Bearer {token}"))],
    )
}

#[test]
fn serve_prints_one_line_and_answers_with_the_token_from_the_state_root() {
    let root = Root::new();
    let serving = Serving::start(&root.path, &[]);

    let line = &serving.line;
    assert_eq!(line["listening"], true);
    assert_eq!(line["address"], "127.0.0.1");
    assert_eq!(line["read_only"], false);
    assert_eq!(line["pid"], serving.child.id());
    assert_eq!(
        line["base_url"],
        format!("http://127.0.0.1:{}/fire/v1", serving.port)
    );
    // The line says where the state root is and never holds the token.
    assert!(!line.to_string().contains(&root.token()));

    let status = get(serving.port, "/fire/v1/status", &root.token());
    assert_eq!(status.status, 200, "{}", status.body);
    assert_eq!(status.json()["api_version"], "v1");
    assert_eq!(status.json()["read_only"], false);

    // Without the token there is nothing, the status included.
    assert_eq!(ask(serving.port, "GET", "/fire/v1/status", &[]).status, 401);
}

/// Whoever starts `fire serve --port 0 --json` with its standard output a pipe learns the port from
/// the ready line, so the line has to arrive while the server runs, never only when it ends. The
/// line is waited for as an event — a reader thread hands it over a channel — bounded, and the
/// server must still be running when it comes and must answer on the port it names.
#[test]
fn the_ready_line_arrives_through_a_pipe_while_serve_runs() {
    let root = Root::new();
    let mut child = fire()
        .args(["serve", "--port", "0", "--json"])
        .arg("--state-dir")
        .arg(&root.path)
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let stdout = child.stdout.take().unwrap();
    let (sender, arrived) = std::sync::mpsc::channel();
    let reader = std::thread::spawn(move || {
        let mut lines = BufReader::new(stdout);
        let mut line = String::new();
        let _ = lines.read_line(&mut line);
        let _ = sender.send(line);
        // Keep the pipe open and drained until the server ends.
        let mut rest = Vec::new();
        let _ = lines.read_to_end(&mut rest);
    });
    let Ok(line) = arrived.recv_timeout(Duration::from_secs(60)) else {
        let _ = child.kill();
        let _ = child.wait();
        panic!("`fire serve --json` printed no line through a pipe while it ran");
    };
    // The line came while the process runs: it has not ended.
    let still_running = child.try_wait().unwrap().is_none();
    let document: Value = serde_json::from_str(&line).unwrap_or_else(|error| {
        let _ = child.kill();
        panic!("not the ready line ({error}): {line:?}")
    });
    assert!(
        still_running,
        "the line came only once the server had ended"
    );
    assert_eq!(document["listening"], true);
    let port = u16::try_from(document["port"].as_u64().unwrap()).unwrap();
    assert_ne!(port, 0);
    // And the server answers on the port it named.
    let status = get(port, "/fire/v1/status", &root.token());
    assert_eq!(status.status, 200, "{}", status.body);
    let _ = child.kill();
    let _ = child.wait();
    reader.join().unwrap();
}

#[test]
fn status_agrees_with_the_version_and_state_commands_field_by_field() {
    let root = Root::new();
    let serving = Serving::start(&root.path, &[]);
    let status = get(serving.port, "/fire/v1/status", &root.token()).json();

    let version = json(&run(&["version", "--json"], &root.path));
    for field in [
        "version",
        "commit",
        "target",
        "profile",
        "channel",
        "schema_version",
        "layout_version",
    ] {
        assert_eq!(
            status[field], version[field],
            "`{field}` differs from `fire version`"
        );
    }
    let state = json(&run(&["state", "--json"], &root.path));
    assert_eq!(status["machine_id"], state["install"]["machine_id"]);
    assert_eq!(status["scope"], state["scope"]);
    assert_eq!(status["scope"], state["install"]["scope"]);
}

#[test]
fn kb_is_the_document_the_command_prints_before_and_after_a_sync() {
    let root = Root::new();
    let serving = Serving::start(&root.path, &[]);
    let token = root.token();

    // Nothing synced: the command's error document, and the resource's, are one document.
    let command = run(&["kb", "status", "--json"], &root.path);
    assert_eq!(code(&command), 20);
    let resource = get(serving.port, "/fire/v1/kb", &token);
    assert_eq!(resource.status, 409);
    assert_eq!(resource.json(), json(&command));

    // Synced while the server runs: it holds no lock, so `fire kb sync` can take it.
    root.sync();
    let command = run(&["kb", "status", "--json"], &root.path);
    assert_eq!(code(&command), 0);
    let resource = get(serving.port, "/fire/v1/kb", &token);
    assert_eq!(resource.status, 200, "{}", resource.body);
    assert_eq!(resource.json(), json(&command));
    assert_eq!(resource.json()["posture"], "fresh");
}

#[test]
fn brain_is_the_document_the_command_prints_before_and_after_a_sync() {
    let root = Root::new();
    let serving = Serving::start(&root.path, &[]);
    let token = root.token();

    let command = run(&["brain", "list", "--json"], &root.path);
    assert_eq!(code(&command), 20);
    let resource = get(serving.port, "/fire/v1/brain", &token);
    assert_eq!(resource.status, 409);
    assert_eq!(resource.json(), json(&command));

    root.sync();
    // A choice is stored too, so that `selected` is compared with something in it.
    assert_eq!(
        code(&run(
            &[
                "brain",
                "set",
                "byok",
                "--provider",
                "provider.example",
                "--model",
                "m1"
            ],
            &root.path
        )),
        0
    );
    let command = run(&["brain", "list", "--json"], &root.path);
    assert_eq!(
        code(&command),
        0,
        "{}",
        String::from_utf8_lossy(&command.stdout)
    );
    let resource = get(serving.port, "/fire/v1/brain", &token);
    assert_eq!(resource.status, 200, "{}", resource.body);
    assert_eq!(resource.json(), json(&command));
    assert_eq!(resource.json()["selected"]["kind"], "byok");
    assert!(resource.json()["brains"].is_array());
}

#[test]
fn machine_is_the_profile_the_probe_command_prints() {
    let root = Root::new();
    let serving = Serving::start(&root.path, &[]);
    let resource = get(serving.port, "/fire/v1/machine", &root.token());
    assert_eq!(resource.status, 200, "{}", resource.body);
    let served = resource.json();
    let command = json(&run(&["probe", "--json"], &root.path));

    // Two probes a moment apart differ in what moves — free memory, free disk, the time — and
    // agree in everything the profile's hash covers, which is what describes the machine.
    assert_eq!(served["profile_hash"], command["profile_hash"]);
    assert_eq!(served["machine_id"], command["machine_id"]);
    assert_eq!(served["schema"], command["schema"]);
    assert_eq!(served["probe"]["depth"], command["probe"]["depth"]);
    for section in ["os", "cpu", "gpus", "engines", "model_stores"] {
        assert_eq!(served[section], command[section], "`{section}` differs");
    }
    let keys = |document: &Value| -> Vec<String> {
        document.as_object().unwrap().keys().cloned().collect()
    };
    assert_eq!(
        keys(&served),
        keys(&command),
        "the two documents have different fields"
    );
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "one table of hostile requests, each with the refusal it must get"
)]
fn the_hostile_requests_are_refused_by_the_binary_and_its_log_holds_no_token() {
    let root = Root::new();
    let serving = Serving::start(&root.path, &["--log-requests"]);
    let port = serving.port;
    let token = root.token();
    let bearer = format!("Bearer {token}");
    let authorised = ("Authorization", bearer.as_str());

    let cases: [(&str, Answer, u16, &str, &str); 8] = [
        (
            "no token",
            ask(port, "GET", "/fire/v1/status", &[]),
            401,
            "unauthorised",
            "",
        ),
        (
            "a wrong token",
            get(
                port,
                "/fire/v1/status",
                &token.replace("fire_adm_", "fire_adn_"),
            ),
            401,
            "unauthorised",
            "",
        ),
        (
            "a wrong Host",
            ask(
                port,
                "GET",
                "/fire/v1/status",
                &[("Host", "attacker.example"), authorised],
            ),
            403,
            "forbidden",
            "HOST_NOT_ALLOWED",
        ),
        (
            "a foreign Origin",
            ask(
                port,
                "GET",
                "/fire/v1/status",
                &[("Origin", "http://attacker.example"), authorised],
            ),
            403,
            "forbidden",
            "ORIGIN_NOT_ALLOWED",
        ),
        (
            "a token in the query",
            ask(port, "GET", &format!("/fire/v1/status?token={token}"), &[]),
            400,
            "bad_request",
            "CREDENTIAL_IN_URL",
        ),
        (
            "a body",
            ask(
                port,
                "POST",
                "/fire/v1/status",
                &[authorised, ("Content-Length", "1048576")],
            ),
            413,
            "bad_request",
            "BODY_TOO_LARGE",
        ),
        (
            "a writing method",
            ask(port, "DELETE", "/fire/v1/kb", &[authorised]),
            405,
            "bad_request",
            "METHOD_NOT_ALLOWED",
        ),
        (
            "a path that is not there",
            get(port, "/fire/v1/nothing", &token),
            404,
            "not_found",
            "",
        ),
    ];
    for (what, answer, status, class, reason) in &cases {
        assert_eq!(answer.status, *status, "{what}: {}", answer.body);
        let document = answer.json();
        assert_eq!(document["error"]["code"], *class, "{what}");
        assert_eq!(
            document["error"]["reason"].as_str().unwrap_or_default(),
            *reason,
            "{what}"
        );
        assert!(
            !answer.body.contains(&token),
            "{what}: the refusal repeats the token"
        );
    }
    assert_eq!(get(port, "/fire/v1/status", &token).status, 200);

    let log = serving.stop();
    assert!(log.contains("fire: GET /fire/v1/status 200"), "{log}");
    assert!(
        log.contains("fire: GET - 403 forbidden HOST_NOT_ALLOWED"),
        "{log}"
    );
    assert!(
        log.contains("fire: GET - 400 bad_request CREDENTIAL_IN_URL"),
        "{log}"
    );
    assert!(!log.contains(&token), "the log holds the token");
    assert!(
        !log.contains("fire_adm_"),
        "the log holds something shaped like a token"
    );
}

#[test]
fn serve_takes_no_lock_and_leaves_the_state_root_as_it_was() {
    let root = Root::new();
    let before = std::fs::read_dir(&root.path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<std::collections::BTreeSet<_>>();
    let serving = Serving::start(&root.path, &[]);
    assert_eq!(
        get(serving.port, "/fire/v1/status", &root.token()).status,
        200
    );

    // While it serves, the lock is free: another command takes it at once.
    let state = json(&run(&["state", "--json"], &root.path));
    assert_eq!(state["lock"]["state"], "free");
    let held = run(&["state", "hold", "--seconds", "1", "--json"], &root.path);
    assert_eq!(code(&held), 0, "{}", String::from_utf8_lossy(&held.stdout));

    let _ = serving.stop();
    let after = std::fs::read_dir(&root.path)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect::<std::collections::BTreeSet<_>>();
    assert_eq!(
        after, before,
        "serving created or removed a file in the state root"
    );
}

#[test]
fn serve_refuses_to_start_without_a_state_root_or_on_a_network_address() {
    // No state root: exit 3, and nothing is created.
    let parent = tempfile::tempdir().unwrap();
    let missing = parent.path().join("never-created");
    let output = run(&["serve", "--port", "0", "--json"], &missing);
    assert_eq!(code(&output), 3);
    assert_eq!(json(&output)["error"]["code"], "state_not_initialised");
    assert!(!missing.exists());

    // Settings that name a network address: exit 46, whatever `--port` says.
    let root = Root::new();
    let settings = root.path.join("config.json");
    for listen in [
        "0.0.0.0:3473",
        "192.168.1.20:3473",
        "[::]:3473",
        "fire.example:3473",
    ] {
        let mut config: Value =
            serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
        config["listen"] = Value::from(listen);
        std::fs::write(&settings, config.to_string()).unwrap();
        for extra in [&[][..], &["--port", "0"]] {
            let mut args = vec!["serve", "--json"];
            args.extend_from_slice(extra);
            let output = run(&args, &root.path);
            assert_eq!(code(&output), 46, "listen = {listen}");
            let document = json(&output);
            assert_eq!(document["error"]["code"], "listen_failed");
            assert_eq!(document["error"]["exit_code"], 46);
            assert_eq!(document["error"]["reason"], "NOT_LOOPBACK");
        }
    }

    // A port that is taken: exit 46 with its own reason, and no other port is tried.
    let root = Root::new();
    let serving = Serving::start(&root.path, &[]);
    let port = serving.port.to_string();
    let output = run(&["serve", "--port", &port, "--json"], &root.path);
    assert_eq!(code(&output), 46);
    assert_eq!(json(&output)["error"]["reason"], "ADDRESS_IN_USE");
}

#[test]
fn no_environment_variable_moves_the_server_off_the_loopback_address() {
    let root = Root::new();
    let mut child = fire()
        .args(["serve", "--port", "0", "--json", "--state-dir"])
        .arg(&root.path)
        // Names a careless implementation might read. None is read.
        .env("FIRE_LISTEN", "0.0.0.0:0")
        .env("FIRE_HOST", "0.0.0.0")
        .env("FIRE_BIND", "0.0.0.0")
        .env("FIRE_ADDRESS", "0.0.0.0")
        .env("HOST", "0.0.0.0")
        .env("BIND", "0.0.0.0")
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let mut first = String::new();
    BufReader::new(child.stdout.as_mut().unwrap())
        .read_line(&mut first)
        .unwrap();
    let line: Value = serde_json::from_str(&first).unwrap();
    let port = u16::try_from(line["port"].as_u64().unwrap()).unwrap();
    let answered = get(port, "/fire/v1/status", &root.token()).status;
    let _ = child.kill();
    let _ = child.wait();
    assert_eq!(line["address"], "127.0.0.1");
    assert_eq!(answered, 200);
}

// ── The exit demo: the plan the command prints is the plan the browser is given ─────────────

const INTENTS: [&str; 5] = ["fastest", "faster", "balanced", "smarter", "smartest"];

/// A state root holding a real release — the knowledge base's own compiler output, as the
/// evaluation harness carries it, synced through the trust boundary — and a recorded machine
/// saved where `fire probe --save` writes one. The release is synced by the harness with the
/// release's own clock, so that this test does not expire on a calendar date.
struct Planned {
    _temp: tempfile::TempDir,
    root: PathBuf,
    profile: PathBuf,
}

impl Planned {
    fn on(machine: &str) -> Self {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("state");
        let release = fire_eval::fixtures::release_dir("edge-43");
        assert!(
            release.join("manifest.json").is_file(),
            "the harness's release fixture is not at {}",
            release.display()
        );
        fire_eval::fixtures::sync_release(&release, &root).unwrap();
        let recorded = fire_eval::fixtures::machines(&fire_eval::fixtures::eval_dir())
            .unwrap()
            .into_iter()
            .find(|found| found.name == machine)
            .unwrap_or_else(|| panic!("the harness carries no machine named `{machine}`"));
        let profile = root.join("machine").join("profile.json");
        std::fs::create_dir_all(profile.parent().unwrap()).unwrap();
        std::fs::write(
            &profile,
            serde_json::to_string_pretty(&recorded.profile).unwrap(),
        )
        .unwrap();
        Self {
            _temp: temp,
            root,
            profile,
        }
    }

    fn token(&self) -> String {
        std::fs::read_to_string(self.root.join("admin.token"))
            .unwrap()
            .trim()
            .to_owned()
    }

    /// `fire plan --json` for the saved machine: what the command printed, and its exit code.
    fn plan(&self, intent: &str, model: Option<&str>) -> (String, i32) {
        let mut args = vec![
            "plan",
            "--intent",
            intent,
            "--brain",
            "none",
            "--json",
            "--profile",
            self.profile.to_str().unwrap(),
        ];
        if let Some(model) = model {
            args.extend_from_slice(&["--model", model]);
        }
        let output = run(&args, &self.root);
        let printed = String::from_utf8(output.stdout.clone()).unwrap();
        assert_eq!(printed.lines().count(), 1, "one line expected: {printed:?}");
        (printed, code(&output))
    }
}

/// The identifier a review gives a candidate of a ranking: its engine and its file.
fn candidate_id(candidate: &Value) -> String {
    format!(
        "{}/{}",
        candidate["candidate"]["engine"].as_str().unwrap(),
        candidate["candidate"]["artifact"].as_str().unwrap()
    )
}

/// A candidate as the review lists it, without the identifier the review adds: what is left is
/// the estimator's own record, which is what the ranking holds.
fn without_id(listed: &Value) -> Value {
    let mut record = listed.clone();
    record.as_object_mut().unwrap().remove("id");
    record
}

#[test]
#[allow(
    clippy::too_many_lines,
    reason = "the exit demo in one sequence: plan, serve, compare, for every intent"
)]
fn the_review_and_the_ranking_over_the_api_are_the_ones_fire_plan_printed() {
    // A machine on which the five intents do not all end the same way: three plan, and two
    // find nothing that meets them — which is an answer, and has to be served as one.
    let planned = Planned::on("desktop-64gb");
    let token = planned.token();
    let printed: Vec<(String, i32)> = INTENTS
        .iter()
        .map(|intent| planned.plan(intent, None))
        .collect();
    let serving = Serving::start(&planned.root, &[]);
    let port = serving.port;

    let (mut saw_a_plan, mut saw_nothing_met) = (false, false);
    for (intent, (line, exit)) in INTENTS.iter().zip(&printed) {
        let review: Value = serde_json::from_str(line).unwrap();
        let run_id = review["run_id"].as_str().unwrap();

        // The review: byte for byte what the command printed. Nothing is allowed for — not
        // layout, not key order, not the last digit of a number.
        let served = get(port, &format!("/fire/v1/runs/{run_id}/review"), &token);
        assert_eq!(served.status, 200, "{intent}: {}", served.body);
        assert_eq!(
            served.body, *line,
            "{intent}: the review over the API is not the one the command printed"
        );

        // The catalog judged for this machine and this intent: the same story.
        let judged = get(
            port,
            &format!("/fire/v1/catalog/models?slot=text&intent={intent}"),
            &token,
        );
        assert_eq!(judged.status, 200, "{intent}: {}", judged.body);
        let ranking = judged.json();
        assert_eq!(ranking["intent"], *intent);
        let ranked = ranking["ranked"].as_array().unwrap();
        let filtered = ranking["filtered"].as_array().unwrap();
        let slot = &review["slots"][0];
        assert_eq!(slot["slot"], "text");

        // Every candidate the review lists as kept out is one the ranking kept out, in the
        // ranking's order, with the same record: the same reasons, the same figures.
        let kept_out = slot["kept_out"].as_array().unwrap();
        assert_eq!(kept_out.len(), filtered.len(), "{intent}");
        for (listed, record) in kept_out.iter().zip(filtered) {
            assert_eq!(listed["id"], candidate_id(record), "{intent}");
            assert_eq!(without_id(listed), *record, "{intent}");
        }

        // Every candidate that passed is in the review, the chosen one first and the others in
        // the ranking's order, each with the ranking's own record of it.
        let mut passed: Vec<&Value> = slot.get("chosen").into_iter().collect();
        passed.extend(slot["others"].as_array().unwrap());
        assert_eq!(passed.len(), ranked.len(), "{intent}");
        let chosen = slot
            .get("chosen")
            .map(|chosen| chosen["id"].as_str().unwrap());
        let others_in_rank_order: Vec<String> = ranked
            .iter()
            .map(candidate_id)
            .filter(|id| Some(id.as_str()) != chosen)
            .collect();
        let others: Vec<&str> = slot["others"]
            .as_array()
            .unwrap()
            .iter()
            .map(|other| other["id"].as_str().unwrap())
            .collect();
        assert_eq!(others, others_in_rank_order, "{intent}");
        for listed in passed {
            let record = ranked
                .iter()
                .find(|record| candidate_id(record) == listed["id"].as_str().unwrap())
                .unwrap_or_else(|| panic!("{intent}: {} is not in the ranking", listed["id"]));
            assert_eq!(without_id(listed), *record, "{intent}");
        }

        // And the two tell one outcome. Nothing ranked is an answer here and a plan that is
        // not one there: exit 10, an outcome that says so, and sentences that say why.
        if ranked.is_empty() {
            saw_nothing_met = true;
            assert_eq!(*exit, 10, "{intent}");
            assert_eq!(review["outcome"], "plan_incomplete", "{intent}");
            assert_ne!(
                review["explanation"].as_array().unwrap().len(),
                0,
                "{intent}"
            );
            assert_ne!(
                filtered.len(),
                0,
                "{intent}: nothing ranked and nothing kept out"
            );
            for record in filtered {
                assert_ne!(record["reasons"].as_array().unwrap().len(), 0, "{intent}");
            }
        } else {
            saw_a_plan = true;
            assert_eq!(*exit, 0, "{intent}");
            assert_eq!(review["outcome"], "planned", "{intent}");
            assert!(
                chosen.is_some(),
                "{intent}: candidates ranked and none was chosen"
            );
        }
    }
    assert!(saw_a_plan, "no intent came to a plan on this machine");
    assert!(
        saw_nothing_met,
        "every intent came to a plan: the empty answer was not seen"
    );

    // Picking another model: what the command plans for it is what the API shows for it.
    let balanced = get(
        port,
        "/fire/v1/catalog/models?slot=text&intent=balanced",
        &token,
    )
    .json();
    let first: Value = serde_json::from_str(&printed[2].0).unwrap();
    let chosen_model = first["slots"][0]["chosen"]["candidate"]["model"]
        .as_str()
        .unwrap();
    let another = balanced["ranked"]
        .as_array()
        .unwrap()
        .iter()
        .map(|record| record["candidate"]["model"].as_str().unwrap())
        .find(|model| *model != chosen_model)
        .expect("a second model ranks on this machine")
        .to_owned();
    let shown = get(
        port,
        &format!("/fire/v1/catalog/models?slot=text&intent=balanced&model={another}"),
        &token,
    );
    assert_eq!(shown.status, 200, "{}", shown.body);
    let best = &shown.json()["ranked"][0];
    assert_eq!(best["candidate"]["model"], another.as_str());
    let (line, exit) = planned.plan("balanced", Some(&another));
    assert_eq!(exit, 0, "{line}");
    let picked: Value = serde_json::from_str(&line).unwrap();
    let pick = &picked["slots"][0]["chosen"];
    assert_eq!(
        pick["id"],
        candidate_id(best),
        "the pick is not the model's best-ranked file"
    );
    assert_eq!(without_id(pick), *best);
    // That run's review, made after the server started, is served like the others.
    let served = get(
        port,
        &format!(
            "/fire/v1/runs/{}/review",
            picked["run_id"].as_str().unwrap()
        ),
        &token,
    );
    assert_eq!(served.body, line);
}

#[test]
fn a_plan_made_in_another_process_is_told_on_the_stream_as_its_journal_reads() {
    let planned = Planned::on("desktop-64gb");
    let token = planned.token();
    let serving = Serving::start(&planned.root, &[]);

    // The stream, open before the plan is made.
    let mut stream = TcpStream::connect(("127.0.0.1", serving.port)).unwrap();
    write!(
        stream,
        "GET /fire/v1/events HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {token}\r\n\r\n",
        serving.port
    )
    .unwrap();
    // A minute for each wait, as a whole: the stream's heartbeat comes sooner than any read
    // timeout, so a read timeout alone would let a wait for an event never told last the
    // stream's fifteen-minute lifetime.
    let mut read_until = |marker: &str| {
        let wait = Duration::from_mins(1);
        let deadline = std::time::Instant::now() + wait;
        let mut raw = Vec::new();
        let mut byte = [0_u8; 1];
        while !raw.ends_with(marker.as_bytes()) {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            assert!(
                !left.is_zero(),
                "{marker:?} did not come within {wait:?}; the stream said: {:?}",
                String::from_utf8_lossy(&raw)
            );
            stream.set_read_timeout(Some(left)).unwrap();
            match stream.read(&mut byte) {
                Ok(0) => break,
                Ok(_) => raw.push(byte[0]),
                Err(error)
                    if matches!(
                        error.kind(),
                        std::io::ErrorKind::Interrupted
                            | std::io::ErrorKind::WouldBlock
                            | std::io::ErrorKind::TimedOut
                    ) => {}
                Err(_) => break,
            }
        }
        String::from_utf8_lossy(&raw).into_owned()
    };
    let opened = read_until("event: hello\n") + &read_until("\n\n");
    assert!(opened.starts_with("HTTP/1.1 200 OK\r\n"), "{opened}");

    // `fire plan`, in a process of its own, holding the lock while it writes.
    let (line, exit) = planned.plan("balanced", None);
    assert_eq!(exit, 0, "{line}");
    let review: Value = serde_json::from_str(&line).unwrap();
    let run_id = review["run_id"].as_str().unwrap();
    let told = read_until("event: review_ready\n") + &read_until("\n\n");

    // What the stream must have said: the one projection from a journal line to an event,
    // applied to the journal that run wrote.
    let journal =
        std::fs::read_to_string(planned.root.join("runs").join(run_id).join("journal.jsonl"))
            .unwrap();
    let records: Vec<fire_types::JournalRecord> = journal
        .lines()
        .map(|record| serde_json::from_str(record).unwrap())
        .collect();
    let expected = fire_agent::events::of_journal(&records);
    assert_eq!(expected.last().unwrap().what.name(), "review_ready");
    // Not one of the run's events, and either may fall between them: a reading of the sampler,
    // live only and with no `id` (spec F18, D-F18-39); and the status and the services, told
    // whole whenever the once-a-second look finds them changed (AR-F12-F14-3) — as it does when
    // it looks while `fire plan` holds the lock. They take ids from the same count, so the run's
    // events have rising ids, not always consecutive ones.
    let frames: Vec<&str> = told
        .split("\n\n")
        .filter(|frame| !frame.is_empty() && !frame.starts_with(':'))
        .filter(|frame| {
            let name = frame
                .lines()
                .find_map(|line| line.strip_prefix("event: "))
                .unwrap_or_default();
            !matches!(name, "sample" | "status" | "services")
        })
        .collect();
    assert_eq!(frames.len(), expected.len(), "{told}");
    let mut last = 0_u64;
    for (frame, event) in frames.iter().zip(&expected) {
        let (id, rest) = frame
            .strip_prefix("id: ")
            .and_then(|frame| frame.split_once('\n'))
            .unwrap_or_else(|| panic!("a run's event without an id: {frame}\n{told}"));
        let id: u64 = id.parse().unwrap();
        assert!(id > last, "ids do not rise: {told}");
        last = id;
        assert_eq!(
            rest,
            format!(
                "event: {}\ndata: {}",
                event.what.name(),
                serde_json::to_string(event).unwrap()
            )
        );
    }
}

#[test]
fn the_class_is_the_document_the_command_prints_for_a_probe_and_for_a_saved_profile() {
    // Before a sync both refuse alike.
    let empty = Root::new();
    let serving = Serving::start(&empty.path, &[]);
    let command = run(&["kb", "class", "--json"], &empty.path);
    assert_eq!(code(&command), 20);
    let resource = get(serving.port, "/fire/v1/machine/class", &empty.token());
    assert_eq!(resource.status, 409);
    assert_eq!(resource.json(), json(&command));
    drop(serving);

    // A real release, and no saved profile: this machine, probed without measuring, by both.
    let planned = Planned::on("desktop-64gb");
    let saved = std::fs::read(&planned.profile).unwrap();
    std::fs::remove_file(&planned.profile).unwrap();
    let serving = Serving::start(&planned.root, &[]);
    let token = planned.token();
    let command = run(&["kb", "class", "--json"], &planned.root);
    assert_eq!(
        code(&command),
        0,
        "{}",
        String::from_utf8_lossy(&command.stdout)
    );
    let resource = get(serving.port, "/fire/v1/machine/class", &token);
    assert_eq!(resource.status, 200, "{}", resource.body);
    // Two probes a moment apart are two readings of a machine whose free memory moves, and the
    // memory a model may use is worked out from it — and from that the tier, and the class
    // that ends in it: on a machine near a tier's edge two readings fall on either side of it
    // (seen under load: `cpu.xs` beside `cpu.s`). Everything else is the same document; the
    // figure, the tier and the class are compared where the reading is the same reading, below.
    let without_the_moving_figure = |document: &Value| {
        let mut document = document.clone();
        let fields = document.as_object_mut().unwrap();
        let figure = fields.remove("usable_model_memory_bytes");
        assert!(figure.is_some_and(|figure| figure.is_u64()));
        for worked_out_from_it in ["tier", "hardware_class"] {
            let found = fields.remove(worked_out_from_it);
            assert!(
                found.is_some_and(|found| found.is_string()),
                "{worked_out_from_it}"
            );
        }
        document
    };
    assert_eq!(
        without_the_moving_figure(&resource.json()),
        without_the_moving_figure(&json(&command))
    );
    assert_eq!(resource.json()["profile"]["probed"]["depth"], "fast");

    // The saved profile: the class of that machine, and the class the plan for it carries.
    std::fs::write(&planned.profile, saved).unwrap();
    let command = run(
        &[
            "kb",
            "class",
            "--json",
            "--profile",
            planned.profile.to_str().unwrap(),
        ],
        &planned.root,
    );
    assert_eq!(
        code(&command),
        0,
        "{}",
        String::from_utf8_lossy(&command.stdout)
    );
    let resource = get(serving.port, "/fire/v1/machine/class", &token);
    assert_eq!(
        resource.body,
        String::from_utf8(command.stdout.clone()).unwrap()
    );
    let (line, _) = planned.plan("balanced", None);
    let review: Value = serde_json::from_str(&line).unwrap();
    assert_eq!(review["hardware_class"], resource.json()["hardware_class"]);
    assert_eq!(review["kb_release"], resource.json()["release"]);
}

#[test]
fn a_brains_minimum_is_served_as_its_terms_beside_the_commands_sentence() {
    let planned = Planned::on("desktop-64gb");
    let serving = Serving::start(&planned.root, &[]);
    let resource = get(serving.port, "/fire/v1/brain", &planned.token());
    assert_eq!(resource.status, 200, "{}", resource.body);
    // One writer: the resource is the command's document, new field and all.
    let command = run(&["brain", "list", "--json"], &planned.root);
    assert_eq!(
        resource.body,
        String::from_utf8(command.stdout.clone()).unwrap()
    );

    let brains = resource.json()["brains"].as_array().unwrap().clone();
    let with_terms: Vec<&Value> = brains
        .iter()
        .filter(|brain| brain.get("minimum_terms").is_some())
        .collect();
    assert_ne!(
        with_terms.len(),
        0,
        "no brain of the release states a minimum in terms"
    );
    for brain in with_terms {
        // The sentence is still there, and every term is a fact, a comparison and a value.
        assert!(brain["minimum"].is_string());
        for term in brain["minimum_terms"].as_array().unwrap() {
            assert!(term["fact"].is_string(), "{term}");
            let comparison = term["comparison"].as_str().unwrap();
            assert!(
                ["equals", "at_least", "at_most"].contains(&comparison),
                "{term}"
            );
            assert!(!term["value"].is_null(), "{term}");
            // The sentence names the fact: the two say one thing.
            assert!(
                brain["minimum"]
                    .as_str()
                    .unwrap()
                    .contains(term["fact"].as_str().unwrap())
            );
        }
    }
}

/// Sends one request with a JSON body and the admin token.
fn post_json(port: u16, path: &str, token: &str, body: &str) -> Answer {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(30)))
        .unwrap();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\
         Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut text = String::new();
    stream.read_to_string(&mut text).unwrap();
    let (head, body) = text.split_once("\r\n\r\n").expect("an HTTP response");
    Answer {
        status: head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        body: body.to_owned(),
    }
}

/// Spec F18, A-F18-17: `fire share`, `GET /fire/v1/sharing` and the switch the page sets agree
/// on one state root; the server's sampler gives the scrapers' text its figures.
#[test]
fn the_server_and_fire_share_agree_and_the_page_sets_the_switch() {
    let root = Root::new();
    let serving = Serving::start(&root.path, &[]);
    let token = root.token();
    let served = get(serving.port, "/fire/v1/sharing", &token);
    assert_eq!(served.status, 200, "{}", served.body);
    assert_eq!(
        served.json(),
        json(&run(&["share", "status", "--json"], &root.path))
    );

    // The page turns it off: the server takes the lock, records that the switch was shown and
    // who decided.
    let set = post_json(
        serving.port,
        "/fire/v1/sharing",
        &token,
        r#"{"results": false}"#,
    );
    assert_eq!(set.status, 200, "{}", set.body);
    assert_eq!(set.json()["results"], false);
    assert_eq!(set.json()["decided_by"], "setup");
    assert!(set.json().get("shown_at").is_some());
    let printed = json(&run(&["share", "status", "--json"], &root.path));
    assert_eq!(
        printed,
        get(serving.port, "/fire/v1/sharing", &token).json()
    );

    // `fire share on` while the server holds the lock is asked of the server.
    let on = run(&["share", "on", "--json"], &root.path);
    assert_eq!(code(&on), 0, "{}", String::from_utf8_lossy(&on.stdout));
    assert_eq!(json(&on)["results"], true);
    assert_eq!(
        get(serving.port, "/fire/v1/sharing", &token).json()["results"],
        true
    );

    // The sampler's first reading reaches the scrapers' text: memory is read on every system
    // this runs on. Waited for as an event, with an outer bound.
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        let metrics = get(serving.port, "/fire/v1/metrics", &token);
        assert_eq!(metrics.status, 200);
        if metrics.body.contains("fire_memory_total_bytes ") {
            break;
        }
        assert!(
            std::time::Instant::now() < deadline,
            "no sample in a minute: {}",
            metrics.body
        );
        std::thread::sleep(Duration::from_millis(200));
    }
    let _ = serving.stop();
}

/// Spec F17, D-F17-84 (A-F17-40): a server nobody has written through holds no lock (D-F12-60).
/// `fire stop` finds it on the port the root's settings name, asks it to end in order, and
/// returns once it serves no more: the server ended by itself, with 0.
#[test]
fn stop_ends_a_server_that_holds_no_lock_on_the_port_the_settings_name() {
    let root = Root::new();
    // The settings name a port that is free now, as a person's settings name another than the
    // default; `fire serve` without `--port` listens there.
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let settings = root.path.join("config.json");
    let mut config: Value =
        serde_json::from_str(&std::fs::read_to_string(&settings).unwrap()).unwrap();
    config["listen"] = Value::String(format!("127.0.0.1:{port}"));
    std::fs::write(&settings, serde_json::to_string_pretty(&config).unwrap()).unwrap();

    let mut child = fire()
        .args(["serve", "--json"])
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
    let line: Value = serde_json::from_str(&first).unwrap_or_else(|error| {
        let _ = child.kill();
        panic!("`fire serve --json` did not print its line ({error}): {first:?}")
    });
    let mut serving = Serving { child, port, line };
    assert_eq!(serving.line["port"], port);
    let state = json(&run(&["state", "--json"], &root.path));
    assert_eq!(state["lock"]["state"], "free", "the server holds no lock");

    let stopped = run(&["stop", "--json"], &root.path);
    assert_eq!(
        code(&stopped),
        0,
        "{}{}",
        String::from_utf8_lossy(&stopped.stdout),
        String::from_utf8_lossy(&stopped.stderr)
    );
    assert_eq!(json(&stopped)["stopped"], true);
    assert!(
        TcpStream::connect(("127.0.0.1", port)).is_err(),
        "the server still listens after `fire stop` returned"
    );
    // In order: the process ends by itself, with 0, and is not ended by the test.
    let end = std::time::Instant::now() + Duration::from_secs(10);
    let status = loop {
        if let Some(status) = serving.child.try_wait().unwrap() {
            break status;
        }
        assert!(
            std::time::Instant::now() < end,
            "the server was asked to end and still runs"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(0));

    // With no server left, the command says so: 40.
    let none = run(&["stop", "--json"], &root.path);
    assert_eq!(code(&none), 40);
}
