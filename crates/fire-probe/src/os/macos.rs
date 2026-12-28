// SPDX-License-Identifier: Apache-2.0
//! The macOS fact readers (spec F02, §4).
//!
//! What the system's own key-value interface can answer is read: the system version, the
//! processor and its performance levels, memory, unified memory and the graphics memory limit,
//! translation and virtualisation. The parsing of those answers is in
//! [`crate::os::macos_facts`], so it is tested everywhere.
//!
//! The keys are read directly through `sysctlbyname` in the system's base library, so no process
//! is started for them (spec F02, D-F02-49). The graphics device's family and working-set size
//! come from Metal, loaded at run time and never linked, and its core count and generation from
//! the system's registry tool (D-F02-42), so the six builds keep cross-building with no Apple kit.

use std::collections::BTreeMap;
use std::process::Command;

use fire_types::facts::{Confidence, Source, UnknownReason, Warning, WarningCode};
use fire_types::{
    CpuCores, CpuFacts, DeviceId, GpuKind, GpuVendor, MemoryFacts, OsFacts, OsFamily, PowerFacts,
    StorageBus, StorageMedia, StorageRole, StorageVolume,
};

use crate::collect::{Collector, FactLog};
use crate::gpu::Adapter;
use crate::os::macos_facts::KeyShape;
use crate::os::{Parts, macos_facts};

/// Every key the probe asks for, with how each stores its value.
const KEYS: &[(&str, KeyShape)] = &[
    ("kern.osproductversion", KeyShape::Text),
    ("kern.osversion", KeyShape::Text),
    ("kern.osrelease", KeyShape::Text),
    ("hw.model", KeyShape::Text),
    ("hw.memsize", KeyShape::Number),
    ("hw.logicalcpu", KeyShape::Number),
    ("hw.physicalcpu", KeyShape::Number),
    ("hw.nperflevels", KeyShape::Number),
    ("hw.perflevel0.physicalcpu", KeyShape::Number),
    ("hw.perflevel1.physicalcpu", KeyShape::Number),
    ("hw.l2cachesize", KeyShape::Number),
    ("hw.l3cachesize", KeyShape::Number),
    ("machdep.cpu.brand_string", KeyShape::Text),
    ("kern.hv_vmm_present", KeyShape::Number),
    ("sysctl.proc_translated", KeyShape::Number),
    ("iogpu.wired_limit_mb", KeyShape::Number),
    ("vm.swapusage", KeyShape::Swap),
    ("kern.memorystatus_vm_pressure_level", KeyShape::Number),
];

/// Where the system keeps its registry tool.
const IOREG: &str = "/usr/sbin/ioreg";
/// How long Metal and the registry tool may take.
const DEVICE_BUDGET: std::time::Duration = std::time::Duration::from_millis(2_500);

/// Reads every fact macOS can answer.
pub fn read(collector: &mut Collector, options: &crate::ProbeOptions) -> Parts {
    let values = sysctl(KEYS);
    let mut parts = Parts {
        os: operating_system(collector, &values),
        cpu: processor(collector, &values),
        memory: memory(collector, &values),
        power: power(collector, &values),
        storage: volumes(collector, options),
        ..Parts::default()
    };
    let (adapters, metal) = adapters(collector, &values);
    parts.adapters = adapters;
    parts.libraries.metal = metal;
    collector.unknown("accelerators", UnknownReason::NotImplementedOnPlatform);
    parts
}

/// Reads every key directly, written as the system's own command prints it, and keeps the ones
/// the system answered (spec F02, D-F02-49).
fn sysctl(keys: &[(&str, KeyShape)]) -> BTreeMap<String, String> {
    keys.iter()
        .filter_map(|(key, shape)| {
            let bytes = crate::os::unix::sysctl_bytes(key)?;
            Some(((*key).to_owned(), macos_facts::key_text(*shape, &bytes)?))
        })
        .collect()
}

fn value<'a>(values: &'a BTreeMap<String, String>, key: &str) -> Option<&'a str> {
    values.get(key).map(String::as_str)
}

