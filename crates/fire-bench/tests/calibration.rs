// SPDX-License-Identifier: Apache-2.0
//! A calibration from what a benchmark recorded, read by the estimator (spec F06, D-F06-30,
//! D-F06-31, D-F06-37).
//!
//! The candidate is the first the estimator ranks on the build machine over a real release; the
//! record holds figures like the ones the first path gave on that machine: a plan of about 2.5
//! tokens a second, a benchmark of 128 tokens in about 14.5 seconds.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::cast_precision_loss)]

use fire_bench::{Skipped, calibrate};
use fire_estimate::{Inputs, rank};
use fire_kb::facts::profile_facts;
use fire_store::catalog;
use fire_types::bench::BenchRecord;
use fire_types::calibration::Calibration;
use fire_types::kb::{
    ArticlesIndex, ArtifactsIndex, Backend, BufferBasis, ClassesIndex, ModelsIndex, PolicyIndex,
    ResultsIndex, Slot,
};
use fire_types::measure::LoadReport;
use fire_types::{EvidenceLevel, Intent, MachineProfile, RankRequest, RankedCandidate, Ranking};
use serde_json::json;

const MODELS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/models.json");
const ARTIFACTS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/artifacts.json");
const CLASSES: &str = include_str!("../../fire-types/tests/kb/edge-43/index/classes.json");
const POLICY: &str = include_str!("../../fire-types/tests/kb/edge-43/index/policy.json");
const RESULTS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/results.json");
const ARTICLES: &str = include_str!("../../fire-types/tests/kb/edge-53/index/articles.json");
const THIS_MACHINE: &str = include_str!("../../fire-probe/tests/profiles/this-machine.json");

fn machine() -> MachineProfile {
    let mut profile: MachineProfile = serde_json::from_str(THIS_MACHINE).unwrap();
    profile.memory.measured_bandwidth_gbps = Some(16.0);
    profile
}

fn ranking(calibration: Option<&Calibration>) -> Ranking {
    let models: ModelsIndex = serde_json::from_str(MODELS).unwrap();
    let artifacts: ArtifactsIndex = serde_json::from_str(ARTIFACTS).unwrap();
    let classes: ClassesIndex = serde_json::from_str(CLASSES).unwrap();
    let policy: PolicyIndex = serde_json::from_str(POLICY).unwrap();
    let results: ResultsIndex = serde_json::from_str(RESULTS).unwrap();
    let articles: ArticlesIndex = serde_json::from_str(ARTICLES).unwrap();
    let catalog = catalog(&models, &artifacts.items);
    let profile = machine();
    let facts = profile_facts(&profile);
    let mut inputs = Inputs::from_parts(
        &catalog,
        classes.rules.as_ref(),
        &policy,
        &results,
        &articles.items,
        &facts,
    );
    if let Some(calibration) = calibration {
        inputs = inputs.with_calibration(calibration.clone());
    }
    let mut request = RankRequest::new(Intent::Fastest, Slot::Text);
    for engine in catalog
        .entries
        .iter()
        .flat_map(|entry| entry.artifacts.clone())
        .flat_map(|file| file.engines)
    {
        request.backends.insert(engine, Backend::Cpu);
    }
    rank(&inputs, &request)
}

/// A benchmark's record with three generation samples of `tokens` in `ms` each, and the
/// requirement as stated.
fn record(held: &str, tokens: u64, ms: [u64; 3]) -> BenchRecord {
    let samples: Vec<_> = ms
        .iter()
        .map(|ms| {
            json!({ "status": 200, "first_byte_ms": 1050, "stream_ms": ms,
                          "prompt_tokens": 18, "completion_tokens": tokens })
        })
        .collect();
    serde_json::from_value(json!({
        "record_id": "rec_01M7FIRSTPATH0000000000000",
        "at": "2026-11-14T22:00:00.000Z",
        "service_id": fire_types::ServiceId::generate().to_string(),
        "profile": "bench.text-default",
        "require": { "held": held },
        "load": { "at": "2026-11-14T22:00:00.000Z", "window_ms": 45000, "logical_processors": 4,
                  "cpu_busy_percent": 30.0, "cpu_other_percent": 4.0 },
        "tests": [{ "test": "tg", "asked_tokens": 128, "sent_is_estimate": false,
                    "samples": samples }]
    }))
    .unwrap()
}

