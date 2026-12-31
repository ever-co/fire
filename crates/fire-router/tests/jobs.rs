// SPDX-License-Identifier: Apache-2.0
//! Jobs, against the stand-in engine's own jobs (spec F11 §11.9, A-F11-26; D-F11-47,
//! D-F11-100 … D-F11-107).
//!
//! The test is the server here: it takes each job a request made and runs it, on its own
//! thread where it must look at a job while it runs.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fire_router::{
    Backend, BackendState, Backends, ClientStream, DataRequest, Limits, Router, Target,
};
use fire_standin_engine::{JOB_ID_AT, JOB_STATE_AT, JOBS_PATH, KEY_ENV, Listening, binary};
use fire_state::SecretValue;
use fire_types::endpoint::{ActiveConfig, ActiveSlot, JobRecord, JobState, RouteMethod};
use fire_types::ids::KbRef;
use fire_types::service::Route;
use fire_types::{KeyId, MachineId, RunId, SCHEMA_VERSION, ServiceId, Timestamp};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

const SECRET: &str = "the-engines-own-secret-of-this-test";
const PROMPT: &str = "a fox under purple rain";

struct Engine {
    _process: Listening,
    port: u16,
}

fn engine(more: &[&str]) -> Engine {
    let mut command = Command::new(binary());
    command
        .args(["--lifetime-s", "120"])
        .args(more)
        .env(KEY_ENV, SECRET)
        .stderr(Stdio::null());
    let process = Listening::start(command);
    let port = process.port();
    Engine {
        _process: process,
        port,
    }
}

#[derive(Default)]
struct Client {
    status: Option<u16>,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl ClientStream for Client {
    fn begin(
        &mut self,
        status: u16,
        headers: &[(&str, &str)],
        _content_length: Option<u64>,
    ) -> io::Result<()> {
        self.status = Some(status);
        for (name, value) in headers {
            self.headers.insert((*name).to_owned(), (*value).to_owned());
        }
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.body.extend_from_slice(bytes);
        Ok(())
    }

    fn is_gone(&mut self) -> bool {
        false
    }
}

impl Client {
    fn document(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|_| {
            panic!(
                "the answer is not JSON: {}",
                String::from_utf8_lossy(&self.body)
            )
        })
    }

    fn refused(&self, reason: &str, status: u16) -> &Self {
        assert_eq!(
            self.status,
            Some(status),
            "{}",
            String::from_utf8_lossy(&self.body)
        );
        assert_eq!(self.headers["fire-source"], "router");
        assert_eq!(self.document()["error"]["reason"], reason);
        self
    }
}

#[derive(Default)]
struct Fixed(Mutex<BTreeMap<ServiceId, Backend>>, Option<Arc<[u8]>>);

impl Backends for Fixed {
    fn lookup(&self, service: ServiceId) -> Option<Backend> {
        self.0.lock().unwrap().get(&service).cloned()
    }

    fn workflow(&self, service: ServiceId, path: &str) -> Option<Arc<[u8]>> {
        assert!(self.0.lock().unwrap().contains_key(&service));
        assert_eq!(path, WORKFLOW);
        self.1.clone()
    }
}

fn adapter(kind: &str) -> Value {
    json!({
        "kind": kind,
        "routes": ["videos"],
        "jobs": {
            "submit": JOBS_PATH,
            "status": format!("{JOBS_PATH}/{{id}}"),
            "result": format!("{JOBS_PATH}/{{id}}/result"),
            "cancel": format!("{JOBS_PATH}/{{id}}/cancel"),
            "id_at": JOB_ID_AT,
            "done_when": { "path": JOB_STATE_AT, "eq": "done" },
            "failed_when": { "path": JOB_STATE_AT, "eq": "failed" }
        }
    })
}

fn limits() -> Limits {
    Limits {
        client_poll: Duration::from_millis(40),
        job_poll: Duration::from_millis(10),
        job_poll_max: Duration::from_millis(20),
        ..Limits::default()
    }
}