fn operating_system(collector: &mut Collector, values: &BTreeMap<String, String>) -> OsFacts {
    let mut facts = OsFacts {
        family: OsFamily::Macos,
        arch: crate::cpu::arch(),
        ..OsFacts::default()
    };
    let mut log = FactLog::new("os");
    log.got("family", Source::Derived, Confidence::High);
    log.got("arch", Source::Derived, Confidence::High);

    log.put(
        "version",
        &mut facts.version,
        value(values, "kern.osproductversion").and_then(macos_facts::product_version),
        Source::Api,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    log.put(
        "build",
        &mut facts.build,
        value(values, "kern.osversion").map(str::to_owned),
        Source::Api,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    log.put(
        "kernel",
        &mut facts.kernel,
        value(values, "kern.osrelease").map(str::to_owned),
        Source::Api,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    log.all_missing(&["distro", "distro_version"], UnknownReason::NotApplicable);
    log.all_missing(&["libc", "libc_version"], UnknownReason::NotApplicable);

    let in_vm = value(values, "kern.hv_vmm_present").and_then(macos_facts::flag);
    log.put(
        "hypervisor_present",
        &mut facts.hypervisor_present,
        in_vm,
        Source::Api,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    log.put(
        "is_vm",
        &mut facts.is_vm,
        in_vm,
        Source::Api,
        Confidence::Medium,
        UnknownReason::ApiFailed,
    );
    if in_vm == Some(true) {
        log.warn(Warning::new(WarningCode::InsideVm));
        log.warn(Warning::new(WarningCode::HypervisorPresent));
    }
    log.missing("hypervisor_vendor", UnknownReason::NotImplementedOnPlatform);
    // A rented Mac carries Apple's own firmware strings, and the probe calls no metadata service
    // (spec F02, D-F02-45).
    for field in ["is_cloud", "cloud_provider"] {
        log.missing_detailed(
            field,
            UnknownReason::ApiAbsent,
            "a rented Mac carries Apple's own firmware strings",
        );
    }
    log.missing("secure_boot", UnknownReason::NotApplicable);
    log.all_missing(
        &[
            "user_in_render_group",
            "user_in_video_group",
            "compute_device_access",
            "code_integrity",
        ],
        UnknownReason::NotApplicable,
    );

    let translated = value(values, "sysctl.proc_translated").and_then(macos_facts::flag);
    log.put(
        "translated",
        &mut facts.translated,
        translated.or(Some(false)),
        Source::Api,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    if translated == Some(true) {
        log.warn(Warning::new(WarningCode::RunningTranslated));
    }

    facts.wsl.inside = false;
    log.got("wsl.inside", Source::Derived, Confidence::High);
    log.all_missing(
        &["wsl.available", "wsl.guests"],
        UnknownReason::NotApplicable,
    );
    facts.container.inside = false;
    log.got("container.inside", Source::Derived, Confidence::High);
    log.missing("container.runtime", UnknownReason::NotApplicable);

    facts.sources = collector.absorb(log);
    facts
}

fn processor(collector: &mut Collector, values: &BTreeMap<String, String>) -> CpuFacts {
    let mut facts = CpuFacts::default();
    let mut log = FactLog::new("cpu");

    let brand = value(values, "machdep.cpu.brand_string").map(str::to_owned);
    facts.vendor = brand
        .as_deref()
        .map_or(fire_types::CpuVendor::Other, macos_facts::vendor);
    log.got("vendor", Source::Api, Confidence::High);
    log.put(
        "model",
        &mut facts.model,
        brand,
        Source::Api,
        Confidence::High,
        UnknownReason::ApiFailed,
    );

    facts.isa = crate::cpu::isa(&mut log);
    let mut cache = crate::cpu::cache();
    if cache.l2_bytes.is_none() {
        cache.l2_bytes = value(values, "hw.l2cachesize").and_then(macos_facts::number);
    }
    if cache.l3_bytes.is_none() {
        cache.l3_bytes = value(values, "hw.l3cachesize").and_then(macos_facts::number);
    }
    facts.cache = cache;
    for (field, present) in [
        ("cache.l2_bytes", facts.cache.l2_bytes.is_some()),
        ("cache.l3_bytes", facts.cache.l3_bytes.is_some()),
    ] {
        if present {
            log.got(field, Source::Api, Confidence::High);
        } else {
            log.missing(field, UnknownReason::ApiFailed);
        }
    }

    let levels: Vec<u64> = [
        value(values, "hw.perflevel0.physicalcpu"),
        value(values, "hw.perflevel1.physicalcpu"),
    ]
    .into_iter()
    .flatten()
    .filter_map(macos_facts::number)
    .collect();
    let logical = value(values, "hw.logicalcpu")
        .and_then(macos_facts::number)
        .and_then(|value| u32::try_from(value).ok())
        .unwrap_or_else(|| {
            u32::try_from(std::thread::available_parallelism().map_or(1, std::num::NonZero::get))
                .unwrap_or(1)
        });
    let physical = value(values, "hw.physicalcpu")
        .and_then(macos_facts::number)
        .and_then(|value| u32::try_from(value).ok());
    let (performance, efficiency, split_by_system) =
        macos_facts::core_split_or_one_kind(&levels, physical);

    facts.cores = CpuCores {
        performance,
        efficiency,
        physical,
        logical,
        smt: Some(physical.is_some_and(|physical| logical > physical)),
    };
    // One kind is derived from the system listing no levels (spec F02, D-F02-18, D-F02-84).
    let (source, confidence) = if split_by_system {
        (Source::Api, Confidence::High)
    } else {
        (Source::Derived, Confidence::Medium)
    };
    for (field, present) in [
        ("cores.performance", performance.is_some()),
        ("cores.efficiency", efficiency.is_some()),
    ] {
        if present {
            log.got(field, source, confidence);
        } else {
            log.missing(field, UnknownReason::ApiFailed);
        }
    }
    if physical.is_some() {
        log.got("cores.physical", Source::Api, Confidence::High);
    } else {
        log.missing("cores.physical", UnknownReason::ApiFailed);
    }
    log.got("cores.logical", Source::Api, Confidence::High);
    log.got("cores.smt", Source::Derived, Confidence::Medium);

    facts.sockets = Some(1);
    facts.numa_nodes = Some(1);
    log.got("sockets", Source::Derived, Confidence::Medium);
    log.got("numa_nodes", Source::Derived, Confidence::Medium);
    facts.emulated = value(values, "sysctl.proc_translated")
        .and_then(macos_facts::flag)
        .or(Some(false));
    log.got("emulated", Source::Api, Confidence::High);

    facts.sources = collector.absorb(log);
    facts
}

fn memory(collector: &mut Collector, values: &BTreeMap<String, String>) -> MemoryFacts {
    let total = value(values, "hw.memsize")
        .and_then(macos_facts::number)
        .unwrap_or(0);
    let mut facts = MemoryFacts {
        total_bytes: total,
        // Every Apple-silicon machine shares one pool between the processor and the graphics
        // device; an Intel Mac does not.
        unified: Some(cfg!(target_arch = "aarch64")),
        ..MemoryFacts::default()
    };
    let mut log = FactLog::new("memory");
    if total > 0 {
        log.got("total_bytes", Source::Api, Confidence::High);
        // The system's own count of the installed memory: there is no firmware table to read,
        // and nothing is held back from the count (spec F02, D-F02-77).
        facts.installed_bytes = Some(total);
        log.got("installed_bytes", Source::Api, Confidence::High);
    } else {
        log.missing("total_bytes", UnknownReason::ApiFailed);
        log.missing("installed_bytes", UnknownReason::ApiFailed);
    }
    log.missing_detailed(
        "firmware_reserved_bytes",
        UnknownReason::NotApplicable,
        "the system counts all of the memory; what the graphics processor may hold is \
         gpu_wired_limit_bytes",
    );
    log.got("unified", Source::Derived, Confidence::High);
    log.put(
        "swap_total_bytes",
        &mut facts.swap_total_bytes,
        value(values, "vm.swapusage").and_then(macos_facts::swap_total_bytes),
        Source::Api,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    log.put(
        "gpu_wired_limit_bytes",
        &mut facts.gpu_wired_limit_bytes,
        value(values, "iogpu.wired_limit_mb").and_then(macos_facts::wired_limit_bytes),
        Source::Api,
        Confidence::Medium,
        UnknownReason::NotApplicable,
    );

    // What is free now comes from the one reading every start is checked against (spec F10,
    // AR-F02-1): the kernel's own page statistics.
    log.put(
        "available_bytes",
        &mut facts.available_bytes,
        crate::memory_now::system_memory().available_bytes,
        Source::Api,
        Confidence::Medium,
        UnknownReason::ApiFailed,
    );
    log.all_missing(
        &[
            "kind",
            "configured_mts",
            "rated_mts",
            "bus_width_bits",
            "modules",
            "theoretical_bandwidth_gbps",
        ],
        UnknownReason::NotImplementedOnPlatform,
    );
    log.missing("measured_bandwidth_gbps", UnknownReason::NotMeasured);
    log.missing("cgroup_limit_bytes", UnknownReason::NotApplicable);
    // The kernel's own memory-pressure level (spec F02, D-F02-52); macOS has no commit limit.
    log.put(
        "pressure",
        &mut facts.pressure,
        value(values, "kern.memorystatus_vm_pressure_level").and_then(macos_facts::pressure),
        Source::Api,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    log.all_missing(
        &["commit_limit_bytes", "commit_used_bytes", "stall"],
        UnknownReason::NotApplicable,
    );

    facts.sources = collector.absorb(log);
    facts
}

fn power(collector: &mut Collector, values: &BTreeMap<String, String>) -> PowerFacts {
    let mut facts = PowerFacts::default();
    let mut log = FactLog::new("power");

    facts.form_factor = value(values, "hw.model")
        .map_or(fire_types::FormFactor::Unknown, |model| {
            macos_facts::form_factor(model)
        });
    log.got("form_factor", Source::Derived, Confidence::Medium);

    let battery = Command::new("/usr/bin/pmset")
        .arg("-g")
        .arg("batt")
        .output()
        .ok()
        .filter(|output| output.status.success())
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned());

    match battery.as_deref() {
        Some(text) => {
            let on_ac = macos_facts::on_ac(text);
            log.put(
                "ac_online",
                &mut facts.ac_online,
                on_ac,
                Source::Cli,
                Confidence::High,
                UnknownReason::ParseFailed,
            );
            let percent = macos_facts::battery_percent(text);
            facts.battery_present = Some(percent.is_some());
            log.got("battery_present", Source::Cli, Confidence::Medium);
            log.put(
                "battery_percent",
                &mut facts.battery_percent,
                percent,
                Source::Cli,
                Confidence::High,
                UnknownReason::NotApplicable,
            );
            if on_ac == Some(false) {
                log.warn(Warning::new(WarningCode::OnBattery));
            }
        }
        None => log.all_missing(
            &["ac_online", "battery_present", "battery_percent"],
            UnknownReason::ApiFailed,
        ),
    }
    // The low-power flag and the thermal state need a framework at link time (D-F02-28).
    log.missing("battery_saver", UnknownReason::NotImplementedOnPlatform);
    log.missing("plan", UnknownReason::NotImplementedOnPlatform);
    log.missing("thermal_state", UnknownReason::NotImplementedOnPlatform);

    facts.sources = collector.absorb(log);
    facts
}

/// The volumes Fire cares about. There is no portable volume reader here, because the one Fire
/// uses elsewhere pulls in a framework at link time (spec F02, D-F02-28).
fn volumes(collector: &mut Collector, options: &crate::ProbeOptions) -> Vec<StorageVolume> {
    let mut wanted: Vec<(String, Vec<StorageRole>)> =
        vec![("/".to_owned(), vec![StorageRole::System])];
    for (path, role) in [
        (options.state_root.as_deref(), StorageRole::StateRoot),
        (options.model_store.as_deref(), StorageRole::ModelStore),
    ] {
        let Some(path) = path else { continue };
        let text = path.to_string_lossy().into_owned();
        match wanted.iter_mut().find(|(known, _)| *known == text) {
            Some((_, roles)) => roles.push(role),
            None => wanted.push((text, vec![role])),
        }
    }

    let mut volumes = Vec::new();
    for (index, (path, holds)) in wanted.into_iter().enumerate() {
        let mut log = FactLog::new(format!("storage[{index}]"));
        let mut volume = StorageVolume {
            id: DeviceId::storage(&path),
            mount: path.clone(),
            media: StorageMedia::Unknown,
            bus: StorageBus::Unknown,
            holds,
            ..StorageVolume::default()
        };
        log.got("id", Source::Derived, Confidence::High);
        log.got("mount", Source::Derived, Confidence::High);
        match crate::os::unix::volume_space(std::path::Path::new(&path)) {
            Some((total, free)) => {
                volume.total_bytes = Some(total);
                volume.free_bytes = Some(free);
                log.got("total_bytes", Source::Api, Confidence::High);
                log.got("free_bytes", Source::Api, Confidence::High);
            }
            None => log.all_missing(&["total_bytes", "free_bytes"], UnknownReason::ApiFailed),
        }
        log.all_missing(
            &["filesystem", "media", "bus", "read_only", "removable"],
            UnknownReason::NotImplementedOnPlatform,
        );
        log.all_missing(
            &["seq_read_mbps", "rand_read_4k_iops", "rand_read_64k_mbps"],
            UnknownReason::NotMeasured,
        );
        volume.sources = collector.absorb(log);
        volumes.push(volume);
    }
    volumes
}

/// The one graphics device of an Apple-silicon machine, with what Metal and the registry say
/// about it (spec F02, D-F02-42), or every Metal device of a Mac on x86-64 (D-F02-62); and why
/// the Metal facts are missing when they are.
fn adapters(
    collector: &mut Collector,
    values: &BTreeMap<String, String>,
) -> (Vec<Adapter>, Option<(UnknownReason, &'static str)>) {
    if !cfg!(target_arch = "aarch64") {
        let metal = crate::collect::start(crate::gpu::ffi::metal::read)
            .and_then(|pending| pending.by(std::time::Instant::now() + DEVICE_BUDGET));
        return match metal {
            Some(crate::gpu::apple::MetalReading::Devices(devices)) => {
                (crate::gpu::apple::adapters(&devices), None)
            }
            Some(reading) => (Vec::new(), Some(reading.unlisted())),
            None => {
                collector.warn(
                    Warning::new(WarningCode::ProbeReaderTimedOut)
                        .with_detail("Metal did not answer in time"),
                );
                (Vec::new(), None)
            }
        };
    }
    let memory = value(values, "hw.memsize").and_then(macos_facts::number);
    let mut adapter = Adapter {
        vendor: GpuVendor::Apple,
        name: value(values, "machdep.cpu.brand_string").map(str::to_owned),
        kind: GpuKind::Integrated,
        shared_memory_bytes: memory,
        source: Source::Api,
        ..Adapter::default()
    };
    let metal = crate::collect::start(crate::gpu::ffi::metal::read);
    let registry = match crate::tool::run(
        std::path::Path::new(IOREG),
        &["-r", "-c", "AGXAccelerator", "-d", "1"],
        DEVICE_BUDGET,
    ) {
        crate::tool::Ran::Output(text) => Some(crate::gpu::apple::ioreg(&text)),
        _ => None,
    };
    let metal = metal
        .and_then(|pending| pending.by(std::time::Instant::now() + DEVICE_BUDGET))
        .unwrap_or_else(|| {
            collector.warn(
                Warning::new(WarningCode::ProbeReaderTimedOut)
                    .with_detail("Metal did not answer in time"),
            );
            crate::gpu::apple::MetalReading::Failed("Metal did not answer in time".to_owned())
        });
    crate::gpu::apple::apply(&mut adapter, &metal, registry.as_ref());
    let missing =
        (!adapter.listed_by.contains(&crate::gpu::Backend::Metal)).then(|| metal.unlisted());
    (vec![adapter], missing)
}
