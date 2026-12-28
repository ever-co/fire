// SPDX-License-Identifier: Apache-2.0
//! The quick measurements of a full probe (spec F02, D-F02-24).
//!
//! Each one replaces a guessed number with a measured one, records the power state it was taken
//! in, and costs no installation, no administrator rights and at most one temporary file.
//!
//! A measurement that cannot run is **not measured** — `null` with a reason — never estimated.

// A measurement is a real number, and the facts it is built from are counts.
#![allow(clippy::cast_precision_loss)]

pub mod bandwidth;
pub mod disk;
pub mod gpu_allocation;

use std::path::{Path, PathBuf};

use fire_types::facts::{Confidence, Source, UnknownReason, Warning, WarningCode};
use fire_types::{
    DeviceId, MachineProfile, Measurement, MeasurementKind, MeasurementUnit, Measurements,
    StorageRole, Timestamp,
};

use crate::collect::Collector;

/// The one ratio in this crate (spec F02, Q-F02-4).
///
/// Architecture §5 asks the probe to flag a measured bandwidth below half of the theoretical
/// figure — single-channel memory, a power-saving mode or a virtual machine. It is an observation
/// about the probe's own measurement, not a statement about what the machine can run; every
/// other boundary is knowledge-base data.
pub const HALF_OF_THEORETICAL: f64 = 0.5;

/// Takes the measurements and writes their results into the profile.
pub fn run(
    collector: &mut Collector,
    profile: &mut MachineProfile,
    options: &crate::ProbeOptions,
) -> Measurements {
    let mut taken = Measurements {
        taken_at: Timestamp::now(),
        on_ac: profile.power.ac_online,
        battery_percent: profile.power.battery_percent,
        entries: Vec::new(),
    };
    let on_ac = profile.power.ac_online;

    // Each step is measured inside a window of its own, and what it recorded carries what
    // the machine was doing in that window (spec F02).
    let mut sampled =
        |step: &mut dyn FnMut(&mut Collector, &mut MachineProfile, &mut Measurements)| {
            let window = options.load.as_ref().map(|sampler| sampler.begin());
            let before = taken.entries.len();
            step(collector, profile, &mut taken);
            if let Some(end) = window {
                let load = end();
                for entry in &mut taken.entries[before..] {
                    entry.load = Some(load.clone());
                }
            }
        };
    sampled(&mut |collector, profile, taken| memory_bandwidth(collector, profile, taken, on_ac));
    sampled(&mut |collector, profile, taken| disk(collector, profile, taken, on_ac, options));
    sampled(&mut |collector, profile, taken| gpu_budget(collector, profile, taken, on_ac));
    if options.gpu_allocation.is_some() {
        sampled(&mut |collector, profile, taken| {
            gpu_allocation_step(collector, profile, taken, on_ac, options);
        });
    }

    // Download speed waits for the client that knows which host a model would come from, so the
    // probe makes no outbound request at any depth (spec F02, D-F02-24).
    collector.unknown("network.download_mbps", UnknownReason::NotMeasured);
    taken
}

/// The allocation test, only when the caller asked for it (spec F02, D-F02-48). A device with
/// no budget, or one the allocator could not use, names its step in `unknown[]` (D-F02-37).
fn gpu_allocation_step(
    collector: &mut Collector,
    profile: &MachineProfile,
    taken: &mut Measurements,
    on_ac: Option<bool>,
    options: &crate::ProbeOptions,
) {
    let Some(request) = options.gpu_allocation else {
        return;
    };
    let fallback = gpu_allocation::VulkanAllocator;
    let allocator: &dyn gpu_allocation::GpuAllocator = match options.allocator.as_deref() {
        Some(allocator) => allocator,
        None => &fallback,
    };
    let (measured, failed) = gpu_allocation::run(&profile.gpus, allocator, request, on_ac);
    taken.entries.extend(measured);
    for (device, reason) in failed {
        collector.unknown_detailed(
            format!("measurements[{}]", device.as_str()),
            reason,
            "the allocation test could not run on this device",
        );
    }
}

