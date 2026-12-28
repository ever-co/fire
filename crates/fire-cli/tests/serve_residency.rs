// SPDX-License-Identifier: Apache-2.0
//! Residency through the built binary (spec F12 A-F12-55, A-F12-56; spec F15 A-F15-25,
//! A-F15-26): `fire serve` over two instances of the stand-in engine, one kept loaded and one
//! loaded on demand, with claims and a budget the test states.
//!
//! What the server's own threads do — the supervisor's thread answering loads and unloads with
//! tickets, the ticker unloading an idle model — is seen through the residency view, read until
//! it says what is waited for (an event with a deadline), never after a length of time.

#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "support/standin.rs"]
mod standin;

use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::time::{Duration, Instant};

use fire_kb::test_support::{BundleBuilder, TestKey};
use fire_router::keys;
use fire_standin_engine::SERVED_PREFIX;
use fire_state::{StateDir, StateLock};
use fire_types::Timestamp;
use fire_types::endpoint::{ActiveConfig, ActiveResidency, DeviceBudget};
use fire_types::ids::KbRef;
use fire_types::kb::IndexName;
use serde_json::{Value, json};

const RELEASE: u64 = 7;
const TEXT: &str = "model.text";
const SPEECH: &str = "model.speech";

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

/// A state root the binary initialised, a release synced that knows the stand-in engine, two
/// instances of it — one kept loaded, one loaded on demand — each claiming 400 bytes of main
/// memory, under a budget of 1,000 bytes, and models idle for a second unloaded.
struct Root {
    _temp: tempfile::TempDir,
    path: PathBuf,
}

impl Root {
    fn new() -> (Self, String) {
        Self::with(1, &[SPEECH])
    }

