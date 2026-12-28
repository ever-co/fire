// SPDX-License-Identifier: Apache-2.0
//! The free space of a volume, as one function (spec F05, `AR-F02-2`).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use fire_probe::{ProbeOptions, free_space, probe};

#[test]
fn the_free_space_of_a_path_is_its_volumes_and_a_path_that_is_not_there_yet_asks_above_it() {
    let folder = tempfile::tempdir().unwrap();
    let free = free_space(folder.path()).expect("the system says how much is free");
    assert!(free > 0);

    // A folder a run is about to make, several levels down: the volume is the same one.
    let later = folder.path().join("store").join("models").join("not-yet");
    let below = free_space(&later).expect("the nearest folder that exists is asked");
    // Other programs write to the volume between the two readings; the figures are close.
    let apart = free.abs_diff(below);
    assert!(apart < 256 << 20, "{free} and {below}");

    // A file is on its folder's volume.
    let file = folder.path().join("a-file");
    std::fs::write(&file, b"x").unwrap();
    assert!(free_space(&file).is_some());

    // The probe's own reader states the same figure for the volume that holds the folder.
    let profile = probe(&ProbeOptions::new("test")).unwrap();
    let stated: Vec<u64> = profile
        .storage
        .iter()
        .filter_map(|volume| volume.free_bytes)
        .collect();
    assert!(
        stated.iter().any(|bytes| bytes.abs_diff(free) < 256 << 20),
        "no volume of the profile has {free} bytes free: {stated:?}"
    );
}
