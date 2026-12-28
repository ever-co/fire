// SPDX-License-Identifier: Apache-2.0
//! A re-probe of the development machine against the recorded profile (spec F02, A-F02-20).
//!
//! The comparison is field by field, and the fields that legitimately move between two probes of
//! the same machine — free memory, free disk, the battery, the measurements, the timestamps, the
//! per-process graphics budget and the file lists of the model stores — are named here rather
//! than tolerated by a loose comparison. Anything that moves and is not on the list is a change
//! in the machine or a change in the probe, and this test is how either is noticed.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use fire_probe::{ProbeOptions, probe};
use fire_types::MachineProfile;
use serde_json::Value;

/// Paths, as dotted prefixes, that two probes of the same machine may differ on.
const MOVES: &[&str] = &[
    "captured_at",
    "memory.available_bytes",
    "memory.measured_bandwidth_gbps",
    // Windows sizes the page file itself and resizes it while the machine runs, so two probes
    // minutes apart legitimately disagree about it.
    "memory.swap_total_bytes",
    // What is committed swings with every program; the limit moves with the page file, as above;
    // the pressure is the kernel's view of now (spec F02, D-F02-52).
    "memory.commit_limit_bytes",
    "memory.commit_used_bytes",
    "memory.pressure",
    "power.battery_percent",
    "power.ac_online",
    "power.thermal_state",
    "power.battery_saver",
    "network.online",
    // Whether the connection is metered is the connection's: it moves when the machine changes
    // networks or its owner changes the setting (spec F02, D-F02-45).
    "network.metered",
    "measurements",
    // The boot's identity is the machine's start, not the machine (spec F02, D-F02-54).
    "os.boot",
    "unknown",
    "warnings",
];

/// Paths inside a list entry that may differ, matched after the index.
const MOVES_IN_LIST: &[&str] = &[
    "free_bytes",
    "vram_free_bytes",
    "seq_read_mbps",
    "rand_read_4k_iops",
    "rand_read_64k_mbps",
    "models",
    // Who uses a device right now, and the locally unique id, which changes at every start of
    // the machine (spec F02, D-F02-50, D-F02-53).
    "processes",
    "luid",
    "truncated",
    "sources",
];

fn recorded() -> (MachineProfile, Value) {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/profiles/this-machine.json");
    let text = std::fs::read_to_string(path).expect("the recorded profile is checked in");
    let json: Value = serde_json::from_str(&text).unwrap();
    (serde_json::from_value(json.clone()).unwrap(), json)
}

/// Records this machine's profile into the fixture set.
///
/// Deliberate, and ignored by default:
/// `cargo test -p fire-probe --test golden -- --ignored record_this_machine`.
/// It probes exactly as the comparison does, so the two can never drift apart over how the
/// probe was called.
#[test]
#[ignore = "writes the recorded profile; run it on purpose, and say so in the commit"]
fn record_this_machine() {
    let profile = probe(&ProbeOptions::new(env!("CARGO_PKG_VERSION"))).unwrap();
    let text = format!("{}\n", serde_json::to_string_pretty(&profile).unwrap());
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/profiles/this-machine.json");
    std::fs::write(&path, text).unwrap();
}

#[test]
fn a_re_probe_of_this_machine_matches_what_was_recorded() {
    let (expected, expected_json) = recorded();
    if expected.os.family != fire_types::OsFamily::Windows && cfg!(windows) {
        // The recorded profile was taken on another kind of machine; a comparison would say
        // nothing. It is still parsed and checked by the schema test.
        return;
    }
    if !cfg!(windows) && expected.os.family == fire_types::OsFamily::Windows {
        return;
    }

    let profile = probe(&ProbeOptions::new(&expected.probe_version)).unwrap();
    let actual = serde_json::to_value(&profile).unwrap();

    let mut differences = Vec::new();
    compare("", &expected_json, &actual, &mut differences);
    assert!(
        differences.is_empty(),
        "this machine no longer matches the recorded profile at:\n  {}\nIf the machine really \
         changed, record it again with `fire probe --json --out \
         crates/fire-probe/tests/profiles/this-machine.json`.",
        differences.join("\n  ")
    );
}

#[test]
fn the_hardware_hash_survives_a_re_probe() {
    let (expected, _) = recorded();
    if cfg!(windows) != (expected.os.family == fire_types::OsFamily::Windows) {
        return;
    }
    let profile = probe(&ProbeOptions::new(&expected.probe_version)).unwrap();
    assert_eq!(
        profile.profile_hash, expected.profile_hash,
        "the hardware fingerprint changed between the recording and now"
    );
}

#[test]
fn a_full_probe_of_this_machine_adds_measurements_and_changes_nothing_else() {
    let (expected, expected_json) = recorded();
    if cfg!(windows) != (expected.os.family == fire_types::OsFamily::Windows) {
        return;
    }
    let options =
        ProbeOptions::new(&expected.probe_version).with_depth(fire_types::ProbeDepth::Full);
    let profile = probe(&options).unwrap();
    assert!(profile.measurements.is_some());
    assert_eq!(profile.profile_hash, expected.profile_hash);

    let mut actual = serde_json::to_value(&profile).unwrap();
    // The depth is the one field a full probe is meant to change.
    actual["depth"] = expected_json["depth"].clone();
    let mut differences = Vec::new();
    compare("", &expected_json, &actual, &mut differences);
    assert!(differences.is_empty(), "{}", differences.join("\n  "));
}

/// Collects every path at which two documents differ, skipping the ones that may move.
fn compare(path: &str, expected: &Value, actual: &Value, differences: &mut Vec<String>) {
    if moves(path) {
        return;
    }
    match (expected, actual) {
        (Value::Object(left), Value::Object(right)) => {
            for (name, value) in left {
                let child = if path.is_empty() {
                    name.clone()
                } else {
                    format!("{path}.{name}")
                };
                match right.get(name) {
                    Some(other) => compare(&child, value, other, differences),
                    None => differences.push(format!("{child} is gone")),
                }
            }
            for name in right.keys() {
                let child = if path.is_empty() {
                    name.clone()
                } else {
                    format!("{path}.{name}")
                };
                if !left.contains_key(name) && !moves(&child) {
                    differences.push(format!("{child} is new"));
                }
            }
        }
        (Value::Array(left), Value::Array(right)) => {
            if left.len() != right.len() {
                differences.push(format!(
                    "{path} holds {} entries and held {}",
                    right.len(),
                    left.len()
                ));
                return;
            }
            for (index, (value, other)) in left.iter().zip(right).enumerate() {
                compare(&format!("{path}[{index}]"), value, other, differences);
            }
        }
        (left, right) if left != right => {
            differences.push(format!("{path}: {left} became {right}"));
        }
        _ => {}
    }
}

/// Whether a path is one of the ones that may move.
fn moves(path: &str) -> bool {
    if path.is_empty() {
        return false;
    }
    if MOVES
        .iter()
        .any(|known| path == *known || path.starts_with(&format!("{known}.")))
    {
        return true;
    }
    let last = path.rsplit('.').next().unwrap_or(path);
    MOVES_IN_LIST.contains(&last)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_of_fields_that_may_move_is_read_as_prefixes() {
        assert!(moves("captured_at"));
        assert!(moves("measurements.entries[0].value"));
        assert!(moves("storage[0].free_bytes"));
        assert!(moves("gpus[1].vram_free_bytes"));
        assert!(!moves("memory.total_bytes"));
        assert!(!moves("gpus[0].vram_total_bytes"));
        assert!(!moves("profile_hash"));
    }
}