/// A router over one video model whose engine works as a job, keeping its jobs under `root`.
fn router(port: u16, root: &Path, adapter: Value, limits: Limits) -> Router {
    with_document(port, root, adapter, limits, None)
}

fn with_document(
    port: u16,
    root: &Path,
    adapter: Value,
    limits: Limits,
    document: Option<&[u8]>,
) -> Router {
    let kind = adapter["kind"].clone();
    let backend = Backend {
        state: BackendState::Ready,
        target: Some(Target {
            port,
            secret: Some(SecretValue::new(SECRET)),
        }),
        api: serde_json::from_value(
            json!({ "adapter": kind, "routes": ["videos"], "auth": "bearer" }),
        )
        .unwrap(),
        adapter: Some(serde_json::from_value(adapter).unwrap()),
    };
    let service = ServiceId::generate();
    let backends = Fixed(Mutex::default(), document.map(Arc::from));
    backends.0.lock().unwrap().insert(service, backend);
    let active = ActiveConfig {
        schema_version: SCHEMA_VERSION,
        machine_id: MachineId::generate(),
        run_id: RunId::generate(),
        kb_release: 7,
        at: Timestamp::now(),
        slots: vec![ActiveSlot {
            slot: "video".to_owned(),
            engine: KbRef::from("engine.standin"),
            model: KbRef::from("model.video"),
            artifact: KbRef::from("artifact.standin-model"),
            service_id: service,
            context: None,
            sequences: 1,
            resident: true,
            knobs: fire_types::tuning::Configuration::new(),
        }],
        devices: Vec::new(),
        residency: None,
    };
    Router::new(Some(active), Arc::new(backends), limits).with_jobs(root)
}

fn ask(
    router: &Router,
    method: RouteMethod,
    job: Option<&str>,
    content: bool,
    key: Option<KeyId>,
    body: &[u8],
) -> Client {
    let mut client = Client::default();
    router.handle(
        &DataRequest {
            route: Route::Videos,
            method,
            job,
            content,
            key_id: key,
            content_type: Some("application/json"),
            accept: Some("*/*"),
            body,
        },
        &mut client,
    );
    client
}

