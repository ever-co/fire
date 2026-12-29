// SPDX-License-Identifier: Apache-2.0
//! Stats sharing over fixture records and a recording transport (spec F18, A-F18-8 …
//! A-F18-13). Nothing here reaches a network: the transport is a fake that keeps every body.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::cell::RefCell;
use std::collections::VecDeque;

use fire_state::{StateDir, StateLock};
use fire_telemetry::share::facts::FixedFacts;
use fire_telemetry::share::send::{self, Answer, Queue};
use fire_telemetry::share::{
    Declared, ReleaseFacts as _, ShareTransport, eligible, receipts, scrub,
};
use fire_types::bench::BenchRecord;
use fire_types::telemetry::{NotShared, SendFailure, ShareEnvelope, ShareKb};
use fire_types::{Channel, ServiceId, Sharing, Timestamp};
use serde_json::{Value, json};

const SHA: &str = "4c1f2b9a8e7d6c5b4a39281706f5e4d3c2b1a09f8e7d6c5b4a39281706f5e4d3";
const PROFILE_HASH: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

fn at(text: &str) -> Timestamp {
    text.parse().unwrap()
}

/// A record as `fire setup`'s benchmark writes it, with a row that may be shared.
fn record(id: &str, when: &str) -> Value {
    json!({
        "schema_version": 1,
        "record_id": id,
        "at": when,
        "service_id": ServiceId::generate().to_string(),
        "profile": "bench.text-default",
        "require": { "held": "held" },
        "load": { "at": when, "window_ms": 900, "logical_processors": 32 },
        "tests": [{ "test": "tg", "asked_tokens": 128, "sent_is_estimate": false }],
        "row": {
            "schema": "ever-fire/result@1",
            "row_id": "row_01JD0000000000000000000000",
            "submitted": "2026-11-16",
            "source": "ours",
            "licence": "",
            "hardware": {
                "fingerprint": PROFILE_HASH,
                "class": "nvidia.m",
                "os": { "family": "windows", "version": "10.0.19045" },
                "cpu": { "model": "AMD Ryzen 9 7950X 16-Core Processor", "cores_performance": 16,
                         "cores_efficiency": 0, "isa": ["avx512f", "avx2"] },
                "memory": { "total_gib": 63.68, "type": "ddr5", "configured_mts": 6000,
                            "measured_bandwidth_gbps": 61.234 },
                "gpus": [{ "vendor": "nvidia", "model": "NVIDIA GeForce RTX 4090", "vram_gib": 23.988,
                           "driver": "580.88", "pcie": "4.0 x16" }],
                "unified_memory": false,
                "storage": { "bus": "nvme", "seq_read_mbps": 6543.0 }
            },
            "engine": { "id": "engine.llama-cpp", "build": "b12287", "backend": "cuda13",
                        "context": 4096,
                        "flags": { "flash_attn": "on", "cache_type_k": "f13",
                                   "model_path": "C:/Users/someone/models/x.gguf", "threads": 8 } },
            "model": { "id": "model.qwen3-8b", "artifact": "qwen3-8b-q4-k-m", "sha256": SHA },
            "measurements": [{ "test": "tg", "tokens": 128, "depth": 0, "tps": 41.2, "std": 0.4 }],
            "conditions": { "on_ac": true, "thermal_throttle": false, "require_held": true },
            "profile": "bench.text-default"
        },
        "kb": { "channel": "edge", "release": 43, "trust": "built_in" }
    })
}

fn parse(value: Value) -> BenchRecord {
    serde_json::from_value(value).unwrap()
}

fn facts() -> FixedFacts {
    FixedFacts {
        kb: Some(ShareKb {
            channel: Channel::Edge,
            release: 43,
        }),
        artifacts: vec![("qwen3-8b-q4-k-m".to_owned(), SHA.to_owned())],
        hubs: vec![(hub(), "c".repeat(64))],
        engines: vec![("engine.llama-cpp".to_owned(), "b12287".to_owned())],
        params: vec![
            (
                "engine.llama-cpp".to_owned(),
                "flash_attn".to_owned(),
                Declared::Values(vec!["on".to_owned(), "off".to_owned()]),
            ),
            (
                "engine.llama-cpp".to_owned(),
                "cache_type_k".to_owned(),
                Declared::Values(vec!["f16".to_owned(), "q8_0".to_owned()]),
            ),
            (
                "engine.llama-cpp".to_owned(),
                "threads".to_owned(),
                Declared::Number,
            ),
        ],
        priors: vec![
            (
                "prior.nvidia-cuda.13g5-to-25g5.achieved".to_owned(),
                fire_types::kb::PriorCoefficient::AchievedGbps,
            ),
            (
                "prior.nvidia-cuda.13g5-to-25g5.pp".to_owned(),
                fire_types::kb::PriorCoefficient::PpReferenceTps,
            ),
        ],
    }
}

