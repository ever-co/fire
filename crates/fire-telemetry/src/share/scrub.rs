// SPDX-License-Identifier: Apache-2.0
//! What a row becomes before it leaves (spec F18, D-F18-12). A pure function.
//!
//! 1. The fingerprint is recomputed from the shared fields only, after rounding: two machines
//!    alike in them share it, and it says nothing the row does not already say.
//! 2. `row_id`, `submitted`, `source`, `source_url` and `licence` are not sent: the ingest
//!    fills them, and a client clock and a client-made id are two more ways to link rows.
//! 3. An engine flag survives only when the release declares it and its value is a number, a
//!    boolean or one of the declared values; anything else is dropped and named. So does an
//!    entry of the coefficients' `priors`: only when the release's prior table has that row,
//!    for that coefficient (D-F18-46).
//! 4. Precision beyond what the estimator uses is removed.
//! 5. Every text field is checked again against the row schema's pattern; one that would not
//!    pass refuses the row (`FIELD_REFUSED`), it is never trimmed into passing.
//! 6. The result is a [`ShareRow`]: closed, so nothing else can be in it.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use fire_kb::pattern::Pattern;
use fire_types::kb::PriorCoefficient;
use fire_types::kb::bench::{RESULT_SCHEMA, ResultRow, RowCoefficients, RowHardware};
use fire_types::telemetry::{NotShared, ShareRow};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::facts::{Declared, ReleaseFacts};

/// The row schema's patterns for the text fields a shared row carries (`result-row.schema.json`
/// and `common.schema.json`, schema 1), compared with the signed copies by this module's tests.
pub mod patterns {
    /// `hardware.class`: `common.schema.json#/$defs/hardware_class`.
    pub const HARDWARE_CLASS: &str = r"^[a-z0-9]+(-[a-z0-9]+)*\.(xs|s|m|l|xl|xxl)$";
    /// `hardware.os.version`.
    pub const OS_VERSION: &str = "^[A-Za-z0-9._ -]+$";
    /// `hardware.cpu.model`, a card's `model`: `#/$defs/device_name`.
    pub const DEVICE_NAME: &str = "^[A-Za-z0-9 ()@.,+/_-]+$";
    /// A card's `driver`, `engine.build`: `common.schema.json#/$defs/version`.
    pub const VERSION: &str = "^[0-9A-Za-z][0-9A-Za-z.+_-]*$";
    /// A card's `pcie`.
    pub const PCIE: &str = "^[0-9.]+ x[0-9]+$";
    /// `engine.id`: `common.schema.json#/$defs/engine_id`.
    pub const ENGINE_ID: &str = r"^engine\.[a-z0-9]+([.-][a-z0-9]+)*$";
    /// `model.id`: `common.schema.json#/$defs/model_id`.
    pub const MODEL_ID: &str = r"^model\.[a-z0-9]+([.-][a-z0-9]+)*$";
    /// `model.artifact`: `common.schema.json#/$defs/artifact_id`.
    pub const ARTIFACT_ID: &str = "^[a-z0-9]+([.-][a-z0-9]+)*$";
    /// `model.hub.repo`: `candidate.schema.json#/properties/repo`.
    pub const HUB_REPO: &str = fire_types::kb::candidate::REPO_PATTERN;
    /// `model.hub.revision`: `candidate.schema.json#/properties/revision`.
    pub const HUB_REVISION: &str = fire_types::kb::candidate::REVISION_PATTERN;
    /// `model.hub.file`: `candidate.schema.json`, a build's `file`.
    pub const HUB_FILE: &str = fire_types::kb::candidate::FILE_PATTERN;
    /// `profile`: `common.schema.json#/$defs/bench_id`.
    pub const BENCH_ID: &str = r"^bench\.[a-z0-9]+(-[a-z0-9]+)*$";
    /// An engine flag's name.
    pub const FLAG_NAME: &str = "^[a-z][a-z0-9_]*$";
    /// A tuning knob's id, as `conditions.knobs` names one (spec F06, D-F06-111).
    pub const KNOB_NAME: &str = "^[a-z][a-z0-9_]*$";
    /// A process figure's counter name.
    pub const COUNTER: &str = "^[A-Za-z0-9][A-Za-z0-9 ._-]*$";
    /// A prior's id, as the coefficients' `priors` name one: `#/$defs/prior_id`.
    pub const PRIOR_ID: &str = fire_types::kb::PRIOR_ID_PATTERN;
}

