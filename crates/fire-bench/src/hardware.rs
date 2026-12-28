// SPDX-License-Identifier: Apache-2.0
//! The machine of a row, from the machine profile (spec F06, D-F06-36).
//!
//! The signed row states the machine in the knowledge base's own words, with every field it
//! requires. This turns a machine profile into that block and nothing else: a fact the row
//! requires that the profile does not have is not guessed — no row is stated, and the record
//! says which fact it was.

use fire_types::MachineProfile;
use fire_types::bench::{NoRow, NoRowCode};
use fire_types::kb::OsFamily;
use fire_types::kb::bench::{
    RowCpu, RowGpu, RowHardware, RowMemory, RowMemoryType, RowOs, RowStorage, RowStorageBus,
};
use fire_types::profile::{MemoryKind, StorageBus, StorageRole};

/// The bytes in a gibibyte, the unit the row states memory in.
const BYTES_PER_GIB: f64 = 1_073_741_824.0;

/// The longest processor name the row takes.
const DEVICE_NAME_MAX: usize = 96;
/// The longest operating-system version the row takes.
const OS_VERSION_MAX: usize = 32;
/// The longest driver version the row takes.
const VERSION_MAX: usize = 64;

/// The row's `hardware` block for the machine `profile` describes. `class` is the hardware
/// class the release's rules derive for it (`fire_kb::Kb::summary`); the probe never fills it.
///
/// `Err` names what the row requires and could not be stated: `HARDWARE_NOT_STATED` without
/// a class, `HARDWARE_UNKNOWN` with the fact of the profile that was not known.
pub fn hardware(profile: &MachineProfile, class: Option<&str>) -> Result<RowHardware, NoRow> {
    let class = class.filter(|class| is_class(class)).ok_or(NoRow {
        code: NoRowCode::HardwareNotStated,
        fact: Some("summary.hardware_class".to_owned()),
    })?;
    let fingerprint = Some(profile.profile_hash.as_str())
        .filter(|hash| (16..=64).contains(&hash.len()))
        .filter(|hash| {
            hash.bytes()
                .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
        })
        .ok_or_else(|| unknown("profile_hash"))?;

    let os = RowOs {
        family: match profile.os.family {
            fire_types::OsFamily::Windows => OsFamily::Windows,
            fire_types::OsFamily::Linux => OsFamily::Linux,
            fire_types::OsFamily::Macos => OsFamily::Macos,
            // A family the knowledge base has no word for is not one of its three.
            fire_types::OsFamily::Other => return Err(unknown("os.family")),
        },
        version: profile
            .os
            .version
            .as_deref()
            .and_then(|version| kept(version, OS_VERSION_MAX, os_version_char))
            .ok_or_else(|| unknown("os.version"))?,
    };

    let row_cpu = cpu(profile)?;

    let memory = &profile.memory;
    let row_memory = RowMemory {
        total_gib: gib(memory.total_bytes),
        kind: memory_type(memory.kind, memory.unified),
        configured_mts: memory.configured_mts.map(u64::from),
        measured_bandwidth_gbps: memory.measured_bandwidth_gbps,
    };

    let gpus = gpus(profile)?;

    // The volume models are read from: the model store's, else the state root's.
    let storage = [StorageRole::ModelStore, StorageRole::StateRoot]
        .iter()
        .find_map(|role| {
            profile
                .storage
                .iter()
                .find(|volume| volume.holds.contains(role))
        })
        .map(|volume| RowStorage {
            bus: storage_bus(volume.bus),
            seq_read_mbps: volume.seq_read_mbps,
        });

    Ok(RowHardware {
        fingerprint: fingerprint.to_owned(),
        class: class.to_owned(),
        os,
        cpu: row_cpu,
        memory: row_memory,
        gpus,
        unified_memory: memory.unified,
        storage,
    })
}

/// The fact the row requires and the profile does not know, as the reason no row is stated.
fn unknown(fact: &str) -> NoRow {
    NoRow {
        code: NoRowCode::HardwareUnknown,
        fact: Some(fact.to_owned()),
    }
}

