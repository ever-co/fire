// SPDX-License-Identifier: Apache-2.0
//! The class rules against machines that were really probed (spec F03).
//!
//! F02 records a profile per machine it has been run on, and those files are the only honest test
//! of the adapter: they carry what a real platform answers and, more usefully, what it does not —
//! a Windows adapter that reports no kind and no free memory, a laptop with no unified-memory
//! flag, a server with two identical cards. A rule set written against a hand-made profile agrees
//! with itself; one written against these does not get the chance.
//!
//! The rule set below mirrors the shape of the knowledge base's `best_device` section, with its
//! two boundaries as they stood when this was written. It is a fixture, not a copy of the truth:
//! the numbers that decide a real machine's class live in `ever-co/fire-kb/classes/rules.yaml`
//! and nowhere in this repository (D-F03-31). What is asserted here is that Fire applies whatever
//! it is given, in the order it is given, over a profile a real machine produced.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use fire_kb::{FactValue, Facts, profile_facts, summarise};
use fire_types::MachineProfile;
use fire_types::kb::{ClassRules, FactPath};
use serde_json::json;

/// One of the machines F02 has been run on.
///
/// A profile that is not there is a failure, not a reason to skip. These tests exist to run the
/// rules over real machines, and one that cannot find its machine has checked nothing: if the
/// files are ever moved or renamed, this is where that has to be noticed, because a test that
/// passes by not running is indistinguishable from one that passed.
fn recorded(name: &str) -> MachineProfile {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../fire-probe/tests/profiles")
        .join(format!("{name}.json"));
    let text = std::fs::read_to_string(&path).unwrap_or_else(|error| {
        panic!(
            "the recorded profile {} cannot be read ({error}); F02 keeps one per machine it has              been run on, and these tests are worth nothing without them",
            path.display()
        )
    });
    serde_json::from_str(&text)
        .unwrap_or_else(|error| panic!("{} is not a machine profile: {error}", path.display()))
}

/// A rule set shaped like the knowledge base's. Every number here is a fixture.
// One rule set written out in full is easier to check against the real file than one assembled
// from parts, which is the whole point of this fixture.
#[allow(clippy::too_many_lines)]
fn rules() -> ClassRules {
    serde_json::from_value(json!({
        "rules_version": 2,
        "best_device": {
            "fallback": "cpu",
            "prefer": [
                {
                    "id": "discrete",
                    "when": { "all": [
                        { "fact": "gpus[candidate].kind", "ne": "virtual" },
                        { "fact": "gpus[candidate].kind", "ne": "integrated" },
                        { "fact": "gpus[candidate].vram_total_bytes", "gte": 2_147_483_648.0 }
                    ]},
                    "rank_by": { "fact": "gpus[candidate].vram_free_bytes", "order": "largest" }
                },
                {
                    "id": "unified",
                    "when": { "all": [
                        { "fact": "memory.unified", "eq": true },
                        { "fact": "gpus[candidate].kind", "ne": "virtual" }
                    ]},
                    "rank_by": { "fact": "gpus[candidate].shared_memory_bytes", "order": "largest" }
                },
                {
                    "id": "integrated",
                    "when": { "all": [
                        { "fact": "gpus[candidate].kind", "ne": "virtual" },
                        { "fact": "gpus[candidate].shared_memory_bytes", "gte": 8_589_934_592.0 }
                    ]},
                    "rank_by": { "fact": "gpus[candidate].shared_memory_bytes", "order": "largest" }
                }
            ]
        },
        "usable_model_memory": [
            {
                "id": "cpu",
                "when": { "fact": "summary.best_device_id", "eq": "cpu" },
                "value": {
                    "from": "memory.available_bytes",
                    "minus_max": { "gib": 4.0, "percent": 15.0 }
                }
            },
            {
                "id": "apple-unified",
                "when": { "fact": "summary.best_device_rule", "eq": "unified" },
                "value": { "from": "gpus[best].shared_memory_bytes", "minus_gib": 4.0 }
            },
            {
                "id": "discrete-gpu",
                "when": { "fact": "summary.best_device_rule", "eq": "discrete" },
                "value": { "from": "gpus[best].vram_free_bytes", "minus_gib": 0.5 }
            },
            {
                "id": "discrete-gpu-total",
                "when": { "fact": "summary.best_device_rule", "eq": "discrete" },
                "value": { "from": "gpus[best].vram_total_bytes", "minus_gib": 1.5 }
            },
            {
                "id": "integrated-shared",
                "when": { "fact": "summary.best_device_rule", "eq": "integrated" },
                "value": {
                    "from": "gpus[best].shared_memory_bytes",
                    "minus_max": { "gib": 4.0, "percent": 15.0 }
                }
            }
        ],
        "tiers": [
            { "id": "xs", "below": 6.0 },
            { "id": "s", "below": 12.0 },
            { "id": "m", "below": 24.0 },
            { "id": "l", "below": 48.0 },
            { "id": "xl", "below": 96.0 },
            { "id": "xxl" }
        ],
        "families": [
            { "id": "nvidia", "when": { "all": [
                { "fact": "summary.best_device_id", "ne": "cpu" },
                { "fact": "gpus[best].vendor", "eq": "nvidia" }
            ]}},
            { "id": "apple", "when": { "all": [
                { "fact": "summary.best_device_id", "ne": "cpu" },
                { "fact": "gpus[best].vendor", "eq": "apple" }
            ]}},
            { "id": "intel-gpu", "when": { "all": [
                { "fact": "summary.best_device_id", "ne": "cpu" },
                { "fact": "gpus[best].vendor", "eq": "intel" }
            ]}},
            { "id": "cpu" }
        ],
        "tags": [
            { "id": "laptop", "when": { "fact": "power.form_factor", "eq": "laptop" } },
            { "id": "avx512", "when": { "fact": "cpu.isa", "has": "avx512f" } },
            { "id": "wsl2-available", "when": { "fact": "os.wsl.available", "eq": true } },
            { "id": "hypervisor-host", "when": { "fact": "os.hypervisor_present", "eq": true } },
            { "id": "display-on-best-gpu",
              "when": { "fact": "gpus[best].drives_display", "eq": true } },
            { "id": "slow-disk",
              "when": { "fact": "storage[model_store].seq_read_mbps", "lt": 500.0 } }
        ],
        "sources": [{ "url": "https://example.org/classes", "read": "2026-11-01" }],
        "reviewed": "2026-11-13"
    }))
    .unwrap()
}