/// Shown at 09:00, left on: records from then on may be shared.
fn shown() -> Sharing {
    Sharing {
        shown_at: Some(at("2026-11-16T09:00:00.000Z")),
        decided_by: Some(fire_types::telemetry::DecidedBy::Setup),
        ..Sharing::default()
    }
}

const NOW: &str = "2026-11-16T12:00:00.000Z";

/// A transport that keeps every body and answers from a script.
#[derive(Default)]
struct Recording {
    bodies: RefCell<Vec<(String, String)>>,
    answers: RefCell<VecDeque<Result<Answer, SendFailure>>>,
}

impl Recording {
    fn answering(answers: Vec<Result<Answer, SendFailure>>) -> Self {
        Self {
            bodies: RefCell::default(),
            answers: RefCell::new(answers.into()),
        }
    }
}

impl ShareTransport for Recording {
    fn post(&self, url: &str, body: &str) -> Result<Answer, SendFailure> {
        self.bodies
            .borrow_mut()
            .push((url.to_owned(), body.to_owned()));
        self.answers
            .borrow_mut()
            .pop_front()
            .unwrap_or(Err(SendFailure::Offline))
    }
}

fn ok(body: &Value) -> Answer {
    Answer {
        status: 200,
        body: serde_json::to_vec(body).unwrap(),
        retry_after_s: None,
    }
}

fn root() -> (tempfile::TempDir, StateDir, StateLock) {
    let temp = tempfile::tempdir().unwrap();
    let dir = StateDir::new(temp.path());
    let lock = StateLock::acquire(temp.path(), "test", "0.0.0").unwrap();
    (temp, dir, lock)
}

fn queue_of(records: &[BenchRecord], sharing: &Sharing, dir: &StateDir) -> Queue {
    send::queue(
        records,
        sharing,
        &facts(),
        &receipts::state(dir).unwrap(),
        at(NOW),
    )
}

/// Sends what is queued and returns what the transport received.
fn send_all(
    dir: &StateDir,
    lock: &StateLock,
    records: &[BenchRecord],
    sharing: &Sharing,
    transport: &Recording,
) -> send::Sent {
    let queue = queue_of(records, sharing, dir);
    let preview = send::preview(&queue);
    send::send(
        dir,
        lock,
        transport,
        "http://127.0.0.1:9",
        &preview,
        &send::recorded_at(&queue),
        at(NOW),
    )
    .unwrap()
}

#[test]
fn a8_nothing_is_queued_before_the_switch_was_shown_and_no_backlog_after() {
    let (_temp, dir, lock) = root();
    let before = parse(record("rec_before", "2026-11-16T08:00:00.000Z"));
    // `results: true` by default, and never shown: the queue is empty and nothing is sent.
    let never = Sharing::default();
    assert!(never.results);
    let queue = queue_of(std::slice::from_ref(&before), &never, &dir);
    assert_eq!(queue.queued.len(), 0);
    assert_eq!(queue.not_shared[0].code, NotShared::BeforeConsent);
    let transport = Recording::default();
    let sent = send_all(
        &dir,
        &lock,
        std::slice::from_ref(&before),
        &never,
        &transport,
    );
    assert_eq!(transport.bodies.borrow().len(), 0);
    assert_eq!(sent.receipts.len(), 0);

    // After `fire share on`, the next benchmark is queued and the earlier one is not.
    let after = parse(record("rec_after", "2026-11-16T10:00:00.000Z"));
    let on = shown();
    let queue = queue_of(&[before, after], &on, &dir);
    let queued: Vec<_> = queue.queued.iter().map(|q| q.record_id.as_str()).collect();
    assert_eq!(queued, ["rec_after"]);
    assert_eq!(queue.not_shared[0].record_id, "rec_before");
    assert_eq!(queue.not_shared[0].code, NotShared::BeforeConsent);
}

