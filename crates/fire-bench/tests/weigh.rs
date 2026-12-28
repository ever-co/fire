// SPDX-License-Identifier: Apache-2.0
//! What a configuration holds against what the plan has to spare (spec F06, D-F06-108), over a
//! plan of a card and system memory written out here. The knob and term names are the test's
//! own: nothing in Fire knows them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;

use fire_bench::{Over, claim_with, fits, growth, weighable};
use fire_types::estimate::MemoryPlan;
use fire_types::tuning::{Configuration, TermScale};
use serde_json::{Value, json};

const GIB: u64 = 1 << 30;

/// A split plan: 6 GiB of weights and 2 GiB of cache on a card with 1 GiB to spare, the rest in
/// system memory with 8 GiB to spare; a buffer term `scratch` of half a gibibyte on the card.
fn plan() -> MemoryPlan {
    serde_json::from_value(json!({
        "placement": "partial_offload",
        "context": 8192,
        "layers": 32,
        "layers_on_best_device": 24,
        "sequences": 1,
        "devices": [
            {
                "device": "gpu0", "pool": "vram",
                "budget_bytes": 12 * GIB, "headroom_bytes": GIB / 2,
                "weights_bytes": 6 * GIB, "kv_bytes": 2 * GIB, "state_bytes": 0,
                "buffers_bytes": GIB / 2, "planned_bytes": 9 * GIB - GIB / 2,
                "spare_bytes": GIB
            },
            {
                "device": "ram", "pool": "ram",
                "budget_bytes": 16 * GIB, "headroom_bytes": 2 * GIB,
                "weights_bytes": 2 * GIB, "kv_bytes": GIB / 2, "state_bytes": 0,
                "buffers_bytes": 0, "planned_bytes": 2 * GIB + GIB / 2,
                "spare_bytes": 8 * GIB
            }
        ],
        "total_bytes": 11 * GIB,
        "buffers": [
            { "engine": "engine.one", "term": "scratch", "bytes": GIB / 2, "basis": "proposal" }
        ],
        "notes": []
    }))
    .unwrap()
}

fn scale(term: &str, by_value: &[(&str, f64)]) -> TermScale {
    TermScale {
        term: term.to_owned(),
        by_value: by_value
            .iter()
            .map(|(value, factor)| ((*value).to_owned(), *factor))
            .collect(),
    }
}

/// A knob `cache` whose `half` value halves the cache and whose `whole` is the base; a knob
/// `batch` whose 1024 doubles `scratch` and whose 256 halves it, 512 the base.
fn memory() -> BTreeMap<String, Vec<TermScale>> {
    [
        (
            "cache".to_owned(),
            vec![scale(
                "kv",
                &[("whole", 2.0), ("half", 1.0), ("eighth", 0.25)],
            )],
        ),
        (
            "batch".to_owned(),
            vec![scale(
                "buffers.scratch",
                &[("256", 0.5), ("512", 1.0), ("1024", 2.0), ("8192", 16.0)],
            )],
        ),
    ]
    .into()
}

fn configuration(cache: &str, batch: u64) -> Configuration {
    [
        ("batch".to_owned(), json!(batch)),
        ("cache".to_owned(), json!(cache)),
    ]
    .into()
}

#[test]
fn a_value_scales_its_term_by_its_factor_over_the_base_on_every_device_that_holds_it() {
    let (plan, memory, base) = (plan(), memory(), configuration("whole", 512));
    // Half the cache: one gibibyte less on the card, a quarter less in system memory.
    let half = growth(&plan, &memory, &base, &configuration("half", 512));
    assert_eq!(half["gpu0"], -i128::from(GIB));
    assert_eq!(half["ram"], -i128::from(GIB / 4));
    assert!(
        fits(&plan, &half).is_ok(),
        "a configuration that holds less always fits"
    );
    // The base changes nothing.
    assert!(
        growth(&plan, &memory, &base, &base)
            .values()
            .all(|bytes| *bytes == 0)
    );
    // A buffer is on the best device only.
    let double = growth(&plan, &memory, &base, &configuration("whole", 1024));
    assert_eq!(double.get("gpu0").copied(), Some(i128::from(GIB / 2)));
    assert_eq!(double.get("ram"), None);
    assert!(
        fits(&plan, &double).is_ok(),
        "half a gibibyte of one to spare"
    );
}