/// The processor, in the row's shape. Its instruction-set flags are the probe's names of the
/// ones it has.
fn cpu(profile: &MachineProfile) -> Result<RowCpu, NoRow> {
    let cpu = &profile.cpu;
    let isa = serde_json::to_value(&cpu.isa)
        .ok()
        .and_then(|flags| flags.as_object().cloned())
        .map(|flags| {
            flags
                .into_iter()
                .filter(|(_, on)| on.as_bool() == Some(true))
                .map(|(name, _)| name)
                .collect()
        })
        .unwrap_or_default();
    Ok(RowCpu {
        model: cpu
            .model
            .as_deref()
            .and_then(|model| kept(model, DEVICE_NAME_MAX, device_name_char))
            .ok_or_else(|| unknown("cpu.model"))?,
        cores_performance: cpu
            .cores
            .performance
            .ok_or_else(|| unknown("cpu.cores.performance"))?,
        cores_efficiency: cpu
            .cores
            .efficiency
            .ok_or_else(|| unknown("cpu.cores.efficiency"))?,
        isa,
    })
}

/// Every graphics processor of the profile, in the row's shape.
fn gpus(profile: &MachineProfile) -> Result<Vec<RowGpu>, NoRow> {
    let mut gpus = Vec::with_capacity(profile.gpus.len());
    for (index, gpu) in profile.gpus.iter().enumerate() {
        let fact = |field: &str| format!("gpus[{index}].{field}");
        // A card's own memory; for one that has none of its own, the memory the system lets
        // it use, which is the memory it works in.
        let memory = gpu
            .vram_total_bytes
            .or(gpu.shared_memory_bytes)
            .ok_or_else(|| unknown(&fact("vram_total_bytes")))?;
        gpus.push(RowGpu {
            vendor: gpu.vendor,
            model: gpu
                .name
                .as_deref()
                .and_then(|name| kept(name, DEVICE_NAME_MAX, device_name_char))
                .ok_or_else(|| unknown(&fact("name")))?,
            vram_gib: gib(memory),
            driver: gpu
                .driver
                .version
                .as_deref()
                .and_then(|version| kept(version, VERSION_MAX, version_char))
                .filter(|version| version.as_bytes()[0].is_ascii_alphanumeric())
                .ok_or_else(|| unknown(&fact("driver.version")))?,
            pcie: gpu
                .pcie
                .gen_current
                .zip(gpu.pcie.width_current)
                .map(|(generation, width)| format!("{generation} x{width}")),
        });
    }
    Ok(gpus)
}

/// Bytes as gibibytes, to a hundredth.
#[allow(clippy::cast_precision_loss)]
fn gib(bytes: u64) -> f64 {
    (bytes as f64 / BYTES_PER_GIB * 100.0).round() / 100.0
}

/// The knowledge base's word for the memory's kind. A kind it has no word for is `unknown`,
/// except that memory one pool with the graphics processor's is `unified`.
const fn memory_type(kind: Option<MemoryKind>, unified: Option<bool>) -> RowMemoryType {
    match (kind, unified) {
        (Some(MemoryKind::Ddr4), _) => RowMemoryType::Ddr4,
        (Some(MemoryKind::Ddr5), _) => RowMemoryType::Ddr5,
        (Some(MemoryKind::Lpddr4x), _) => RowMemoryType::Lpddr4x,
        (Some(MemoryKind::Lpddr5), _) => RowMemoryType::Lpddr5,
        (Some(MemoryKind::Lpddr5x), _) => RowMemoryType::Lpddr5x,
        (Some(MemoryKind::Hbm2 | MemoryKind::Hbm3), _) => RowMemoryType::Hbm,
        (_, Some(true)) => RowMemoryType::Unified,
        _ => RowMemoryType::Unknown,
    }
}