#[test]
fn a9_with_the_switch_off_nothing_reaches_the_transport_and_turning_it_off_empties_the_queue() {
    let (_temp, dir, lock) = root();
    let records: Vec<BenchRecord> = (0..5)
        .map(|n| {
            parse(record(
                &format!("rec_{n}"),
                &format!("2026-11-16T10:0{n}:00.000Z"),
            ))
        })
        .collect();
    let on = shown();
    assert_eq!(queue_of(&records, &on, &dir).queued.len(), 5);
    let off = Sharing {
        results: false,
        ..on
    };
    let queue = queue_of(&records, &off, &dir);
    assert_eq!(queue.queued.len(), 0, "turning it off empties the queue");
    assert!(
        queue
            .not_shared
            .iter()
            .all(|not| not.code == NotShared::SwitchOff)
    );
    let transport = Recording::default();
    send_all(&dir, &lock, &records, &off, &transport);
    assert_eq!(transport.bodies.borrow().len(), 0);

    // Turned on again later: what was recorded while it was off is never sent.
    let again = Sharing {
        results: true,
        on_since: Some(at("2026-11-16T11:00:00.000Z")),
        ..off
    };
    assert_eq!(queue_of(&records, &again, &dir).queued.len(), 0);
}

/// A release in a state root with a tier of model candidates, the tier fetched and one line
/// taken, as `fire plan --model <hub repository>` leaves it; and the id of that line's build.
fn release_with_a_taken_candidate(
    root: &std::path::Path,
) -> (std::sync::Arc<fire_kb::Release>, String) {
    use fire_kb::test_support::{BundleBuilder, NOW as KB_NOW};
    let digest = "c".repeat(64);
    let line = json!({
        "repo": "Solo/Eight-B-GGUF",
        "revision": "0123456789abcdef0123456789abcdef01234567",
        "slot": "text",
        "licence": { "tag": "apache-2.0", "spdx": "Apache-2.0", "class": "permissive",
                     "commercial": "yes", "restricted": "none" },
        "gated": false,
        "popularity": 4,
        "builds": [{ "format": "gguf", "quant": "Q4_K_M", "file": "model-Q4_K_M.gguf",
                     "bytes": 4_000_000_000_u64, "sha256": digest }],
        "params": 8_000_000_000_u64,
        "context": 8192
    });
    let out = root.join("bundle");
    let state = root.join("state");
    let bundle = BundleBuilder::new().with_candidates(vec![line]).build();
    bundle.write_to(&out).unwrap();
    let source = fire_kb::DirSource::open(&out).unwrap();
    std::fs::create_dir_all(&state).unwrap();
    let lock = StateLock::acquire(&state, "test", "0").unwrap();
    let mut kb = fire_kb::Kb::open(&state).unwrap();
    let keys = bundle.keys.clone();
    kb.sync(
        &lock,
        &source,
        &fire_kb::SyncOptions::new(Channel::Edge, KB_NOW, &keys),
    )
    .unwrap();
    kb.fetch_candidates(&lock, &source).unwrap();
    let tier = kb.candidates().unwrap();
    let found = tier.find("Solo/Eight-B-GGUF").unwrap().unwrap();
    fire_kb::candidates::take(kb.store(), &lock, found, &tier).unwrap();
    drop(lock);
    let kb = fire_kb::Kb::open(&state).unwrap();
    let release = std::sync::Arc::clone(kb.release().unwrap());
    (
        release,
        fire_types::untested_pin_id(
            &fire_kb::candidates::repo_digest("Solo/Eight-B-GGUF"),
            &digest.parse().unwrap(),
        ),
    )
}