fn submit(router: &Router, key: Option<KeyId>) -> String {
    let body = format!(r#"{{"model":"model.video","prompt":"{PROMPT}","seconds":4}}"#);
    let client = ask(router, RouteMethod::Post, None, false, key, body.as_bytes());
    assert_eq!(client.status, Some(200));
    assert_eq!(client.headers["fire-source"], "router");
    let document = client.document();
    assert_eq!(document["object"], "video");
    assert_eq!(document["status"], "queued");
    assert_eq!(document["model"], "model.video");
    document["id"].as_str().unwrap().to_owned()
}

fn read(router: &Router, job: &str, key: Option<KeyId>) -> Client {
    ask(router, RouteMethod::Get, Some(job), false, key, b"")
}

fn content(router: &Router, job: &str, key: Option<KeyId>) -> Client {
    ask(router, RouteMethod::Get, Some(job), true, key, b"")
}

fn run_next(router: &Router) {
    let job = router.take_job().expect("a job waits for a thread");
    router.run_job(&job);
}

fn record(root: &Path, job: &str) -> Option<JobRecord> {
    let text = std::fs::read(root.join("jobs").join(job).join("job.json")).ok()?;
    Some(serde_json::from_slice(&text).unwrap())
}

const WORKFLOW: &str = "files/engines/standin/workflows/video.json";
const GRAPH: &[u8] = br#"{"graph":{"4":{"fixed":"keep","inputs":["default",3,true]}}}"#;

fn workflow() -> Value {
    let mut definition = adapter("submit_poll_fetch");
    definition["workflow"] = json!(WORKFLOW);
    definition["request_map"] = json!({
        "prompt": "graph.4.inputs[0]",
        "options[0].seconds": "graph.4.inputs[1]",
        "flag": "graph.4.inputs[2]"
    });
    definition
}

#[test]
fn workflow_submits_only_the_releases_graph_and_exact_mapped_values() {
    let expected =
        r#"{"graph":{"4":{"fixed":"keep","inputs":["a \"quoted\" fox",9007199254740993,false]}}}"#;
    let engine = engine(&["--expect-job-body", expected]);
    let root = tempfile::tempdir().unwrap();
    let jobs = with_document(engine.port, root.path(), workflow(), limits(), Some(GRAPH));
    let body = br#"{"model":"model.video","graph":{"extra":"ignore"},"prompt":"a \"quoted\" fox","flag":false,"options":[{"seconds":9007199254740993}]}"#;
    let client = ask(&jobs, RouteMethod::Post, None, false, None, body);
    assert_eq!(client.status, Some(200));
    let job = client.document()["id"].as_str().unwrap().to_owned();
    run_next(&jobs);
    assert_eq!(read(&jobs, &job, None).document()["status"], "done");
    let text =
        std::fs::read_to_string(root.path().join("jobs").join(job).join("job.json")).unwrap();
    assert!(!text.contains("quoted") && !text.contains("graph"));
}

#[test]
fn workflow_must_resolve_before_a_job_is_queued() {
    let root = tempfile::tempdir().unwrap();
    let body = br#"{"model":"model.video","prompt":"x"}"#;
    for document in [
        None,
        Some(b"broken".as_slice()),
        Some(b"[]"),
        Some(b"{}"),
        Some(br#"{"graph":{},"graph":{"4":{"inputs":[1,2,3]}}}"#),
    ] {
        let jobs = with_document(9, root.path(), workflow(), limits(), document);
        ask(&jobs, RouteMethod::Post, None, false, None, body).refused("ADAPTER_INVALID", 503);
        assert!(jobs.take_job().is_none());
    }
    let mut collision = workflow();
    collision["request_map"]["flag"] = json!("graph.4.inputs[0]");
    let jobs = with_document(9, root.path(), collision, limits(), Some(GRAPH));
    ask(&jobs, RouteMethod::Post, None, false, None, body).refused("ADAPTER_INVALID", 503);
    assert!(jobs.take_job().is_none());
}

#[test]
fn workflow_does_not_accept_a_client_graph_or_ambiguous_values() {
    let root = tempfile::tempdir().unwrap();
    let jobs = with_document(9, root.path(), workflow(), limits(), Some(GRAPH));
    for input in [r#"{"nodes":[1]}"#, r#"["next",0]"#] {
        let body = format!(r#"{{"model":"model.video","prompt":{input}}}"#);
        ask(&jobs, RouteMethod::Post, None, false, None, body.as_bytes())
            .refused("FIELD_NOT_SUPPORTED", 400);
    }
    let duplicate = br#"{"model":"model.video","prompt":"one","pro\u006dpt":"two"}"#;
    ask(&jobs, RouteMethod::Post, None, false, None, duplicate).refused("BODY_NOT_JSON", 400);
    assert!(jobs.take_job().is_none());
}

#[test]
fn workflow_checks_the_template_and_the_filled_body_against_the_limit() {
    let root = tempfile::tempdir().unwrap();
    let body = br#"{"model":"model.video","prompt":"too long"}"#;
    let mut tight = limits();
    tight.max_body_bytes = GRAPH.len() as u64 - 1;
    let jobs = with_document(9, root.path(), workflow(), tight, Some(GRAPH));
    ask(&jobs, RouteMethod::Post, None, false, None, body).refused("ADAPTER_INVALID", 503);
    assert!(jobs.take_job().is_none());
    let mut tight = limits();
    tight.max_body_bytes = GRAPH.len() as u64;
    let jobs = with_document(9, root.path(), workflow(), tight, Some(GRAPH));
    ask(&jobs, RouteMethod::Post, None, false, None, body).refused("BODY_TOO_LARGE", 413);
    assert!(jobs.take_job().is_none());
}

#[test]
fn a_job_is_queued_at_once_run_polled_fetched_and_hashed() {
    let engine = engine(&["--job-polls", "3", "--job-output-bytes", "1024"]);
    let root = tempfile::tempdir().unwrap();
    let key = KeyId::generate();
    let jobs = router(
        engine.port,
        root.path(),
        adapter("submit_poll_fetch"),
        limits(),
    );
    let job = submit(&jobs, Some(key));
    assert_eq!(record(root.path(), &job).unwrap().state, JobState::Queued);

    // Before it is done, its content is not there, and the answer says to ask again.
    let early = content(&jobs, &job, Some(key));
    early.refused("JOB_NOT_DONE", 409);
    assert_eq!(early.document()["error"]["code"], "conflict");
    assert!(early.headers.contains_key("retry-after"));

    run_next(&jobs);
    let document = read(&jobs, &job, Some(key)).document();
    assert_eq!(document["status"], "done");
    assert!(document["completed_at"].as_i64().unwrap() >= document["created_at"].as_i64().unwrap());

    let output = content(&jobs, &job, Some(key));
    assert_eq!(output.status, Some(200));
    assert_eq!(output.headers["content-type"], "video/mp4");
    #[allow(clippy::cast_possible_truncation)]
    let expected: Vec<u8> = (0..1024_usize).map(|i| (i % 251) as u8).collect();
    assert_eq!(output.body, expected, "the content is the engine's bytes");
    let kept = record(root.path(), &job).unwrap().output.unwrap();
    assert_eq!(kept.bytes, 1024);
    let digest = Sha256::digest(&expected)
        .iter()
        .fold(String::new(), |mut text, byte| {
            use std::fmt::Write as _;
            let _ = write!(text, "{byte:02x}");
            text
        });
    assert_eq!(kept.sha256.to_string(), digest);
    assert!(jobs.timings().iter().all(|timing| timing.job.is_some()));
}

#[test]
fn a_job_fetches_the_name_in_its_own_completed_status() {
    let engine = engine(&["--job-polls", "2", "--job-output-bytes", "723"]);
    let root = tempfile::tempdir().unwrap();
    let key = KeyId::generate();
    let mut definition = adapter("submit_poll_fetch");
    definition["jobs"]["result"] = json!(format!("{JOBS_PATH}/{{id}}/{{result}}"));
    definition["jobs"]["result_at"] = json!("data.outputs[0].name");
    let jobs = router(engine.port, root.path(), definition, limits());
    for name in ["j1.mp4", "j2.mp4"] {
        let job = submit(&jobs, Some(key));
        run_next(&jobs);
        let document = read(&jobs, &job, Some(key)).document();
        assert_eq!(document["status"], "done", "{document}");
        let output = content(&jobs, &job, Some(key));
        assert_eq!(output.status, Some(200));
        assert_eq!(output.body.len(), 723);
        assert_eq!(output.headers["content-type"], "video/mp4");
        let saved = record(root.path(), &job).unwrap();
        assert_eq!(saved.output.as_ref().unwrap().bytes, 723);
        assert!(!serde_json::to_string(&saved).unwrap().contains(name));
        assert!(!document.to_string().contains(name));
    }
}

#[test]
fn result_parameter_fetches_the_file_for_the_submitted_job() {
    let engine = engine(&["--job-output-bytes", "411"]);
    let root = tempfile::tempdir().unwrap();
    let jobs = router(engine.port, root.path(), query_result(), limits());
    for (name, marker) in [("j1.mp4", b"j1"), ("j2.mp4", b"j2")] {
        let job = submit(&jobs, None);
        run_next(&jobs);
        let document = read(&jobs, &job, None).document();
        assert_eq!(document["status"], "done", "{document}");
        let output = content(&jobs, &job, None);
        assert_eq!(output.status, Some(200));
        assert_eq!(output.body.len(), 411);
        assert!(output.body.starts_with(marker));
        assert!(!document.to_string().contains(name));
        let saved = record(root.path(), &job).unwrap();
        assert!(!serde_json::to_string(&saved).unwrap().contains(name));
    }
}

fn query_result() -> Value {
    let mut definition = adapter("submit_poll_fetch");
    let jobs = &mut definition["jobs"];
    jobs["result"] = json!(format!("{JOBS_PATH}/download"));
    jobs["result_at"] = json!("data.outputs[0].name");
    jobs["result_param"] = json!("filename");
    jobs["status_id_at"] = json!("data.id");
    definition
}

#[test]
fn engine_cancellation_ends_a_retained_job_without_fetching_a_result() {
    let engine = engine(&["--job-cancels", "--job-polls", "2"]);
    let root = tempfile::tempdir().unwrap();
    let mut definition = query_result();
    let fields = definition["jobs"].as_object_mut().unwrap();
    fields.remove("cancel");
    fields.insert(
        "cancelled_when".into(),
        json!({ "path": JOB_STATE_AT, "eq": "cancelled" }),
    );
    let jobs = router(engine.port, root.path(), definition, limits());
    let key = KeyId::generate();
    let job = submit(&jobs, Some(key));
    run_next(&jobs);
    let document = read(&jobs, &job, Some(key)).document();
    assert_eq!(document["status"], "cancelled");
    assert_eq!(document["error"]["code"], "CANCELLED");
    assert_eq!(document["error"]["message"], "The job was cancelled.");
    assert!(document["completed_at"].is_number());
    let saved = record(root.path(), &job).unwrap();
    assert_eq!(saved.state, JobState::Cancelled);
    assert!(saved.finished.is_some() && saved.output.is_none());
    content(&jobs, &job, Some(key)).refused("JOB_NOT_DONE", 409);
    read(&jobs, &job, Some(KeyId::generate())).refused("JOB_NOT_FOUND", 404);
}

#[test]
fn cancellation_follows_identity_and_failure_but_precedes_output_lookup() {
    let engine = engine(&["--job-fails"]);
    for (identity, failed, reason) in [
        ("data.state", "failed", "UPSTREAM_INVALID"),
        ("data.id", "failed", "ENGINE_FAILED"),
        ("data.id", "different", "CANCELLED"),
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut definition = query_result();
        let fields = &mut definition["jobs"];
        fields["status_id_at"] = json!(identity);
        fields["failed_when"]["eq"] = json!(failed);
        // All three conditions can match. The engine provides no result name here.
        fields["cancelled_when"] = json!({ "path": "data.code", "eq": 1 });
        fields["done_when"] = json!({ "path": JOB_STATE_AT, "eq": "failed" });
        let jobs = router(engine.port, root.path(), definition, limits());
        let job = submit(&jobs, None);
        run_next(&jobs);
        let document = read(&jobs, &job, None).document();
        assert_eq!(document["error"]["code"], reason);
        assert!(record(root.path(), &job).unwrap().output.is_none());
    }
}

#[test]
fn result_parameter_refuses_a_mismatched_or_missing_id_before_testing_state() {
    let engine = engine(&["--job-fails"]);
    for path in ["data.state", "data.missing", "data.code"] {
        let root = tempfile::tempdir().unwrap();
        let mut definition = query_result();
        definition["jobs"]["status_id_at"] = json!(path);
        let jobs = router(engine.port, root.path(), definition, limits());
        let job = submit(&jobs, None);
        run_next(&jobs);
        let document = read(&jobs, &job, None).document();
        assert_eq!(document["status"], "failed");
        assert_eq!(document["error"]["code"], "UPSTREAM_INVALID");
        assert!(record(root.path(), &job).unwrap().output.is_none());
    }
}

#[test]
fn result_parameter_rejects_malformed_declarations_before_queueing() {
    for (field, value) in [
        ("result", json!("/download/{result}")),
        ("result", json!("/download?key=value")),
        ("result", json!("/download#ignore")),
        ("result", json!("{id}/download")),
        ("result", json!(format!("/{}", "x".repeat(256)))),
        ("result_param", json!("name=first")),
        ("result_param", json!("name&extra")),
        ("result_param", json!("1bad")),
        ("result_param", json!("")),
        ("result_param", json!("x".repeat(65))),
        ("result_at", Value::Null),
        ("status_id_at", Value::Null),
        ("status_id_at", json!("data[].id")),
        (
            "cancelled_when",
            json!({ "path": "data[].state", "eq": "cancelled" }),
        ),
        ("status", json!("/jobs/current")),
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut definition = query_result();
        definition["jobs"][field] = value;
        let jobs = router(0, root.path(), definition, limits());
        let body = br#"{"model":"model.video","prompt":"x"}"#;
        ask(&jobs, RouteMethod::Post, None, false, None, body).refused("ADAPTER_INVALID", 503);
        assert!(jobs.take_job().is_none());
    }
}

#[test]
fn a_missing_or_non_string_result_name_fails_the_job_without_an_output() {
    let engine = engine(&[]);
    for field in ["data.outputs[1].name", "data.code"] {
        let root = tempfile::tempdir().unwrap();
        let mut definition = adapter("submit_poll_fetch");
        definition["jobs"]["result"] = json!(format!("{JOBS_PATH}/{{id}}/{{result}}"));
        definition["jobs"]["result_at"] = json!(field);
        let jobs = router(engine.port, root.path(), definition, limits());
        let job = submit(&jobs, None);
        run_next(&jobs);
        let document = read(&jobs, &job, None).document();
        assert_eq!(document["status"], "failed");
        assert_eq!(document["error"]["code"], "RESULT_NAME_REFUSED");
        assert!(record(root.path(), &job).unwrap().output.is_none());
        assert!(!root.path().join("jobs").join(&job).join("output").exists());
    }
}

#[test]
fn malformed_result_paths_are_refused_before_a_job_is_queued() {
    let body = br#"{"model":"model.video","prompt":"x"}"#;
    for (field, value) in [
        ("result", "/jobs/{id}/output"),
        ("result", "/jobs/{id}/{result}/{result}"),
        ("result", "/jobs/{id}/{result}.mp4"),
        ("status", "/jobs/current"),
        ("submit", "/jobs/{result}"),
        ("cancel", "/jobs/{result}/cancel"),
        ("result_at", "data.outputs[].name"),
        ("result_at", ""),
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut definition = adapter("submit_poll_fetch");
        definition["jobs"]["result"] = json!("/jobs/{id}/{result}");
        definition["jobs"]["result_at"] = json!("data.outputs[0].name");
        definition["jobs"][field] = json!(value);
        let jobs = router(0, root.path(), definition, limits());
        ask(&jobs, RouteMethod::Post, None, false, None, body).refused("ADAPTER_INVALID", 503);
        assert!(jobs.take_job().is_none());
    }
    let root = tempfile::tempdir().unwrap();
    let mut definition = adapter("submit_poll_fetch");
    definition["jobs"]["result"] = json!("/jobs/{id}/{result}");
    let jobs = router(0, root.path(), definition, limits());
    ask(&jobs, RouteMethod::Post, None, false, None, body).refused("ADAPTER_INVALID", 503);
}

#[test]
fn engine_failure_takes_precedence_over_the_missing_result_name() {
    let engine = engine(&["--job-fails"]);
    let root = tempfile::tempdir().unwrap();
    let mut definition = adapter("submit_poll_fetch");
    definition["jobs"]["result"] = json!("/jobs/{id}/{result}");
    definition["jobs"]["result_at"] = json!("data.outputs[0].name");
    let jobs = router(engine.port, root.path(), definition, limits());
    let job = submit(&jobs, None);
    run_next(&jobs);
    assert_eq!(
        read(&jobs, &job, None).document()["error"]["code"],
        "ENGINE_FAILED"
    );
}

#[test]
fn a_job_is_its_keys_alone() {
    let engine = engine(&[]);
    let root = tempfile::tempdir().unwrap();
    let (mine, theirs) = (KeyId::generate(), KeyId::generate());
    let jobs = router(
        engine.port,
        root.path(),
        adapter("submit_poll_fetch"),
        limits(),
    );
    let job = submit(&jobs, Some(mine));
    run_next(&jobs);
    assert_eq!(read(&jobs, &job, Some(mine)).status, Some(200));

    // Another key, the run's own key, an id never made and no id at all: one answer, byte
    // for byte.
    let never = read(&jobs, "job_01JD3W5N8Q0000000000000009", Some(mine));
    never.refused("JOB_NOT_FOUND", 404);
    for other in [
        read(&jobs, &job, Some(theirs)),
        read(&jobs, &job, None),
        content(&jobs, &job, Some(theirs)),
        ask(
            &jobs,
            RouteMethod::Delete,
            Some(&job),
            false,
            Some(theirs),
            b"",
        ),
        read(&jobs, "not-an-id", Some(mine)),
    ] {
        assert_eq!(other.status, never.status);
        assert_eq!(other.body, never.body);
    }
    // Another key's DELETE removed nothing.
    assert!(record(root.path(), &job).is_some());
}

#[test]
fn delete_removes_the_folder_and_stops_a_running_job() {
    let quick = engine(&[]);
    let slow = engine(&["--job-polls", "100000"]);
    let root = tempfile::tempdir().unwrap();
    let key = KeyId::generate();

    // An ended job: its folder goes.
    let jobs = router(
        quick.port,
        root.path(),
        adapter("submit_poll_fetch"),
        limits(),
    );
    let done = submit(&jobs, Some(key));
    run_next(&jobs);
    let deleted = ask(
        &jobs,
        RouteMethod::Delete,
        Some(&done),
        false,
        Some(key),
        b"",
    );
    assert_eq!(deleted.status, Some(200));
    assert_eq!(deleted.document()["status"], "done");
    assert!(!root.path().join("jobs").join(&done).exists());
    read(&jobs, &done, Some(key)).refused("JOB_NOT_FOUND", 404);

    // A running job: deleted while it runs, it is cancelled and its folder goes.
    let jobs = router(
        slow.port,
        root.path(),
        adapter("submit_poll_fetch"),
        limits(),
    );
    let job = submit(&jobs, Some(key));
    std::thread::scope(|scope| {
        let running = scope.spawn(|| run_next(&jobs));
        // The event: its record says it runs.
        let until = Instant::now() + Duration::from_secs(60);
        while record(root.path(), &job).is_none_or(|record| record.state != JobState::Running) {
            assert!(Instant::now() < until, "the job never ran");
            std::thread::yield_now();
        }
        let cancelled = ask(
            &jobs,
            RouteMethod::Delete,
            Some(&job),
            false,
            Some(key),
            b"",
        );
        assert_eq!(cancelled.document()["status"], "cancelled");
        running.join().unwrap();
    });
    assert!(!root.path().join("jobs").join(&job).exists());
}

#[test]
fn an_output_over_its_bound_leaves_no_file() {
    let large = engine(&["--job-output-bytes", "1024"]);
    let root = tempfile::tempdir().unwrap();
    let key = KeyId::generate();
    let tight = Limits {
        max_job_output_bytes: 1023,
        ..limits()
    };
    let jobs = router(large.port, root.path(), adapter("submit_poll_fetch"), tight);
    let job = submit(&jobs, Some(key));
    run_next(&jobs);
    let document = read(&jobs, &job, Some(key)).document();
    assert_eq!(document["status"], "failed");
    assert_eq!(document["error"]["code"], "OUTPUT_TOO_LARGE");
    let folder = root.path().join("jobs").join(&job);
    assert!(!folder.join("output").exists() && !folder.join("output.part").exists());
    content(&jobs, &job, Some(key)).refused("JOB_NOT_DONE", 409);

    // A job the engine says failed ends so.
    let failing = engine(&["--job-fails"]);
    let jobs = router(
        failing.port,
        root.path(),
        adapter("submit_poll_fetch"),
        limits(),
    );
    let job = submit(&jobs, Some(key));
    run_next(&jobs);
    let document = read(&jobs, &job, Some(key)).document();
    assert_eq!(document["error"]["code"], "ENGINE_FAILED");
}

#[test]
fn a_running_job_fails_when_the_server_starts_again() {
    let engine = engine(&[]);
    let root = tempfile::tempdir().unwrap();
    let key = KeyId::generate();
    let first = router(
        engine.port,
        root.path(),
        adapter("submit_poll_fetch"),
        limits(),
    );
    let job = submit(&first, Some(key));
    drop(first);
    // The server starts again over the same root: the job's engine ended with the last one.
    let again = router(
        engine.port,
        root.path(),
        adapter("submit_poll_fetch"),
        limits(),
    );
    let document = read(&again, &job, Some(key)).document();
    assert_eq!(document["status"], "failed");
    assert_eq!(document["error"]["code"], "ENGINE_RESTARTED");
    assert!(
        again.take_job().is_none(),
        "nothing of the last server runs"
    );
}

#[test]
fn an_ended_job_is_removed_after_its_ttl() {
    let engine = engine(&[]);
    let root = tempfile::tempdir().unwrap();
    let key = KeyId::generate();
    let jobs = router(
        engine.port,
        root.path(),
        adapter("submit_poll_fetch"),
        limits(),
    );
    let job = submit(&jobs, Some(key));
    run_next(&jobs);
    let finished = record(root.path(), &job).unwrap().finished.unwrap();
    let ttl = i64::try_from(limits().job_ttl.as_millis()).unwrap();
    let at = |offset: i64| {
        Timestamp::from_unix_millis(i64::try_from(finished.unix_millis()).unwrap() + offset)
            .unwrap()
    };
    // The clock is the test's.
    jobs.sweep_jobs(at(ttl - 1));
    assert!(record(root.path(), &job).is_some());
    jobs.sweep_jobs(at(ttl));
    assert!(record(root.path(), &job).is_none());
    read(&jobs, &job, Some(key)).refused("JOB_NOT_FOUND", 404);
}

#[test]
fn a_job_record_holds_no_word_of_the_prompt() {
    let engine = engine(&[]);
    let root = tempfile::tempdir().unwrap();
    let jobs = router(
        engine.port,
        root.path(),
        adapter("submit_poll_fetch"),
        limits(),
    );
    let job = submit(&jobs, Some(KeyId::generate()));
    run_next(&jobs);
    let text =
        std::fs::read_to_string(root.path().join("jobs").join(&job).join("job.json")).unwrap();
    for word in PROMPT.split(' ').filter(|word| word.len() > 2) {
        assert!(!text.contains(word), "job.json holds `{word}`: {text}");
    }
    assert!(!text.contains("seconds"));
}

#[test]
fn a_job_needs_a_store_and_an_engine_that_works_as_one() {
    let engine = engine(&[]);
    let root = tempfile::tempdir().unwrap();
    let body = br#"{"model":"model.video","prompt":"x"}"#;
    // A video's engine whose adapter is not a job's.
    let passthrough = router(engine.port, root.path(), adapter("passthrough"), limits());
    ask(&passthrough, RouteMethod::Post, None, false, None, body).refused("ADAPTER_INVALID", 503);
    // A router that keeps no jobs (a run's own endpoint) makes none.
    let none = Router::new(None, Arc::new(Fixed::default()), limits());
    ask(&none, RouteMethod::Post, None, false, None, body).refused("ADAPTER_NOT_BUILT", 503);
}