#[test]
fn a_new_line_from_an_older_standalone_measurement_names_the_local_installation() {
    use fire_state::{InitOptions, RecordFile, RelPath, StateDir, StateLock, layout};
    use fire_types::{Channel, InstallScope};

    let temp = tempfile::tempdir().unwrap();
    let local = fire_state::init(
        temp.path(),
        &InitOptions {
            scope: InstallScope::User,
            version: "0.0.0-test".to_owned(),
            channel: Channel::Edge,
        },
    )
    .unwrap()
    .install
    .machine_id;
    let dir = StateDir::new(temp.path());
    let lock = StateLock::acquire(temp.path(), "test", "0.0.0").unwrap();
    let old = record("held", 128, [1000; 3]);
    assert!(old.run_id.is_none());
    assert!(old.machine_id.is_none());
    fire_bench::append(&dir, &lock, &old).unwrap();
    let file = RecordFile::new(&dir, RelPath::new(layout::files::BENCH_RESULTS).unwrap());
    let (records, _) = file.read::<BenchRecord>().unwrap();
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].machine_id, Some(local));
    assert!(records[0].run_id.is_none());
    assert!(
        serde_json::to_value(old)
            .unwrap()
            .get("machine_id")
            .is_none()
    );
}

/// The start of the instance, with its private memory as `private` bytes.
fn report(private: Option<u64>) -> LoadReport {
    let mut process = json!({ "at": "2026-11-14T22:00:00.000Z", "scope": "process",
                              "source": {} });
    if let Some(private) = private {
        process["private_bytes"] = json!(private);
        process["source"]["private_bytes"] = json!("a private-memory counter");
    }
    serde_json::from_value(json!({
        "service_id": fire_types::ServiceId::generate().to_string(),
        "spawned": "2026-11-14T21:59:00.000Z",
        "ready_at": "2026-11-14T21:59:43.500Z",
        "load_ms": 43500,
        "before": { "at": "2026-11-14T21:59:00.000Z", "window_ms": 500, "logical_processors": 4 },
        "during": { "at": "2026-11-14T21:59:43.500Z", "window_ms": 43500, "logical_processors": 4 },
        "process": process
    }))
    .unwrap()
}

fn known_bytes(ranked: &RankedCandidate) -> u64 {
    let device = &ranked.memory.devices[0];
    let published: u64 = ranked
        .memory
        .buffers
        .iter()
        .filter(|term| term.basis != BufferBasis::Proposal)
        .map(|term| term.bytes)
        .sum();
    device.weights_bytes + device.kv_bytes + device.state_bytes + published
}

#[test]
fn a_benchmark_moves_the_next_estimate_to_what_was_measured() {
    let before = ranking(None);
    let first = before.ranked[0].clone();
    assert_eq!(first.speed.as_ref().unwrap().level, EvidenceLevel::Prior);
    // The plan as it stood on the first path's machine: about 2.5 tokens a second.
    let mut planned = first.clone();
    let scale = 2.5 / planned.speed.as_ref().unwrap().tg_tps.mid;
    planned.speed.as_mut().unwrap().tg_tps.low *= scale;
    planned.speed.as_mut().unwrap().tg_tps.mid = 2.5;
    planned.speed.as_mut().unwrap().tg_tps.high *= scale;

    // 128 tokens in 14.4, 14.5 and 14.6 seconds: the middle is 128 / 14.5.
    let measured = 128.0 / 14.5;
    let made = calibrate(
        None,
        &machine().profile_hash,
        &record("held", 128, [14_400, 14_500, 14_600]),
        &planned,
        Some(&report(Some(known_bytes(&first) + (300 << 20)))),
    );
    assert_eq!((made.speed, made.buffers), (Ok(()), Ok(())));
    let calibration = made.calibration;
    assert!(calibration.is_for(&machine().profile_hash));
    let speed = &calibration.speeds[0];
    assert_eq!(speed.engine, first.candidate.engine);
    assert_eq!(
        speed.observations[0].record_id,
        "rec_01M7FIRSTPATH0000000000000"
    );
    assert!((speed.observations[0].measured_tps - measured).abs() < 1e-9);
    assert!(
        (speed.ratio - measured / 2.5).abs() < 1e-9,
        "{}",
        speed.ratio
    );
    let buffers = &calibration.buffers[0];
    assert_eq!(buffers.bytes, 300 << 20);
    assert_eq!(buffers.observations[0].source, "a private-memory counter");

    // The next plan, with the calibration: the speed at the calibrated level, the measured
    // figure for the plan the benchmark was of — here the plan's own figure times the ratio.
    let after = ranking(Some(&calibration));
    let same = after
        .ranked
        .iter()
        .find(|ranked| ranked.candidate == first.candidate)
        .expect("still ranked");
    assert_eq!(
        same.speed.as_ref().unwrap().level,
        EvidenceLevel::Calibrated
    );
    let expected = first.speed.as_ref().unwrap().tg_tps.mid * measured / 2.5;
    assert!((same.speed.as_ref().unwrap().tg_tps.mid - expected).abs() < 1e-9);
    // And the engine's buffers are what was observed, not the proposal.
    assert!(
        same.memory
            .buffers
            .iter()
            .any(|term| term.term == "observed" && term.bytes == 300 << 20)
    );
    assert!(
        same.memory
            .buffers
            .iter()
            .all(|term| term.basis != BufferBasis::Proposal)
    );

    // A second benchmark of the same plan, already calibrated: the prior's own figure is
    // recovered from the ratio it was calibrated with, and the two ratios' middle is kept.
    let again = calibrate(
        Some(&calibration),
        &machine().profile_hash,
        &record("held", 128, [16_000, 16_000, 16_000]),
        same,
        None,
    );
    assert_eq!(again.speed, Ok(()));
    assert_eq!(again.buffers, Err(Skipped::NoPrivateMemory));
    let entry = &again.calibration.speeds[0];
    assert_eq!(entry.observations.len(), 2);
    assert!(
        (entry.observations[1].prior_tps - first.speed.as_ref().unwrap().tg_tps.mid).abs() < 1e-9
    );
    let ratios = [
        measured / 2.5,
        8.0 / first.speed.as_ref().unwrap().tg_tps.mid,
    ];
    assert!((entry.ratio - f64::midpoint(ratios[0], ratios[1])).abs() < 1e-9);
    // The buffers entry from the first record is kept as it was.
    assert_eq!(again.calibration.buffers, calibration.buffers);
}