/// Spec F18 D-F18-54 (A-F18-25, its sharing half): the release a plan of a model nobody has run
/// is made from carries a pin for its build, which Fire wrote from the taken line. What decides
/// whether a row is shared reads only the pins the release signed, so a row of that build is
/// refused with `MODEL_NOT_PINNED`: a row never names a file by an id only this machine knows.
#[test]
fn a_row_of_a_model_nobody_has_run_is_not_shared() {
    let temp = tempfile::tempdir().unwrap();
    let (release, artifact) = release_with_a_taken_candidate(temp.path());
    assert!(
        release.artifact(&artifact).is_some(),
        "the plan's release carries the build"
    );
    let facts: &dyn fire_telemetry::share::ReleaseFacts = release.as_ref();
    assert_eq!(facts.artifact_sha256(&artifact), None);

    let (_temp, dir, _lock) = root();
    let state = receipts::state(&dir).unwrap();
    let mut row = record("r", "2026-11-16T10:00:00.000Z");
    row["row"]["model"] = json!({
        "id": "model.untested.solo-eight-b-gguf.cccccccc",
        "artifact": artifact,
        "sha256": "c".repeat(64)
    });
    let record = parse(row);
    assert_eq!(
        eligible::judge(&record, &shown(), facts, &state, at(NOW))
            .map(|_| ())
            .unwrap_err(),
        NotShared::ModelNotPinned
    );
}

/// The file of the taken candidate of `release_with_a_taken_candidate`, as a row names it on the
/// hub.
fn hub() -> fire_types::kb::RowHub {
    fire_types::kb::RowHub {
        repo: "Solo/Eight-B-GGUF".to_owned(),
        revision: "0123456789abcdef0123456789abcdef01234567".to_owned(),
        file: "model-Q4_K_M.gguf".to_owned(),
        sha256: "c".repeat(64),
    }
}

/// Spec F18 D-F18-54 (the knowledge base's KR-FCAND-3): the release states the digest of a build a
/// person took, for the repository, commit and path a row names it by on the hub, read from the
/// tier's own line; another commit or another path of the same repository is no build of it.
#[test]
fn the_release_states_the_digest_of_a_taken_build_named_on_the_hub() {
    let temp = tempfile::tempdir().unwrap();
    let (release, _artifact) = release_with_a_taken_candidate(temp.path());
    let facts: &dyn fire_telemetry::share::ReleaseFacts = release.as_ref();
    assert_eq!(facts.hub_sha256(&hub()), Some("c".repeat(64)));
    let mut other = hub();
    other.revision = "f".repeat(40);
    assert_eq!(facts.hub_sha256(&other), None);
    let mut other = hub();
    other.file = "model-Q8_0.gguf".to_owned();
    assert_eq!(facts.hub_sha256(&other), None);

    // The ingest's reading: the tier's own line, whoever took it, in the tier's spelling.
    let kb = fire_kb::Kb::open(temp.path().join("state")).unwrap();
    let ingest = fire_telemetry::share::facts::WithTier {
        release: std::sync::Arc::clone(&release),
        tier: Some(kb.candidates().unwrap()),
    };
    assert_eq!(ingest.hub_sha256(&hub()), Some("c".repeat(64)));
    let mut other = hub();
    other.repo = "solo/eight-b-gguf".to_owned();
    assert_eq!(ingest.hub_sha256(&other), None);
    let without = fire_telemetry::share::facts::WithTier {
        release,
        tier: None,
    };
    assert_eq!(without.hub_sha256(&hub()), None);
}

/// Spec F18 D-F18-54: a row that names a tier candidate's file by `hub`, with the digest the
/// release's tier states for it, is shared, and its `hub` passes the scrub as it is. A hub the tier
/// does not state, a digest that is not the hub's, a row in both forms and a hub outside its
/// patterns are not.
#[test]
fn a_row_that_names_a_taken_candidate_by_its_hub_is_shared_and_kept_whole() {
    let (_temp, dir, _lock) = root();
    let state = receipts::state(&dir).unwrap();
    let with = |model: Value| {
        let mut value = record("r", "2026-11-16T10:00:00.000Z");
        value["row"]["model"] = model;
        parse(value)
    };
    let named = json!({ "hub": hub(), "sha256": "c".repeat(64) });

    let shared_record = with(named.clone());
    let row = eligible::judge(&shared_record, &shown(), &facts(), &state, at(NOW)).unwrap();
    let scrubbed = scrub::scrub(row, &facts()).unwrap();
    let shared = serde_json::to_value(&scrubbed.row).unwrap();
    assert_eq!(shared["model"], named, "the scrub keeps the four whole");

    let refused = |model: Value| {
        eligible::judge(&with(model), &shown(), &facts(), &state, at(NOW))
            .map(|_| ())
            .unwrap_err()
    };
    let mut unknown = named.clone();
    unknown["hub"]["revision"] = json!("f".repeat(40));
    assert_eq!(refused(unknown), NotShared::ModelNotPinned);
    let mut other_digest = named.clone();
    other_digest["sha256"] = json!(SHA);
    assert_eq!(refused(other_digest), NotShared::ModelNotPinned);
    let mut both = named.clone();
    both["id"] = json!("model.qwen3-8b");
    both["artifact"] = json!("qwen3-8b-q4-k-m");
    assert_eq!(refused(both), NotShared::ModelNotPinned);

    // A hub outside the candidate schema's patterns is refused by the scrub, never trimmed.
    let mut odd = hub();
    odd.repo = "Solo/Eight B".to_owned();
    let odd_facts = FixedFacts {
        hubs: vec![(odd.clone(), "c".repeat(64))],
        ..facts()
    };
    let odd_record = with(json!({ "hub": odd, "sha256": "c".repeat(64) }));
    let row = eligible::judge(&odd_record, &shown(), &odd_facts, &state, at(NOW)).unwrap();
    assert_eq!(
        scrub::scrub(row, &odd_facts).unwrap_err(),
        NotShared::FieldRefused
    );
}

