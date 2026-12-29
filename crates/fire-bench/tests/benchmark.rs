// SPDX-License-Identifier: Apache-2.0
//! A benchmark through Fire's own endpoint (spec F06, D-F06-28, D-F06-29, D-F06-33,
//! D-F06-34; A-F06-23), with real processes and real connections.
//!
//! The engine is the stand-in engine, started by the test on `127.0.0.1` and ended through
//! the handle the test holds. The endpoint is the real one: the router, mounted on the local
//! API's server, on a listener of the test's own, opened by a key made in memory as a run
//! makes one. The benchmark is a client of that address and of nothing else.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::print_stdout,
    clippy::cast_precision_loss
)]

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpStream};
use std::path::Path;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use fire_bench::{Estimator, Inputs, Limits, Sizing, Subject, Through, append, benchmark, record};
use fire_router::keys::RunKey;
use fire_router::{Backend, BackendState, Backends, Router, Target};
use fire_server::{BuildInfo, DataPlane, NoEngines, Server, ServerConfig, ServerHandle};
use fire_standin_engine::{KEY_ENV, Listening, SERVED_PREFIX, binary};
use fire_state::{InitOptions, RecordFile, RelPath, SecretValue, StateDir, StateLock, layout};
use fire_types::bench::{Absent, BenchRecord, Held, NoRowCode};
use fire_types::endpoint::{ActiveConfig, ActiveSlot};
use fire_types::ids::KbRef;
use fire_types::kb::bench::{BenchProfile, PromptSizing, TestKind};
use fire_types::measure::LoadSample;
use fire_types::{Channel, InstallScope, MachineId, RunId, SCHEMA_VERSION, ServiceId, Timestamp};
use serde_json::json;

const SECRET: &str = "the-engines-own-secret-of-this-test";
const MODEL: &str = "model.one";
/// A sentence that is in the prompt file of this test and nowhere else.
const SENTENCE: &str = "the heron of the benchmark stood in the reeds";

// ── the stand-in engine, started by the test ─────────────────────────────────

/// A stand-in engine of this test, on a port it bound itself, ended when it is dropped.
struct Engine {
    _process: Listening,
    port: u16,
}

/// Starts the stand-in engine. Its readiness is an event the test waits for: the line in
/// which it names the port it holds (`Listening`), never a port the test chose and gave up.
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

// ── the endpoint: the router on the server, on a listener of the test's own ──

#[derive(Default)]
struct Fixed(Mutex<BTreeMap<ServiceId, Backend>>);

impl Backends for Fixed {
    fn lookup(&self, service: ServiceId) -> Option<Backend> {
        self.0.lock().unwrap().get(&service).cloned()
    }
}

struct Endpoint {
    machine_id: MachineId,
    root: tempfile::TempDir,
    server: ServerHandle,
    router: Arc<Router>,
    key: String,
    service: ServiceId,
}

fn endpoint(engine: &Engine) -> Endpoint {
    let root = tempfile::tempdir().unwrap();
    let init = fire_state::init(
        root.path(),
        &InitOptions {
            scope: InstallScope::User,
            version: "0.0.0-test".to_owned(),
            channel: Channel::Edge,
        },
    )
    .unwrap();
    let service = ServiceId::generate();
    let backends = Fixed::default();
    backends.0.lock().unwrap().insert(
        service,
        Backend {
            state: BackendState::Ready,
            target: Some(Target {
                port: engine.port,
                secret: Some(SecretValue::new(SECRET)),
            }),
            api: serde_json::from_value(json!(
                { "adapter": "passthrough", "routes": ["chat", "completions"], "auth": "bearer" }
            ))
            .unwrap(),
            adapter: Some(
                serde_json::from_value(json!({
                    "kind": "passthrough", "routes": ["chat", "completions"],
                    "path_prefix": SERVED_PREFIX
                }))
                .unwrap(),
            ),
        },
    );
    let active = ActiveConfig {
        schema_version: SCHEMA_VERSION,
        machine_id: init.install.machine_id,
        run_id: RunId::generate(),
        kb_release: 7,
        at: Timestamp::now(),
        slots: vec![ActiveSlot {
            slot: "text".to_owned(),
            engine: KbRef::from("engine.standin"),
            model: KbRef::from(MODEL),
            artifact: KbRef::from("artifact.standin-model"),
            service_id: service,
            context: Some(4096),
            sequences: 1,
            resident: true,
            knobs: fire_types::tuning::Configuration::new(),
        }],
        devices: Vec::new(),
        residency: None,
    };
    let router = Arc::new(Router::new(
        Some(active),
        Arc::new(backends),
        fire_router::Limits::default(),
    ));
    // The key a run makes for itself: in memory, in no file.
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
        machine_id: init.install.machine_id,
        root,
        server,
        router,
        key,
        service,
    }
}