fn memory_bandwidth(
    collector: &mut Collector,
    profile: &mut MachineProfile,
    taken: &mut Measurements,
    on_ac: Option<bool>,
) {
    let threads = profile.cpu.cores.logical.max(1) as usize;
    let cache = profile.cpu.cache.l3_bytes.or(profile.cpu.cache.l2_bytes);
    let Some(result) = bandwidth::measure(cache, profile.memory.total_bytes, threads) else {
        collector.unknown(
            "memory.measured_bandwidth_gbps",
            UnknownReason::MeasurementFailed,
        );
        return;
    };

    profile.memory.measured_bandwidth_gbps = Some(round(result.gbps, 2));
    collector.answered("memory.measured_bandwidth_gbps");
    profile.memory.sources.insert(
        "measured_bandwidth_gbps".to_owned(),
        fire_types::FactSource::new(Source::Measured, measured_confidence()),
    );
    taken.entries.push(Measurement {
        kind: MeasurementKind::MemoryBandwidth,
        device_id: Some(DeviceId::cpu()),
        value: round(result.gbps, 2),
        unit: MeasurementUnit::Gbps,
        on_ac,
        duration_ms: u64::try_from(result.duration.as_millis()).unwrap_or(u64::MAX),
        note: Some(format!(
            "read, best of three, {} thread(s){}",
            result.threads,
            build_note()
        )),
        load: None,
    });

    // A figure the firmware could not vouch for is a ceiling: with four modules that may sit on
    // two channels, or on one, the bus has less than the stated number. So the measurement is
    // held against the least that figure can stand for, and a machine is never called slow for
    // being under a ceiling.
    let trusted = profile
        .memory
        .sources
        .get("theoretical_bandwidth_gbps")
        .is_none_or(|source| source.confidence != Confidence::Low);
    if let Some(theoretical) = profile.memory.theoretical_bandwidth_gbps
        && let Some(floor) =
            least_the_rating_stands_for(theoretical, trusted, profile.memory.modules)
        && result.gbps < floor * HALF_OF_THEORETICAL
    {
        let against = if trusted {
            format!("{theoretical:.1} GB/s theoretical")
        } else {
            format!(
                "{floor:.1} GB/s, the least the stated {theoretical:.1} GB/s can stand for if every module shares one channel"
            )
        };
        collector.warn(
            Warning::new(WarningCode::MeasuredBandwidthBelowHalfTheoretical).with_detail(format!(
                "{:.1} GB/s measured against {against}",
                result.gbps
            )),
        );
    }
}

/// The least bandwidth a stated figure can stand for.
///
/// A figure the firmware vouches for stands for itself. One it cannot vouch for was summed over
/// every module as if each had a channel of its own (spec F02, D-F02-17); the fewest channels
/// those modules can share is one, which is the stated figure divided by their number. With no
/// module count there is nothing to hold a measurement against, and the answer is `None`.
fn least_the_rating_stands_for(
    theoretical: f64,
    trusted: bool,
    modules: Option<u32>,
) -> Option<f64> {
    if theoretical <= 0.0 {
        return None;
    }
    if trusted {
        return Some(theoretical);
    }
    match modules {
        Some(modules) if modules >= 1 => Some(theoretical / f64::from(modules)),
        _ => None,
    }
}

fn disk(
    collector: &mut Collector,
    profile: &mut MachineProfile,
    taken: &mut Measurements,
    on_ac: Option<bool>,
    options: &crate::ProbeOptions,
) {
    let Some(index) = target_volume(profile) else {
        collector.unknown("storage[].seq_read_mbps", UnknownReason::NotApplicable);
        return;
    };
    let mount = profile.storage[index].mount.clone();

    // Prefer a large file that is already there; write one only when there is none.
    let existing = largest_model_file(profile, &mount);
    let temp = if existing.is_none() {
        options
            .state_root
            .as_deref()
            .map(|root| root.join("tmp"))
            .and_then(|folder| disk::TempFile::create(&folder).ok())
    } else {
        None
    };
    let target: Option<(PathBuf, u64)> = existing.or_else(|| {
        temp.as_ref()
            .map(|file| (file.path().to_path_buf(), disk::TEMP_BYTES))
    });

    let Some((path, size)) = target else {
        for field in ["seq_read_mbps", "rand_read_4k_iops", "rand_read_64k_mbps"] {
            collector.unknown_detailed(
                format!("storage[{index}].{field}"),
                UnknownReason::MeasurementFailed,
                "no large file on the volume to read, and no state root to put one in",
            );
        }
        return;
    };

    let Some(speed) = disk::measure(&path, size) else {
        for field in ["seq_read_mbps", "rand_read_4k_iops", "rand_read_64k_mbps"] {
            collector.unknown(
                format!("storage[{index}].{field}"),
                UnknownReason::MeasurementFailed,
            );
        }
        return;
    };

    let note = (!speed.cache_bypassed).then(|| {
        "page cache not bypassed: this number describes memory as much as the volume".to_owned()
    });
    let confidence = if speed.cache_bypassed {
        Confidence::High
    } else {
        Confidence::Low
    };

    let volume = &mut profile.storage[index];
    volume.seq_read_mbps = Some(round(speed.seq_mbps, 1));
    volume.rand_read_4k_iops = Some(round(speed.rand_4k_iops, 0));
    volume.rand_read_64k_mbps = Some(round(speed.rand_64k_mbps, 1));
    for field in ["seq_read_mbps", "rand_read_4k_iops", "rand_read_64k_mbps"] {
        volume.sources.insert(
            field.to_owned(),
            fire_types::FactSource::new(Source::Measured, confidence),
        );
        collector.answered(&format!("storage[{index}].{field}"));
    }
    let device = volume.id.clone();
    let duration = u64::try_from(speed.duration.as_millis()).unwrap_or(u64::MAX);

    taken.entries.push(Measurement {
        kind: MeasurementKind::DiskSequentialRead,
        device_id: Some(device.clone()),
        value: round(speed.seq_mbps, 1),
        unit: MeasurementUnit::Mbps,
        on_ac,
        duration_ms: duration,
        note: note.clone(),
        load: None,
    });
    taken.entries.push(Measurement {
        kind: MeasurementKind::DiskRandomRead,
        device_id: Some(device),
        value: round(speed.rand_4k_iops, 0),
        unit: MeasurementUnit::Iops,
        on_ac,
        duration_ms: duration,
        note: note.or_else(|| Some("4 KiB reads at aligned offsets".to_owned())),
        load: None,
    });
}

