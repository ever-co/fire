// SPDX-License-Identifier: Apache-2.0
//! What a configuration of the knobs holds, against what the plan has to spare (spec F06,
//! D-F06-108).
//!
//! The plan's memory was planned at the plan's own configuration. A knob whose values change a
//! term of it states a factor per value (the tuning article's `memory`); a configuration then
//! holds each such term times the factor of its value over the factor of the knob's base, and
//! two knobs on one term multiply. Nothing here knows what any knob or term does: the terms
//! are the plan's, the factors the knowledge base's.

use std::collections::BTreeMap;

use fire_types::estimate::MemoryPlan;
use fire_types::service::{ClaimedMemory, MemoryClaim};
use fire_types::tuning::{Configuration, TermScale};

/// The terms of a plan's memory a knob may change, by the tuning article's words.
const WEIGHTS: &str = "weights";
const KV: &str = "kv";
const STATE: &str = "state";
const BUFFERS: &str = "buffers.";
const WORKING_SET: &str = "working_set.";

/// A configuration that holds more on a device than the plan has to spare there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Over {
    /// The device.
    pub device: String,
    /// By how many bytes it is more than what is to spare.
    pub bytes: u64,
}

/// The bytes `term` holds on each device of `plan`. `None`: the plan holds no such term — a
/// buffer or a working-set term the plan has none of, or a word that names no term.
fn term_bytes(plan: &MemoryPlan, term: &str) -> Option<BTreeMap<String, u64>> {
    let each = |of: fn(&fire_types::estimate::DeviceMemory) -> u64| {
        plan.devices
            .iter()
            .map(|device| (device.device.clone(), of(device)))
            .collect::<BTreeMap<_, _>>()
    };
    // Buffers and the working set are planned on the best device, the plan's first.
    let on_best = |bytes: u64| {
        plan.devices
            .first()
            .map(|best| BTreeMap::from([(best.device.clone(), bytes)]))
    };
    match term {
        WEIGHTS => Some(each(|device| device.weights_bytes)),
        KV => Some(each(|device| device.kv_bytes)),
        STATE => Some(each(|device| device.state_bytes)),
        _ => {
            if let Some(id) = term.strip_prefix(BUFFERS) {
                let found = plan.buffers.iter().find(|buffer| buffer.term == id)?;
                on_best(found.bytes)
            } else if let Some(id) = term.strip_prefix(WORKING_SET) {
                let found = plan.working_set.iter().find(|held| held.term == id)?;
                on_best(found.bytes)
            } else {
                None
            }
        }
    }
}

/// Whether the knob's memory can be weighed for `plan` at all (spec F06, D-F06-106): every
/// term it names is one the plan holds, and its base has a factor for each. `Err` names the
/// term that cannot.
pub fn weighable(
    plan: &MemoryPlan,
    scales: &[TermScale],
    base: &serde_json::Value,
) -> Result<(), String> {
    for scale in scales {
        if term_bytes(plan, &scale.term).is_none() || scale.factor(base).is_none() {
            return Err(scale.term.clone());
        }
    }
    Ok(())
}

/// What `configuration` holds beyond the plan on each device, in bytes — below nought where it
/// holds less. `memory` is each knob's terms; `base` the plan's configuration. A knob at its
/// base, or one with no terms, changes nothing; a value or a base with no factor changes
/// nothing either, because [`weighable`] and the caller left such values out before.
pub fn growth(
    plan: &MemoryPlan,
    memory: &BTreeMap<String, Vec<TermScale>>,
    base: &Configuration,
    configuration: &Configuration,
) -> BTreeMap<String, i128> {
    // Each term's ratio, the knobs on it multiplied.
    let mut ratios: BTreeMap<&str, f64> = BTreeMap::new();
    for (knob, scales) in memory {
        let (Some(at), Some(from)) = (configuration.get(knob), base.get(knob)) else {
            continue;
        };
        if at == from {
            continue;
        }
        for scale in scales {
            if let (Some(to), Some(was)) = (scale.factor(at), scale.factor(from)) {
                *ratios.entry(scale.term.as_str()).or_insert(1.0) *= to / was;
            }
        }
    }
    let mut grows: BTreeMap<String, i128> = BTreeMap::new();
    for (term, ratio) in ratios {
        for (device, bytes) in term_bytes(plan, term).unwrap_or_default() {
            // Bytes are below 2^53 on any machine, so the product is exact enough to a byte.
            #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
            let change = (bytes as f64 * (ratio - 1.0)).round() as i128;
            *grows.entry(device).or_insert(0) += change;
        }
    }
    grows
}

/// Whether `growth` fits in what `plan` has to spare on every device: the headroom and the
/// class rule's margin are never spent by a tuning. `Err`: the first device it does not fit
/// on, and by how much.
pub fn fits(plan: &MemoryPlan, growth: &BTreeMap<String, i128>) -> Result<(), Over> {
    for device in &plan.devices {
        let grows = growth.get(&device.device).copied().unwrap_or(0);
        let spare = i128::from(device.spare_bytes);
        if grows > spare {
            return Err(Over {
                device: device.device.clone(),
                bytes: u64::try_from(grows - spare).unwrap_or(u64::MAX),
            });
        }
    }
    Ok(())
}

/// The claim of a configuration: the plan's claim with each device's growth (spec F06,
/// D-F06-108), so the supervisor's check of free memory weighs what the configuration holds.
pub fn claim_with(claim: &MemoryClaim, growth: &BTreeMap<String, i128>) -> MemoryClaim {
    MemoryClaim(
        claim
            .0
            .iter()
            .map(|held| {
                let grows = growth.get(&held.device).copied().unwrap_or(0);
                let bytes = (i128::from(held.bytes) + grows).max(0);
                ClaimedMemory {
                    bytes: u64::try_from(bytes).unwrap_or(u64::MAX),
                    ..held.clone()
                }
            })
            .collect(),
    )
}