/// The knowledge base's word for a volume's bus. One it has no word for is `unknown`.
const fn storage_bus(bus: StorageBus) -> RowStorageBus {
    match bus {
        StorageBus::Nvme => RowStorageBus::Nvme,
        StorageBus::Sata => RowStorageBus::Sata,
        StorageBus::Usb => RowStorageBus::Usb,
        StorageBus::Network => RowStorageBus::Network,
        _ => RowStorageBus::Unknown,
    }
}

/// `text` with every character the row's field does not take left out, its spaces made
/// single, cut to `most` characters. `None`: nothing is left.
fn kept(text: &str, most: usize, allowed: fn(char) -> bool) -> Option<String> {
    let filtered: String = text.chars().filter(|found| allowed(*found)).collect();
    let single = filtered.split_whitespace().collect::<Vec<_>>().join(" ");
    let cut: String = single.chars().take(most).collect();
    let cut = cut.trim().to_owned();
    (!cut.is_empty()).then_some(cut)
}

/// The characters of a device's name in the row (`device_name`).
const fn device_name_char(found: char) -> bool {
    found.is_ascii_alphanumeric()
        || matches!(
            found,
            ' ' | '(' | ')' | '@' | '.' | ',' | '+' | '/' | '_' | '-'
        )
}

/// The characters of an operating system's version in the row.
const fn os_version_char(found: char) -> bool {
    found.is_ascii_alphanumeric() || matches!(found, '.' | '_' | ' ' | '-')
}

/// The characters of a version in the row (`version`).
const fn version_char(found: char) -> bool {
    found.is_ascii_alphanumeric() || matches!(found, '.' | '+' | '_' | '-')
}

/// Whether `class` has the shape of a hardware class: a family of lower-case words joined by
/// single hyphens, a dot, and one of the six tiers.
fn is_class(class: &str) -> bool {
    let Some((family, tier)) = class.rsplit_once('.') else {
        return false;
    };
    let words_ok = family.split('-').all(|word| {
        !word.is_empty()
            && word
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
    });
    words_ok && matches!(tier, "xs" | "s" | "m" | "l" | "xl" | "xxl")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_keeps_only_what_the_row_takes() {
        assert_eq!(
            kept(
                "Intel(R) Core(TM) i5-3570 CPU @ 3.40GHz",
                DEVICE_NAME_MAX,
                device_name_char
            ),
            Some("Intel(R) Core(TM) i5-3570 CPU @ 3.40GHz".to_owned())
        );
        assert_eq!(
            kept("AMD Ryzen™  9   7950X", DEVICE_NAME_MAX, device_name_char),
            Some("AMD Ryzen 9 7950X".to_owned())
        );
        assert_eq!(kept("™", DEVICE_NAME_MAX, device_name_char), None);
        assert_eq!(kept("1.2.3", 3, version_char), Some("1.2".to_owned()));
    }

    #[test]
    fn a_class_has_a_family_and_a_tier() {
        assert!(is_class("cpu-ram.m") && is_class("nvidia-48g.xl") && is_class("a1.xs"));
        for not in [
            "cpu.medium",
            "cpu-.m",
            "-cpu.m",
            "CPU.m",
            "cpu..m",
            "cpu",
            ".m",
            "cpu--a.m",
        ] {
            assert!(!is_class(not), "{not}");
        }
    }

    #[test]
    fn a_kind_the_knowledge_base_has_no_word_for_is_unknown() {
        assert_eq!(
            memory_type(Some(MemoryKind::Ddr3), None),
            RowMemoryType::Unknown
        );
        assert_eq!(
            memory_type(Some(MemoryKind::Hbm3), None),
            RowMemoryType::Hbm
        );
        assert_eq!(memory_type(None, Some(true)), RowMemoryType::Unified);
        assert_eq!(
            memory_type(Some(MemoryKind::Lpddr5), Some(true)),
            RowMemoryType::Lpddr5
        );
        assert_eq!(memory_type(None, None), RowMemoryType::Unknown);
        assert_eq!(storage_bus(StorageBus::Sd), RowStorageBus::Unknown);
        assert_eq!(gib(34_240_770_048), 31.89);
    }
}