#[test]
fn two_identical_cards_go_to_the_one_the_probe_listed_first() {
    let profile = recorded("linux-nvidia-server");
    let summary = summarise(&rules(), &profile_facts(&profile));
    assert_eq!(summary.best_device_rule.as_deref(), Some("discrete"));
    assert_eq!(
        summary.best_device_id.as_deref(),
        Some("gpu:pci:0000:41:00.0"),
        "the cards report the same free memory, so the probe's order decides"
    );
    assert_eq!(summary.family.as_deref(), Some("nvidia"));
    assert_eq!(
        summary.usable_model_memory_rule.as_deref(),
        Some("discrete-gpu")
    );
    assert!(
        summary.tags.contains(&"avx512".to_owned()),
        "{:?}",
        summary.tags
    );
    assert_eq!(summary.warnings, Vec::new());
}

#[test]
fn a_unified_machine_uses_its_graphics_and_not_its_processor() {
    let profile = recorded("apple-silicon-laptop");
    let summary = summarise(&rules(), &profile_facts(&profile));
    assert_eq!(summary.best_device_rule.as_deref(), Some("unified"));
    assert_eq!(summary.family.as_deref(), Some("apple"));
    assert_eq!(
        summary.usable_model_memory_rule.as_deref(),
        Some("apple-unified")
    );
    assert!(summary.tags.contains(&"laptop".to_owned()));
    // The processor reports no AVX-512 and the adapter does not invent one for it.
    assert!(!summary.tags.contains(&"avx512".to_owned()));
}

#[test]
fn a_pool_below_the_line_leaves_the_machine_on_its_processor() {
    let profile = recorded("cpu-only-8gb-laptop");
    let summary = summarise(&rules(), &profile_facts(&profile));
    assert_eq!(
        summary.best_device_id.as_deref(),
        Some("cpu"),
        "a 4 GiB shared pool is below the fixture's line, so no rule claims the card"
    );
    assert_eq!(summary.best_device_rule, None);
    assert_eq!(summary.family.as_deref(), Some("cpu"));
    assert_eq!(summary.usable_model_memory_rule.as_deref(), Some("cpu"));
    // There is a card, and nothing chose it, so a term about the best card is unknown.
    assert!(!summary.tags.contains(&"display-on-best-gpu".to_owned()));
}

#[test]
fn a_windows_adapter_that_reports_no_kind_is_still_decided_by_its_size() {
    let profile = recorded("this-machine");
    // The one adapter reports `kind: unknown`, 32 MiB of its own and a 1.72 GiB shared pool:
    // too little for either rule, whatever the platform could not say about it.
    let summary = summarise(&rules(), &profile_facts(&profile));
    assert_eq!(summary.best_device_id.as_deref(), Some("cpu"));
    assert_eq!(summary.best_device_rule, None);
    assert_eq!(summary.family.as_deref(), Some("cpu"));
    assert_eq!(summary.usable_model_memory_rule.as_deref(), Some("cpu"));
    // 15.16 GiB available, less the larger of 4 GiB and 15 per cent.
    assert_eq!(summary.usable_model_memory_bytes, Some(11_980_124_160));
    assert_eq!(summary.hardware_class.as_deref(), Some("cpu.s"));
    // The adapter carried the probe's own warnings through as codes.
    assert!(summary.tags.contains(&"hypervisor-host".to_owned()));
    assert!(summary.tags.contains(&"wsl2-available".to_owned()));
    assert_eq!(summary.warnings, Vec::new());
}

#[test]
fn the_adapter_reshapes_what_a_fact_path_asks_for_and_invents_nothing() {
    let profile = recorded("linux-nvidia-server");
    let facts = profile_facts(&profile);
    let path = |text: &str| text.parse::<FactPath>().unwrap();

    // The volume that holds the model store is selected by what it holds, not by its position.
    assert!(matches!(
        facts.fact(&path("storage[model_store].free_bytes")),
        Some(FactValue::Number(_))
    ));
    // The instruction sets are a list a rule can say `has` of.
    let Some(FactValue::List(isa)) = facts.fact(&path("cpu.isa")) else {
        panic!("cpu.isa is a list");
    };
    assert!(isa.contains(&FactValue::Text("avx512f".to_owned())));
    assert!(
        !isa.contains(&FactValue::Text("neon".to_owned())),
        "a flag the processor does not have is not in the list"
    );
    // A fact this machine did not answer stays missing rather than becoming a default.
    assert_eq!(facts.fact(&path("memory.measured_bandwidth_gbps")), None);
}