// ── what a release would give, and what a run would state ────────────────────

/// A profile as a compiled release carries one, with made-up sizes.
fn profile() -> BenchProfile {
    serde_json::from_value(json!({
        "id": "bench.made-up",
        "slot": "text",
        "inputs": { "prompts": ["files/bench/prompts/made-up.txt"] },
        "tests": [
            { "test": "load" },
            { "test": "ttft", "prompt_tokens": 8 },
            { "test": "pp", "tokens": 16, "depth": 0 },
            { "test": "tg", "tokens": 3, "depth": 0 }
        ],
        "repetitions": 3,
        "warmup": 1,
        "require": { "all": [
            { "fact": "power.ac_online", "eq": true },
            { "fact": "load.cpu_other_percent", "lte": 20.0 }
        ] },
        "sources": [{ "url": "https://example.org/a-table", "read": "2026-11-14" }],
        "reviewed": "2026-11-14"
    }))
    .unwrap()
}

fn prompt_file() -> String {
    format!(
        "In the morning {SENTENCE}, and nothing else moved for a long while.\n\nA second paragraph.\n"
    )
}

/// The load the machine was under, as a caller's sampler would give it: figures the test
/// states, so that what the profile requires of them can be seen to be judged.
fn load(cpu_other_percent: Option<f64>) -> LoadSample {
    let mut sample = json!({
        "at": "2026-11-14T10:00:00Z",
        "window_ms": 1800,
        "logical_processors": 4,
        "memory_total_bytes": 34_359_738_368_u64,
        "memory_available_bytes": 17_179_869_184_u64
    });
    if let Some(other) = cpu_other_percent {
        sample["cpu_busy_percent"] = json!(other + 20.0);
        sample["cpu_other_percent"] = json!(other);
    }
    serde_json::from_value(sample).unwrap()
}

fn subject(endpoint: &Endpoint) -> Subject {
    Subject {
        machine_id: endpoint.machine_id,
        run_id: Some(RunId::generate()),
        service_id: endpoint.service,
        hardware: Ok(serde_json::from_value(json!({
            "fingerprint": "0123456789abcdef",
            "class": "cpu.small",
            "os": { "family": "linux", "version": "6.8" },
            "cpu": { "model": "A processor", "cores_performance": 4, "cores_efficiency": 0 },
            "memory": { "total_gib": 32.0, "type": "ddr4" },
            "gpus": []
        }))
        .unwrap()),
        engine: serde_json::from_value(json!(
            { "id": "engine.standin", "build": "0.0.0", "backend": "cpu", "context": 4096,
              "sequences": 1 }
        ))
        .unwrap(),
        model: serde_json::from_value(json!(
            { "id": MODEL, "artifact": "artifact.standin-model", "sha256": "0".repeat(64) }
        ))
        .unwrap(),
        placement: None,
        on_ac: Some(true),
        thermal_throttle: Some(false),
        estimate: Some(serde_json::from_value(json!({ "tg_d0": 9.5, "level": "prior" })).unwrap()),
        licence: "CC0-1.0".to_owned(),
        engines_beside: Some(0),
        kb: None,
        knobs: None,
        drafting: None,
    }
}

fn run(endpoint: &Endpoint, key: &str) -> Vec<fire_types::bench::TestRecord> {
    let file = prompt_file();
    let router = Arc::clone(&endpoint.router);
    benchmark(
        &Through {
            port: endpoint.server.port(),
            key,
            model: MODEL,
        },
        &profile(),
        &Inputs::of_prompt(Sizing {
            prompt: &file,
            estimator: Estimator::named("chars-div-4"),
        }),
        &move || router.timings(),
        &Limits::default(),
    )
}

fn run_within(
    endpoint: &Endpoint,
    key: &str,
    limits: &Limits,
) -> Vec<fire_types::bench::TestRecord> {
    let file = prompt_file();
    let router = Arc::clone(&endpoint.router);
    benchmark(
        &Through {
            port: endpoint.server.port(),
            key,
            model: MODEL,
        },
        &profile(),
        &Inputs::of_prompt(Sizing {
            prompt: &file,
            estimator: Estimator::named("chars-div-4"),
        }),
        &move || router.timings(),
        limits,
    )
}