/// Spec F18 D-F18-55: a record that says nothing was drafted, or that it is not known, is shared
/// as one that says nothing of drafting is.
#[test]
fn a_record_in_which_nothing_was_drafted_is_shared_as_before() {
    let (_temp, dir, _lock) = root();
    let state = receipts::state(&dir).unwrap();
    for method in [None, Some("none"), Some("unstated")] {
        let mut value = record("r", "2026-11-16T10:00:00.000Z");
        if let Some(method) = method {
            value["drafting"] = json!({ "method": method });
        }
        let record = parse(value);
        let judged = eligible::judge(&record, &shown(), &facts(), &state, at(NOW));
        assert!(judged.is_ok(), "{method:?}: {judged:?}");
    }
}

#[test]
fn a10_each_condition_left_unmet_gives_its_code() {
    let (_temp, dir, _lock) = root();
    let when = "2026-11-16T10:00:00.000Z";
    let state = receipts::state(&dir).unwrap();
    let judge = |value: Value| {
        let record = parse(value);
        eligible::judge(&record, &shown(), &facts(), &state, at(NOW))
            .map(|_| ())
            .unwrap_err()
    };
    let mut no_row = record("r", when);
    no_row.as_object_mut().unwrap().remove("row");
    no_row["no_row"] = json!({ "code": "NOTHING_MEASURED" });
    assert_eq!(judge(no_row), NotShared::NoRow);

    let mut not_held = record("r", when);
    not_held["require"] = json!({ "held": "unknown", "unknown": ["power.ac_online"] });
    assert_eq!(judge(not_held), NotShared::RequirementNotHeld);

    let mut battery = record("r", when);
    battery["row"]["conditions"]["on_ac"] = json!(false);
    assert_eq!(judge(battery), NotShared::OnBattery);

    let mut hot = record("r", when);
    hot["row"]["conditions"]["thermal_throttle"] = json!(true);
    assert_eq!(judge(hot), NotShared::Throttled);

    let mut old_record = record("r", when);
    old_record.as_object_mut().unwrap().remove("kb");
    assert_eq!(judge(old_record), NotShared::ReleaseNotStated);

    let mut unpinned = record("r", when);
    unpinned["row"]["model"]["sha256"] = json!("0".repeat(64));
    assert_eq!(judge(unpinned), NotShared::ModelNotPinned);

    // A test stand-in is never an engine of the release.
    let mut standin = record("r", when);
    standin["row"]["engine"]["build"] = json!("standin-0");
    assert_eq!(judge(standin), NotShared::EngineNotInRelease);

    // The row cannot say that tokens were drafted, so it is not sent as one without (D-F18-55).
    let mut drafted = record("r", when);
    drafted["drafting"] = json!({ "method": "draft-model" });
    assert_eq!(judge(drafted), NotShared::DraftingNotInRow);

    let mut development = record("r", when);
    development["kb"]["trust"] = json!("development");
    assert_eq!(judge(development), NotShared::DevelopmentTrust);

    assert_eq!(
        judge(record("r", "2026-11-16T08:59:59.999Z")),
        NotShared::BeforeConsent
    );

    let long_ago = Sharing {
        shown_at: Some(at("2026-09-01T00:00:00.000Z")),
        ..shown()
    };
    let old = parse(record("r", "2026-10-01T00:00:00.000Z"));
    assert_eq!(
        eligible::judge(&old, &long_ago, &facts(), &state, at(NOW))
            .map(|_| ())
            .unwrap_err(),
        NotShared::TooOld
    );

    let mut bad_text = record("r", when);
    bad_text["row"]["hardware"]["cpu"]["model"] = json!("CPU at C:\\Users\\someone");
    let record = parse(bad_text);
    let row = eligible::judge(&record, &shown(), &facts(), &state, at(NOW)).unwrap();
    assert_eq!(
        scrub::scrub(row, &facts()).unwrap_err(),
        NotShared::FieldRefused,
        "a text field outside its pattern refuses the row; it is never trimmed"
    );
}

