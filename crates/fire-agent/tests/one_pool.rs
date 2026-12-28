// SPDX-License-Identifier: Apache-2.0
//! The plan of a machine whose processor and graphics processor share one pool and whose driver
//! gives the device no memory figure: the NVIDIA GB10 (spec F02, D-F02-85, A-F02-74).
//!
//! The release is the knowledge base's own, copied into `crates/fire-types/tests/kb/`. The machine
//! is a profile **written from published facts, no evidence about hardware**: the project owns no
//! such machine, so what this proves is what Fire plans there, not that the plan runs there.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use fire_agent::validate::Constraints;
use fire_agent::{Knowledge, Serving, Site};
use fire_estimate::budget::{Budgets, DeviceBudget, budgets};
use fire_kb::test_support::BundleBuilder;
use fire_kb::{Release, profile_facts};
use fire_types::kb::{BundleManifest, MemoryPool, Slot, ThresholdsPolicy};
use fire_types::{GpuKind, Intent, MachineProfile, ReasonCode};
use serde_json::{Value, json};

/// The release fixture this test plans on.
const RELEASE: &str = "edge-368";

const GIB: u64 = 1 << 30;

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn bundle_files(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) if text.starts_with("files/") => out.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| bundle_files(item, out)),
        Value::Object(fields) => fields.values().for_each(|item| bundle_files(item, out)),
        _ => {}
    }
}

/// The release fixture, with `add` given each of its indices by name before it is loaded.
fn release_with(add: &[fn(&str, &mut Value)]) -> Arc<Release> {
    let dir = root()
        .join("crates/fire-types/tests/kb")
        .join(RELEASE)
        .join("index");
    let mut files = BTreeMap::new();
    let mut carried = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|kind| kind != "json") {
            continue;
        }
        let mut index: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        for add in add {
            add(&name, &mut index);
        }
        bundle_files(&index, &mut carried);
        files.insert(format!("index/{name}"), serde_json::to_vec(&index).unwrap());
    }
    for path in carried {
        files.insert(path, b"{}".to_vec());
    }
    let bundle = BundleBuilder::new().build();
    let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    Release::load(manifest, bundle.manifest_sha256, &files).unwrap()
}

/// The reserve requested of the knowledge base for this machine (`KR-FPROBE-9`): a share of what
/// is available now, before the rules that answer from the total. The fixture is older than it.
fn the_reserve(name: &str, index: &mut Value) {
    if name != "classes.json" {
        return;
    }
    let rule = json!({
        "id": "gb10-shared",
        "when": { "all": [
            { "fact": "gpus[best].pci.vendor_id", "eq": "10de" },
            { "fact": "gpus[best].pci.device_id", "eq": "2e12" },
        ] },
        "value": { "from": "memory.available_bytes", "minus_max": { "gib": 8, "percent": 15 } },
    });
    index["rules"]["usable_model_memory"]
        .as_array_mut()
        .unwrap()
        .insert(0, rule);
}

/// The speed figures for the same device through Vulkan (`KR-FPROBE-10`, D-K14-27). One GB10
/// ran the 3.82 GB reference file with flash attention both on and off. Count one contributor.
/// See <https://github.com/ggml-org/llama.cpp/discussions/10879>, read on 2026-12-20. The
/// fixture has figures for this device with CUDA alone.
fn the_speed_figures(name: &str, index: &mut Value) {
    if name != "results.json" {
        return;
    }
    let when = json!({ "all": [
        { "fact": "gpus[best].vendor", "eq": "nvidia" },
        { "fact": "gpus[best].pci.device_id", "eq": "2e12" },
        { "fact": "summary.best_device_rule", "in": ["integrated", "unified"] },
    ] });
    let mut achieved = json!({
        "id": "prior.nvidia-shared-vulkan.achieved", "coefficient": "achieved_gbps",
        "pool": "unified", "value": 231, "low": 224, "high": 231,
    });
    let mut reading = json!({
        "id": "prior.nvidia-shared-vulkan.pp", "coefficient": "pp_reference_tps",
        "reference_params_b": 6.74, "value": 3322, "low": 2790, "high": 3322,
    });
    for row in [&mut achieved, &mut reading] {
        row["when"] = when.clone();
        row["backends"] = json!(["vulkan"]);
        row["spread"] = json!("range");
        row["rows"] = json!(1);
        row["basis"] = json!("derived");
        row["derived"] = json!("2026-12-20");
    }
    index["priors"]
        .as_array_mut()
        .unwrap()
        .extend([achieved, reading]);
}

/// Everything this machine needs of the knowledge base.
const REQUESTED: &[fn(&str, &mut Value)] = &[the_reserve, the_speed_figures];