fn results(root: &Path) -> Vec<BenchRecord> {
    let dir = StateDir::new(root);
    RecordFile::new(&dir, RelPath::new(layout::files::BENCH_RESULTS).unwrap())
        .read::<BenchRecord>()
        .unwrap()
        .0
}

/// Every file under `dir`, with its bytes as text.
fn files_under(dir: &Path, found: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files_under(&path, found);
        } else {
            let bytes = std::fs::read(&path).unwrap();
            found.push((
                path.display().to_string(),
                String::from_utf8_lossy(&bytes).into_owned(),
            ));
        }
    }
}

// ── the tests ────────────────────────────────────────────────────────────────

#[test]
#[allow(clippy::too_many_lines)]
fn a_benchmark_is_measured_at_the_client_counted_by_the_engine_and_recorded() {
    // An engine that sends its answer piece by piece, with a pause between the pieces: a
    // second from its first event to its last, so that a client kept waiting on a crowded
    // runner still sees the pieces apart and has a stream to time (D-F06-50).
    let engine = engine(&["--stream-gap-ms", "250"]);
    let endpoint = endpoint(&engine);
    let tests = run(&endpoint, &endpoint.key);

    // One record per test of the profile, in its order.
    let kinds: Vec<TestKind> = tests.iter().map(|test| test.test).collect();
    assert_eq!(
        kinds,
        [TestKind::Load, TestKind::Ttft, TestKind::Pp, TestKind::Tg]
    );
    // The time to load is the start's: this test is no request.
    assert_eq!(tests[0].absent, Some(Absent::NotARequest));
    assert_eq!(tests[0].samples.len(), 0);
    // Three requests each, after one that was not measured: twelve reached the endpoint.
    assert_eq!(endpoint.router.timings().len(), 12);
    for test in &tests[1..] {
        assert_eq!(test.samples.len(), 3, "{test:?}");
        assert_eq!(test.absent, None, "{test:?}");
        for sample in &test.samples {
            assert_eq!(sample.status, Some(200));
            // Measured at the client.
            assert!(sample.first_byte_ms.is_some() && sample.stream_ms.is_some());
            // Counted by the engine: its own `usage`, not the profile's sizes.
            assert_eq!(
                (sample.prompt_tokens, sample.completion_tokens),
                (Some(4), Some(3))
            );
            // Timed by the server: Fire's share, beside the client's times.
            let server = sample.server.expect("the endpoint timed the request");
            assert_eq!(server.in_flight, 0);
            assert!(server.upstream_first_byte_ms.is_some());
        }
    }
    // What was asked, and that the length sent was an estimate where one was asked for.
    assert_eq!(
        (tests[1].asked_tokens, tests[1].sent_is_estimate),
        (Some(8), true)
    );
    assert_eq!(
        (tests[2].asked_tokens, tests[2].sent_is_estimate),
        (Some(16), true)
    );
    assert_eq!(
        (tests[3].asked_tokens, tests[3].sent_is_estimate),
        (Some(3), false)
    );
    // The answer came in pieces, so there is a time to divide the engine's count by.
    assert!(
        tests[3]
            .samples
            .iter()
            .all(|sample| sample.stream_ms > Some(0))
    );

    // The record: a quiet machine on mains power, as the profile requires.
    let lock = StateLock::acquire(endpoint.root.path(), "test", "0.0.0").unwrap();
    let dir = StateDir::new(endpoint.root.path());
    let stated = subject(&endpoint);
    let quiet = record(&profile(), tests.clone(), load(Some(3.5)), None, &stated);
    assert_eq!(quiet.require.held, Held::Held);
    assert_eq!(quiet.no_row, None);
    let row = quiet.row.as_ref().expect("a row can be stated");
    assert_eq!(row.profile, "bench.made-up");
    assert_eq!(row.conditions.on_ac, Some(true));
    assert_eq!(row.conditions.cpu_other_percent, Some(3.5));
    assert_eq!(row.conditions.memory_available_gib, Some(16.0));
    assert_eq!(row.conditions.load_window_ms, Some(1800));
    assert_eq!(row.conditions.require_held, Some(true));
    assert_eq!(row.estimate_at_time.unwrap().tg_d0, Some(9.5));
    // No start was measured here, so the row has no figure for the load; the other three.
    let measured: Vec<TestKind> = row.measurements.iter().map(|one| one.test).collect();
    assert_eq!(measured, [TestKind::Ttft, TestKind::Pp, TestKind::Tg]);
    let (ttft, pp, tg) = (
        &row.measurements[0],
        &row.measurements[1],
        &row.measurements[2],
    );
    assert!(ttft.ms.is_some() && ttft.std.is_some() && ttft.tps.is_none());
    // What the profile asked stays what it asked; the engine's own count sits beside it.
    assert_eq!((pp.tokens, pp.engine_prompt_tokens), (Some(16), Some(4)));
    assert_eq!(pp.prompt_sizing, Some(PromptSizing::Estimate));
    assert!(pp.tps.is_some_and(|tps| tps > 0.0));
    assert_eq!((tg.tokens, tg.engine_completion_tokens), (Some(3), Some(3)));
    // Three tokens, as the engine counted them, over the time the client measured.
    let slowest = tests[3]
        .samples
        .iter()
        .filter_map(|sample| sample.stream_ms)
        .max()
        .unwrap();
    let fastest = tests[3]
        .samples
        .iter()
        .filter_map(|sample| sample.stream_ms)
        .min()
        .unwrap();
    let tps = tg.tps.unwrap();
    assert!(
        tps >= 3000.0 / slowest as f64 && tps <= 3000.0 / fastest as f64,
        "{tps}"
    );
    assert_eq!((tg.in_flight, tg.queued_ms), (Some(0), Some(0.0)));
    append(&dir, &lock, &quiet).unwrap();

    // The same figures on a machine that was doing something else: kept, and marked.
    let loaded = record(&profile(), tests.clone(), load(Some(55.0)), None, &stated);
    assert_eq!(loaded.require.held, Held::NotMet);
    assert_eq!(
        loaded.row.as_ref().unwrap().conditions.require_held,
        Some(false)
    );
    append(&dir, &lock, &loaded).unwrap();

    // A machine that cannot say whether it is on mains power: the requirement cannot be
    // judged, and the row states the condition as not known — never as `false`.
    let unknown = record(
        &profile(),
        tests.clone(),
        load(Some(3.5)),
        None,
        &Subject {
            on_ac: None,
            ..stated.clone()
        },
    );
    assert_eq!(unknown.require.held, Held::Unknown);
    assert_eq!(unknown.require.unknown, ["power.ac_online"]);
    let written = serde_json::to_value(unknown.row.as_ref().unwrap()).unwrap();
    assert_eq!(written["conditions"]["on_ac"], serde_json::Value::Null);
    assert!(written["conditions"].get("require_held").is_none());
    append(&dir, &lock, &unknown).unwrap();

    // A load whose processor share could not be read is not a quiet machine either.
    let unread = record(&profile(), tests.clone(), load(None), None, &stated);
    assert_eq!(unread.require.held, Held::Unknown);
    assert_eq!(unread.require.unknown, ["load.cpu_other_percent"]);

    // A machine nobody stated: the measurements are kept, and no row is.
    let nobody = record(
        &profile(),
        tests,
        load(Some(3.5)),
        None,
        &Subject {
            hardware: Err(fire_types::bench::NoRow {
                code: NoRowCode::HardwareNotStated,
                fact: Some("summary.hardware_class".to_owned()),
            }),
            ..stated
        },
    );
    assert_eq!(nobody.row, None);
    assert_eq!(
        nobody.no_row.as_ref().unwrap().code,
        NoRowCode::HardwareNotStated
    );
    append(&dir, &lock, &nobody).unwrap();
    drop(lock);

    // The file holds what was added, in order, one line each. A figure with a fraction may
    // come back from its text one last digit away, so the records are compared by what is
    // whole in them: the times, the counts, the answers and the rows' ids.
    let read = results(endpoint.root.path());
    assert!(
        read.iter()
            .all(|r| r.machine_id == Some(endpoint.machine_id))
    );
    let written = [quiet.clone(), loaded, unknown, nobody];
    assert_eq!(read.len(), written.len());
    for (read, written) in read.iter().zip(&written) {
        assert_eq!(read.at, written.at);
        assert_eq!(read.tests, written.tests);
        assert_eq!(read.require, written.require);
        assert_eq!(read.no_row, written.no_row);
        assert_eq!(
            read.row.as_ref().map(|row| &row.row_id),
            written.row.as_ref().map(|row| &row.row_id)
        );
        assert_eq!(
            read.row.as_ref().map(|row| row.measurements.len()),
            written.row.as_ref().map(|row| row.measurements.len())
        );
    }
    let text = std::fs::read_to_string(endpoint.root.path().join("bench/results.jsonl")).unwrap();
    assert_eq!(text.lines().count(), 4);
    // Shown with `--nocapture`: a record as a benchmark of this test wrote it.
    println!("{}", serde_json::to_string(&quiet).unwrap());

    // No word of the prompt or of the answer is in any file under the state root, nor the
    // key, nor the engine's secret.
    endpoint.server.stop();
    let mut files = Vec::new();
    files_under(endpoint.root.path(), &mut files);
    assert!(
        files
            .iter()
            .any(|(name, _)| name.ends_with("results.jsonl"))
    );
    for (name, text) in &files {
        for hidden in [
            SENTENCE,
            "heron",
            "\"token\"",
            "two",
            endpoint.key.as_str(),
            SECRET,
        ] {
            assert!(!text.contains(hidden), "`{name}` holds `{hidden}`");
        }
    }
}

