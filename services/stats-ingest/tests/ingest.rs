// SPDX-License-Identifier: Apache-2.0
//! The ingest on fixture envelopes and a fixture release, over the wire on loopback (spec F18,
//! A-F18-14, A-F18-15, A-F18-16). Nothing here reaches a deployed service: the ingest is started
//! by the test on `127.0.0.1` and stopped by it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::fmt::Write as _;
use std::io::{Read as _, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use fire_state::{StateDir, StateLock};
use fire_telemetry::share::facts::FixedFacts;
use fire_telemetry::share::send::{self, Answer};
use fire_telemetry::share::{Declared, ReleaseFacts, ShareTransport, receipts, scrub};
use fire_types::bench::BenchRecord;
use fire_types::kb::bench::ResultRow;
use fire_types::telemetry::{SendFailure, ShareKb, ShareRow};
use fire_types::{Channel, ServiceId, Sharing, Timestamp};
use serde_json::{Value, json};
use stats_ingest::limit::RateLimit;
use stats_ingest::publish::{self, OutlierPolicy};
use stats_ingest::store::IngestStore;
use stats_ingest::{Ingest, Releases, validate};

const SHA: &str = "4c1f2b9a8e7d6c5b4a39281706f5e4d3c2b1a09f8e7d6c5b4a39281706f5e4d3";
const CLIENT: &str = "203.0.113.77";
const NOW: &str = "2026-11-16T12:34:56.789Z";

fn kb() -> ShareKb {
    ShareKb {
        channel: Channel::Edge,
        release: 43,
    }
}

fn facts() -> FixedFacts {
    FixedFacts {
        kb: Some(kb()),
        artifacts: vec![("qwen3-8b-q4-k-m".to_owned(), SHA.to_owned())],
        hubs: vec![(hub(), "c".repeat(64))],
        engines: vec![("engine.llama-cpp".to_owned(), "b12287".to_owned())],
        params: vec![(
            "engine.llama-cpp".to_owned(),
            "flash_attn".to_owned(),
            Declared::Values(vec!["on".to_owned(), "off".to_owned()]),
        )],
        priors: vec![(
            "prior.nvidia-cuda.13g5-to-25g5.achieved".to_owned(),
            fire_types::kb::PriorCoefficient::AchievedGbps,
        )],
    }
}

/// A build of the release's tier of model candidates, as a row names it on the hub.
fn hub() -> fire_types::kb::RowHub {
    fire_types::kb::RowHub {
        repo: "Solo/Eight-B-GGUF".to_owned(),
        revision: "0123456789abcdef0123456789abcdef01234567".to_owned(),
        file: "model-Q4_K_M.gguf".to_owned(),
        sha256: "c".repeat(64),
    }
}

/// A record `fire setup` wrote, measured at `tps`.
fn record(id: &str, tps: f64, gpu: &str) -> BenchRecord {
    serde_json::from_value(json!({
        "schema_version": 1, "record_id": id, "at": "2026-11-16T10:00:00.000Z",
        "service_id": ServiceId::generate().to_string(), "profile": "bench.text-default",
        "require": { "held": "held" },
        "load": { "at": "2026-11-16T10:00:00.000Z", "window_ms": 900, "logical_processors": 32 },
        "tests": [{ "test": "tg", "asked_tokens": 128, "sent_is_estimate": false }],
        "row": {
            "schema": "ever-fire/result@1", "row_id": "row_01JD0000000000000000000000",
            "submitted": "2026-11-16", "source": "ours", "licence": "",
            "hardware": {
                "fingerprint": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                "class": "nvidia.m",
                "os": { "family": "windows", "version": "10.0.19045" },
                "cpu": { "model": "AMD Ryzen 9 7950X", "cores_performance": 16, "cores_efficiency": 0 },
                "memory": { "total_gib": 64.0, "type": "ddr5" },
                "gpus": [{ "vendor": "nvidia", "model": gpu, "vram_gib": 24.0, "driver": "580.88" }]
            },
            "engine": { "id": "engine.llama-cpp", "build": "b12287", "backend": "cuda13",
                        "flags": { "flash_attn": "on" } },
            "model": { "id": "model.qwen3-8b", "artifact": "qwen3-8b-q4-k-m", "sha256": SHA },
            "measurements": [{ "test": "tg", "tokens": 128, "depth": 0, "tps": tps }],
            "conditions": { "on_ac": true, "thermal_throttle": false },
            "profile": "bench.text-default"
        },
        "kb": { "channel": "edge", "release": 43, "trust": "built_in" }
    }))
    .unwrap()
}

/// A shared row, as Fire's scrub makes it.
fn shared(tps: f64) -> Value {
    let record = record("rec_x", tps, "NVIDIA GeForce RTX 4090");
    let row = scrub::scrub(record.row.as_ref().unwrap(), &facts())
        .unwrap()
        .row;
    serde_json::to_value(row).unwrap()
}

fn envelope(rows: &[Value]) -> Value {
    json!({ "schema": "ever-fire/share@1", "kb": { "channel": "edge", "release": 43 }, "rows": rows })
}

/// A log that keeps what is written to it.
#[derive(Clone, Default)]
struct Log(Arc<Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn ingest(data: &Path, log: &Log, per_hour: u32) -> Ingest {
    let held: Vec<Arc<dyn ReleaseFacts + Send + Sync>> = vec![Arc::new(facts())];
    Ingest {
        store: IngestStore::open(data).unwrap(),
        releases: Releases::new(held),
        limit: RateLimit::with(per_hour),
        licence: "CC-BY-4.0".to_owned(),
        clock: Box::new(|| NOW.parse().unwrap()),
        log: Mutex::new(Box::new(log.clone())),
    }
}

/// An ingest listening on loopback, served by a thread the returned guard stops.
struct Running {
    port: u16,
    stop: Arc<AtomicBool>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Running {
    fn start(ingest: Ingest) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let stop = Arc::new(AtomicBool::new(false));
        let ingest = Arc::new(ingest);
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

/// One request over a socket, as an ingress would forward it.
fn post(port: u16, body: &str, headers: &[(&str, &str)]) -> (u16, Value, Option<u64>) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    let mut head = format!(
        "POST /v1/rows HTTP/1.1\r\nHost: ingest\r\nContent-Type: application/json\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (name, value) in headers {
        let _ = write!(head, "{name}: {value}\r\n");
    }
    head.push_str("\r\n");
    stream.write_all(head.as_bytes()).unwrap();
    stream.write_all(body.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    let (head, body) = answer.split_once("\r\n\r\n").unwrap();
    let status = head.split(' ').nth(1).unwrap().parse().unwrap();
    let retry = head
        .lines()
        .find_map(|line| line.strip_prefix("Retry-After: "))
        .map(|value| value.trim().parse().unwrap());
    (status, serde_json::from_str(body).unwrap(), retry)
}

fn files_under(root: &Path) -> String {
    let mut all = String::new();
    for entry in std::fs::read_dir(root).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            all.push_str(&files_under(&path));
        } else {
            all.push_str(&std::fs::read_to_string(&path).unwrap_or_default());
        }
    }
    all
}

#[test]
#[allow(clippy::too_many_lines)]
fn a14_each_refusal_with_its_code_over_the_wire() {
    let data = tempfile::tempdir().unwrap();
    let log = Log::default();
    let running = Running::start(ingest(data.path(), &log, 120));
    let port = running.port;
    let code = |body: &str| {
        let (status, answer, _) = post(port, body, &[]);
        (
            status,
            answer["error"]["code"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        )
    };
    assert_eq!(code("not json"), (400, "ENVELOPE_INVALID".to_owned()));
    assert_eq!(
        code(&json!({ "schema": "ever-fire/share@2", "kb": {}, "rows": [] }).to_string()),
        (400, "SCHEMA_UNKNOWN".to_owned())
    );
    assert_eq!(
        code(&envelope(&[]).to_string()),
        (400, "ENVELOPE_INVALID".to_owned())
    );
    let mut extra = envelope(&[shared(41.0)]);
    extra["fire_version"] = json!("0.1.0");
    assert_eq!(
        code(&extra.to_string()),
        (400, "ENVELOPE_INVALID".to_owned())
    );
    let too_many = envelope(&(0..51).map(|n| shared(f64::from(n))).collect::<Vec<_>>());
    assert_eq!(
        code(&too_many.to_string()),
        (400, "ENVELOPE_INVALID".to_owned())
    );
    let mut unknown = envelope(&[shared(41.0)]);
    unknown["kb"]["release"] = json!(44);
    assert_eq!(
        code(&unknown.to_string()),
        (400, "KB_RELEASE_UNKNOWN".to_owned())
    );

    // Row by row.
    let mut extra_field = shared(41.1);
    extra_field["hostname"] = json!("my-pc");
    let mut long_fingerprint = shared(41.2);
    long_fingerprint["hardware"]["fingerprint"] =
        json!("9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08");
    let mut undeclared = shared(41.3);
    undeclared["engine"]["flags"]["model_path"] = json!("/home/someone/x.gguf");
    let mut engine = shared(41.4);
    engine["engine"]["build"] = json!("b1");
    let mut artifact = shared(41.5);
    artifact["model"]["sha256"] = json!("0".repeat(64));
    let mut battery = shared(41.6);
    battery["conditions"]["on_ac"] = json!(false);
    let mut throttled = shared(41.7);
    throttled["conditions"]["thermal_throttle"] = json!(true);
    let rows = vec![
        shared(41.0),
        extra_field,
        long_fingerprint,
        undeclared,
        engine,
        artifact,
        battery,
        throttled,
        shared(41.0),
    ];
    let (status, answer, _) = post(port, &envelope(&rows).to_string(), &[]);
    assert_eq!(status, 200);
    assert_eq!(answer["accepted"].as_array().unwrap().len(), 1);
    assert_eq!(answer["accepted"][0]["index"], json!(0));
    let codes: Vec<(u64, String)> = answer["rejected"]
        .as_array()
        .unwrap()
        .iter()
        .map(|rejected| {
            (
                rejected["index"].as_u64().unwrap(),
                rejected["code"].as_str().unwrap().to_owned(),
            )
        })
        .collect();
    let expected = [
        (1, "FIELD_REFUSED"),
        (2, "FIELD_REFUSED"),
        (3, "FIELD_REFUSED"),
        (4, "ENGINE_UNKNOWN"),
        (5, "ARTIFACT_UNKNOWN"),
        (6, "CONDITIONS_NOT_HELD"),
        (7, "CONDITIONS_NOT_HELD"),
        // The same row twice in one envelope, or again later, is one row.
        (8, "DUPLICATE"),
    ];
    assert_eq!(
        codes,
        expected
            .iter()
            .map(|(index, code)| (*index, (*code).to_owned()))
            .collect::<Vec<_>>()
    );
    let (_, again, _) = post(port, &envelope(&[shared(41.0)]).to_string(), &[]);
    assert_eq!(again["rejected"][0]["code"], json!("DUPLICATE"));

    // A body over the limit, before it is read.
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .write_all(b"POST /v1/rows HTTP/1.1\r\nContent-Type: application/json\r\nContent-Length: 300000\r\n\r\n")
        .unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 413"), "{answer}");
    assert!(answer.contains("BODY_TOO_LARGE"));
}

#[test]
fn a14_the_completed_row_is_the_knowledge_bases_row_and_nothing_keeps_the_client() {
    let data = tempfile::tempdir().unwrap();
    let log = Log::default();
    let running = Running::start(ingest(data.path(), &log, 3));
    let headers = [
        ("X-Forwarded-For", CLIENT),
        ("User-Agent", "ever-fire"),
        ("X-Request-Note", "hunter2"),
    ];
    let (status, answer, _) = post(
        running.port,
        &envelope(&[shared(41.0), shared(42.0)]).to_string(),
        &headers,
    );
    assert_eq!(status, 200, "{answer}");
    // The same sender, past its rows of the hour: refused with the wait.
    let (status, answer, retry) = post(
        running.port,
        &envelope(&[shared(43.0), shared(44.0)]).to_string(),
        &headers,
    );
    assert_eq!(status, 429);
    assert_eq!(answer["error"]["code"], json!("RATE_LIMITED"));
    assert!(retry.unwrap() > 0);
    drop(running);

    let store = IngestStore::open(data.path()).unwrap();
    let rows = store.incoming("2026-11-16").unwrap();
    assert_eq!(rows.len(), 2);
    let row = serde_json::to_value(&rows[0]).unwrap();
    // The knowledge base's own row schema: every property one it names, every required one
    // there, the five fields filled by the ingest.
    let signed: Value = serde_json::from_str(
        &std::fs::read_to_string(
            Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../crates/fire-types/tests/kb/schema-1/result-row.schema.json"),
        )
        .unwrap(),
    )
    .unwrap();
    let properties = signed["properties"].as_object().unwrap();
    for key in row.as_object().unwrap().keys() {
        assert!(properties.contains_key(key), "{key}");
    }
    for required in signed["required"].as_array().unwrap() {
        assert!(row.get(required.as_str().unwrap()).is_some(), "{required}");
    }
    assert_eq!(row["source"], json!("user-shared"));
    assert_eq!(
        row["submitted"],
        json!("2026-11-16"),
        "the day, not the time"
    );
    assert_eq!(row["licence"], json!("CC-BY-4.0"));
    let id = row["row_id"].as_str().unwrap();
    assert!(id.starts_with('u') && id.len() == 25);

    // Nothing on its volume or in its log holds the client's address, a header or the time.
    let kept = files_under(data.path());
    let logged = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    for needle in [
        CLIENT,
        "127.0.0.1",
        "hunter2",
        "ever-fire\"",
        "X-Forwarded",
        "12:34",
    ] {
        assert!(!kept.contains(needle), "{needle} kept on the volume");
        assert!(!logged.contains(needle), "{needle} in the log");
    }
    assert_eq!(logged.lines().count(), 2, "one line per request: {logged}");
    assert!(logged.contains("\"status\":429"));
}

#[test]
fn a15_the_daily_job_moves_outliers_out_and_writes_rows_by_family_and_month() {
    let data = tempfile::tempdir().unwrap();
    let checkout = tempfile::tempdir().unwrap();
    let store = IngestStore::open(data.path()).unwrap();
    let complete = |tps: f64, gpu: &str| -> ResultRow {
        let record = record("r", tps, gpu);
        let row = scrub::scrub(record.row.as_ref().unwrap(), &facts())
            .unwrap()
            .row;
        validate::row(
            &serde_json::to_value(row).unwrap(),
            &facts(),
            "2026-11-16",
            "CC-BY-4.0",
        )
        .unwrap()
    };
    // What the repository already holds for the 4090 bucket: four rows around 41.
    let earlier: Vec<ResultRow> = [40.0, 41.0, 42.0, 40.5]
        .iter()
        .map(|tps| {
            let mut row = complete(*tps, "NVIDIA GeForce RTX 4090");
            row.submitted = serde_json::from_value(json!("2026-10-02")).unwrap();
            row
        })
        .collect();
    let folder = checkout.path().join("results/rows/nvidia");
    std::fs::create_dir_all(&folder).unwrap();
    let text: String = earlier
        .iter()
        .map(|row| serde_json::to_string(row).unwrap() + "\n")
        .collect();
    std::fs::write(folder.join("2026-10.jsonl"), &text).unwrap();

    // The day: one row near the bucket, one far out; a bucket of two rows that differ wildly
    // keeps both.
    let day = vec![
        complete(41.5, "NVIDIA GeForce RTX 4090"),
        complete(400.0, "NVIDIA GeForce RTX 4090"),
        complete(5.0, "NVIDIA GeForce RTX 3060"),
        complete(90.0, "NVIDIA GeForce RTX 3060"),
    ];
    store.keep("2026-11-16", &day).unwrap();
    let policy = OutlierPolicy {
        bucket_min_rows: 4,
        outlier_mad: 3.0,
    };
    let report = publish::publish(&store, checkout.path(), "2026-11-16", Some(policy)).unwrap();
    assert_eq!(report.rejected.get("OUTLIER"), Some(&1));
    assert_eq!(report.families.get("nvidia"), Some(&3));
    assert_eq!(report.files, ["results/rows/nvidia/2026-11.jsonl"]);
    let written: Vec<ResultRow> =
        stats_ingest::store::read_lines(&folder.join("2026-11.jsonl")).unwrap();
    assert_eq!(written.len(), 3);
    let ids: Vec<&str> = written.iter().map(|row| row.row_id.as_str()).collect();
    let mut sorted = ids.clone();
    sorted.sort_unstable();
    assert_eq!(ids, sorted, "sorted by row_id");
    assert!(
        written
            .iter()
            .all(|row| row.measurements[0].tps != Some(400.0))
    );
    // The earlier month is untouched.
    assert_eq!(
        std::fs::read_to_string(folder.join("2026-10.jsonl")).unwrap(),
        text
    );
    // The rejected row is on the volume, with its code.
    assert!(
        std::fs::read_to_string(data.path().join("rejected/2026-11-16.jsonl"))
            .unwrap()
            .contains("OUTLIER")
    );
    // The body holds counts only, never a row.
    let body = std::fs::read_to_string(data.path().join("published/2026-11-16.md")).unwrap();
    assert!(body.contains("| nvidia | 3 |"));
    assert!(body.contains("| OUTLIER | 1 |"));
    for row in &day {
        assert!(!body.contains(&row.row_id));
        assert!(!body.contains(&row.hardware.fingerprint));
    }
    assert_eq!(store.published("2026-11-16").unwrap().unwrap().rows, 3);

    // A release that states no rule keeps every row, and says so.
    let other = tempfile::tempdir().unwrap();
    let report = publish::publish(&store, other.path(), "2026-11-16", None).unwrap();
    assert_eq!(report.families.get("nvidia"), Some(&4));
    assert!(report.body().contains("every row was kept"));
}

/// Fire's sender's transport for the test: HTTP over a loopback socket.
struct Loopback;

impl ShareTransport for Loopback {
    fn post(&self, url: &str, body: &str) -> Result<Answer, SendFailure> {
        let rest = url
            .strip_prefix("http://127.0.0.1:")
            .ok_or(SendFailure::ConnectionNotSecured)?;
        let (port, path) = rest.split_once('/').ok_or(SendFailure::HttpStatus)?;
        let mut stream = TcpStream::connect(("127.0.0.1", port.parse::<u16>().unwrap()))
            .map_err(|_| SendFailure::Offline)?;
        let head = format!(
            "POST /{path} HTTP/1.1\r\nHost: ingest\r\nUser-Agent: ever-fire\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
            body.len()
        );
        stream.write_all(head.as_bytes()).unwrap();
        stream.write_all(body.as_bytes()).unwrap();
        let mut answer = String::new();
        stream.read_to_string(&mut answer).unwrap();
        let (head, body) = answer.split_once("\r\n\r\n").unwrap();
        Ok(Answer {
            status: head.split(' ').nth(1).unwrap().parse().unwrap(),
            body: body.as_bytes().to_vec(),
            retry_after_s: None,
        })
    }
}

#[test]
fn a16_a_row_fire_sends_reaches_the_ingest_and_the_daily_job_writes_it_into_the_checkout() {
    // Fire's side: a state root whose person turned sharing on, and one record.
    let fire = tempfile::tempdir().unwrap();
    let dir = StateDir::new(fire.path());
    let lock = StateLock::acquire(fire.path(), "test", "0.0.0").unwrap();
    let records = vec![record("rec_wire", 41.2, "NVIDIA GeForce RTX 4090")];
    let sharing = Sharing {
        shown_at: Some("2026-11-16T09:00:00.000Z".parse().unwrap()),
        ..Sharing::default()
    };
    let now: Timestamp = "2026-11-16T11:00:00.000Z".parse().unwrap();

    // The ingest, on loopback.
    let data = tempfile::tempdir().unwrap();
    let running = Running::start(ingest(data.path(), &Log::default(), 120));
    let endpoint = send::endpoint(
        Channel::Edge,
        false,
        Some(&format!("http://127.0.0.1:{}", running.port)),
    )
    .unwrap();

    let queue = send::queue(
        &records,
        &sharing,
        &facts(),
        &receipts::state(&dir).unwrap(),
        now,
    );
    let preview = send::preview(&queue);
    let sent = send::send(
        &dir,
        &lock,
        &Loopback,
        &endpoint,
        &preview,
        &send::recorded_at(&queue),
        now,
    )
    .unwrap();
    assert_eq!(sent.failure, None);
    let answer = sent.receipts[0].answer.as_ref().unwrap();
    assert_eq!(answer.accepted.len(), 1);
    drop(running);

    // The daily job writes it into a fixture checkout of the knowledge base.
    let checkout = tempfile::tempdir().unwrap();
    let store = IngestStore::open(data.path()).unwrap();
    let report = publish::publish(&store, checkout.path(), "2026-11-16", None).unwrap();
    assert_eq!(report.files, ["results/rows/nvidia/2026-11.jsonl"]);
    let written: Vec<ResultRow> =
        stats_ingest::store::read_lines(&checkout.path().join("results/rows/nvidia/2026-11.jsonl"))
            .unwrap();
    assert_eq!(written.len(), 1);
    assert_eq!(written[0].row_id, answer.accepted[0].row_id);
    // What reached the checkout is what Fire's preview showed, plus the five fields the ingest
    // filled, and nothing else.
    let shown: Value = serde_json::from_str(&preview.envelopes[0].body).unwrap();
    let mut row = serde_json::to_value(&written[0]).unwrap();
    for field in ["row_id", "submitted", "source", "licence"] {
        row.as_object_mut().unwrap().remove(field);
    }
    let shown_row: ShareRow = serde_json::from_value(shown["rows"][0].clone()).unwrap();
    assert_eq!(row, serde_json::to_value(shown_row).unwrap());
}

/// Spec F18 D-F18-54, D-F18-17 step 2: the ingest takes a row that names a tier
/// candidate's file by `hub` when its release's tier states that build with that digest, keeps
/// the four in the row it publishes, and refuses a hub its tier does not state with
/// `ARTIFACT_UNKNOWN`, as a pin its release does not hold.
#[test]
fn the_ingest_takes_a_row_of_a_candidates_file_its_tier_states() {
    let mut sent = shared(41.0);
    sent["model"] = json!({ "hub": hub(), "sha256": "c".repeat(64) });
    let row = validate::row(&sent, &facts(), "2026-11-16", "CC-BY-4.0").unwrap();
    assert_eq!(row.model.hub, Some(hub()));
    assert_eq!(row.model.id, None);

    let mut unknown = sent.clone();
    unknown["model"]["hub"]["file"] = json!("model-Q8_0.gguf");
    assert_eq!(
        validate::row(&unknown, &facts(), "2026-11-16", "CC-BY-4.0").unwrap_err(),
        fire_types::telemetry::RowRefusal::ArtifactUnknown
    );
}

/// A-F18-20 (D-F18-46): the ingest holds a row's coefficients to the envelope's release as
/// Fire's scrub does — with the same function — so an entry the release does not hold is
/// dropped, never a refusal, and the figures are rounded as Fire rounds them.
#[test]
fn a20_the_ingest_holds_the_coefficients_priors_to_its_release() {
    let mut sent = shared(41.0);
    sent["coefficients"] = json!({
        "estimator_version": 1,
        "pool": "vram",
        "achieved_gbps": 412.34,
        "pp_reference_tps": 2104.04,
        "priors": {
            "achieved_gbps": "prior.nvidia-cuda.13g5-to-25g5.achieved",
            "pp_reference_tps": "prior.not-held-by-this-release"
        }
    });
    let row = validate::row(&sent, &facts(), "2026-11-16", "CC-BY-4.0").unwrap();
    let coefficients = row.coefficients.unwrap();
    assert_eq!(coefficients.achieved_gbps, Some(412.3));
    assert_eq!(coefficients.pp_reference_tps, Some(2104.0));
    assert_eq!(
        coefficients.priors.achieved_gbps.as_deref(),
        Some("prior.nvidia-cuda.13g5-to-25g5.achieved")
    );
    assert_eq!(coefficients.priors.pp_reference_tps, None);
    // An unknown field in it is the closed shape's refusal, as anywhere in a row.
    sent["coefficients"]["machine"] = json!("x");
    assert!(validate::row(&sent, &facts(), "2026-11-16", "CC-BY-4.0").is_err());
}