    /// The model kept loaded, and beside it each of `on_demand` loaded on demand, each an
    /// instance of its own claiming 400 bytes; a model idle for `idle_unload_s` is unloaded.
    fn with(idle_unload_s: u64, on_demand: &[&str]) -> (Self, String) {
        let temp = tempfile::tempdir().unwrap();
        let path = temp.path().join("state");
        assert_eq!(code(&run(&["state", "init"], &path)), 0);
        let bundle = temp.path().join("bundle");
        let trusted = temp.path().join("keys");
        BundleBuilder::in_date()
            .release(RELEASE)
            .with_file(
                standin::PROOF_BODY,
                br#"{"prompt":"say something"}"#.to_vec(),
            )
            .with_index(
                IndexName::Adapters,
                &json!({
                    "schema": fire_types::kb::KB_SCHEMA,
                    "index": "adapters",
                    "items": [{
                        "engine": standin::ENGINE,
                        "adapter": { "kind": "passthrough", "routes": ["chat", "completions"],
                                     "path_prefix": SERVED_PREFIX }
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
                "--channel",
                "edge",
                "--kb-source",
                bundle.to_str().unwrap(),
                "--kb-keys",
                trusted.to_str().unwrap(),
            ],
            &path,
        );
        assert_eq!(code(&synced), 0);

        let lock = StateLock::acquire(&path, "test", "0.0.0").unwrap();
        let claim = json!([{ "device": "ram", "pool": "ram", "bytes": 400 }]);
        let text = standin::configure_claiming(
            &path,
            &lock,
            RELEASE,
            &[],
            (true, false),
            None,
            Some(claim.clone()),
        );
        let mut slots = vec![text.slots[0].clone()];
        slots[0].model = KbRef::from(TEXT);
        let mut last = text;
        for model in on_demand {
            let configured = standin::configure_claiming(
                &path,
                &lock,
                RELEASE,
                &[],
                (false, false),
                None,
                Some(claim.clone()),
            );
            let mut slot = configured.slots[0].clone();
            slot.model = KbRef::from(*model);
            // A second text model: the request that loads it is a chat request, and a route
            // serves the models of its own slot alone (spec F11, D-F11-39).
            "text".clone_into(&mut slot.slot);
            slots.push(slot);
            last = configured;
        }
        let active = ActiveConfig {
            slots,
            residency: Some(ActiveResidency {
                idle_unload_s: Some(idle_unload_s),
            }),
            devices: vec![DeviceBudget {
                device: "ram".to_owned(),
                budget_bytes: 1000,
            }],
            ..last
        };
        std::fs::write(
            path.join("active.json"),
            serde_json::to_vec(&active).unwrap(),
        )
        .unwrap();
        let key = keys::create(&StateDir::new(&path), &lock, "a client of this test")
            .unwrap()
            .key;
        drop(lock);
        (Self { _temp: temp, path }, key)
    }

    fn token(&self) -> String {
        std::fs::read_to_string(self.path.join("admin.token"))
            .unwrap()
            .trim()
            .to_owned()
    }
}

/// A running `fire serve`, ended when dropped.
struct Serving {
    child: Child,
    port: u16,
    line: Value,
}

impl Serving {
    fn start(root: &Path) -> Self {
        Self::start_as(root, true)
    }

    /// `json`: the first line is the document; otherwise it is the text, held as a string.
    fn start_as(root: &Path, json: bool) -> Self {
        let mut command = fire();
        command.args(["serve", "--port", "0"]);
        if json {
            command.arg("--json");
        }
        let mut child = command
            .arg("--state-dir")
            .arg(root)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        let mut first = String::new();
        BufReader::new(child.stdout.as_mut().unwrap())
            .read_line(&mut first)
            .unwrap();
        if !json {
            let port = first
                .split("http://127.0.0.1:")
                .nth(1)
                .and_then(|rest| rest.split('/').next())
                .and_then(|port| port.parse().ok());
            let Some(port) = port else {
                let _ = child.kill();
                panic!("`fire serve` did not print its line: {first:?}")
            };
            let line = Value::String(first.trim_end().to_owned());
            return Self { child, port, line };
        }
        let line: Value = serde_json::from_str(&first).unwrap_or_else(|error| {
            let _ = child.kill();
            panic!("`fire serve --json` did not print its line ({error}): {first:?}")
        });
        let port = u16::try_from(line["port"].as_u64().unwrap()).unwrap();
        Self { child, port, line }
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
    body: String,
}

impl Answer {
    fn json(&self) -> Value {
        serde_json::from_str(&self.body).unwrap_or(Value::Null)
    }
}

fn ask(port: u16, method: &str, path: &str, bearer: &str, body: &str) -> Answer {
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {bearer}\r\n"
    );
    if method == "POST" {
        let _ = write!(request, "Content-Length: {}\r\n", body.len());
        if !body.is_empty() {
            request.push_str("Content-Type: application/json\r\n");
        }
    }
    request.push_str("\r\n");
    request.push_str(body);
    stream.write_all(request.as_bytes()).unwrap();
    let mut text = String::new();
    let _ = stream.read_to_string(&mut text);
    let (head, body) = text.split_once("\r\n\r\n").expect("an HTTP response");
    Answer {
        status: head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        body: body.to_owned(),
    }
}

fn chat(port: u16, key: &str, model: &str) -> Answer {
    ask(
        port,
        "POST",
        "/v1/chat/completions",
        key,
        &format!(r#"{{"model":"{model}","messages":[{{"role":"user","content":"hello"}}]}}"#),
    )
}

/// The view's instance of `model`.
fn instance(view: &Value, model: &str) -> Value {
    view["instances"]
        .as_array()
        .unwrap()
        .iter()
        .find(|instance| instance["model"] == model)
        .cloned()
        .unwrap()
}

/// Reads the residency view until `wanted` says the instance of `model` is as waited for.
fn until(
    port: u16,
    token: &str,
    model: &str,
    what: &str,
    wanted: impl Fn(&Value) -> bool,
) -> Value {
    until_view(port, token, what, |view| wanted(&instance(view, model)))
}

/// Reads the residency view until `wanted` says the whole view is as waited for.
fn until_view(port: u16, token: &str, what: &str, wanted: impl Fn(&Value) -> bool) -> Value {
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let view = ask(port, "GET", "/fire/v1/residency", token, "").json();
        if wanted(&view) {
            return view;
        }
        assert!(Instant::now() < deadline, "never {what}: {view}");
        std::thread::sleep(Duration::from_millis(50));
    }
}

/// A-F12-55, A-F12-56, A-F15-25, A-F15-26: a model loaded on demand is loaded by its first
/// request, unloaded when idle, and loaded and unloaded by hand through the routes and the
/// command line; a model kept loaded and unloaded by hand stays down until it is loaded by hand.
#[test]
#[allow(clippy::too_many_lines)]
fn a_model_on_demand_is_loaded_by_a_request_let_go_when_idle_and_moved_by_hand() {
    let (root, key) = Root::new();
    let token = root.token();
    let serving = Serving::start(&root.path);
    let port = serving.port;
    let engines = serving.line["engines"].as_array().unwrap();
    assert_eq!(engines[0]["serving"], true, "{engines:?}");
    assert_eq!(engines[1]["reason"], "ON_DEMAND", "{engines:?}");

    // The list says what will happen, and loads nothing.
    let models = ask(port, "GET", "/v1/models", &key, "").json();
    let card = |id: &str| {
        models["data"]
            .as_array()
            .unwrap()
            .iter()
            .find(|card| card["id"] == id)
            .cloned()
            .unwrap()
    };
    assert_eq!(card(SPEECH)["fire"]["state"], "cold");
    assert_eq!(card(SPEECH)["fire"]["residency"], "on_demand");
    assert_eq!(card(TEXT)["fire"]["residency"], "resident");
    // A cold model is no fault: the status is `ready`.
    let status = ask(port, "GET", "/fire/v1/status", &token, "").json();
    assert_eq!(status["state"], "ready");

    // The first request loads it and is answered after the load.
    let answered = chat(port, &key, SPEECH);
    assert_eq!(answered.status, 200, "{}", answered.body);
    let view = ask(port, "GET", "/fire/v1/residency", &token, "").json();
    assert_eq!(view["devices"][0]["budget_bytes"], 1000);
    assert_eq!(view["devices"][0]["held_bytes"], 800);
    assert_eq!(instance(&view, SPEECH)["state"], "ready");

    // `fire status` says each slot's residency and state, and the device.
    let status = run(&["status"], &root.path);
    let text = String::from_utf8_lossy(&status.stdout);
    assert!(text.contains("text model.speech: on demand,"), "{text}");
    assert!(text.contains("text model.text: resident, ready"), "{text}");
    assert!(text.contains("ram: 0.00 GiB of 0.00 GiB held"), "{text}");

    // Idle for longer than a second: the ticker unloads it, and its claim is released.
    // The view is read until both say so: what is held and the instance are two readings.
    let deadline = Instant::now() + Duration::from_secs(60);
    loop {
        let view = ask(port, "GET", "/fire/v1/residency", &token, "").json();
        let seen = instance(&view, SPEECH);
        if seen["unloaded"]["cause"] == "idle"
            && seen["state"] != "stopping"
            && view["devices"][0]["held_bytes"] == 400
        {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "never unloaded for being idle: {view}"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(
        ask(port, "GET", "/v1/models", &key, "").json()["data"][1]["fire"]["state"],
        "cold"
    );

    // By hand, through the route: `202` with the view, then ready.
    let loaded = ask(
        port,
        "POST",
        &format!("/fire/v1/models/{SPEECH}/load"),
        &token,
        "",
    );
    assert_eq!(loaded.status, 202, "{}", loaded.body);
    until(port, &token, SPEECH, "loaded by hand", |seen| {
        seen["state"] == "ready"
    });
    // And through the command line: unloaded, and loaded again, each waited for.
    let unloaded = run(&["models", "unload", SPEECH, "--wait"], &root.path);
    assert_eq!(
        code(&unloaded),
        0,
        "{}",
        String::from_utf8_lossy(&unloaded.stderr)
    );
    // Unloaded — by hand, or for being idle if the ticker came first: either way not ready.
    let view = ask(port, "GET", "/fire/v1/residency", &token, "").json();
    assert_ne!(instance(&view, SPEECH)["state"], "ready");
    let loaded = run(&["models", "load", SPEECH, "--wait"], &root.path);
    assert_eq!(
        code(&loaded),
        0,
        "{}",
        String::from_utf8_lossy(&loaded.stderr)
    );
    // A model not set up: `404` / `MODEL_NOT_CONFIGURED`, and 44 on the command line.
    let unknown = ask(port, "POST", "/fire/v1/models/model.none/load", &token, "");
    assert_eq!(unknown.status, 404);
    assert_eq!(unknown.json()["error"]["reason"], "MODEL_NOT_CONFIGURED");
    assert_eq!(
        code(&run(&["models", "load", "model.none"], &root.path)),
        44
    );

    // The model kept loaded, unloaded by hand, stays down until it is loaded by hand.
    let unloaded = run(&["models", "unload", TEXT, "--wait"], &root.path);
    assert_eq!(code(&unloaded), 0);
    let view = ask(port, "GET", "/fire/v1/residency", &token, "").json();
    assert_eq!(instance(&view, TEXT)["unloaded"]["cause"], "by_hand");
    let refused = chat(port, &key, TEXT);
    assert_eq!(refused.status, 503);
    assert_eq!(refused.json()["error"]["reason"], "NOT_RUNNING");
    let loaded = run(&["models", "load", TEXT, "--wait"], &root.path);
    assert_eq!(code(&loaded), 0);
    assert_eq!(chat(port, &key, TEXT).status, 200);
    drop(serving);

    // With no server, there is no ledger to load into: 4.
    assert_eq!(code(&run(&["models", "load", SPEECH], &root.path)), 4);
}

/// A-F12-62 (D-F12-120; findings E and F of M6's path test): the first line says that the
/// models loaded on demand are loaded when asked; and the view says which model was unloaded,
/// when and why — to make room, naming the model whose load needed it, and for being idle —
/// and keeps saying it.
#[test]
fn the_view_says_which_model_was_unloaded_when_and_why() {
    const OTHER: &str = "model.other";
    // Five idle seconds: the two requests below come well within them.
    let (root, key) = Root::with(5, &[SPEECH, OTHER]);
    let token = root.token();
    let serving = Serving::start_as(&root.path, false);
    let port = serving.port;
    let line = serving.line.as_str().unwrap();
    assert!(
        line.ends_with(&format!(
            "the model endpoint at http://127.0.0.1:{port}/v1 serves {TEXT}; loads {SPEECH} and \
             {OTHER} when a request first asks for each"
        )),
        "{line}"
    );

    // The first loads beside the model kept loaded: 800 of 1,000 bytes.
    let answered = chat(port, &key, SPEECH);
    assert_eq!(answered.status, 200, "{}", answered.body);
    // The second does not fit beside both: the idle one is unloaded to make room, and the
    // request is answered once its own load has ended.
    let before = Timestamp::now();
    let answered = chat(port, &key, OTHER);
    assert_eq!(answered.status, 200, "{}", answered.body);
    let view = until(port, &token, SPEECH, "unloaded for room", |seen| {
        seen["unloaded"]["cause"] == "room" && seen["state"] == "stopped"
    });
    let unloaded = &instance(&view, SPEECH)["unloaded"];
    assert_eq!(unloaded["for_model"], OTHER, "{view}");
    let at: Timestamp = unloaded["at"].as_str().unwrap().parse().unwrap();
    assert!(at.unix_millis() >= before.unix_millis(), "{view}");
    assert_eq!(instance(&view, OTHER)["state"], "ready", "{view}");
    assert!(instance(&view, OTHER).get("unloaded").is_none(), "{view}");
    assert!(instance(&view, TEXT).get("unloaded").is_none(), "{view}");
    assert_eq!(view["devices"][0]["held_bytes"], 800, "{view}");

    // Idle for longer than its five seconds, the second is unloaded too, for being idle and
    // for no other model; what the first was unloaded for is still said.
    let view = until_view(port, &token, "unloaded for being idle", |view| {
        let seen = instance(view, OTHER);
        seen["unloaded"]["cause"] == "idle"
            && seen["state"] == "stopped"
            && view["devices"][0]["held_bytes"] == 400
    });
    let unloaded = &instance(&view, OTHER)["unloaded"];
    assert!(unloaded.get("for_model").is_none(), "{view}");
    let idle_at: Timestamp = unloaded["at"].as_str().unwrap().parse().unwrap();
    assert!(idle_at.unix_millis() >= at.unix_millis(), "{view}");
    assert_eq!(
        instance(&view, SPEECH)["unloaded"]["cause"],
        "room",
        "{view}"
    );
    assert_eq!(instance(&view, SPEECH)["unloaded"]["for_model"], OTHER);
    // `fire status` says why each was last unloaded.
    let status = run(&["status"], &root.path);
    let text = String::from_utf8_lossy(&status.stdout);
    assert!(text.contains("last unloaded room"), "{text}");
    assert!(text.contains("last unloaded idle"), "{text}");
    // And that a model let go is loaded again by its next request, not that it is not served.
    assert!(
        text.contains(&format!(
            "text  {OTHER}  not loaded: the first request for it loads it (ON_DEMAND)"
        )),
        "{text}"
    );
    drop(serving);
}