#[test]
fn an_engine_that_states_no_count_gives_no_speed_and_says_why() {
    let engine = engine(&["--stream-gap-ms", "30", "--no-usage"]);
    let endpoint = endpoint(&engine);
    let tests = run(&endpoint, &endpoint.key);

    // The requests were answered; what cannot be worked out is absent, with the reason.
    assert_eq!(tests[1].absent, None, "a time needs no count");
    assert_eq!(tests[2].absent, Some(Absent::NoUsage));
    assert_eq!(tests[3].absent, Some(Absent::NoUsage));
    for sample in tests[1..].iter().flat_map(|test| &test.samples) {
        assert_eq!(sample.status, Some(200));
        assert_eq!(
            (sample.prompt_tokens, sample.completion_tokens),
            (None, None)
        );
        assert!(sample.first_byte_ms.is_some());
    }
    let made = record(
        &profile(),
        tests,
        load(Some(3.5)),
        None,
        &subject(&endpoint),
    );
    let row = made
        .row
        .expect("the time to the first token is still a figure");
    // One measurement: no speed was estimated in silence, and none counted from events.
    assert_eq!(row.measurements.len(), 1);
    assert_eq!(row.measurements[0].test, TestKind::Ttft);
    assert_eq!(row.measurements[0].engine_prompt_tokens, None);
    assert!(row.measurements.iter().all(|one| one.tps.is_none()));
}