/// A scrubbed row, and what was dropped from it.
#[derive(Debug, Clone, PartialEq)]
pub struct Scrubbed {
    /// The row that may leave.
    pub row: ShareRow,
    /// The flags dropped, by name, and the entries of the coefficients' `priors` dropped, as
    /// `coefficients.priors.<coefficient>`.
    pub dropped_flags: Vec<String>,
}

/// Scrubs `row` against `facts` (D-F18-12).
pub fn scrub(row: &ResultRow, facts: &dyn ReleaseFacts) -> Result<Scrubbed, NotShared> {
    // Step 4 first: the fingerprint is made of the rounded fields.
    let mut hardware = row.hardware.clone();
    round(&mut hardware);
    hardware.fingerprint = fingerprint(&hardware);

    let mut engine = row.engine.clone();
    let mut dropped_flags = Vec::new();
    if let Some(flags) = engine.flags.take() {
        let mut kept = BTreeMap::new();
        for (name, value) in flags {
            if flag_kept(facts, &engine.id, &name, &value) {
                kept.insert(name, value);
            } else {
                dropped_flags.push(name);
            }
        }
        engine.flags = (!kept.is_empty()).then_some(kept);
    }
    let mut coefficients = row.coefficients.clone();
    if let Some(coefficients) = coefficients.as_mut() {
        dropped_flags.extend(hold_coefficients(coefficients, facts));
    }

    let shared = ShareRow {
        schema: row.schema.clone(),
        hardware,
        engine,
        model: row.model.clone(),
        placement: row.placement,
        measurements: row.measurements.clone(),
        process: row.process.clone(),
        estimate_at_time: row.estimate_at_time,
        coefficients,
        conditions: row.conditions.clone(),
        profile: row.profile.clone(),
    };
    check(&shared)?;
    // Step 6: the closed type, through its own reader, so that what leaves is what it reads.
    let written = serde_json::to_value(&shared).map_err(|_| NotShared::FieldRefused)?;
    let row: ShareRow = serde_json::from_value(written).map_err(|_| NotShared::FieldRefused)?;
    Ok(Scrubbed { row, dropped_flags })
}

/// The coarse fingerprint (D-F18-12 step 1): the first 16 hexadecimal characters of the SHA-256
/// of the canonical JSON of the shared fields that describe the machine, rounded.
pub fn fingerprint(hardware: &RowHardware) -> String {
    let mut isa = hardware.cpu.isa.clone();
    isa.sort();
    let gpus: Vec<Value> = hardware
        .gpus
        .iter()
        .map(|gpu| {
            json!({
                "driver": gpu.driver,
                "model": gpu.model,
                "vendor": gpu.vendor,
                "vram_gib": gpu.vram_gib,
            })
        })
        .collect();
    let canonical = json!({
        "cpu": {
            "cores_efficiency": hardware.cpu.cores_efficiency,
            "cores_performance": hardware.cpu.cores_performance,
            "isa": isa,
            "model": hardware.cpu.model,
        },
        "gpus": gpus,
        "memory": {
            "configured_mts": hardware.memory.configured_mts,
            "total_gib": hardware.memory.total_gib,
            "type": hardware.memory.kind,
        },
        "os": {
            "family": hardware.os.family,
            "version": hardware.os.version,
        },
        "storage_bus": hardware.storage.as_ref().map(|storage| storage.bus),
        "unified_memory": hardware.unified_memory,
    });
    let digest = Sha256::digest(self::canonical(&canonical).as_bytes());
    hex(&digest).chars().take(16).collect()
}

/// The canonical JSON of `value`: object keys sorted at every level, no space. What a digest of
/// a document is taken over, so that it does not depend on how a map keeps its keys.
pub fn canonical(value: &Value) -> String {
    let mut out = String::new();
    write_canonical(value, &mut out);
    out
}

fn write_canonical(value: &Value, out: &mut String) {
    match value {
        Value::Object(fields) => {
            let mut keys: Vec<&String> = fields.keys().collect();
            keys.sort();
            out.push('{');
            for (index, key) in keys.into_iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String(key.clone()).to_string());
                out.push(':');
                if let Some(item) = fields.get(key) {
                    write_canonical(item, out);
                }
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        other => out.push_str(&other.to_string()),
    }
}