#[test]
fn a11_the_scrub_on_fixture_records() {
    let record = parse(record("rec_a", "2026-11-16T10:00:00.000Z"));
    let row = record.row.as_ref().unwrap();
    let scrubbed = scrub::scrub(row, &facts()).unwrap();
    let shared = serde_json::to_value(&scrubbed.row).unwrap();

    // The five fields the ingest fills are absent.
    for field in ["row_id", "submitted", "source", "source_url", "licence"] {
        assert!(shared.get(field).is_none(), "{field}");
    }
    // The fingerprint is the coarse hash, not the probe's.
    let fingerprint = shared["hardware"]["fingerprint"].as_str().unwrap();
    assert_eq!(fingerprint.len(), 16);
    assert!(!PROFILE_HASH.starts_with(fingerprint));
    // Rounding as stated.
    assert_eq!(shared["hardware"]["memory"]["total_gib"], json!(64.0));
    assert_eq!(
        shared["hardware"]["memory"]["measured_bandwidth_gbps"],
        json!(61.2)
    );
    assert_eq!(shared["hardware"]["gpus"][0]["vram_gib"], json!(24.0));
    assert_eq!(
        shared["hardware"]["storage"]["seq_read_mbps"],
        json!(6540.0)
    );
    // A declared flag with a declared value stays; an undeclared one (a path) and a declared
    // one with an undeclared value are dropped and named.
    assert_eq!(
        shared["engine"]["flags"],
        json!({ "flash_attn": "on", "threads": 8 })
    );
    let mut dropped = scrubbed.dropped_flags.clone();
    dropped.sort();
    assert_eq!(dropped, ["cache_type_k", "model_path"]);
    assert!(!shared.to_string().contains("someone"), "no path leaves");

    // Two machines that differ only in device ids and mount points share the fingerprint:
    // the probe's hash differs, the shared one does not.
    let mut other = record.row.clone().unwrap();
    other.hardware.fingerprint = "0".repeat(64);
    let again = scrub::scrub(&other, &facts()).unwrap();
    assert_eq!(again.row.hardware.fingerprint, fingerprint);
    // A machine that differs in a shared field does not.
    other.hardware.memory.total_gib = 32.0;
    assert_ne!(
        scrub::scrub(&other, &facts())
            .unwrap()
            .row
            .hardware
            .fingerprint,
        fingerprint
    );

    // The result passes the shared row's schema: closed, read back by its own type.
    let schema =
        serde_json::to_value(schemars::schema_for!(fire_types::telemetry::ShareRow)).unwrap();
    let allowed: Vec<&String> = schema["properties"].as_object().unwrap().keys().collect();
    for key in shared.as_object().unwrap().keys() {
        assert!(allowed.contains(&key), "{key}");
    }
}