#[test]
fn a_request_the_endpoint_refuses_is_a_sample_with_no_figure() {
    let engine = engine(&[]);
    let endpoint = endpoint(&engine);
    // A key that opens nothing: every request comes back as the endpoint's refusal.
    let tests = run(&endpoint, "fire_key_not-this-runs");
    for test in &tests[1..] {
        assert_eq!(test.absent, Some(Absent::RequestFailed), "{test:?}");
        assert!(test.samples.iter().all(|sample| sample.status == Some(401)));
        assert!(
            test.samples
                .iter()
                .all(|sample| sample.prompt_tokens.is_none())
        );
    }
    let made = record(
        &profile(),
        tests,
        load(Some(3.5)),
        None,
        &subject(&endpoint),
    );
    assert_eq!(made.row, None);
    assert_eq!(made.no_row.unwrap().code, NoRowCode::NothingMeasured);
    // Nothing reached the engine, so the endpoint timed nothing as served.
    assert!(
        endpoint
            .router
            .timings()
            .iter()
            .all(|timing| timing.status != 200)
    );
}

// ── the view's fixtures ──────────────────────────────────────────────────────

/// Where the view keeps what this test makes for it.
fn view_fixtures() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../apps/web/testdata/measured")
}

/// One trial of the fixture's tuning: a stand-in engine started with the knob's gap between the
/// pieces of its answers, benchmarked through a fresh endpoint and recorded under `run_id`.
struct StandinTrials {
    run_id: RunId,
    root: tempfile::TempDir,
    records: Vec<BenchRecord>,
}

