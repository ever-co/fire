// SPDX-License-Identifier: Apache-2.0
//! A probe's measurements carry what the machine was doing while each ran (spec F02), sampled
//! by this crate's one reading of the machine's load (D-F10-24).

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::sync::Arc;

use fire_engines::MachineLoad;
use fire_probe::{ProbeOptions, probe};
use fire_types::ProbeDepth;

#[test]
fn every_measurement_of_a_full_probe_carries_the_load_it_was_taken_under() {
    let root = tempfile::tempdir().unwrap();
    let state = root.path().join("state");
    std::fs::create_dir_all(state.join("tmp")).unwrap();
    let options = ProbeOptions::new("test")
        .with_depth(ProbeDepth::Full)
        .with_folders(Some(state.clone()), None);

    // Without a sampler a measurement carries no load: absent, which is not "idle".
    let unsampled = probe(&options).unwrap();
    let taken = unsampled.measurements.expect("a full probe measures");
    assert_ne!(taken.entries.len(), 0);
    assert!(taken.entries.iter().all(|entry| entry.load.is_none()));
    let written = serde_json::to_value(&taken).unwrap();
    assert!(written["entries"][0].get("load").is_none());

    // With one, each does: over the measurement's own window.
    let sampled = probe(&options.clone().with_load(Arc::new(MachineLoad))).unwrap();
    let taken = sampled.measurements.expect("a full probe measures");
    assert_ne!(taken.entries.len(), 0);
    for entry in &taken.entries {
        let load = entry.load.as_ref().expect("the load was sampled");
        // Long enough to give a percentage, however short the measurement was.
        assert!(load.window_ms >= 500, "{entry:?}");
        #[cfg(any(windows, target_os = "linux"))]
        assert!(
            load.cpu_busy_percent.is_some() && load.cpu_other_percent.is_some(),
            "{entry:?}"
        );
        assert!(load.memory_available_bytes.is_some(), "{entry:?}");
        assert!(load.logical_processors >= 1);
        // The window is the measurement's own: at least as long as the measurement took.
        assert!(load.window_ms + 50 >= entry.duration_ms, "{entry:?}");
        for percent in [load.cpu_busy_percent, load.cpu_other_percent]
            .into_iter()
            .flatten()
        {
            assert!((0.0..=100.0).contains(&percent), "{entry:?}");
        }
        // What other programs used is never more than what all programs used.
        if let (Some(busy), Some(other)) = (load.cpu_busy_percent, load.cpu_other_percent) {
            assert!(other <= busy + 0.001, "{entry:?}");
        }
    }
    // Shown with `--nocapture`: what this machine wrote beside its measurements.
    println!("{}", serde_json::to_string_pretty(&taken).unwrap());
}