fn gb10() -> MachineProfile {
    let path = root().join("crates/fire-probe/tests/profiles/linux-nvidia-gb10.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// The same machine as the probe described it before D-F02-85: the device as every NVIDIA card,
/// with no memory figure at all.
fn gb10_before() -> MachineProfile {
    let mut profile = gb10();
    profile.memory.unified = None;
    profile.gpus[0].kind = GpuKind::Discrete;
    profile.gpus[0].shared_memory_bytes = None;
    profile
}

/// What the release's class rules and margins give a model on this machine.
fn budgets_of(release: &Release, profile: &MachineProfile) -> Budgets {
    let thresholds = release
        .policy()
        .thresholds
        .as_ref()
        .and_then(|block| ThresholdsPolicy::from_open(block).ok());
    budgets(
        release.class_rules().unwrap(),
        &profile_facts(profile),
        thresholds.as_ref(),
    )
}

#[test]
fn a_device_of_unknown_memory_is_planned_on_the_processor() {
    let release = release_with(REQUESTED);
    let profile = gb10_before();
    let budgets = budgets_of(&release, &profile);
    assert_eq!(budgets.summary.best_device_rule, None);
    assert_eq!(budgets.summary.best_device_id.as_deref(), Some("cpu"));
    assert_eq!(budgets.best.unwrap().pool, MemoryPool::Ram);
}

#[test]
fn the_gb10_gets_a_plan_on_its_graphics_processor() {
    let release = release_with(REQUESTED);
    let profile = gb10();
    let gpu = profile.gpus[0].id.clone();

    let budgets = budgets_of(&release, &profile);
    assert_eq!(
        budgets.summary.usable_model_memory_rule.as_deref(),
        Some("gb10-shared")
    );
    let best = budgets.best.unwrap();
    assert_eq!(best.device, gpu.as_str());
    assert_eq!(best.pool, MemoryPool::Unified);
    // 116 GiB available less 15 per cent of it.
    assert_eq!(best.available_bytes() / GIB, 98);

    // The driver these machines ship serves CUDA 13.0, so the CUDA 13.5 build stays out.
    planned_on_the_graphics_processor(&release, &profile, "linux-arm64-vulkan", &best);

    // A driver that serves it gets the CUDA build.
    let mut newer = profile;
    newer.gpus[0].driver.max_cuda = Some("13.5".to_owned());
    planned_on_the_graphics_processor(&release, &newer, "linux-arm64-cuda13", &best);
}

/// Every intent's first choice on llama.cpp: the build's variant, nothing in the way, and no more
/// memory than the reserve leaves.
fn planned_on_the_graphics_processor(
    release: &Arc<Release>,
    profile: &MachineProfile,
    variant: &str,
    best: &DeviceBudget,
) {
    let site = Site::new(release, profile);
    for intent in [Intent::Fastest, Intent::Balanced, Intent::Smartest] {
        let ranking = site.ranking(intent, Slot::Text, &Constraints::default());
        let first = ranking
            .ranked
            .iter()
            .find(|ranked| ranked.candidate.engine.as_str() == "engine.llama-cpp")
            .unwrap_or_else(|| panic!("nothing ranked: {:?}", ranking.filtered));
        let steps = site.steps(&Serving::of("text", first));
        assert!(
            steps.blockers.is_empty(),
            "{intent:?}: {:?}",
            steps.blockers
        );
        assert_eq!(steps.variant.as_deref(), Some(variant), "{intent:?}");
        let claim = first.memory.claim().unwrap();
        for held in &claim.0 {
            assert_eq!(held.device, best.device, "{intent:?}");
            assert_eq!(held.pool, MemoryPool::Unified, "{intent:?}");
            assert!(held.bytes <= best.available_bytes(), "{intent:?}");
        }
    }
}

/// Why the speed figures have to be released before this change is: with the driver these machines
/// ship, the one build that runs on them has no estimate, and nothing is ranked at all.
#[test]
fn without_the_speed_figures_nothing_is_ranked_with_the_driver_it_ships() {
    let release = release_with(&[the_reserve]);
    let profile = gb10();
    let ranking = Site::new(&release, &profile).ranking(
        Intent::Balanced,
        Slot::Text,
        &Constraints::default(),
    );
    assert_eq!(ranking.ranked.len(), 0);
    let no_figure = ranking
        .filtered
        .iter()
        .flat_map(|kept_out| &kept_out.reasons)
        .any(|reason| reason.code == ReasonCode::NoSpeedPrior);
    assert!(no_figure, "{:?}", ranking.filtered);
}

/// Why the reserve has to be released before this change is: without it the budget is the total
/// less what the rule for a desktop with shared memory leaves, whatever else holds memory.
#[test]
fn without_the_reserve_the_budget_ignores_what_is_in_use() {
    let release = release_with(&[the_speed_figures]);
    let mut profile = gb10();
    profile.memory.available_bytes = Some(20 * GIB);
    let budgets = budgets_of(&release, &profile);
    assert_eq!(
        budgets.summary.usable_model_memory_rule.as_deref(),
        Some("apple-unified")
    );
    assert_eq!(budgets.best.unwrap().available_bytes() / GIB, 117);
}
