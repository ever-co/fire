// SPDX-License-Identifier: Apache-2.0
//! `profile_hash`: a fingerprint of the hardware, and of nothing that moves (spec F02, D-F02-11).
//!
//! A plan, a benchmark row and the estimator's calibration are all keyed on this hash. So it must
//! change when the machine or a driver changes, and must **not** change because the user opened a
//! browser: free memory, free disk space, the battery level, the measurements, the timestamps and
//! the inventory are deliberately outside it.

use fire_types::MachineProfile;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};

/// The hardware fingerprint of a profile: 64 lower-case hexadecimal characters.
pub fn profile_hash(profile: &MachineProfile) -> String {
    let mut hasher = Sha256::new();
    hasher.update(canonical(profile).to_string().as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// The document the hash is taken over. Returned so a test can show exactly what is in it.
///
/// `serde_json`'s object is sorted by key, so the same facts always produce the same bytes.
pub fn canonical(profile: &MachineProfile) -> Value {
    let os = &profile.os;
    let cpu = &profile.cpu;
    let memory = &profile.memory;

    let gpus: Vec<Value> = profile
        .gpus
        .iter()
        .map(|gpu| {
            json!({
                "id": gpu.id,
                "vendor": gpu.vendor,
                "name": gpu.name,
                "kind": gpu.kind,
                "vram_total_bytes": gpu.vram_total_bytes,
                "shared_memory_bytes": gpu.shared_memory_bytes,
                "partitioned": gpu.partitioned,
                "driver_version": gpu.driver.version,
                "cuda_cc": gpu.compute.cuda_cc,
                "amd_gfx": gpu.compute.amd_gfx,
                "metal_family": gpu.compute.metal_family,
            })
        })
        .collect();

    let accelerators: Vec<Value> = profile
        .accelerators
        .iter()
        .map(|accelerator| {
            json!({
                "id": accelerator.id,
                "kind": accelerator.kind,
                "vendor": accelerator.vendor,
            })
        })
        .collect();

    let storage: Vec<Value> = profile
        .storage
        .iter()
        .map(|volume| {
            json!({
                "id": volume.id,
                "media": volume.media,
                "bus": volume.bus,
            })
        })
        .collect();

    let mut document = Map::new();
    document.insert(
        "os".to_owned(),
        json!({
            "family": os.family,
            "version": os.version,
            "build": os.build,
            "arch": os.arch,
            "is_vm": os.is_vm,
            "hypervisor_present": os.hypervisor_present,
            "hypervisor_vendor": os.hypervisor_vendor,
            "is_cloud": os.is_cloud,
            "cloud_provider": os.cloud_provider,
            "wsl_inside": os.wsl.inside,
            "container_inside": os.container.inside,
        }),
    );
    // The flags the hash was defined over. A flag the probe learns to read later (`bmi2`,
    // spec F02, D-F02-75) is the same machine's, so it stays out: a newer Fire must not make
    // an unchanged machine look like another one to a plan, a row or the calibration.
    let mut isa = serde_json::to_value(&cpu.isa).unwrap_or(Value::Null);
    if let Some(flags) = isa.as_object_mut() {
        for later in FLAGS_ADDED_AFTER_THE_HASH {
            flags.remove(*later);
        }
    }
    document.insert(
        "cpu".to_owned(),
        json!({
            "vendor": cpu.vendor,
            "model": cpu.model,
            "sockets": cpu.sockets,
            "cores": cpu.cores,
            "isa": isa,
        }),
    );
    document.insert(
        "memory".to_owned(),
        json!({
            "total_bytes": memory.total_bytes,
            "kind": memory.kind,
            "configured_mts": memory.configured_mts,
            "bus_width_bits": memory.bus_width_bits,
            "modules": memory.modules,
            "unified": memory.unified,
        }),
    );
    document.insert("gpus".to_owned(), Value::Array(gpus));
    document.insert("accelerators".to_owned(), Value::Array(accelerators));
    document.insert("storage".to_owned(), Value::Array(storage));
    Value::Object(document)
}

/// Instruction-set flags read since the hash was defined, kept out of it (spec F02, D-F02-11,
/// D-F02-75).
const FLAGS_ADDED_AFTER_THE_HASH: &[&str] = &["bmi2"];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flag_read_since_the_hash_was_defined_does_not_move_it() {
        let mut before = profile();
        before.cpu.isa.avx2 = Some(true);
        let mut after = before.clone();
        after.cpu.isa.bmi2 = Some(true);
        assert_eq!(profile_hash(&before), profile_hash(&after));
        // A flag the hash was defined over still moves it.
        after.cpu.isa.avx2 = Some(false);
        assert_ne!(profile_hash(&before), profile_hash(&after));
    }
    use fire_types::facts::DeviceId;
    use fire_types::{
        Arch, CpuFacts, GpuFacts, MemoryFacts, NetworkFacts, OsFacts, OsFamily, PowerFacts,
        ProbeDepth, ScanSpecSource, StorageMedia, StorageVolume,
    };

    fn profile() -> MachineProfile {
        MachineProfile {
            schema: crate::PROFILE_SCHEMA.to_owned(),
            schema_version: fire_types::SCHEMA_VERSION,
            captured_at: "2026-11-13T10:04:11.250Z".parse().unwrap(),
            probe_version: "0.1.0".to_owned(),
            depth: ProbeDepth::Fast,
            machine_id: None,
            profile_hash: String::new(),
            os: OsFacts {
                family: OsFamily::Windows,
                arch: Arch::X86_64,
                version: Some("11".to_owned()),
                ..OsFacts::default()
            },
            cpu: CpuFacts::default(),
            memory: MemoryFacts {
                total_bytes: 34_027_192_320,
                available_bytes: Some(4_452_388_864),
                ..MemoryFacts::default()
            },
            gpus: vec![GpuFacts {
                id: DeviceId::gpu_pci("0000:01:00.0"),
                vram_total_bytes: Some(4_294_967_296),
                vram_free_bytes: Some(3_010_461_696),
                ..GpuFacts::default()
            }],
            ignored_adapters: Vec::new(),
            accelerators: Vec::new(),
            storage: vec![StorageVolume {
                id: DeviceId::storage("C:"),
                mount: "C:".to_owned(),
                media: StorageMedia::Ssd,
                free_bytes: Some(1),
                ..StorageVolume::default()
            }],
            power: PowerFacts::default(),
            network: NetworkFacts::default(),
            engines: Vec::new(),
            model_stores: Vec::new(),
            scan_spec_source: ScanSpecSource::Caller,
            found: None,
            measurements: None,
            unknown: Vec::new(),
            warnings: Vec::new(),
            summary: None,
        }
    }

    #[test]
    fn the_hash_is_sixty_four_hexadecimal_characters() {
        let hash = profile_hash(&profile());
        assert_eq!(hash.len(), 64);
        assert!(
            hash.chars()
                .all(|c| c.is_ascii_hexdigit() && !c.is_uppercase())
        );
    }

    #[test]
    fn nothing_that_swings_changes_the_hash() {
        let base = profile_hash(&profile());

        let mut moved = profile();
        moved.captured_at = "2027-01-01T00:00:00.000Z".parse().unwrap();
        moved.memory.available_bytes = Some(1);
        moved.gpus[0].vram_free_bytes = Some(1);
        moved.storage[0].free_bytes = Some(2);
        moved.power.battery_percent = Some(3);
        moved.memory.measured_bandwidth_gbps = Some(42.0);
        moved.unknown.push(fire_types::UnknownFact::new(
            "memory.kind",
            fire_types::facts::UnknownReason::NeedsAdmin,
        ));
        assert_eq!(profile_hash(&moved), base);
    }

    #[test]
    fn hardware_identity_changes_the_hash() {
        let base = profile_hash(&profile());
        for change in [
            |p: &mut MachineProfile| p.memory.total_bytes += 1,
            |p: &mut MachineProfile| p.os.version = Some("10".to_owned()),
            |p: &mut MachineProfile| p.cpu.cores.logical += 1,
            |p: &mut MachineProfile| p.cpu.isa.avx2 = Some(true),
            |p: &mut MachineProfile| p.gpus[0].vram_total_bytes = Some(8_589_934_592),
            |p: &mut MachineProfile| p.gpus[0].driver.version = Some("580.0".to_owned()),
            |p: &mut MachineProfile| p.storage[0].media = StorageMedia::Hdd,
        ] {
            let mut changed = profile();
            change(&mut changed);
            assert_ne!(profile_hash(&changed), base);
        }
    }

    #[test]
    fn the_canonical_document_holds_no_moving_field() {
        let text = canonical(&profile()).to_string();
        for moving in [
            "available_bytes",
            "vram_free_bytes",
            "free_bytes",
            "captured_at",
            "battery",
            "measured",
        ] {
            assert!(!text.contains(moving), "{moving} is in the hashed document");
        }
    }
}
