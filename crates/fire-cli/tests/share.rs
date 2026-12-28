// SPDX-License-Identifier: Apache-2.0
//! `fire share` over a state root with a synced release and a stats ingest on loopback (spec
//! F18, A-F18-8, A-F18-12, A-F18-16, A-F18-17). The ingest is started by the test on
//! `127.0.0.1` and stopped by it; the address is set the way a development build reads it,
//! from `config.json`. Nothing here reaches a deployed service.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use fire_kb::test_support::{BundleBuilder, TestKey, canonical, sample_files};
use fire_telemetry::share::facts::FixedFacts;
use fire_telemetry::share::{Declared, ReleaseFacts};
use fire_types::kb::IndexName;
use fire_types::kb::bench::ResultRow;
use fire_types::telemetry::ShareKb;
use fire_types::{Channel, ServiceId, Timestamp};
use serde_json::{Value, json};
use stats_ingest::limit::RateLimit;
use stats_ingest::store::IngestStore;
use stats_ingest::{Ingest, Releases, publish};

const SHA: &str = "1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef";
const RELEASE: u64 = 7;

fn fire() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fire"));
    command
        .env_remove("FIRE_STATE_DIR")
        .env_remove("FIRE_SCOPE")
        .stdin(Stdio::null());
    command
}

fn run(root: &Path, args: &[&str]) -> Output {
    fire()
        .args(args)
        .arg("--json")
        .arg("--state-dir")
        .arg(root)
        .output()
        .unwrap()
}

fn document(output: &Output) -> Value {
    let text = String::from_utf8_lossy(&output.stdout);
    serde_json::from_str(text.trim_end())
        .unwrap_or_else(|error| panic!("not one JSON document ({error}): {text:?}"))
}