impl fire_bench::Trials for StandinTrials {
    fn trial(
        &mut self,
        configuration: &fire_types::tuning::Configuration,
        budget: &fire_bench::Budget<'_>,
    ) -> fire_bench::Trial {
        let gap = configuration["gap_ms"].as_u64().unwrap();
        if gap == 0 {
            // A configuration the engine does not survive: it ends while it loads, as a real
            // start that fails does.
            let mut child = Command::new(binary())
                .args([
                    "--port",
                    "1",
                    "--load-ms",
                    "50",
                    "--exit-while-loading",
                    "7",
                ])
                .env(KEY_ENV, SECRET)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .unwrap();
            let _ = child.wait();
            return fire_bench::Trial::Failed("EXITED_BEFORE_READY".to_owned());
        }
        let engine = engine(&["--stream-gap-ms", &gap.to_string()]);
        let endpoint = endpoint(&engine);
        let tests = run(&endpoint, &endpoint.key);
        let mut stated = subject(&endpoint);
        stated.run_id = Some(self.run_id);
        let made = record(&profile(), tests, load(Some(4.0)), None, &stated);
        let value = made
            .row
            .as_ref()
            .and_then(|row| row.measurements.iter().find(|one| one.test == TestKind::Tg))
            .and_then(|tg| tg.tps);
        let record_id = made.record_id.clone();
        let held = made.require.held == Held::Held;
        let lock = StateLock::acquire(self.root.path(), "test", "0.0.0").unwrap();
        append(&StateDir::new(self.root.path()), &lock, &made).unwrap();
        self.records.push(made);
        if budget.over() {
            return fire_bench::Trial::Cut {
                value: None,
                load: Some(load(Some(4.0))),
            };
        }
        fire_bench::Trial::Measured {
            value,
            load: load(Some(4.0)),
            require_held: Some(held),
            record_id: Some(record_id),
        }
    }

    fn settle(&mut self, _configuration: &fire_types::tuning::Configuration) {}
}

/// A clock that moves forty seconds each time it is read, so that the fixture's box ends in the
/// middle of a trial whatever this machine's speed.
struct MinutePerTrial(std::cell::Cell<u64>);

impl fire_bench::Clock for MinutePerTrial {
    fn elapsed(&self) -> Duration {
        let ticks = self.0.get();
        self.0.set(ticks + 1);
        // The loop reads the clock before a trial and around it, and a trial once inside:
        // forty seconds a read puts the third configuration past a box of five minutes.
        Duration::from_secs(ticks * 40)
    }
}

/// Makes the view's measurement fixtures, when asked: `FIRE_UPDATE_VIEW_FIXTURES=1`. The
/// benchmark records are real benchmarks of the stand-in engine through the real endpoint; the
/// tuning is the real loop, each trial a stand-in engine started with the knob's value.
#[test]
fn the_views_measurement_fixtures_are_made_by_the_stand_in_path() {
    if std::env::var_os("FIRE_UPDATE_VIEW_FIXTURES").is_none() {
        return;
    }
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
    let run_id = RunId::generate();
    let knobs = vec![fire_bench::KnobValues {
        name: "gap_ms".to_owned(),
        values: vec![json!(30), json!(10), json!(0), json!(60), json!(5)],
    }];
    let base = fire_bench::base_of(&knobs);
    // What the plan's own configuration measured, before the tuning: a benchmark of it.
    let mut trials = StandinTrials {
        run_id,
        root,
        records: Vec::new(),
    };
    let budget_clock = MinutePerTrial(std::cell::Cell::new(0));
    let first = fire_bench::Trials::trial(
        &mut trials,
        &base,
        &fire_bench::Budget::of(&budget_clock, u64::MAX),
    );
    let fire_bench::Trial::Measured {
        value: base_value, ..
    } = first
    else {
        panic!("the base did not measure: {first:?}");
    };
    let plan = fire_bench::Plan {
        run_id,
        engine: KbRef::from("engine.standin"),
        base,
        knobs,
        // Five minutes, the policy's figure: on the clock above, the third configuration is cut.
        budget_seconds: Some(300),
        stop_gain_below_percent: None,
        base_value,
        metric: TestKind::Tg,
    };
    let clock = MinutePerTrial(std::cell::Cell::new(0));
    let tuning = fire_bench::tune(&plan, &mut trials, &clock, &mut |_| {});

    let folder = view_fixtures();
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("tuning.json"),
        format!("{}\n", serde_json::to_string(&tuning).unwrap()),
    )
    .unwrap();
    let records: Vec<serde_json::Value> = trials
        .records
        .iter()
        .map(|record| serde_json::to_value(record).unwrap())
        .collect();
    std::fs::write(
        folder.join("bench.json"),
        format!(
            "{}\n",
            serde_json::to_string(&json!({ "records": records })).unwrap()
        ),
    )
    .unwrap();
}