#[test]
fn a_configuration_that_holds_more_than_is_to_spare_does_not_fit_and_says_where() {
    let (plan, memory, base) = (plan(), memory(), configuration("whole", 512));
    // A batch sixteen times the base: 7.5 GiB more on a card with 1 to spare.
    let large = growth(&plan, &memory, &base, &configuration("whole", 8192));
    assert_eq!(
        fits(&plan, &large),
        Err(Over {
            device: "gpu0".to_owned(),
            bytes: 7 * GIB / 2 + 3 * GIB,
        })
    );
    // Two knobs together: the cache's saving is weighed with the larger batch.
    let both = growth(&plan, &memory, &base, &configuration("eighth", 8192));
    // The card: 7.5 GiB more scratch, 1.75 GiB less cache — still more than is to spare.
    assert_eq!(
        both["gpu0"],
        i128::from(7 * GIB + GIB / 2) - i128::from(7 * GIB / 4)
    );
    assert!(fits(&plan, &both).is_err());
}

#[test]
fn two_knobs_on_one_term_multiply() {
    let plan = plan();
    let memory: BTreeMap<String, Vec<TermScale>> = [
        (
            "one".to_owned(),
            vec![scale("kv", &[("a", 1.0), ("b", 0.5)])],
        ),
        (
            "two".to_owned(),
            vec![scale("kv", &[("x", 1.0), ("y", 0.5)])],
        ),
    ]
    .into();
    let base: Configuration = [
        ("one".to_owned(), json!("a")),
        ("two".to_owned(), json!("x")),
    ]
    .into();
    let both: Configuration = [
        ("one".to_owned(), json!("b")),
        ("two".to_owned(), json!("y")),
    ]
    .into();
    // A quarter of the card's 2 GiB cache is left: 1.5 GiB less.
    assert_eq!(
        growth(&plan, &memory, &base, &both)["gpu0"],
        -i128::from(3 * GIB / 2)
    );
}

#[test]
fn a_configuration_is_claimed_as_it_holds() {
    let (plan, memory, base) = (plan(), memory(), configuration("whole", 512));
    let claim = plan.claim().unwrap();
    let grown = growth(&plan, &memory, &base, &configuration("half", 1024));
    let claimed = claim_with(&claim, &grown);
    let on = |device: &str| {
        claimed
            .0
            .iter()
            .find(|held| held.device == device)
            .unwrap()
            .bytes
    };
    // The card: half a gibibyte more scratch, one less cache.
    assert_eq!(on("gpu0"), 9 * GIB - GIB / 2 + GIB / 2 - GIB);
    assert_eq!(on("ram"), 2 * GIB + GIB / 2 - GIB / 4);
}

#[test]
fn a_term_the_plan_does_not_hold_or_a_base_without_a_factor_cannot_be_weighed() {
    let plan = plan();
    assert!(weighable(&plan, &memory()["cache"], &json!("whole")).is_ok());
    assert!(weighable(&plan, &memory()["batch"], &json!(512)).is_ok());
    // No such buffer term in this plan.
    assert_eq!(
        weighable(&plan, &[scale("buffers.logits", &[("1", 1.0)])], &json!(1)),
        Err("buffers.logits".to_owned())
    );
    // No such term at all.
    assert!(weighable(&plan, &[scale("everything", &[("1", 1.0)])], &json!(1)).is_err());
    // A base the knob states no factor for.
    assert!(weighable(&plan, &memory()["cache"], &json!("quarter")).is_err());
    // A factor that is not above nought is no factor.
    let nought = scale("kv", &[("whole", 0.0)]);
    assert_eq!(nought.factor(&Value::from("whole")), None);
    assert!(weighable(&plan, &[nought], &json!("whole")).is_err());
}
