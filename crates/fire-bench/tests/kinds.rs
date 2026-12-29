// SPDX-License-Identifier: Apache-2.0
//! The benchmark of every test kind through Fire's own endpoint (spec F06, D-F06-71,
//! D-F06-83 … D-F06-86; A-F06-45), with real processes and real connections.
//!
//! The engine is the stand-in engine, started by the test, which answers every route as its kind
//! of model would. The endpoint is the real one: the router, with a model of each slot, mounted
//! on the local API's server on a listener of the test's own, and a job store for the video. The
//! benchmark is a client of that address and of nothing else.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::cast_precision_loss,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)]

use std::collections::BTreeMap;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fire_bench::{Clip, Estimator, Inputs, Limits, Sizing, Through, benchmark};
use fire_router::keys::RunKey;
use fire_router::{Backend, BackendState, Backends, Router, Target};
use fire_server::{BuildInfo, DataPlane, NoEngines, Server, ServerConfig, ServerHandle};
use fire_standin_engine::{
    JOB_ID_AT, JOB_STATE_AT, JOBS_PATH, KEY_ENV, Listening, SERVED_PREFIX, binary,
};
use fire_state::{InitOptions, SecretValue};
use fire_types::bench::{Absent, TestRecord};
use fire_types::endpoint::{ActiveConfig, ActiveSlot, RequestTiming};
use fire_types::ids::KbRef;
use fire_types::kb::bench::{BenchProfile, TestKind};
use fire_types::{Channel, InstallScope, MachineId, RunId, SCHEMA_VERSION, ServiceId, Timestamp};
use serde_json::{Value, json};

const SECRET: &str = "the-engines-own-secret-of-this-test";
/// The prompt file: three paragraphs, the first the query of a rerank.
const PROMPT: &str = "A heron stood in the reeds.\n\nThe river ran past it.\n\nNothing moved.\n";

/// A stand-in engine of this test, on a port it bound itself, ended when it is dropped.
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
struct Fixed(Mutex<BTreeMap<ServiceId, Backend>>);

impl Backends for Fixed {
    fn lookup(&self, service: ServiceId) -> Option<Backend> {
        self.0.lock().unwrap().get(&service).cloned()
    }
}

/// The models of the endpoint: each slot's, with the route its model serves.
const MODELS: [(&str, &str, &str); 6] = [
    ("embeddings", "model.emb", "embeddings"),
    ("rerank", "model.rerank", "rerank"),
    ("stt", "model.stt", "audio_transcriptions"),
    ("tts", "model.tts", "audio_speech"),
    ("image", "model.image", "images_generations"),
    ("video", "model.video", "videos"),
];

struct Endpoint {
    root: tempfile::TempDir,
    server: ServerHandle,
    router: Arc<Router>,
    key: String,
}