#[test]
fn every_request_carries_a_bound_and_so_ends() {
    // An engine that writes until the request's bound, and for ever without one: a request
    // with no bound would run until the benchmark's own limit ends it, and be cut.
    let engine = engine(&["--to-the-bound", "--stream-gap-ms", "2"]);
    let endpoint = endpoint(&engine);
    let tests = run(&endpoint, &endpoint.key);
    for test in &tests[1..] {
        // Every request ended by itself and was answered: none was cut, none failed. Whether
        // three tokens two milliseconds apart can be timed is not this test's question: on a
        // crowded runner this client can be kept waiting until the whole stream is there, and
        // then there is a stream too short to measure (D-F06-50). The figure itself is the
        // first test's.
        assert!(
            matches!(test.absent, None | Some(Absent::TooShort)),
            "{test:?}"
        );
        assert_eq!(test.samples.len(), 3, "{test:?}");
        for sample in &test.samples {
            assert_eq!((sample.cut, sample.status), (None, Some(200)), "{test:?}");
        }
    }
    // A test of a prompt has no stream to time.
    assert_eq!((tests[1].absent, tests[2].absent), (None, None));
    // A test of a prompt asks for one token; generation for the profile's three.
    let counted = |at: usize| tests[at].samples[0].completion_tokens;
    assert_eq!(
        (counted(1), counted(2), counted(3)),
        (Some(1), Some(1), Some(3))
    );
}

#[test]
fn an_engine_that_will_not_stop_is_cut_at_the_bound_and_the_benchmark_goes_on() {
    // An engine that ignores the request's bound and writes for ever.
    let engine = engine(&["--ignore-bound", "--stream-gap-ms", "5"]);
    let endpoint = endpoint(&engine);
    let short = Limits {
        connect: Duration::from_secs(2),
        first_byte: Duration::from_secs(2),
        total: Duration::from_millis(800),
        total_job: Duration::from_millis(800),
    };
    let began = Instant::now();
    let tests = run_within(&endpoint, &endpoint.key, &short);
    for test in &tests[1..] {
        assert_eq!(test.absent, Some(Absent::Cut), "{test:?}");
        // The first cut repetition ends the test: the rest would be cut the same way.
        assert_eq!(test.samples.len(), 1, "{test:?}");
        let sample = &test.samples[0];
        assert_eq!(sample.cut, Some(true));
        assert_eq!((sample.first_byte_ms, sample.stream_ms), (None, None));
        assert_eq!(
            sample.completion_tokens, None,
            "no figure is made from a cut answer"
        );
    }
    // Three tests, one warm-up and one cut repetition each, at the bound: seconds, not hours.
    assert!(
        began.elapsed() < Duration::from_secs(60),
        "{:?}",
        began.elapsed()
    );
    let made = record(
        &profile(),
        tests,
        load(Some(3.5)),
        None,
        &subject(&endpoint),
    );
    assert_eq!(made.row, None);
    assert_eq!(made.no_row.unwrap().code, NoRowCode::NothingMeasured);
}

#[test]
fn a_stream_states_its_usage_only_when_the_request_asks() {
    let engine = engine(&[]);
    let endpoint = endpoint(&engine);
    // Asked, through the endpoint, as the benchmark asks: the engine's counts are there.
    let tests = run(&endpoint, &endpoint.key);
    assert!(
        tests[3]
            .samples
            .iter()
            .all(|sample| sample.completion_tokens == Some(3))
    );
    // Not asked: the same stream has no count, so a benchmark that forgot would have no speed.
    let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, endpoint.server.port())).unwrap();
    let body = format!(r#"{{"model":"{MODEL}","stream":true,"messages":[]}}"#);
    let request = format!(
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        endpoint.server.port(),
        endpoint.key,
        body.len()
    );
    stream.write_all(request.as_bytes()).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.contains("[DONE]"));
    assert!(!answer.contains("usage"), "{answer}");
    let newest = endpoint.router.timings().pop().unwrap();
    assert_eq!(newest.completion_tokens, None);
}