/// Lower-case hexadecimal.
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// D-F18-12 step 4.
fn round(hardware: &mut RowHardware) {
    hardware.memory.total_gib = hardware.memory.total_gib.round();
    hardware.memory.measured_bandwidth_gbps = hardware
        .memory
        .measured_bandwidth_gbps
        .map(|gbps| (gbps * 10.0).round() / 10.0);
    for gpu in &mut hardware.gpus {
        gpu.vram_gib = (gpu.vram_gib * 10.0).round() / 10.0;
    }
    if let Some(storage) = hardware.storage.as_mut() {
        storage.seq_read_mbps = storage
            .seq_read_mbps
            .map(|mbps| (mbps / 10.0).round() * 10.0);
    }
}

/// D-F18-46: the coefficients rounded to what the estimator uses (D-F18-45), and each entry of
/// their `priors` kept only when the release's prior table has that row for that coefficient,
/// and its coefficient is still stated. Gives the entries dropped, as
/// `coefficients.priors.<coefficient>`. The ingest asks the same of every row it receives.
pub fn hold_coefficients(
    coefficients: &mut RowCoefficients,
    facts: &dyn ReleaseFacts,
) -> Vec<String> {
    let round = |value: Option<f64>, scale: f64| {
        value
            .map(|value| (value * scale).round() / scale)
            .filter(|value| value.is_finite() && *value > 0.0)
    };
    coefficients.achieved_gbps = round(coefficients.achieved_gbps, 10.0);
    coefficients.bandwidth_fraction = round(coefficients.bandwidth_fraction, 1000.0);
    coefficients.pp_reference_tps = round(coefficients.pp_reference_tps, 10.0);
    let stated = [
        coefficients.achieved_gbps.is_some(),
        coefficients.bandwidth_fraction.is_some(),
        coefficients.pp_reference_tps.is_some(),
    ];
    let priors = &mut coefficients.priors;
    let mut dropped = Vec::new();
    for ((entry, coefficient), stated) in [
        (&mut priors.achieved_gbps, PriorCoefficient::AchievedGbps),
        (
            &mut priors.bandwidth_fraction,
            PriorCoefficient::BandwidthFraction,
        ),
        (
            &mut priors.pp_reference_tps,
            PriorCoefficient::PpReferenceTps,
        ),
    ]
    .into_iter()
    .zip(stated)
    {
        let Some(id) = entry.as_deref() else {
            continue;
        };
        let held = stated
            && id.chars().count() <= 96
            && Pattern::compile(patterns::PRIOR_ID).is_ok_and(|pattern| pattern.is_match(id))
            && facts.prior(id) == Some(coefficient);
        if !held {
            dropped.push(format!("coefficients.priors.{}", coefficient.as_str()));
            *entry = None;
        }
    }
    dropped
}

/// D-F18-12 step 3: whether a flag survives. The ingest asks the same (D-F18-17 step 2).
pub fn flag_kept(facts: &dyn ReleaseFacts, engine: &str, name: &str, value: &Value) -> bool {
    let Some(declared) = facts.declared(engine, name) else {
        return false;
    };
    match value {
        Value::Number(_) | Value::Bool(_) => true,
        Value::String(text) => {
            matches!(declared, Declared::Values(values) if values.contains(text))
        }
        _ => false,
    }
}