#[test]
fn what_cannot_be_trusted_replaces_nothing_and_says_why() {
    let first = ranking(None).ranked[0].clone();
    let hash = machine().profile_hash;
    let known = known_bytes(&first);

    // Measured on a busy machine, or one whose state could not be judged.
    for held in ["not_met", "unknown"] {
        let made = calibrate(None, &hash, &record(held, 128, [14_500; 3]), &first, None);
        assert_eq!(made.speed, Err(Skipped::RequirementNotHeld));
        assert_eq!(
            made.calibration.speeds.len() + made.calibration.buffers.len(),
            0
        );
    }
    // An engine that held less than its plan states: nothing is called its buffers. (The
    // first path's engine was planned at 4.71 GiB and held 4.33.)
    let below = calibrate(
        None,
        &hash,
        &record("held", 128, [14_500; 3]),
        &first,
        Some(&report(Some(known - 1))),
    );
    assert_eq!(below.buffers, Err(Skipped::BelowPlan));
    assert_eq!(below.speed, Ok(()));
    // A start whose counter cannot tell private memory: nothing.
    let unread = calibrate(
        None,
        &hash,
        &record("held", 128, [14_500; 3]),
        &first,
        Some(&report(None)),
    );
    assert_eq!(unread.buffers, Err(Skipped::NoPrivateMemory));
    // No count from the engine: no generation figure, and no speed is invented.
    let mut silent = record("held", 128, [14_500; 3]);
    for sample in &mut silent.tests[0].samples {
        sample.completion_tokens = None;
    }
    let made = calibrate(None, &hash, &silent, &first, None);
    assert_eq!(made.speed, Err(Skipped::NoGenerationFigure));
    // A calibration of another machine is left as it is.
    let other = Calibration::new("another-machine");
    let made = calibrate(
        Some(&other),
        &hash,
        &record("held", 128, [14_500; 3]),
        &first,
        None,
    );
    assert_eq!(made.speed, Err(Skipped::OtherMachine));
    assert_eq!(made.calibration, other);
}

/// The plan of an image model, made from the first text candidate: no generation speed, its own
/// figure (`img_s`, `mid` seconds an image) at `level`, and a working set of a published term and
/// a proposal, held whole in main memory (spec F06, D-F06-67, D-F06-88).
fn image_plan(mid: f64, level: EvidenceLevel) -> RankedCandidate {
    let mut ranked = ranking(None).ranked[0].clone();
    ranked.speed = None;
    ranked.estimate = Some(
        serde_json::from_value(json!({
            "level": level,
            "metric": "img_s",
            "figure": { "low": mid / 2.0, "mid": mid, "high": mid * 2.0 },
            "basis": [{ "device": "ram", "pool": "ram", "coefficient": "img_s_reference",
                        "prior": "prior.cpu-img", "prior_rows": 0, "basis": "proposal" }]
        }))
        .unwrap(),
    );
    ranked.memory.working_set = serde_json::from_value(json!([
        { "model": "model.image", "term": "decoding", "bytes": 100 << 20, "basis": "published" },
        { "model": "model.image", "term": "denoising", "bytes": 1 << 30, "basis": "proposal",
          "note": "a proposal" }
    ]))
    .unwrap();
    ranked
}

