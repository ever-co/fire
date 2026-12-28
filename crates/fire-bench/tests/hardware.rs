// SPDX-License-Identifier: Apache-2.0
//! The machine of a row, from real machine profiles (spec F06, D-F06-36).
//!
//! The profiles are the probe's own fixtures: one recorded on the build machine and three
//! that stand for the machines the product is for.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use fire_bench::hardware;
use fire_types::MachineProfile;
use fire_types::bench::NoRowCode;
use fire_types::kb::OsFamily;
use fire_types::kb::bench::{RowMemoryType, RowStorageBus};

fn profile(name: &str) -> MachineProfile {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../fire-probe/tests/profiles")
        .join(format!("{name}.json"));
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

#[test]
fn the_build_machine_is_stated_in_the_knowledge_bases_words() {
    let machine = profile("this-machine");
    let row = hardware(&machine, Some("cpu-ram.m")).unwrap();
    assert_eq!(row.fingerprint, machine.profile_hash);
    assert_eq!(row.class, "cpu-ram.m");
    assert_eq!(row.os.family, OsFamily::Windows);
    assert_eq!(row.cpu.model, "Intel(R) Core(TM) i5-3570 CPU @ 3.40GHz");
    assert_eq!(
        (row.cpu.cores_performance, row.cpu.cores_efficiency),
        (4, 0)
    );
    assert_eq!(row.cpu.isa, ["f16c"]);
    // A kind of memory the knowledge base has no word for is `unknown`, not a near word.
    assert_eq!(row.memory.kind, RowMemoryType::Unknown);
    assert_eq!(row.memory.total_gib, 31.89);
    assert_eq!(row.memory.configured_mts, Some(1600));
    // The card's own 32 MiB, not the memory the system lends it.
    assert_eq!(row.gpus.len(), 1);
    assert_eq!(row.gpus[0].vram_gib, 0.03);
    assert_eq!(row.gpus[0].driver, "10.18.10.5059");
    assert_eq!(
        row.gpus[0].pcie, None,
        "a link that was not read is not stated"
    );
    // No volume holds the state root or the store in this recording.
    assert_eq!(row.storage, None);
    // It is the row's own shape: it reads back as it was written.
    let written = serde_json::to_value(&row).unwrap();
    assert_eq!(written["memory"]["type"], "unknown");
    assert_eq!(
        serde_json::from_value::<fire_types::kb::bench::RowHardware>(written).unwrap(),
        row
    );
}

#[test]
fn a_server_states_its_cards_and_the_volume_its_models_are_read_from() {
    let row = hardware(&profile("linux-nvidia-server"), Some("nvidia-48g.xl")).unwrap();
    assert_eq!(row.gpus.len(), 2);
    assert_eq!(row.gpus[0].pcie.as_deref(), Some("4 x16"));
    assert_eq!(row.gpus[0].vram_gib, 48.0);
    // The model store's volume, not the system's.
    assert_eq!(row.storage.unwrap().bus, RowStorageBus::Nvme);
    assert!(row.cpu.isa.contains(&"avx512f".to_owned()));
}

#[test]
fn what_the_row_requires_and_the_profile_does_not_know_is_named() {
    // The laptop's integrated card has no memory of its own: the memory it works in is the
    // memory the system lends it.
    let laptop = hardware(&profile("cpu-only-8gb-laptop"), Some("cpu-ram.s")).unwrap();
    assert_eq!(laptop.gpus[0].vram_gib, 4.0);
    assert_eq!(laptop.memory.kind, RowMemoryType::Lpddr4x);
    assert_eq!(
        (laptop.cpu.cores_performance, laptop.cpu.cores_efficiency),
        (2, 8)
    );

    // The other laptop's card states no driver version: no row, and the fact is named.
    let apple = hardware(&profile("apple-silicon-laptop"), Some("apple-m.m")).unwrap_err();
    assert_eq!(apple.code, NoRowCode::HardwareUnknown);
    assert_eq!(apple.fact.as_deref(), Some("gpus[0].driver.version"));

    // Without the class the release derives, the machine is not stated.
    let machine = profile("this-machine");
    for class in [None, Some("not a class")] {
        let missing = hardware(&machine, class).unwrap_err();
        assert_eq!(missing.code, NoRowCode::HardwareNotStated);
        assert_eq!(missing.fact.as_deref(), Some("summary.hardware_class"));
    }
    let mut unknown_model = machine;
    unknown_model.cpu.model = None;
    assert_eq!(
        hardware(&unknown_model, Some("cpu-ram.m"))
            .unwrap_err()
            .fact
            .as_deref(),
        Some("cpu.model")
    );
}