/// A state root with the sample release synced, its engine pinned at `b100`.
fn synced(work: &Path) -> PathBuf {
    let mut files = sample_files();
    let mut edit = |name: IndexName, change: &dyn Fn(&mut Value)| {
        let path = name.bundle_path();
        let mut index: Value = serde_json::from_slice(&files[&path]).unwrap();
        change(&mut index);
        files.insert(path, canonical(&index).into_bytes());
    };
    edit(IndexName::Articles, &|index| {
        for item in index["items"].as_array_mut().unwrap() {
            if item["id"] == json!("engine.example") {
                item["meta"]["pin"] = json!({ "build": "b100" });
            }
        }
    });
    let mut builder = BundleBuilder::in_date().release(RELEASE);
    builder.files = files;
    let bundle = work.join("bundle");
    builder.build().write_to(&bundle).unwrap();
    let keys = work.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::write(
        keys.join("dev-local.pub"),
        TestKey::from_seed(11).public_file(),
    )
    .unwrap();
    let root = work.join("state");
    let init = fire()
        .args(["state", "init", "--state-dir"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(init.status.code(), Some(0));
    let sync = fire()
        .args(["kb", "sync", "--channel", "edge", "--kb-source"])
        .arg(&bundle)
        .arg("--kb-keys")
        .arg(&keys)
        .arg("--state-dir")
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(
        sync.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&sync.stderr)
    );
    root
}

/// One record of a benchmark, as `fire setup` writes it, at `at`.
fn record(at: Timestamp, id: &str) -> Value {
    json!({
        "schema_version": 1, "record_id": id, "at": at,
        "service_id": ServiceId::generate().to_string(), "profile": "bench.text-default",
        "require": { "held": "held" },
        "load": { "at": at, "window_ms": 900, "logical_processors": 8 },
        "tests": [{ "test": "tg", "asked_tokens": 64, "sent_is_estimate": false }],
        "row": {
            "schema": "ever-fire/result@1", "row_id": "row_01JD0000000000000000000000",
            "submitted": "2026-11-16", "source": "ours", "licence": "",
            "hardware": {
                "fingerprint": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                "class": "cpu-avx2.s",
                "os": { "family": "linux", "version": "6.8" },
                "cpu": { "model": "Example CPU 8-Core", "cores_performance": 8, "cores_efficiency": 0 },
                "memory": { "total_gib": 15.6, "type": "ddr4" },
                "gpus": []
            },
            "engine": { "id": "engine.example", "build": "b100", "backend": "cpu" },
            "model": { "id": "model.example", "artifact": "example.linux-x64", "sha256": SHA },
            "measurements": [{ "test": "tg", "tokens": 64, "depth": 0, "tps": 9.5 }],
            "conditions": { "on_ac": true, "thermal_throttle": null },
            "profile": "bench.text-default"
        },
        // The release the record was made under, at built-in trust: what a real one states.
        "kb": { "channel": "edge", "release": RELEASE, "trust": "built_in" }
    })
}

/// A moment just after the switch was shown, as `fire share on` printed it.
fn after(status: &Value) -> Timestamp {
    let shown: Timestamp = status["shown_at"].as_str().unwrap().parse().unwrap();
    Timestamp::from_unix_millis(i64::try_from(shown.unix_millis()).unwrap() + 1).unwrap()
}

fn append_record(root: &Path, record: &Value) {
    let folder = root.join("bench");
    std::fs::create_dir_all(&folder).unwrap();
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(folder.join("results.jsonl"))
        .unwrap();
    writeln!(file, "{record}").unwrap();
}

/// Names a local ingest in `config.json`, as a development build reads it (D-F18-15).
fn name_ingest(root: &Path, port: u16) {
    let path = root.join("config.json");
    let mut config: Value = std::fs::read(&path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_else(|| json!({}));
    config["sharing"]["endpoint"] = json!(format!("http://127.0.0.1:{port}"));
    std::fs::write(&path, serde_json::to_vec_pretty(&config).unwrap()).unwrap();
}

/// The ingest, holding the same release, on a loopback port.
struct Running {
    port: u16,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Running {
    fn start(data: &Path) -> Self {
        let facts = FixedFacts {
            kb: Some(ShareKb {
                channel: Channel::Edge,
                release: RELEASE,
            }),
            artifacts: vec![("example.linux-x64".to_owned(), SHA.to_owned())],
            hubs: Vec::new(),
            engines: vec![("engine.example".to_owned(), "b100".to_owned())],
            params: vec![(
                "engine.example".to_owned(),
                "threads".to_owned(),
                Declared::Number,
            )],
            priors: Vec::new(),
        };
        let held: Vec<Arc<dyn ReleaseFacts + Send + Sync>> = vec![Arc::new(facts)];
        let ingest = Arc::new(Ingest {
            store: IngestStore::open(data).unwrap(),
            releases: Releases::new(held),
            limit: RateLimit::new(),
            licence: "CC-BY-4.0".to_owned(),
            clock: Box::new(Timestamp::now),
            log: Mutex::new(Box::new(std::io::sink())),
        });
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let flag = Arc::clone(&stop);
        let thread = std::thread::spawn(move || {
            stats_ingest::serve(&listener, &ingest, &flag).unwrap();
        });
        Self {
            port,
            stop,
            thread: Some(thread),
        }
    }
}

impl Drop for Running {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(thread) = self.thread.take() {
            thread.thread().unpark();
            let _ = thread.join();
        }
    }
}

#[test]
fn a16_fire_share_send_delivers_a_row_the_daily_job_writes_into_a_checkout() {
    let work = tempfile::tempdir().unwrap();
    let root = synced(work.path());
    let data = work.path().join("ingest");
    let running = Running::start(&data);
    name_ingest(&root, running.port);

    // A record made before the switch was shown is never sent (A-F18-8).
    append_record(&root, &record(Timestamp::now(), "rec_before"));
    let status = run(&root, &["share", "status"]);
    assert_eq!(status.status.code(), Some(0));
    let status = document(&status);
    assert_eq!(status["results"], json!(true), "on by default");
    assert!(status.get("shown_at").is_none());
    assert_eq!(status["queued"], json!(0));
    let refused = run(&root, &["share", "send"]);
    assert_eq!(refused.status.code(), Some(16));
    assert_eq!(
        document(&refused)["error"]["reason"],
        json!("SHARING_NOT_SHOWN")
    );

    // `fire share on`, then a benchmark: that one is queued.
    let on = run(&root, &["share", "on"]);
    assert_eq!(on.status.code(), Some(0));
    append_record(&root, &record(after(&document(&on)), "rec_after"));

    // The status, the preview and the sender agree on one root (A-F18-17).
    let status = document(&run(&root, &["share", "status"]));
    assert_eq!(status["queued"], json!(1));
    let preview = document(&run(&root, &["share", "preview"]));
    let envelopes = preview["envelopes"].as_array().unwrap();
    assert_eq!(envelopes.len(), 1);
    assert_eq!(envelopes[0]["records"], json!(["rec_after"]));
    let shown_body = envelopes[0]["body"].as_str().unwrap().to_owned();
    assert!(
        preview["not_shared"]
            .as_array()
            .unwrap()
            .iter()
            .any(|not| not["record_id"] == json!("rec_before")
                && not["code"] == json!("BEFORE_CONSENT"))
    );

    // `fire share send` posts the preview's bytes and keeps them as the receipt (A-F18-12).
    let sent = run(&root, &["share", "send"]);
    assert_eq!(
        sent.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&sent.stdout)
    );
    let receipts = document(&run(&root, &["share", "receipts"]));
    assert_eq!(receipts[0]["body"].as_str().unwrap(), shown_body);
    assert_eq!(receipts[0]["status"], json!(200));
    let row_id = receipts[0]["answer"]["accepted"][0]["row_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(
        document(&run(&root, &["share", "status"]))["queued"],
        json!(0)
    );
    drop(running);

    // The daily job writes the row into a fixture checkout of the knowledge base.
    let checkout = work.path().join("fire-kb");
    std::fs::create_dir_all(&checkout).unwrap();
    let store = IngestStore::open(&data).unwrap();
    let day: String = Timestamp::now().to_string().chars().take(10).collect();
    let report = publish::publish(&store, &checkout, &day, None).unwrap();
    assert_eq!(report.families.get("cpu"), Some(&1));
    let written: Vec<ResultRow> =
        stats_ingest::store::read_lines(&checkout.join(&report.files[0])).unwrap();
    assert_eq!(written[0].row_id, row_id);

    // With the switch off, a send is refused and nothing more is queued.
    assert_eq!(run(&root, &["share", "off"]).status.code(), Some(0));
    let off = run(&root, &["share", "send"]);
    assert_eq!(off.status.code(), Some(16));
    assert_eq!(document(&off)["error"]["reason"], json!("SHARING_OFF"));
}

/// The `at` of the newest line of the attachment log, plus one millisecond.
fn after_the_last_act(root: &Path) -> Timestamp {
    let log = document(&run(root, &["attachment", "log"]));
    let last = log["lines"].as_array().unwrap().last().unwrap().clone();
    let at: Timestamp = last["at"].as_str().unwrap().parse().unwrap();
    Timestamp::from_unix_millis(i64::try_from(at.unix_millis()).unwrap() + 1).unwrap()
}

/// Spec F19, D-F19-25, D-F19-48 (FC-11, the label half of A-F19-5): while attached, the switch in
/// force is the controller's decision from its `attached_at`; while it holds sharing off nothing
/// is queued, and turning it on shares only what is measured from then on. The row sent carries
/// no label, no attachment id and no controller name. At detach the person's own switch — never
/// shown here — applies again, and nothing more is sent.
#[test]
fn an_attached_machine_shares_what_its_controller_decided_and_no_label() {
    const MARKER: &str = "label-marker-5c1e";
    let work = tempfile::tempdir().unwrap();
    let root = synced(work.path());
    let data = work.path().join("ingest");
    let running = Running::start(&data);
    name_ingest(&root, running.port);

    let request = work.path().join("request.json");
    std::fs::write(
        &request,
        json!({
            "controller": { "name": "Controller of the test" },
            "labels": { "marker": MARKER },
            "policy": { "share_results": false },
        })
        .to_string(),
    )
    .unwrap();
    let token_file = work.path().join("controller.token");
    let attach = run(
        &root,
        &[
            "attach",
            "--request",
            request.to_str().unwrap(),
            "--controller-token-out",
            token_file.to_str().unwrap(),
            "--headless",
            "--yes",
        ],
    );
    assert_eq!(attach.status.code(), Some(0), "{attach:?}");
    append_record(&root, &record(after_the_last_act(&root), "rec_held_off"));

    let status = document(&run(&root, &["share", "status"]));
    assert_eq!(status["results"], json!(false));
    assert_eq!(status["managed"], json!(true));
    assert_eq!(status["decided_by"], json!("controller"));
    assert_eq!(status["queued"], json!(0));
    let on = run(&root, &["share", "on"]);
    assert_eq!(on.status.code(), Some(47));
    assert_eq!(document(&on)["error"]["reason"], json!("SETTING_MANAGED"));
    let off = run(&root, &["share", "send"]);
    assert_eq!(off.status.code(), Some(16));
    assert_eq!(document(&off)["error"]["reason"], json!("SHARING_OFF"));

    // The controller turns it on: only what is measured from then on is shared.
    let change = run(
        &root,
        &[
            "attach",
            "--change",
            "--share-results",
            "on",
            "--controller-token-file",
            token_file.to_str().unwrap(),
        ],
    );
    assert_eq!(change.status.code(), Some(0), "{change:?}");
    append_record(&root, &record(after_the_last_act(&root), "rec_shared"));
    let preview = document(&run(&root, &["share", "preview"]));
    let envelopes = preview["envelopes"].as_array().unwrap();
    assert_eq!(envelopes.len(), 1, "{preview}");
    assert_eq!(envelopes[0]["records"], json!(["rec_shared"]));
    assert!(
        preview["not_shared"]
            .as_array()
            .unwrap()
            .iter()
            .any(|not| not["record_id"] == json!("rec_held_off")
                && not["code"] == json!("BEFORE_CONSENT")),
        "{preview}"
    );
    let attachment = document(&run(&root, &["attachment"]));
    let id = attachment["attachment_id"].as_str().unwrap().to_owned();
    let body = envelopes[0]["body"].as_str().unwrap();
    for never in [MARKER, id.as_str(), "Controller of the test"] {
        assert!(
            !body.contains(never),
            "{never} is in the shared row: {body}"
        );
    }
    let sent = run(&root, &["share", "send"]);
    assert_eq!(sent.status.code(), Some(0), "{sent:?}");
    let receipts = document(&run(&root, &["share", "receipts"]));
    assert_eq!(receipts[0]["status"], json!(200));
    assert!(!receipts.to_string().contains(MARKER));

    // Detached: the person's own switch, never shown on this machine, sends nothing.
    let detach = run(&root, &["detach"]);
    assert_eq!(detach.status.code(), Some(0), "{detach:?}");
    append_record(&root, &record(Timestamp::now(), "rec_after_detach"));
    let back = document(&run(&root, &["share", "status"]));
    assert!(back.get("managed").is_none(), "{back}");
    assert!(back.get("shown_at").is_none(), "{back}");
    let refused = run(&root, &["share", "send"]);
    assert_eq!(refused.status.code(), Some(16));
    assert_eq!(
        document(&refused)["error"]["reason"],
        json!("SHARING_NOT_SHOWN")
    );
}

#[test]
fn a_build_that_knows_no_ingest_says_sharing_is_not_open_and_keeps_the_rows() {
    let work = tempfile::tempdir().unwrap();
    let root = synced(work.path());
    let on = run(&root, &["share", "on"]);
    assert_eq!(on.status.code(), Some(0));
    append_record(&root, &record(after(&document(&on)), "rec_kept"));
    let sent = run(&root, &["share", "send"]);
    assert_eq!(sent.status.code(), Some(27));
    let error = &document(&sent)["error"];
    assert_eq!(error["code"], json!("sharing_unavailable"));
    assert_eq!(error["reason"], json!("INGEST_NOT_OPEN"));
    let status = document(&run(&root, &["share", "status"]));
    assert_eq!(status["queued"], json!(1), "the row stays queued");
    assert!(status.get("endpoint").is_none());
    assert_eq!(status["last_failure"], json!("INGEST_NOT_OPEN"));
}