impl Endpoint {
    fn through(&self, model: &'static str) -> Through<'_> {
        Through {
            port: self.server.port(),
            key: &self.key,
            model,
        }
    }

    /// The job folders left under the state root.
    fn jobs_left(&self) -> usize {
        std::fs::read_dir(self.root.path().join("jobs")).map_or(0, Iterator::count)
    }
}

fn endpoint(engine: &Engine) -> Endpoint {
    let root = tempfile::tempdir().unwrap();
    fire_state::init(
        root.path(),
        &InitOptions {
            scope: InstallScope::User,
            version: "0.0.0-test".to_owned(),
            channel: Channel::Edge,
        },
    )
    .unwrap();
    let backends = Fixed::default();
    let mut slots = Vec::new();
    for (slot, model, route) in MODELS {
        let service = ServiceId::generate();
        let job = route == "videos";
        let adapter = if job {
            json!({
                "kind": "submit_poll_fetch",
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
        } else {
            json!({ "kind": "passthrough", "routes": [route], "path_prefix": SERVED_PREFIX })
        };
        backends.0.lock().unwrap().insert(
            service,
            Backend {
                state: BackendState::Ready,
                target: Some(Target {
                    port: engine.port,
                    secret: Some(SecretValue::new(SECRET)),
                }),
                api: serde_json::from_value(json!({
                    "adapter": adapter["kind"], "routes": [route], "auth": "bearer"
                }))
                .unwrap(),
                adapter: Some(serde_json::from_value(adapter).unwrap()),
            },
        );
        slots.push(ActiveSlot {
            slot: slot.to_owned(),
            engine: KbRef::from("engine.standin"),
            model: KbRef::from(model),
            artifact: KbRef::from("artifact.standin-model"),
            service_id: service,
            context: None,
            sequences: 1,
            resident: true,
            knobs: fire_types::tuning::Configuration::new(),
        });
    }
    let active = ActiveConfig {
        schema_version: SCHEMA_VERSION,
        machine_id: MachineId::generate(),
        run_id: RunId::generate(),
        kb_release: 7,
        at: Timestamp::now(),
        slots,
        devices: Vec::new(),
        residency: None,
    };
    let router = Arc::new(
        Router::new(
            Some(active),
            Arc::new(backends),
            fire_router::Limits {
                job_poll: Duration::from_millis(10),
                job_poll_max: Duration::from_millis(20),
                ..fire_router::Limits::default()
            },
        )
        .with_jobs(root.path()),
    );
    let run = RunKey::new().unwrap();
    let key = run.text().expose().to_owned();
    let server = Server::bind(ServerConfig {
        root: root.path().to_path_buf(),
        port: 0,
        build: BuildInfo {
            version: "0.0.0-test".to_owned(),
            commit: "unknown".to_owned(),
            target: "test".to_owned(),
            profile: "debug".to_owned(),
            channel: Channel::Edge,
        },
        limits: fire_server::Limits::default(),
        log: None,
    })
    .unwrap()
    .with_data_plane(DataPlane {
        router: Arc::clone(&router),
        run_key: Some(run),
        engines: Arc::new(NoEngines),
    })
    .spawn()
    .unwrap();
    Endpoint {
        root,
        server,
        router,
        key,
    }
}

/// A profile of `slot` with `tests`, two repetitions after one warm-up.
fn profile(slot: &str, tests: Value, request: Value) -> BenchProfile {
    serde_json::from_value(json!({
        "id": format!("bench.{slot}-made-up"),
        "slot": slot,
        "inputs": { "prompts": ["files/bench/prompts/made-up.txt"] },
        "tests": tests,
        "repetitions": 2,
        "warmup": 1,
        "request": request,
        "sources": [{ "url": "https://example.org/a-table", "read": "2026-11-17" }],
        "reviewed": "2026-11-17"
    }))
    .unwrap()
}

/// A recording of eleven seconds, as the release's pin states it: its bytes are not looked at by
/// the stand-in engine.
const RECORDING: &[u8] = b"RIFF\x24\0\0\0WAVEnot the samples of a real recording";

fn inputs(seconds: Option<f64>) -> Inputs<'static> {
    Inputs {
        sizing: Sizing {
            prompt: PROMPT,
            estimator: Estimator::named("chars-div-4"),
        },
        clip: Some(Clip {
            name: "speech-en.wav",
            bytes: RECORDING,
            seconds,
        }),
        request: BTreeMap::new(),
        size: Some("512x512".to_owned()),
    }
}

fn run(
    endpoint: &Endpoint,
    model: &'static str,
    profile: &BenchProfile,
    inputs: &Inputs<'_>,
    limits: &Limits,
) -> Vec<TestRecord> {
    let router = Arc::clone(&endpoint.router);
    let timings = move || -> Vec<RequestTiming> { router.timings() };
    benchmark(&endpoint.through(model), profile, inputs, &timings, limits)
}

/// The middle of a test's figures, as the row states it.
fn row_figure(profile: &BenchProfile, tests: Vec<TestRecord>, kind: TestKind) -> Option<f64> {
    let load: fire_types::measure::LoadSample = serde_json::from_value(json!({
        "at": "2026-11-17T10:00:00Z", "window_ms": 1000, "logical_processors": 4,
        "cpu_busy_percent": 10.0, "cpu_other_percent": 2.0
    }))
    .unwrap();
    let subject = fire_bench::Subject {
        machine_id: MachineId::generate(),
        run_id: None,
        service_id: ServiceId::generate(),
        hardware: Ok(serde_json::from_value(json!({
            "fingerprint": "0123456789abcdef", "class": "cpu.small",
            "os": { "family": "windows", "version": "10" },
            "cpu": { "model": "A processor", "cores_performance": 4, "cores_efficiency": 0 },
            "memory": { "total_gib": 32.0, "type": "ddr4" }, "gpus": []
        }))
        .unwrap()),
        engine: serde_json::from_value(
            json!({ "id": "engine.standin", "build": "0.0.0", "backend": "cpu" }),
        )
        .unwrap(),
        model: serde_json::from_value(
            json!({ "id": "model.x", "artifact": "artifact.x", "sha256": "0".repeat(64) }),
        )
        .unwrap(),
        placement: None,
        on_ac: Some(true),
        thermal_throttle: Some(false),
        estimate: None,
        licence: String::new(),
        engines_beside: Some(2),
        kb: None,
        knobs: Some([("threads".to_owned(), serde_json::json!(3))].into()),
        drafting: Some(fire_types::service::Drafting {
            method: "draft-model".to_owned(),
            drafter: None,
        }),
    };
    let record = fire_bench::record(profile, tests, load, None, &subject);
    assert_eq!(record.machine_id, Some(subject.machine_id));
    assert!(record.run_id.is_none());
    // How tokens were drafted is said beside the row (spec F06, D-F06-114).
    assert_eq!(record.drafting, subject.drafting);
    let row = record.row.as_ref()?;
    assert_eq!(row.conditions.engines_beside, Some(2));
    // A knob changed while it was measured is said (spec F06, D-F06-111).
    assert_eq!(
        row.conditions.knobs,
        Some([("threads".to_owned(), serde_json::json!(3))].into())
    );
    let measured = row
        .measurements
        .iter()
        .find(|measurement| measurement.test == kind)?;
    let figure = match kind {
        TestKind::EmbTps => measured.tps,
        TestKind::TtsTtfaMs => measured.ms,
        _ => measured.value,
    };
    assert_eq!(figure, fire_bench::figure(&record, kind));
    figure
}

#[test]
#[allow(clippy::too_many_lines)]
fn every_test_kind_is_measured_through_the_endpoint_from_its_own_source() {
    let engine = engine(&["--job-polls", "2"]);
    let endpoint = endpoint(&engine);
    let limits = Limits::default();
    let given = inputs(Some(11.0));

    // An embedding: the engine's own count of the prompt over the whole answer's time.
    let embedding = profile(
        "embeddings",
        json!([{ "test": "load" }, { "test": "emb_tps" }]),
        json!({}),
    );
    let tests = run(&endpoint, "model.emb", &embedding, &given, &limits);
    assert_eq!(tests[0].absent, Some(Absent::NotARequest));
    assert_eq!(tests[1].absent, None, "{:?}", tests[1]);
    assert_eq!(tests[1].samples.len(), 2);
    for sample in &tests[1].samples {
        assert_eq!(sample.status, Some(200));
        assert_eq!(sample.prompt_tokens, Some(4), "the engine's own count");
        assert!(sample.answer_us.is_some_and(|us| us > 0));
    }
    let tps = row_figure(&embedding, tests.clone(), TestKind::EmbTps).unwrap();
    let slowest = tests[1].samples.iter().filter_map(|s| s.answer_us).max();
    assert!(tps >= 4.0 * 1e6 / slowest.unwrap() as f64, "{tps}");

    // A rerank: the same figure, on its own route.
    let rerank = profile("rerank", json!([{ "test": "emb_tps" }]), json!({}));
    let tests = run(&endpoint, "model.rerank", &rerank, &given, &limits);
    assert_eq!(tests[0].absent, None, "{:?}", tests[0]);
    assert!(row_figure(&rerank, tests, TestKind::EmbTps).is_some());

    // A transcription: the time over the clip's length as the release states it.
    let stt = profile(
        "stt",
        json!([{ "test": "asr_rtf" }]),
        json!({ "response_format": "json" }),
    );
    let tests = run(&endpoint, "model.stt", &stt, &given, &limits);
    assert_eq!(tests[0].absent, None, "{:?}", tests[0]);
    assert_eq!(tests[0].clip_ms, Some(11_000));
    let rtf = row_figure(&stt, tests.clone(), TestKind::AsrRtf).unwrap();
    let times: Vec<f64> = tests[0]
        .samples
        .iter()
        .map(|sample| sample.answer_us.unwrap() as f64 / 1e6 / 11.0)
        .collect();
    // The middle of two repetitions is their mean.
    let expected = f64::midpoint(times[0], times[1]);
    assert!((rtf - expected).abs() < 1e-9, "{rtf} {times:?}");

    // Speech: the time over the answer's own length, from its WAV header — a thousand samples at
    // 16 kHz — and the time to its first byte.
    let tts = profile(
        "tts",
        json!([{ "test": "tts_ttfa_ms" }, { "test": "tts_rtf" }]),
        json!({ "response_format": "wav" }),
    );
    let tests = run(&endpoint, "model.tts", &tts, &given, &limits);
    assert_eq!(
        (tests[0].absent, tests[1].absent),
        (None, None),
        "{tests:?}"
    );
    assert!(
        tests[1]
            .samples
            .iter()
            .all(|sample| sample.audio_us == Some(62_500))
    );
    assert!(row_figure(&tts, tests.clone(), TestKind::TtsRtf).is_some_and(|rtf| rtf > 0.0));
    assert!(row_figure(&tts, tests, TestKind::TtsTtfaMs).is_some());

    // An image: its time in seconds.
    let image = profile("image", json!([{ "test": "img_s" }]), json!({ "n": 1 }));
    let tests = run(&endpoint, "model.image", &image, &given, &limits);
    assert_eq!(tests[0].absent, None, "{:?}", tests[0]);
    assert!(row_figure(&image, tests, TestKind::ImgS).is_some_and(|seconds| seconds > 0.0));

    // A video: a job, from its submit to the reading that says it is done; every job the test
    // made is deleted, so no output stays on disk.
    let video = profile("video", json!([{ "test": "vid_s" }]), json!({}));
    let tests = run(&endpoint, "model.video", &video, &given, &limits);
    assert_eq!(tests[0].absent, None, "{:?}", tests[0]);
    assert!(row_figure(&video, tests, TestKind::VidS).is_some_and(|seconds| seconds > 0.0));
    assert_eq!(endpoint.jobs_left(), 0, "every job made was deleted");

    // A kind outside the slot's column is no test this build makes for it.
    let wrong = profile(
        "image",
        json!([{ "test": "tg", "tokens": 3 }, { "test": "asr_rtf" }]),
        json!({}),
    );
    let tests = run(&endpoint, "model.image", &wrong, &given, &limits);
    assert!(
        tests
            .iter()
            .all(|test| test.absent == Some(Absent::TestNotBuilt))
    );
}

#[test]
fn without_its_source_a_figure_is_absent_with_its_reason() {
    // An engine that states no count, and one that answers speech with what it was sent.
    let quiet = engine(&["--no-usage"]);
    let endpoint_of_quiet = endpoint(&quiet);
    let limits = Limits::default();
    let embedding = profile("embeddings", json!([{ "test": "emb_tps" }]), json!({}));
    let tests = run(
        &endpoint_of_quiet,
        "model.emb",
        &embedding,
        &inputs(Some(11.0)),
        &limits,
    );
    assert_eq!(tests[0].absent, Some(Absent::NoUsage));

    // A recording whose length the release does not state.
    let stt = profile("stt", json!([{ "test": "asr_rtf" }]), json!({}));
    let tests = run(
        &endpoint_of_quiet,
        "model.stt",
        &stt,
        &inputs(None),
        &limits,
    );
    assert_eq!(tests[0].absent, Some(Absent::NoDuration));
    assert!(tests[0].samples.iter().all(|s| s.status == Some(200)));

    // No recording at all: nothing is sent. The two runs above sent three requests each (a
    // warm-up and two repetitions), and the router records a request's timing once its answer
    // has gone out — after the client may have read it. Their six timings are waited for, so
    // that a late one is not counted against the run below.
    let deadline = Instant::now() + Duration::from_secs(30);
    while endpoint_of_quiet.router.timings().len() < 6 {
        assert!(Instant::now() < deadline, "the six timings never arrived");
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut none = inputs(Some(11.0));
    none.clip = None;
    let sent = endpoint_of_quiet.router.timings().len();
    let tests = run(&endpoint_of_quiet, "model.stt", &stt, &none, &limits);
    assert_eq!(tests[0].absent, Some(Absent::NoInput));
    assert_eq!(endpoint_of_quiet.router.timings().len(), sent);

    // An answer that is not WAV has no length to divide by.
    let echo = engine(&["--echo"]);
    let endpoint_of_echo = endpoint(&echo);
    let tts = profile("tts", json!([{ "test": "tts_rtf" }]), json!({}));
    let tests = run(
        &endpoint_of_echo,
        "model.tts",
        &tts,
        &inputs(Some(11.0)),
        &limits,
    );
    assert_eq!(tests[0].absent, Some(Absent::NoDuration));
}

#[test]
fn a_video_job_past_its_bound_is_cut_and_deleted() {
    // A job that is never done.
    let engine = engine(&["--job-polls", "1000000"]);
    let endpoint = endpoint(&engine);
    let short = Limits {
        total_job: Duration::from_millis(600),
        ..Limits::default()
    };
    let video = profile("video", json!([{ "test": "vid_s" }]), json!({}));
    let began = Instant::now();
    let tests = run(
        &endpoint,
        "model.video",
        &video,
        &inputs(Some(11.0)),
        &short,
    );
    assert_eq!(tests[0].absent, Some(Absent::Cut));
    // The first cut repetition ends the test.
    assert_eq!(tests[0].samples.len(), 1);
    assert!(began.elapsed() < Duration::from_secs(60));
    assert_eq!(endpoint.jobs_left(), 0, "a job that was cut is deleted too");
}