/// D-F18-12 step 5: every text field of the row, against its pattern and length. The ingest
/// asks the same of every row it receives (D-F18-17 step 1).
pub fn check(row: &ShareRow) -> Result<(), NotShared> {
    let refuse = || NotShared::FieldRefused;
    let matches = |pattern: &str, text: &str, max: usize| -> bool {
        !text.is_empty()
            && text.chars().count() <= max
            && Pattern::compile(pattern).is_ok_and(|pattern| pattern.is_match(text))
    };
    let hardware = &row.hardware;
    // The model in one of its two forms, and its digest the hub's when it names the hub
    // (spec F18, D-F18-54; the knowledge base's `C01_ROW_HUB_DIGEST`).
    if !row.model.is_one_form() {
        return Err(refuse());
    }
    let mut fields = vec![
        (patterns::HARDWARE_CLASS, hardware.class.as_str(), 64),
        (patterns::OS_VERSION, hardware.os.version.as_str(), 32),
        (patterns::DEVICE_NAME, hardware.cpu.model.as_str(), 96),
        (patterns::ENGINE_ID, row.engine.id.as_str(), 128),
        (patterns::VERSION, row.engine.build.as_str(), 64),
        (patterns::BENCH_ID, row.profile.as_str(), 128),
    ];
    match (&row.model.hub, &row.model.id, &row.model.artifact) {
        (Some(hub), ..) => fields.extend([
            (patterns::HUB_REPO, hub.repo.as_str(), 200),
            (patterns::HUB_REVISION, hub.revision.as_str(), 40),
            (patterns::HUB_FILE, hub.file.as_str(), 240),
        ]),
        (None, Some(id), Some(artifact)) => fields.extend([
            (patterns::MODEL_ID, id.as_str(), 128),
            (patterns::ARTIFACT_ID, artifact.as_str(), 128),
        ]),
        _ => return Err(refuse()),
    }
    if fields
        .iter()
        .any(|(pattern, text, max)| !matches(pattern, text, *max))
    {
        return Err(refuse());
    }
    for gpu in &hardware.gpus {
        if !matches(patterns::DEVICE_NAME, &gpu.model, 96)
            || !matches(patterns::VERSION, &gpu.driver, 64)
            || gpu
                .pcie
                .as_deref()
                .is_some_and(|pcie| !matches(patterns::PCIE, pcie, 32))
        {
            return Err(refuse());
        }
    }
    let sha = &row.model.sha256;
    if sha.len() != 64
        || !sha
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(refuse());
    }
    if let Some(flags) = &row.engine.flags
        && flags
            .keys()
            .any(|name| !matches(patterns::FLAG_NAME, name, 64))
    {
        return Err(refuse());
    }
    // A knob changed while the row was measured: an id the row's pattern takes, and a value
    // that is a string, a number or a yes or no (spec F06, D-F06-111).
    if let Some(knobs) = &row.conditions.knobs
        && knobs.iter().any(|(name, value)| {
            !matches(patterns::KNOB_NAME, name, 48)
                || !(value.is_string() || value.is_number() || value.is_boolean())
        })
    {
        return Err(refuse());
    }
    if let Some(process) = &row.process
        && process
            .source
            .values()
            .any(|counter| !matches(patterns::COUNTER, counter, 64))
    {
        return Err(refuse());
    }
    if row.schema != RESULT_SCHEMA || row.measurements.is_empty() {
        return Err(refuse());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    /// The signed schema's pattern at `pointer` of `file`, from the copy fire-types keeps.
    fn signed(file: &str, pointer: &str) -> String {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../fire-types/tests/kb/schema-1")
            .join(file);
        let document: Value =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        document
            .pointer(pointer)
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn the_patterns_are_the_signed_schemas_own_and_compile() {
        let row = "result-row.schema.json";
        let common = "common.schema.json";
        for (ours, file, pointer) in [
            (
                patterns::HARDWARE_CLASS,
                common,
                "/$defs/hardware_class/pattern",
            ),
            (
                patterns::OS_VERSION,
                row,
                "/properties/hardware/properties/os/properties/version/pattern",
            ),
            (patterns::DEVICE_NAME, row, "/$defs/device_name/pattern"),
            (patterns::VERSION, common, "/$defs/version/pattern"),
            (
                patterns::PCIE,
                row,
                "/properties/hardware/properties/gpus/items/properties/pcie/pattern",
            ),
            (patterns::ENGINE_ID, common, "/$defs/engine_id/pattern"),
            (patterns::MODEL_ID, common, "/$defs/model_id/pattern"),
            (patterns::ARTIFACT_ID, common, "/$defs/artifact_id/pattern"),
            (patterns::BENCH_ID, common, "/$defs/bench_id/pattern"),
            (
                patterns::FLAG_NAME,
                row,
                "/properties/engine/properties/flags/propertyNames/pattern",
            ),
            (
                patterns::KNOB_NAME,
                row,
                "/properties/conditions/properties/knobs/propertyNames/pattern",
            ),
            (
                patterns::COUNTER,
                row,
                "/properties/process/properties/source/additionalProperties/pattern",
            ),
            (patterns::PRIOR_ID, row, "/$defs/prior_id/pattern"),
            (
                patterns::HUB_REPO,
                "candidate.schema.json",
                "/properties/repo/pattern",
            ),
            (
                patterns::HUB_REVISION,
                "candidate.schema.json",
                "/properties/revision/pattern",
            ),
            (
                patterns::HUB_FILE,
                "candidate.schema.json",
                "/properties/builds/items/properties/file/pattern",
            ),
        ] {
            assert_eq!(ours, signed(file, pointer), "{pointer}");
            assert!(Pattern::compile(ours).is_ok(), "{ours}");
        }
    }
}