/// A-F18-20 (D-F18-46): the coefficients leave rounded, and an entry of their `priors` the
/// release does not hold — or holds for another coefficient — is dropped and named; the ingest
/// holds the same row to the same release the same way.
#[test]
fn a20_the_coefficients_priors_are_held_to_the_release() {
    let mut value = record("rec_c", "2026-11-16T10:00:00.000Z");
    value["row"]["coefficients"] = json!({
        "estimator_version": 1,
        "pool": "vram",
        "achieved_gbps": 412.345_67,
        "bandwidth_fraction": 0.712_49,
        "pp_reference_tps": 2104.04,
        "priors": {
            "achieved_gbps": "prior.nvidia-cuda.13g5-to-25g5.achieved",
            // Held by the release, but for another coefficient.
            "bandwidth_fraction": "prior.nvidia-cuda.13g5-to-25g5.pp",
            // Not a row of the release at all.
            "pp_reference_tps": "prior.not-in-this-release"
        }
    });
    let record = parse(value);
    let scrubbed = scrub::scrub(record.row.as_ref().unwrap(), &facts()).unwrap();
    let coefficients = scrubbed.row.coefficients.clone().unwrap();
    assert_eq!(coefficients.achieved_gbps, Some(412.3));
    assert_eq!(coefficients.bandwidth_fraction, Some(0.712));
    assert_eq!(coefficients.pp_reference_tps, Some(2104.0));
    assert_eq!(
        coefficients.priors.achieved_gbps.as_deref(),
        Some("prior.nvidia-cuda.13g5-to-25g5.achieved")
    );
    assert_eq!(coefficients.priors.bandwidth_fraction, None);
    assert_eq!(coefficients.priors.pp_reference_tps, None);
    let mut dropped = scrubbed.dropped_flags.clone();
    dropped.retain(|name| name.starts_with("coefficients."));
    dropped.sort();
    assert_eq!(
        dropped,
        [
            "coefficients.priors.bandwidth_fraction",
            "coefficients.priors.pp_reference_tps"
        ]
    );
    // The preview names them beside the flags.
    let (_temp, dir, _lock) = root();
    let queue = queue_of(std::slice::from_ref(&record), &shown(), &dir);
    let preview = send::preview(&queue);
    assert!(
        preview.envelopes[0]
            .dropped_flags
            .contains(&"rec_c: coefficients.priors.pp_reference_tps".to_owned())
    );
    // A row with nothing held keeps its figures and leaves `priors` out.
    let mut held = coefficients;
    held.priors.achieved_gbps = None;
    let written = serde_json::to_value(&held).unwrap();
    assert!(written.get("priors").is_none());
}

#[test]
fn the_local_sharing_decision_covers_legacy_and_local_measurements_only() {
    use fire_state::{InitOptions, RecordFile, RelPath, layout};
    use fire_telemetry::share::document;
    use fire_types::{InstallScope, MachineId};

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
    let file = RecordFile::new(&dir, RelPath::new(layout::files::BENCH_RESULTS).unwrap());
    for (id, machine) in [
        ("rec_old", None),
        ("rec_other", Some(MachineId::generate())),
        ("rec_here", Some(local)),
    ] {
        let mut item = record(id, "2026-11-16T10:00:00.000Z");
        if let Some(machine) = machine {
            item["machine_id"] = json!(machine);
        }
        file.append(&lock, &item).unwrap();
    }
    let queue = document::queue(&document::Context {
        dir: &dir,
        sharing: shown(),
        facts: Some(&facts()),
        endpoint: Err(SendFailure::Offline),
        now: at(NOW),
    })
    .unwrap();
    assert_eq!(
        queue
            .queued
            .iter()
            .map(|r| r.record_id.as_str())
            .collect::<Vec<_>>(),
        ["rec_old", "rec_here"]
    );
    let history = document::records(&dir).unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(history[0].machine_id, None);
    assert!(history[0].is_local_to(local));
    assert!(!history[1].is_local_to(local));
    assert_eq!(history[2].machine_id, Some(local));
}

#[test]
fn a11_privacy_nothing_of_the_person_or_the_machines_identity_leaves() {
    let (_temp, dir, lock) = root();
    let local = fire_types::MachineId::generate();
    let mut measured = record("rec_a", "2026-11-16T10:00:00.000Z");
    measured["machine_id"] = json!(local);
    let records = vec![parse(measured)];
    let transport = Recording::answering(vec![Ok(ok(
        &json!({ "accepted": [{ "index": 0, "row_id": "u0123456789abcdef01234567" }], "rejected": [] }),
    ))]);
    send_all(&dir, &lock, &records, &shown(), &transport);
    let bodies = transport.bodies.borrow();
    let body = &bodies[0].1;
    assert!(!body.contains(&local.to_string()));
    // Hardware specs and speeds only: no host or user name, no path, no serial or address,
    // no id of the machine or the record, and the time not even as a day.
    let host = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default();
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    for needle in [
        "someone",
        ":/",
        ":\\",
        "rec_a",
        "row_01",
        PROFILE_HASH,
        "2026-",
        "T10:",
        "service_id",
        "machine_id",
        "submitted",
    ] {
        assert!(!body.contains(needle), "{needle} leaked");
    }
    for name in [host, user] {
        if name.len() > 3 {
            assert!(
                !body.to_lowercase().contains(&name.to_lowercase()),
                "{name} leaked"
            );
        }
    }
    let envelope: ShareEnvelope = serde_json::from_str(body).unwrap();
    assert_eq!(envelope.schema, "ever-fire/share@1");
    assert_eq!(envelope.kb.release, 43);
}