/// Reads each device's reported memory budget twice, a moment apart, so that a number that is
/// frozen or impossible shows up as one.
fn gpu_budget(
    collector: &mut Collector,
    profile: &mut MachineProfile,
    taken: &mut Measurements,
    on_ac: Option<bool>,
) {
    if profile.gpus.is_empty() {
        return;
    }
    let started = std::time::Instant::now();
    let first = crate::os::free_gpu_memory();
    std::thread::sleep(std::time::Duration::from_millis(120));
    let second = crate::os::free_gpu_memory();

    for gpu in &profile.gpus {
        let (Some(before), Some(after)) = (first.get(&gpu.id), second.get(&gpu.id)) else {
            collector.unknown_detailed(
                format!("measurements[{}]", gpu.id),
                UnknownReason::NotImplementedOnPlatform,
                "this build cannot read the device's memory budget a second time",
            );
            continue;
        };
        let moved = before != after;
        taken.entries.push(Measurement {
            kind: MeasurementKind::GpuMemoryBudget,
            device_id: Some(gpu.id.clone()),
            value: *after as f64,
            unit: MeasurementUnit::Bytes,
            on_ac,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            note: Some(if moved {
                "read twice; the budget moved between the reads".to_owned()
            } else {
                "read twice; the budget was the same both times".to_owned()
            }),
            load: None,
        });
    }
}

/// The volume to measure: the one that holds the model store, else the state root, else the one
/// the operating system is on.
fn target_volume(profile: &MachineProfile) -> Option<usize> {
    for role in [
        StorageRole::ModelStore,
        StorageRole::StateRoot,
        StorageRole::System,
    ] {
        if let Some(index) = profile
            .storage
            .iter()
            .position(|volume| volume.holds.contains(&role))
        {
            return Some(index);
        }
    }
    None
}

/// The largest model file already on a volume, so the measurement need write nothing.
fn largest_model_file(profile: &MachineProfile, mount: &str) -> Option<(PathBuf, u64)> {
    let mount = crate::paths::slashes(mount).to_ascii_lowercase();
    let mount = mount.trim_end_matches('/').to_owned();
    let mut best: Option<(PathBuf, u64)> = None;
    for store in &profile.model_stores {
        for file in &store.models {
            if file.size_bytes < disk::MIN_FILE_BYTES {
                continue;
            }
            let Some(path) = crate::paths::expand(&file.path) else {
                continue;
            };
            let text = crate::paths::slashes(&path.to_string_lossy()).to_ascii_lowercase();
            if !mount.is_empty() && !text.starts_with(&mount) {
                continue;
            }
            if !path.is_file() {
                continue;
            }
            if best
                .as_ref()
                .is_none_or(|(_, size)| file.size_bytes > *size)
            {
                best = Some((path, file.size_bytes));
            }
        }
    }
    best
}

/// Says so when the measurement was taken by a build with the optimiser off.
///
/// The measuring kernels are ordinary Rust loops, so an unoptimised build measures the build and
/// not the machine. The workspace optimises this crate in every profile, so the note appears
/// only when somebody built the probe another way; the flag comes from the build script, which
/// is told the optimisation level, and not from whether debug assertions are on.
fn build_note() -> &'static str {
    if cfg!(fire_probe_unoptimised) {
        "; taken by an unoptimised build, so the figure is below what this machine can do"
    } else {
        ""
    }
}

