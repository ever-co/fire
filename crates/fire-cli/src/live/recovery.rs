// SPDX-License-Identifier: Apache-2.0
//! Exercise the real child lifecycle and HTTP path without a GPU or a model download.
#![allow(clippy::unwrap_used)]

use std::fs;

use fire_brain::{ActionSchema, Enumerations, PromptRef};
use fire_kb::verify::sha256_hex;
use fire_types::RunState;
use fire_types::kb::ArtifactPin;
use fire_types::profile::{BackendStatus, GpuKind, GpuVendor};
use serde_json::{Value, json};

use super::policy::{BrainSpec, Variant};
use super::*;

fn pin(root: &Path, id: &str, data: &[u8], kind: &str) -> ArtifactPin {
    let digest = sha256_hex(data);
    fs::write(root.join("blobs").join(&digest), data).unwrap();
    serde_json::from_value(json!({
        "id": id, "kind": kind, "urls": ["https://example.org/fixture"],
        "bytes": data.len(), "sha256": digest, "licence": "MIT", "format":"tar.gz",
        "gated": false, "requires_acceptance": false, "restricted": "none",
        "supply_chain": "hashed-archive"
    }))
    .unwrap()
}

fn runtime(root: &Path, archive: &[u8], mode: &str) -> Runtime {
    let mut args = vec![
        mode.to_owned(),
        root.join("journal").to_string_lossy().into_owned(),
    ];
    args.extend(["{host}", "{port}", "{model}", "{alias}"].map(String::from));
    let backend = if mode.starts_with("cpu") {
        "cpu"
    } else {
        "vulkan"
    };
    let id = format!("fixture.{mode}");
    if backend == "vulkan" {
        args.extend(["{device}", "{layers}"].map(String::from));
    }
    let mut doc = json!({
        "backend":backend, "os":"linux", "arch":"x86_64", "artifact":id,
        "binary":"bin/engine", "args":args
    });
    if backend == "vulkan" {
        doc["device_prefix"] = json!("VK");
        doc["probe_args"] = json!(["--enumerate"]);
        doc["min_vulkan"] = json!("1.2");
    }
    let variant: Variant = serde_json::from_value(doc).unwrap();
    Runtime {
        variant,
        pin: pin(root, &id, archive, "runtime-archive"),
    }
}

fn fixture(root: &Path, modes: &[&str]) -> LiveBrain {
    fs::create_dir(root.join("blobs")).unwrap();
    fs::write(root.join("journal"), []).unwrap();
    let script = include_str!("../../tests/fixtures/live_sidecar.py").replace("\r\n", "\n");
    let writer = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
    let mut tar = tar::Builder::new(writer);
    let mut header = tar::Header::new_gnu();
    header.set_mode(0o755);
    header.set_size(script.len() as u64);
    header.set_cksum();
    tar.append_data(&mut header, "bin/engine", script.as_bytes())
        .unwrap();
    let archive = tar.into_inner().unwrap().finish().unwrap();
    let mut gpu = GpuFacts {
        vendor: GpuVendor::Intel,
        kind: GpuKind::Discrete,
        name: Some("Test Adapter".to_owned()),
        vram_free_bytes: Some(4096),
        ..GpuFacts::default()
    };
    gpu.backends.vulkan = BackendStatus::Ok;
    gpu.driver.vulkan_api = Some("1.3".to_owned());
    let plan = Plan {
        model: BrainSpec {
            id: "fixture.brain".to_owned(),
            model: "fixture.weights".to_owned(),
            max_layers: 8,
            memory_reserve_bytes: 64,
        },
        weights: pin(root, "fixture.weights", b"model fixture", "model-file"),
        runtimes: modes
            .iter()
            .map(|mode| runtime(root, &archive, mode))
            .collect(),
    };
    LiveBrain {
        media: LiveMedia::new(root, None).unwrap(),
        plan,
        diagnostic: true,
        ram: 8192,
        gpus: vec![gpu],
        run: Mutex::new(Run::default()),
    }
}

fn question() -> BrainCall {
    BrainCall::new(
        RunState::Plan,
        PromptRef::new("fixture"),
        ActionSchema::build(
            RunState::Plan,
            Enumerations::new().with_slot("text", ["fixture.first"]),
        ),
    )
}