/// A benchmark's record of images, `seconds` each.
fn image_record(seconds: [f64; 3]) -> BenchRecord {
    let samples: Vec<_> = seconds
        .iter()
        .map(|seconds| {
            #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
            let us = (seconds * 1e6) as u64;
            json!({ "status": 200, "first_byte_ms": us / 1000, "stream_ms": 0, "answer_us": us })
        })
        .collect();
    serde_json::from_value(json!({
        "record_id": "rec_01M7IMAGE000000000000000000",
        "at": "2026-11-17T22:00:00.000Z",
        "service_id": fire_types::ServiceId::generate().to_string(),
        "profile": "bench.image-default",
        "require": { "held": "held" },
        "load": { "at": "2026-11-17T22:00:00.000Z", "window_ms": 45000, "logical_processors": 4,
                  "cpu_busy_percent": 30.0, "cpu_other_percent": 4.0 },
        "tests": [{ "test": "img_s", "sent_is_estimate": false, "samples": samples }]
    }))
    .unwrap()
}

#[test]
fn a_figure_where_less_is_better_is_calibrated_in_its_direction() {
    let hash = machine().profile_hash;
    // Planned at 90 seconds an image; measured at 60: faster than estimated, so the ratio of
    // a speed in the better direction is above one.
    let planned = image_plan(90.0, EvidenceLevel::Prior);
    let made = calibrate(
        None,
        &hash,
        &image_record([59.0, 60.0, 61.0]),
        &planned,
        None,
    );
    assert_eq!(made.speed, Ok(()));
    let entry = &made.calibration.speeds[0];
    assert_eq!(entry.metric, Some(fire_types::kb::bench::TestKind::ImgS));
    assert_eq!(entry.devices, ["ram"]);
    assert!((entry.observations[0].measured_tps - 60.0).abs() < 1e-9);
    assert!((entry.observations[0].prior_tps - 90.0).abs() < 1e-9);
    assert!((entry.ratio - 1.5).abs() < 1e-9, "{}", entry.ratio);
    // Generation was not measured, and no entry of it is made.
    assert!(
        made.calibration
            .speed(&entry.engine, entry.backend, &entry.devices)
            .is_none()
    );

    // The next plan was calibrated by it: 90 / 1.5 = 60 seconds. Measured again at 75, the
    // prior's own figure is recovered (60 × 1.5) and the two ratios' middle is kept.
    let calibrated = image_plan(60.0, EvidenceLevel::Calibrated);
    let again = calibrate(
        Some(&made.calibration),
        &hash,
        &image_record([75.0; 3]),
        &calibrated,
        None,
    );
    assert_eq!(again.speed, Ok(()));
    let entry = &again.calibration.speeds[0];
    assert!((entry.observations[1].prior_tps - 90.0).abs() < 1e-9);
    assert!((entry.ratio - f64::midpoint(1.5, 1.2)).abs() < 1e-9);
}

#[test]
fn a_model_that_holds_a_working_set_observes_it_and_not_its_buffers() {
    let hash = machine().profile_hash;
    let planned = image_plan(90.0, EvidenceLevel::Prior);
    let device = &planned.memory.devices[0];
    // What the plan counted: weights, cache and state, the buffers as planned, and the
    // published working-set term; the proposal term is what is observed.
    let known = device.weights_bytes
        + device.kv_bytes
        + device.state_bytes
        + device.buffers_bytes.unwrap_or(0)
        + (100 << 20);
    let made = calibrate(
        None,
        &hash,
        &image_record([60.0; 3]),
        &planned,
        Some(&report(Some(known + (700 << 20)))),
    );
    assert_eq!(made.working_set, Ok(()));
    assert_eq!(made.buffers, Err(Skipped::HoldsWorkingSet));
    let observed = &made.calibration.working_sets[0];
    assert_eq!(observed.bytes, 700 << 20);
    assert_eq!(observed.model, planned.candidate.model);
    assert_eq!(observed.observations[0].source, "a private-memory counter");
    assert_eq!(made.calibration.buffers, Vec::new());

    // Below the plan: nothing is called its working set.
    let below = calibrate(
        None,
        &hash,
        &image_record([60.0; 3]),
        &planned,
        Some(&report(Some(known - 1))),
    );
    assert_eq!(below.working_set, Err(Skipped::BelowPlan));

    // A text plan observes its buffers, and no working set.
    let text = ranking(None).ranked[0].clone();
    let made = calibrate(
        None,
        &hash,
        &record("held", 128, [14_500; 3]),
        &text,
        Some(&report(Some(known_bytes(&text) + (300 << 20)))),
    );
    assert_eq!(made.buffers, Ok(()));
    assert_eq!(made.working_set, Err(Skipped::NoWorkingSet));
}