/// How far a figure this build measured can be trusted.
///
/// A measurement is `medium`: it is real, and it is one moment of one machine. From a build with
/// the optimiser off it is `low`, because what it timed was mostly the loop.
fn measured_confidence() -> Confidence {
    if cfg!(fire_probe_unoptimised) {
        Confidence::Low
    } else {
        Confidence::Medium
    }
}

/// A number with the digits a reader of a profile should see, and no more.
fn round(value: f64, digits: u32) -> f64 {
    let factor = 10f64.powi(i32::try_from(digits).unwrap_or(0));
    (value * factor).round() / factor
}

/// Keeps the temporary-file guard visible to the measurement that uses it.
#[allow(dead_code)]
fn temp_folder(root: &Path) -> PathBuf {
    root.join("tmp")
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::{ProbeDepth, StorageVolume};

    fn profile() -> MachineProfile {
        let mut profile = crate::probe(&crate::ProbeOptions::new("0.0.0-test")).unwrap();
        profile.depth = ProbeDepth::Full;
        profile
    }

    #[test]
    fn a_rating_the_firmware_vouches_for_stands_for_itself() {
        assert_eq!(least_the_rating_stands_for(25.6, true, Some(2)), Some(25.6));
        assert_eq!(least_the_rating_stands_for(25.6, true, None), Some(25.6));
    }

    #[test]
    fn a_rating_it_cannot_vouch_for_stands_for_one_channel_at_least() {
        // Four modules summed as four channels: the bus has at least one of them.
        let floor = least_the_rating_stands_for(51.2, false, Some(4)).unwrap();
        assert!((floor - 12.8).abs() < 1e-9);
        // So 6.4 GB/s is the line: a reading of 1.3 is flagged, a reading of 12 is not.
        assert!(1.3 < floor * HALF_OF_THEORETICAL);
        assert!(12.0 > floor * HALF_OF_THEORETICAL);
    }

    #[test]
    fn with_no_module_count_or_no_rating_there_is_nothing_to_compare_with() {
        assert_eq!(least_the_rating_stands_for(51.2, false, None), None);
        assert_eq!(least_the_rating_stands_for(51.2, false, Some(0)), None);
        assert_eq!(least_the_rating_stands_for(0.0, true, Some(2)), None);
    }

    #[test]
    fn the_note_and_the_confidence_follow_the_optimiser_and_nothing_else() {
        if cfg!(fire_probe_unoptimised) {
            assert!(build_note().contains("unoptimised"));
            assert_eq!(measured_confidence(), Confidence::Low);
        } else {
            assert_eq!(build_note(), "");
            assert_eq!(measured_confidence(), Confidence::Medium);
        }
    }

    #[test]
    fn numbers_are_rounded_to_what_a_reader_should_see() {
        assert!((round(12.3456, 2) - 12.35).abs() < f64::EPSILON);
        assert!((round(12.5, 0) - 13.0).abs() < f64::EPSILON);
    }

    #[test]
    fn the_volume_to_measure_is_the_one_that_holds_the_models() {
        let mut machine = profile();
        machine.storage = vec![
            StorageVolume {
                mount: "C:".to_owned(),
                holds: vec![StorageRole::System],
                ..StorageVolume::default()
            },
            StorageVolume {
                mount: "D:".to_owned(),
                holds: vec![StorageRole::ModelStore],
                ..StorageVolume::default()
            },
        ];
        assert_eq!(target_volume(&machine), Some(1));

        machine.storage[1].holds.clear();
        assert_eq!(target_volume(&machine), Some(0));

        machine.storage.clear();
        assert_eq!(target_volume(&machine), None);
    }

    #[test]
    fn a_full_probe_measures_this_machine_and_records_the_power_state() {
        let options = crate::ProbeOptions::new("0.0.0-test").with_depth(ProbeDepth::Full);
        let machine = crate::probe(&options).unwrap();
        let measurements = machine.measurements.expect("a full probe measures");
        assert!(
            measurements
                .entries
                .iter()
                .any(|entry| entry.kind == MeasurementKind::MemoryBandwidth)
        );
        for entry in &measurements.entries {
            assert_eq!(entry.on_ac, machine.power.ac_online);
            assert!(entry.value >= 0.0);
        }
        assert!(machine.memory.measured_bandwidth_gbps.is_some());
    }

    #[test]
    fn a_fast_probe_measures_nothing_and_says_so() {
        let machine = crate::probe(&crate::ProbeOptions::new("0.0.0-test")).unwrap();
        assert!(machine.measurements.is_none());
        assert!(machine.memory.measured_bandwidth_gbps.is_none());
        assert!(
            machine
                .unknown
                .iter()
                .any(|fact| fact.fact == "memory.measured_bandwidth_gbps"
                    && fact.reason == UnknownReason::NotMeasured)
        );
    }
}