fn journal(root: &Path) -> Vec<Value> {
    fs::read_to_string(root.join("journal"))
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

#[test]
fn a_failed_gpu_is_reaped_then_the_cpu_answers_and_is_reused() {
    for mode in ["exit", "failure", "invalid"] {
        let scratch = tempfile::tempdir().unwrap();
        let brain = fixture(scratch.path(), &[mode, "cpu"]);
        for _ in 0..2 {
            let answer = block_on(brain.decide(question())).unwrap();
            assert_eq!(answer.action.to_json()["candidate"], "fixture.first");
            assert_eq!(answer.usage.completion_tokens, 9);
        }
        let rows = journal(scratch.path());
        let starts: Vec<_> = rows
            .iter()
            .filter(|row| row["event"] == "start")
            .map(|row| row["mode"].as_str().unwrap())
            .collect();
        assert_eq!(starts, [mode, "cpu"]);
        let questions: Vec<_> = rows
            .iter()
            .filter(|row| row["event"] == "question")
            .collect();
        assert_eq!(questions.len(), if mode == "exit" { 2 } else { 3 });
        assert!(
            questions
                .iter()
                .all(|row| row["data"] == questions[0]["data"])
        );
        drop(brain);
        for row in rows {
            assert!(!Path::new("/proc").join(row["pid"].to_string()).exists());
        }
    }
}

#[test]
fn an_incomplete_or_failed_device_list_falls_back_before_gpu_start() {
    for mode in ["oversize", "error"] {
        let scratch = tempfile::tempdir().unwrap();
        let mut brain = fixture(scratch.path(), &["alternative", "cpu"]);
        brain.plan.runtimes[0]
            .variant
            .probe_args
            .push(mode.to_owned());
        let answer = block_on(brain.decide(question())).unwrap();
        assert_eq!(answer.usage.completion_tokens, 9);
        let rows = journal(scratch.path());
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().all(|row| row["mode"] == "cpu"));
    }
}

#[test]
fn corrupt_gpu_bytes_are_never_executed_and_do_not_block_cpu() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let mut brain = fixture(root, &["alternative", "cpu"]);
    let pin = pin(
        root,
        "fixture.alternative",
        b"initial bytes",
        "runtime-archive",
    );
    fs::write(
        root.join("blobs").join(sha256_hex(b"initial bytes")),
        b"changed bytes",
    )
    .unwrap();
    brain.plan.runtimes[0].pin = pin;
    let answer = block_on(brain.decide(question())).unwrap();
    assert_eq!(answer.usage.completion_tokens, 9);
    let rows = journal(root);
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|row| row["mode"] == "cpu"));
}

#[test]
fn unusable_weights_cannot_start_any_child_or_impersonate_a_local_answer() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let mut brain = fixture(root, &["alternative", "cpu"]);
    fs::write(
        root.join("blobs").join(sha256_hex(b"model fixture")),
        b"model changed",
    )
    .unwrap();
    assert!(block_on(brain.decide(question())).is_err());
    brain.diagnostic = false;
    let answer = block_on(brain.decide(question())).unwrap();
    assert_eq!(answer.action.to_json()["candidate"], "fixture.first");
    assert_eq!(brain.info().kind, BrainKind::None);
    assert_eq!(journal(root), Vec::<Value>::new());
}

#[test]
fn terminal_failures_use_kb_defaults_without_restarting_children() {
    let scratch = tempfile::tempdir().unwrap();
    let root = scratch.path();
    let mut brain = fixture(root, &["failure", "cpu-failure"]);
    brain.diagnostic = false;
    for _ in 0..2 {
        let answer = block_on(brain.decide(question())).unwrap();
        assert_eq!(answer.action.to_json()["candidate"], "fixture.first");
        assert_eq!(brain.info().kind, BrainKind::None);
    }
    let rows = journal(root);
    assert_eq!(rows.len(), 4);
    assert_eq!(rows[1]["mode"], "failure");
    assert_eq!(rows[3]["mode"], "cpu-failure");
    for row in rows {
        assert!(!Path::new("/proc").join(row["pid"].to_string()).exists());
    }
}

#[test]
fn a_second_eligible_vulkan_runtime_can_answer_before_the_cpu() {
    let scratch = tempfile::tempdir().unwrap();
    let brain = fixture(scratch.path(), &["failure", "alternative", "cpu"]);
    block_on(brain.decide(question())).unwrap();
    let rows = journal(scratch.path());
    assert_eq!(rows.last().unwrap()["mode"], "alternative");
    assert_eq!(rows.len(), 4);
}