#[test]
fn a12_the_preview_is_byte_for_byte_what_the_transport_receives() {
    let (_temp, dir, lock) = root();
    let records = vec![
        parse(record("rec_a", "2026-11-16T10:00:00.000Z")),
        parse(record("rec_b", "2026-11-16T10:05:00.000Z")),
    ];
    let preview = send::preview(&queue_of(&records, &shown(), &dir));
    assert_eq!(preview.envelopes.len(), 1);
    assert_eq!(preview.envelopes[0].records, ["rec_a", "rec_b"]);
    let transport = Recording::answering(vec![Ok(ok(&json!({
        "accepted": [{ "index": 0, "row_id": "u0123456789abcdef01234567" }],
        "rejected": [{ "index": 1, "code": "DUPLICATE" }]
    })))]);
    let sent = send_all(&dir, &lock, &records, &shown(), &transport);
    let bodies = transport.bodies.borrow();
    assert_eq!(bodies.len(), 1);
    assert_eq!(bodies[0].0, "http://127.0.0.1:9/v1/rows");
    assert_eq!(
        bodies[0].1, preview.envelopes[0].body,
        "the preview is the bytes"
    );
    let receipt = &sent.receipts[0];
    assert_eq!(receipt.body, bodies[0].1);
    assert_eq!(receipt.body_sha256, send::body_sha256(&bodies[0].1));
    assert_eq!(receipt.body_sha256, preview.envelopes[0].body_sha256);
    assert_eq!(receipts::receipts(&dir, 10).unwrap(), sent.receipts);
}

#[test]
fn a13_a_row_rejected_for_good_is_not_sent_again_and_a_timeout_leaves_it_queued() {
    let (_temp, dir, lock) = root();
    let records = vec![
        parse(record("rec_a", "2026-11-16T10:00:00.000Z")),
        parse(record("rec_b", "2026-11-16T10:05:00.000Z")),
    ];
    let transport = Recording::answering(vec![Ok(ok(&json!({
        "accepted": [{ "index": 0, "row_id": "u0123456789abcdef01234567" }],
        "rejected": [{ "index": 1, "code": "ENGINE_UNKNOWN" }]
    })))]);
    send_all(&dir, &lock, &records, &shown(), &transport);
    let queue = queue_of(&records, &shown(), &dir);
    assert_eq!(queue.queued.len(), 0);
    let codes: Vec<_> = queue.not_shared.iter().map(|not| not.code).collect();
    assert_eq!(
        codes,
        [NotShared::RejectedByIngest, NotShared::AlreadyShared]
    );
    // Clearing the receipts never sends a row twice.
    receipts::clear(&dir, &lock).unwrap();
    assert_eq!(queue_of(&records, &shown(), &dir).queued.len(), 0);

    // A timeout leaves no receipt, the row queued, and the back-off doubling.
    let (_temp, dir, lock) = root();
    let one = vec![parse(record("rec_c", "2026-11-16T10:00:00.000Z"))];
    for (attempt, hours) in [(1_u32, 1_i128), (2, 2), (3, 4)] {
        let transport = Recording::answering(vec![Err(SendFailure::Timeout)]);
        let sent = send_all(&dir, &lock, &one, &shown(), &transport);
        assert_eq!(sent.failure, Some(SendFailure::Timeout));
        assert_eq!(sent.receipts.len(), 0);
        let state = receipts::state(&dir).unwrap();
        assert_eq!(state.failures, attempt);
        assert_eq!(state.last_failure, Some(SendFailure::Timeout));
        assert_eq!(
            state.next_attempt.unwrap().unix_millis() - at(NOW).unix_millis(),
            hours * 3_600_000
        );
    }
    assert_eq!(receipts::receipts(&dir, 10).unwrap().len(), 0);
    assert_eq!(queue_of(&one, &shown(), &dir).queued.len(), 1);
}
