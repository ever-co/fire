// SPDX-License-Identifier: Apache-2.0
//! The Windows fact readers (spec F02, §4).
//!
//! Facts come from the registry, the firmware table, the logical-processor relationship, the
//! power status and the graphics interface — all of them free of administrator rights and of a
//! management query. The NVIDIA management library is layered over the adapter list, because it
//! is the authority for its own devices.

pub mod ffi;

use std::collections::BTreeMap;

use fire_types::facts::{Confidence, Source, UnknownReason, Warning, WarningCode};
use fire_types::{
    Arch, CpuCores, CpuFacts, GpuKind, GpuVendor, IgnoredAdapter, IgnoredReason, MemoryFacts,
    OsFacts, OsFamily, PowerFacts, StorageRole,
};

use ::windows::Win32::Devices::DeviceAndDriverInstallation::{
    GUID_DEVCLASS_COMPUTEACCELERATOR, GUID_DEVCLASS_DISPLAY,
};

use crate::collect::{Collector, FactLog, with_timeout};
use crate::gpu::{self, Adapter};
use crate::os::windows_facts::{self, DisplayDriver, RegistryRead, WindowsRegistry, device_ids};
use crate::os::{Parts, smbios};

/// Where Windows keeps the version of itself.
const CURRENT_VERSION: &str = r"SOFTWARE\Microsoft\Windows NT\CurrentVersion";
/// Where Windows keeps the secure-boot state.
const SECURE_BOOT: &str = r"SYSTEM\CurrentControlSet\Control\SecureBoot\State";
/// Where Windows keeps the active power scheme and the power-mode overlay.
const POWER_SCHEMES: &str = r"SYSTEM\CurrentControlSet\Control\Power\User\PowerSchemes";
/// Where Windows keeps the current user's subsystem guests, one subkey each.
const LXSS: &str = r"Software\Microsoft\Windows\CurrentVersion\Lxss";
/// Where Windows keeps the description of the first processor, which names an ARM processor.
const PROCESSOR_ZERO: &str = r"HARDWARE\DESCRIPTION\System\CentralProcessor\0";
/// Where Windows keeps one key per installed driver of a class.
const CLASS_KEYS: &str = r"SYSTEM\CurrentControlSet\Control\Class";
/// How long the graphics enumeration and the management library may take before the probe gives
/// up on them. A sleeping device can take seconds to answer.
const DEVICE_BUDGET: std::time::Duration = std::time::Duration::from_millis(2_500);

/// The machine's registry, through the seam its recorded stand-in shares (spec F02, D-F02-78).
#[derive(Debug, Clone, Copy, Default)]
pub struct Registry;

impl WindowsRegistry for Registry {
    fn text(&self, key: &str, name: &str) -> RegistryRead<String> {
        ffi::registry_text(key, name)
    }

    fn texts(&self, key: &str, name: &str) -> RegistryRead<Vec<String>> {
        ffi::registry_texts(key, name)
    }

    fn number(&self, key: &str, name: &str) -> RegistryRead<u64> {
        ffi::registry_number_value(key, name)
    }
}

/// Reads every fact Windows can answer.
#[allow(
    clippy::too_many_lines,
    reason = "the operating-system block is one `put` per field; helpers would scatter it"
)]
pub fn read(collector: &mut Collector, options: &crate::ProbeOptions) -> Parts {
    let firmware = ffi::firmware_table()
        .and_then(|table| smbios::parse_raw(&table))
        .unwrap_or_default();

    let mut parts = Parts {
        os: operating_system(collector, &firmware),
        cpu: processor(collector),
        memory: memory(collector, &firmware),
        power: power(collector, &firmware),
        storage: crate::os::volumes(collector),
        ..Parts::default()
    };
    crate::os::mark_system_volume(&mut parts.storage);
    let _ = options;

    let (mut finished, ignored) = adapters(collector, firmware.maker_word.as_deref());
    // Who uses each adapter, for every vendor, from the system's graphics counters (spec F02,
    // D-F02-60). A counter set that does not answer in time is one that could not be read.
    let counters = crate::collect::with_timeout(DEVICE_BUDGET, ffi::gpu_process_memory)
        .flatten()
        .map(|(dedicated, shared)| gpu::usage::counter_rows(&dedicated, &shared));
    gpu::usage::apply_counters(
        &mut finished.adapters,
        counters.as_deref(),
        crate::os::process_name,
    );
    parts.adapters = finished.adapters;
    parts.ignored_adapters = ignored;
    parts.libraries = finished.libraries;

    // The present compute accelerators, and Intel's NPU through Level Zero where the class does
    // not list it (spec F02, D-F02-41, D-F02-45). An empty class is a fact.
    match accelerators(collector, finished.level_zero.as_ref()) {
        Some(found) => parts.accelerators = found,
        None => collector.unknown("accelerators", UnknownReason::ApiFailed),
    }
    parts
}

#[allow(
    clippy::too_many_lines,
    reason = "one `put` per field of the block; helpers would scatter it"
)]
fn operating_system(collector: &mut Collector, firmware: &smbios::Firmware) -> OsFacts {
    let mut facts = OsFacts {
        family: OsFamily::Windows,
        arch: crate::cpu::arch(),
        ..OsFacts::default()
    };
    let mut log = FactLog::new("os");
    log.got("family", Source::Derived, Confidence::High);
    log.got("arch", Source::Derived, Confidence::High);

    // The product name carries the marketing version; the build number is the authority a
    // knowledge-base rule should prefer, because an upgraded machine can keep the older name.
    let product = ffi::registry_string(CURRENT_VERSION, "ProductName");
    log.put(
        "version",
        &mut facts.version,
        product
            .as_deref()
            .and_then(|name| crate::text::number(name).map(|number| number.to_string())),
        Source::Registry,
        Confidence::Medium,
        UnknownReason::ApiFailed,
    );
    log.put(
        "build",
        &mut facts.build,
        ffi::registry_string(CURRENT_VERSION, "CurrentBuild"),
        Source::Registry,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    log.all_missing(
        &["kernel", "distro", "distro_version"],
        UnknownReason::NotApplicable,
    );
    log.all_missing(&["libc", "libc_version"], UnknownReason::NotApplicable);

    let (present, cpuid_vendor) = crate::cpu::hypervisor();
    log.put(
        "hypervisor_present",
        &mut facts.hypervisor_present,
        present,
        Source::Api,
        Confidence::High,
        UnknownReason::NotImplementedOnPlatform,
    );
    if present == Some(true) {
        log.warn(Warning::new(WarningCode::HypervisorPresent).with_detail(
            "a hypervisor is present; on Windows this is also true of a machine that runs a \
             subsystem guest, a container runtime or virtualisation-based security",
        ));
    }
    // "Is this a virtual machine" is decided by the firmware strings, never by the processor's
    // hypervisor bit (spec F02, D-F02-13).
    log.put(
        "is_vm",
        &mut facts.is_vm,
        firmware.is_vm,
        Source::Firmware,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    log.put(
        "hypervisor_vendor",
        &mut facts.hypervisor_vendor,
        firmware.hypervisor.or(cpuid_vendor),
        Source::Firmware,
        Confidence::Medium,
        UnknownReason::NotApplicable,
    );
    if firmware.is_vm == Some(true) {
        log.warn(Warning::new(WarningCode::InsideVm));
    }
    log.put(
        "is_cloud",
        &mut facts.is_cloud,
        firmware.is_cloud,
        Source::Firmware,
        Confidence::Medium,
        UnknownReason::ApiFailed,
    );
    log.put(
        "cloud_provider",
        &mut facts.cloud_provider,
        firmware.cloud,
        Source::Firmware,
        Confidence::Medium,
        UnknownReason::NotApplicable,
    );
    log.put(
        "secure_boot",
        &mut facts.secure_boot,
        ffi::registry_u32(SECURE_BOOT, "UEFISecureBootEnabled").map(|value| value == 1),
        Source::Registry,
        Confidence::High,
        UnknownReason::PermissionDenied,
    );
    log.put(
        "translated",
        &mut facts.translated,
        ffi::translated(),
        Source::Api,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    if facts.translated == Some(true) {
        log.warn(Warning::new(WarningCode::RunningTranslated));
    }
    log.missing("user_in_render_group", UnknownReason::NotApplicable);
    log.missing("user_in_video_group", UnknownReason::NotApplicable);
    log.missing("compute_device_access", UnknownReason::NotApplicable);
    code_integrity(
        &mut facts,
        &mut log,
        ffi::code_integrity_options(),
        &Registry,
    );

    // Inside a subsystem guest is a Linux question; whether the subsystem is installed is a
    // Windows one, and the guest list needs a tool that parses in M4 (spec F02, §4).
    facts.wsl.inside = false;
    log.got("wsl.inside", Source::Derived, Confidence::High);
    let system_root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
    let wsl = std::path::Path::new(&system_root)
        .join("System32")
        .join("wsl.exe");
    facts.wsl.available = Some(wsl.is_file());
    log.got("wsl.available", Source::Derived, Confidence::Medium);
    // The registered distributions, from the current user's registry and not from the tool,
    // which can start the subsystem's virtual machine (spec F02, D-F02-45). No key is no guest.
    facts.wsl.guests = wsl_guests();
    log.got("wsl.guests", Source::Registry, Confidence::High);
    facts.container.inside = false;
    log.got("container.inside", Source::Derived, Confidence::High);
    log.missing("container.runtime", UnknownReason::NotApplicable);

    facts.sources = collector.absorb(log);
    facts
}

/// Whether Windows will start a program nobody signed (spec F02, D-F02-79): the system's
/// code-integrity options, and the Smart App Control setting where the system has one.
pub fn code_integrity(
    facts: &mut OsFacts,
    log: &mut FactLog,
    options: Option<u32>,
    registry: &impl WindowsRegistry,
) {
    let mut block = fire_types::CodeIntegrity::default();
    match options {
        Some(options) => {
            block.user_mode = Some(windows_facts::user_mode_integrity(options));
            log.got("code_integrity.user_mode", Source::Api, Confidence::High);
        }
        None => log.missing("code_integrity.user_mode", UnknownReason::ApiFailed),
    }
    match windows_facts::smart_app_control(registry.number(
        windows_facts::CODE_INTEGRITY_POLICY,
        "VerifiedAndReputablePolicyState",
    )) {
        Ok(setting) => {
            block.smart_app_control = Some(setting);
            log.got(
                "code_integrity.smart_app_control",
                Source::Registry,
                Confidence::Medium,
            );
        }
        Err(UnknownReason::NotApplicable) => log.missing_detailed(
            "code_integrity.smart_app_control",
            UnknownReason::NotApplicable,
            "this Windows has no Smart App Control",
        ),
        Err(reason) => log.missing("code_integrity.smart_app_control", reason),
    }
    if !block.is_empty() {
        facts.code_integrity = Some(block);
    }
}

fn processor(collector: &mut Collector) -> CpuFacts {
    let mut facts = CpuFacts::default();
    let mut log = FactLog::new("cpu");

    // An ARM processor carries no brand string; Windows names it (spec F02, D-F02-47).
    let model = crate::cpu::brand_string()
        .or_else(|| ffi::registry_string(PROCESSOR_ZERO, "ProcessorNameString"));
    facts.vendor = model
        .as_deref()
        .map_or(fire_types::CpuVendor::Other, crate::cpu::vendor_from_model);
    log.got("vendor", Source::Api, Confidence::High);
    log.put(
        "model",
        &mut facts.model,
        model,
        Source::Api,
        Confidence::High,
        UnknownReason::NotApplicable,
    );

    facts.isa = crate::cpu::isa(&mut log);
    if cfg!(target_arch = "aarch64") {
        // The 8-bit matrix instructions are asked of the system's query by number, because the
        // standard library's detection may predate the number (spec F02, D-F02-47).
        if facts.isa.i8mm != Some(true)
            && ffi::processor_feature(crate::os::windows_facts::ARM_I8MM_FEATURE)
        {
            facts.isa.i8mm = Some(true);
        }
        // Windows' feature query does not cover these, so a "not reported" is not a "no"
        // (spec F02, D-F02-19, D-F02-47).
        for field in crate::os::windows_facts::windows_arm_gaps(&mut facts.isa) {
            log.forget(&format!("isa.{field}"));
            log.missing_detailed(
                &format!("isa.{field}"),
                UnknownReason::ApiAbsent,
                "Windows' processor-feature query does not report this feature",
            );
        }
    }
    facts.cache = crate::cpu::cache();
    let no_cache_leaf = if cfg!(any(target_arch = "x86", target_arch = "x86_64")) {
        UnknownReason::ApiFailed
    } else {
        UnknownReason::ApiAbsent
    };
    for (field, value) in [
        ("cache.l2_bytes", facts.cache.l2_bytes),
        ("cache.l3_bytes", facts.cache.l3_bytes),
    ] {
        if value.is_some() {
            log.got(field, Source::Api, Confidence::High);
        } else {
            log.missing(field, no_cache_leaf);
        }
    }

    facts.cores = cores(&mut log);
    log.put_api("sockets", &mut facts.sockets, ffi::processor_packages());
    log.put_api("numa_nodes", &mut facts.numa_nodes, ffi::numa_nodes());
    log.put(
        "emulated",
        &mut facts.emulated,
        ffi::translated(),
        Source::Api,
        Confidence::High,
        UnknownReason::ApiFailed,
    );

    facts.sources = collector.absorb(log);
    facts
}

/// The core counts, from the operating system's own description of each core.
fn cores(log: &mut FactLog) -> CpuCores {
    let logical_fallback = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let Some(cores) = ffi::processor_cores() else {
        log.all_missing(
            &[
                "cores.performance",
                "cores.efficiency",
                "cores.physical",
                "cores.smt",
            ],
            UnknownReason::ApiFailed,
        );
        log.got("cores.logical", Source::Derived, Confidence::Medium);
        return CpuCores {
            logical: u32::try_from(logical_fallback).unwrap_or(1),
            ..CpuCores::default()
        };
    };

    let highest = cores
        .iter()
        .map(|core| core.efficiency_class)
        .max()
        .unwrap_or(0);
    let performance = cores
        .iter()
        .filter(|core| core.efficiency_class == highest)
        .count();
    let logical: u32 = cores.iter().map(|core| core.logical).sum();
    let counts = CpuCores {
        performance: Some(u32::try_from(performance).unwrap_or(0)),
        efficiency: Some(u32::try_from(cores.len() - performance).unwrap_or(0)),
        physical: Some(u32::try_from(cores.len()).unwrap_or(0)),
        logical: if logical > 0 {
            logical
        } else {
            u32::try_from(logical_fallback).unwrap_or(1)
        },
        smt: Some(cores.iter().any(|core| core.smt)),
    };
    for field in [
        "cores.performance",
        "cores.efficiency",
        "cores.physical",
        "cores.logical",
        "cores.smt",
    ] {
        log.got(field, Source::Api, Confidence::High);
    }
    counts
}

fn memory(collector: &mut Collector, firmware: &smbios::Firmware) -> MemoryFacts {
    let system = sysinfo::System::new().map(|mut system| {
        system.refresh_memory();
        system
    });
    // Installed and available memory come from the one reading every start is checked
    // against (spec F10, AR-F02-1).
    let now = crate::memory_now::system_memory();
    let mut facts = MemoryFacts {
        total_bytes: now.total_bytes.unwrap_or(0),
        ..MemoryFacts::default()
    };
    let mut log = FactLog::new("memory");
    if facts.total_bytes > 0 {
        log.got("total_bytes", Source::Api, Confidence::High);
    } else {
        log.missing("total_bytes", UnknownReason::ApiFailed);
    }
    log.put_api(
        "available_bytes",
        &mut facts.available_bytes,
        now.available_bytes,
    );
    log.put_api(
        "swap_total_bytes",
        &mut facts.swap_total_bytes,
        system.as_ref().ok().map(sysinfo::System::total_swap),
    );

    log.put(
        "kind",
        &mut facts.kind,
        firmware.memory_kind,
        Source::Firmware,
        Confidence::High,
        UnknownReason::ParseFailed,
    );
    log.put(
        "configured_mts",
        &mut facts.configured_mts,
        firmware.configured_mts,
        Source::Firmware,
        Confidence::High,
        UnknownReason::ParseFailed,
    );
    log.put(
        "rated_mts",
        &mut facts.rated_mts,
        firmware.rated_mts,
        Source::Firmware,
        Confidence::High,
        UnknownReason::ParseFailed,
    );
    log.put(
        "bus_width_bits",
        &mut facts.bus_width_bits,
        firmware.bus_width_bits,
        Source::Firmware,
        Confidence::High,
        UnknownReason::ParseFailed,
    );
    log.put(
        "modules",
        &mut facts.modules,
        firmware.modules,
        Source::Firmware,
        Confidence::High,
        UnknownReason::ParseFailed,
    );
    crate::os::installed_memory(
        &mut facts,
        &mut log,
        firmware.installed_bytes.ok_or(UnknownReason::ParseFailed),
    );
    match (firmware.bus_width_bits, firmware.configured_mts) {
        (Some(width), Some(rate)) => {
            facts.theoretical_bandwidth_gbps =
                Some(smbios::theoretical_bandwidth_gbps(width, rate));
            if firmware.bus_width_is_certain() {
                log.derived("theoretical_bandwidth_gbps");
            } else {
                // Several modules in sockets: the firmware cannot say how many share a channel,
                // so this is the most the bus could carry, not what it does. Low confidence is how
                // a reader is told, and it is what keeps the comparison with a measurement from
                // accusing a healthy machine (spec F02, D-F02-17).
                log.got(
                    "theoretical_bandwidth_gbps",
                    Source::Derived,
                    Confidence::Low,
                );
            }
        }
        _ => log.missing("theoretical_bandwidth_gbps", UnknownReason::ParseFailed),
    }

    // Whether the graphics processor shares main memory is answered from the adapter list; on
    // Windows a shared-memory adapter reports the memory it may address, which the graphics
    // reader puts in `gpus[].shared_memory_bytes`.
    log.missing("unified", UnknownReason::NotImplementedOnPlatform);
    log.missing("gpu_wired_limit_bytes", UnknownReason::NotApplicable);
    log.missing("measured_bandwidth_gbps", UnknownReason::NotMeasured);
    log.missing("cgroup_limit_bytes", UnknownReason::NotApplicable);
    commit_and_pressure(&mut log, &mut facts);

    facts.sources = collector.absorb(log);
    facts
}

/// How far committed memory may grow, main memory and the page file together (spec F02,
/// D-F02-52), and how pressed the system says it is, from its two memory notifications
/// (D-F02-61).
fn commit_and_pressure(log: &mut FactLog, facts: &mut MemoryFacts) {
    let commit = ffi::memory_commit();
    log.put_api(
        "commit_limit_bytes",
        &mut facts.commit_limit_bytes,
        commit.map(|(limit, _)| limit),
    );
    log.put_api(
        "commit_used_bytes",
        &mut facts.commit_used_bytes,
        commit.map(|(_, used)| used),
    );
    log.put_api(
        "pressure",
        &mut facts.pressure,
        ffi::memory_notifications()
            .map(|(low, high)| crate::os::windows_facts::memory_pressure(low, high)),
    );
    log.missing("stall", UnknownReason::NotApplicable);
}

fn power(collector: &mut Collector, firmware: &smbios::Firmware) -> PowerFacts {
    let mut facts = PowerFacts::default();
    let mut log = FactLog::new("power");

    facts.form_factor = firmware
        .form_factor
        .unwrap_or(fire_types::FormFactor::Unknown);
    if firmware.form_factor.is_some() {
        log.got("form_factor", Source::Firmware, Confidence::High);
    } else {
        log.missing("form_factor", UnknownReason::ParseFailed);
    }

    match ffi::power_status() {
        Some(status) => {
            log.put(
                "ac_online",
                &mut facts.ac_online,
                status.ac_online,
                Source::Api,
                Confidence::High,
                UnknownReason::ApiFailed,
            );
            facts.battery_present = Some(status.battery_present);
            log.got("battery_present", Source::Api, Confidence::High);
            log.put(
                "battery_percent",
                &mut facts.battery_percent,
                status.battery_percent.filter(|_| status.battery_present),
                Source::Api,
                Confidence::High,
                UnknownReason::NotApplicable,
            );
            facts.battery_saver = Some(status.battery_saver);
            log.got("battery_saver", Source::Api, Confidence::High);
            if status.ac_online == Some(false) {
                log.warn(Warning::new(WarningCode::OnBattery));
            }
            if status.battery_saver {
                log.warn(Warning::new(WarningCode::BatterySaverOn));
            }
        }
        None => log.all_missing(
            &[
                "ac_online",
                "battery_present",
                "battery_percent",
                "battery_saver",
            ],
            UnknownReason::ApiFailed,
        ),
    }
    // The overlay of the current power source is what the user's slider moves; the scheme is
    // what applies without one (spec F02, D-F02-45).
    let overlay = if facts.ac_online == Some(false) {
        "ActiveOverlayDcPowerScheme"
    } else {
        "ActiveOverlayAcPowerScheme"
    };
    log.put(
        "plan",
        &mut facts.plan,
        crate::os::windows_facts::power_plan(
            ffi::registry_string(POWER_SCHEMES, "ActivePowerScheme").as_deref(),
            ffi::registry_string(POWER_SCHEMES, overlay).as_deref(),
        ),
        Source::Registry,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    log.missing("thermal_state", UnknownReason::NotImplementedOnPlatform);

    facts.sources = collector.absorb(log);
    facts
}

/// The adapters a start reads (spec F02, D-F02-70, D-F02-71): the graphics interface's list
/// with NVIDIA's management library over it and, when `processes` is asked, who uses each
/// from the graphics counters — no other reader, each under the probe's deadline.
pub fn quick_adapters(processes: bool) -> Vec<Adapter> {
    let mut collector = Collector::new();
    let deadline = std::time::Instant::now() + DEVICE_BUDGET;
    let nvml = crate::collect::start(gpu::nvml::read);
    let platform = with_timeout(DEVICE_BUDGET, ffi::dxgi_adapters)
        .flatten()
        .map(|listed| {
            listed_adapters(
                listed,
                &windows_facts::display_drivers(&Registry),
                None,
                &mut Vec::new(),
            )
        })
        .unwrap_or_default();
    let mut adapters = match nvml.and_then(|pending| pending.by(deadline)) {
        Some(reading) => gpu::nvml::merge(&mut collector, platform, reading),
        None => platform,
    };
    if processes {
        let counters = with_timeout(DEVICE_BUDGET, ffi::gpu_process_memory)
            .flatten()
            .map(|(dedicated, shared)| gpu::usage::counter_rows(&dedicated, &shared));
        gpu::usage::apply_counters(&mut adapters, counters.as_deref(), crate::os::process_name);
    }
    adapters
}

/// The adapters the graphics interface enumerates, filtered, with the registry's driver facts and
/// the vendor readers layered over them (spec F02, D-F02-38).
fn adapters(
    collector: &mut Collector,
    maker_word: Option<&str>,
) -> (gpu::Finished, Vec<IgnoredAdapter>) {
    // The vendor readers start first, so they run while the graphics interface enumerates.
    let vendors = gpu::start_vendor_readers(DEVICE_BUDGET);
    let mut ignored = Vec::new();
    let platform = match with_timeout(DEVICE_BUDGET, ffi::dxgi_adapters) {
        None => {
            collector.unknown("gpus", UnknownReason::TimedOut);
            collector.warn(
                Warning::new(WarningCode::ProbeReaderTimedOut)
                    .with_detail("the graphics interface did not enumerate its adapters in time"),
            );
            Vec::new()
        }
        Some(None) => {
            collector.unknown("gpus", UnknownReason::ApiFailed);
            Vec::new()
        }
        Some(Some(listed)) => listed_adapters(
            listed,
            &windows_facts::display_drivers(&Registry),
            maker_word,
            &mut ignored,
        ),
    };
    let finished = vendors.finish(collector, platform, &mut ignored, false);
    (finished, ignored)
}

/// The graphics interface's adapters, with the registry's driver facts, and the ones that are
/// not graphics processors set aside.
fn listed_adapters(
    listed: Vec<ffi::DxgiAdapter>,
    drivers: &BTreeMap<(u16, u16), DisplayDriver>,
    maker_word: Option<&str>,
    ignored: &mut Vec<IgnoredAdapter>,
) -> Vec<Adapter> {
    let addresses = display_addresses(&listed);
    let mut adapters = Vec::new();
    for adapter in listed {
        let vendor = gpu::vendor_from_pci(adapter.vendor_id);
        if adapter.software {
            ignored.push(IgnoredAdapter {
                name: adapter.description.clone(),
                reason: IgnoredReason::SoftwareRenderer,
            });
            continue;
        }
        if !gpu::is_compute_vendor(vendor) {
            ignored.push(IgnoredAdapter {
                name: adapter.description.clone(),
                reason: IgnoredReason::UnknownVendor,
            });
            continue;
        }
        let driver = drivers.get(&(adapter.vendor_id, adapter.device_id));
        let mut entry = Adapter {
            vendor,
            name: crate::text::non_empty(&adapter.description),
            // Whether an adapter with memory of its own is discrete cannot be told from this
            // interface; the vendor's library or the cross-vendor loader answers it (spec F02,
            // D-F02-39).
            kind: if adapter.dedicated_video_bytes == 0 {
                GpuKind::Integrated
            } else {
                GpuKind::Unknown
            },
            pci_vendor_id: Some(adapter.vendor_id),
            pci_device_id: Some(adapter.device_id),
            pci_address: addresses
                .get(&(adapter.vendor_id, adapter.device_id))
                .cloned(),
            luid: Some(adapter.luid),
            drives_display: Some(adapter.has_output),
            vram_total_bytes: driver
                .and_then(|driver| driver.memory_bytes)
                .or((adapter.dedicated_video_bytes > 0).then_some(adapter.dedicated_video_bytes)),
            vram_free_bytes: match (adapter.budget_bytes, adapter.usage_bytes) {
                (Some(budget), Some(usage)) => Some(budget.saturating_sub(usage)),
                _ => None,
            },
            shared_memory_bytes: (adapter.shared_system_bytes > 0)
                .then_some(adapter.shared_system_bytes),
            driver_version: driver.and_then(|driver| marketing_version(vendor, driver)),
            driver_raw_version: driver.and_then(|driver| driver.version.clone()),
            driver_date: driver.and_then(|driver| driver.date.clone()),
            source: Source::Api,
            ..Adapter::default()
        };
        driver_package(&mut entry, driver, maker_word);
        if vendor == GpuVendor::Amd {
            // The target is the knowledge base's to map from the PCI id on Windows (spec F02,
            // D-F02-40).
            entry.miss(
                "compute.amd_gfx",
                UnknownReason::NotImplementedOnPlatform,
                "on Windows the knowledge base maps the target from the PCI identifier",
            );
        }
        adapters.push(entry);
    }
    adapters
}

/// A driver package's packaging and provider (spec F02, D-F02-78), or why each is missing.
pub fn driver_package(
    entry: &mut Adapter,
    driver: Option<&DisplayDriver>,
    maker_word: Option<&str>,
) {
    let Some(driver) = driver else {
        entry.miss(
            "driver.packaging",
            UnknownReason::ApiFailed,
            "no display driver key matches this adapter",
        );
        entry.miss(
            "driver.provider",
            UnknownReason::ApiFailed,
            "no display driver key matches this adapter",
        );
        return;
    };
    match driver.packaging {
        Some(Ok(packaging)) => {
            entry.packaging = Some(packaging);
            entry.vouch("driver.packaging", Source::Registry, Confidence::Medium);
        }
        Some(Err(UnknownReason::ParseFailed)) => entry.miss(
            "driver.packaging",
            UnknownReason::ParseFailed,
            "the user-mode drivers are neither all in the driver store nor all named alone",
        ),
        Some(Err(reason)) => entry.miss("driver.packaging", reason, ""),
        None => {}
    }
    match driver.provider_name.as_deref() {
        Some(name) => {
            let provider = windows_facts::provider(name, entry.vendor, maker_word);
            entry.provider = Some(provider);
            let confidence = if provider == fire_types::DriverProvider::ComputerMaker {
                Confidence::Medium
            } else {
                Confidence::High
            };
            entry.vouch("driver.provider", Source::Registry, confidence);
        }
        None => entry.miss(
            "driver.provider",
            UnknownReason::ApiFailed,
            "the driver key names no provider",
        ),
    }
}

/// The bus address of each listed adapter whose vendor and device identifier exactly one present
/// display device and exactly one listed adapter carry — two identical cards keep no address
/// rather than risk swapping them (spec F02, D-F02-44).
fn display_addresses(listed: &[ffi::DxgiAdapter]) -> BTreeMap<(u16, u16), String> {
    let Some(present) = ffi::present_devices(&GUID_DEVCLASS_DISPLAY) else {
        return BTreeMap::new();
    };
    let mut found: BTreeMap<(u16, u16), Vec<String>> = BTreeMap::new();
    for device in present {
        let (Some(ids), Some(bus), Some(address)) = (
            device.hardware_id.as_deref().and_then(device_ids),
            device.bus,
            device.address,
        ) else {
            continue;
        };
        if let Some(address) = crate::os::windows_facts::pci_address(bus, address) {
            found.entry(ids).or_default().push(address);
        }
    }
    found
        .into_iter()
        .filter(|(ids, addresses)| {
            addresses.len() == 1
                && listed
                    .iter()
                    .filter(|adapter| (adapter.vendor_id, adapter.device_id) == *ids)
                    .count()
                    == 1
        })
        .filter_map(|(ids, mut addresses)| addresses.pop().map(|address| (ids, address)))
        .collect()
}

/// The current user's registered subsystem guests, by the names they were registered under.
fn wsl_guests() -> Vec<String> {
    let mut guests: Vec<String> = ffi::user_subkeys(LXSS)
        .unwrap_or_default()
        .into_iter()
        .filter(|key| key.starts_with('{'))
        .filter_map(|key| ffi::user_string(&format!("{LXSS}\\{key}"), "DistributionName"))
        .collect();
    guests.sort();
    guests
}

/// The present devices of the compute-accelerator class (spec F02, D-F02-45), with their driver
/// version from the class key; Intel's NPU is also named by Level Zero, and the two are one entry.
/// `None` when the class could not be listed.
pub fn accelerators(
    collector: &mut Collector,
    level_zero: Option<&gpu::level_zero::Reading>,
) -> Option<Vec<fire_types::Accelerator>> {
    use fire_types::{AcceleratorKind, DeviceId};
    let present = ffi::present_devices(&GUID_DEVCLASS_COMPUTEACCELERATOR)?;
    let mut counts: BTreeMap<&'static str, u32> = BTreeMap::new();
    let mut found = Vec::new();
    for device in present {
        let index = found.len();
        let id = device
            .hardware_id
            .as_deref()
            .unwrap_or_default()
            .to_ascii_uppercase();
        let (vendor, slug) = crate::os::windows_facts::accelerator_vendor(&id);
        let number = counts.entry(slug).or_insert(0);
        let mut log = FactLog::new(format!("accelerators[{index}]"));
        let mut accelerator = fire_types::Accelerator {
            id: DeviceId::npu(slug, *number),
            kind: AcceleratorKind::Npu,
            vendor,
            name: None,
            driver_version: None,
            runtimes_detected: Vec::new(),
            sources: BTreeMap::default(),
        };
        *number += 1;
        log.got("id", Source::Derived, Confidence::High);
        log.got("kind", Source::Api, Confidence::Medium);
        log.got("vendor", Source::Api, Confidence::Medium);
        log.put(
            "name",
            &mut accelerator.name,
            device.description,
            Source::Api,
            Confidence::High,
            UnknownReason::ApiFailed,
        );
        log.put(
            "driver_version",
            &mut accelerator.driver_version,
            device.driver_key.and_then(|key| {
                ffi::registry_string(&format!("{CLASS_KEYS}\\{key}"), "DriverVersion")
            }),
            Source::Registry,
            Confidence::High,
            UnknownReason::ApiFailed,
        );
        accelerator.sources = collector.absorb(log);
        found.push(accelerator);
    }
    // Level Zero's NPUs are the same devices as the class lists for Intel; they are added only
    // when the class lists no Intel accelerator.
    if !found
        .iter()
        .any(|accelerator| accelerator.vendor == fire_types::CpuVendor::Intel)
        && let Some(reading) = level_zero
    {
        let first = found.len();
        found.extend(gpu::level_zero::accelerators(collector, reading, first));
    }
    Some(found)
}

/// The version the vendor writes on its own releases.
///
/// NVIDIA's driver version is the last five digits of the version the operating system stores:
/// `31.0.15.3713` is driver `537.13`.
fn marketing_version(vendor: GpuVendor, driver: &DisplayDriver) -> Option<String> {
    let raw = driver.version.as_deref()?;
    if vendor != GpuVendor::Nvidia {
        return Some(raw.to_owned());
    }
    let digits: String = raw.chars().filter(char::is_ascii_digit).collect();
    if digits.len() < 5 {
        return Some(raw.to_owned());
    }
    let last = &digits[digits.len() - 5..];
    Some(format!("{}.{}", &last[..3], &last[3..]))
}

/// The volume roles this platform marks without being told: the one the operating system is on.
#[allow(dead_code)]
const SYSTEM_ROLE: StorageRole = StorageRole::System;
#[allow(dead_code)]
const ARCH_IS_SET: Arch = Arch::X86_64;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_nvidia_marketing_version_is_the_last_five_digits() {
        let driver = |version: &str| DisplayDriver {
            version: Some(version.to_owned()),
            ..DisplayDriver::default()
        };
        assert_eq!(
            marketing_version(GpuVendor::Nvidia, &driver("31.0.15.3713")).as_deref(),
            Some("537.13")
        );
        assert_eq!(
            marketing_version(GpuVendor::Nvidia, &driver("32.0.15.8070")).as_deref(),
            Some("580.70")
        );
        // Another vendor's version is its own.
        assert_eq!(
            marketing_version(GpuVendor::Intel, &driver("31.0.101.4032")).as_deref(),
            Some("31.0.101.4032")
        );
        assert_eq!(
            marketing_version(GpuVendor::Nvidia, &DisplayDriver::default()),
            None
        );
    }

    #[test]
    fn a_recorded_policy_and_registry_give_the_code_integrity_block() {
        use crate::os::windows_facts::{RecordedRegistry, RecordedValue};
        // spec F02, A-F02-68, through the seam.
        let registry = RecordedRegistry::default().with(
            windows_facts::CODE_INTEGRITY_POLICY,
            "VerifiedAndReputablePolicyState",
            RecordedValue::Number(1),
        );
        let mut facts = OsFacts::default();
        let mut log = FactLog::new("os");
        code_integrity(&mut facts, &mut log, Some(0x01 | 0x04), &registry);
        assert_eq!(
            facts.code_integrity,
            Some(fire_types::CodeIntegrity {
                user_mode: Some(fire_types::UserModeIntegrity::Enforced),
                smart_app_control: Some(fire_types::SmartAppControl::On),
            })
        );

        // A Windows without the setting, whose options could not be read: no block at all.
        let mut facts = OsFacts::default();
        let mut collector = Collector::new();
        let mut log = FactLog::new("os");
        code_integrity(&mut facts, &mut log, None, &RecordedRegistry::default());
        let _ = collector.absorb(log);
        assert_eq!(facts.code_integrity, None);
        let unknown = collector.finish().0;
        assert!(
            unknown
                .iter()
                .any(|fact| fact.fact == "os.code_integrity.user_mode"
                    && fact.reason == UnknownReason::ApiFailed)
        );
        assert!(
            unknown
                .iter()
                .any(|fact| fact.fact == "os.code_integrity.smart_app_control"
                    && fact.reason == UnknownReason::NotApplicable)
        );
    }

    #[test]
    fn a_driver_key_gives_the_adapter_its_packaging_and_provider() {
        let driver = DisplayDriver {
            packaging: Some(Ok(fire_types::DriverPackaging::Dch)),
            provider_name: Some("Dell".to_owned()),
            ..DisplayDriver::default()
        };
        let mut entry = Adapter {
            vendor: GpuVendor::Intel,
            ..Adapter::default()
        };
        driver_package(&mut entry, Some(&driver), Some("dell"));
        assert_eq!(entry.packaging, Some(fire_types::DriverPackaging::Dch));
        assert_eq!(
            entry.provider,
            Some(fire_types::DriverProvider::ComputerMaker)
        );
        assert_eq!(
            entry.vouched.get("driver.provider"),
            Some(&(Source::Registry, Confidence::Medium))
        );

        let mut entry = Adapter::default();
        driver_package(&mut entry, None, None);
        assert_eq!(entry.packaging, None);
        assert!(entry.missing.contains_key("driver.packaging"));
        assert!(entry.missing.contains_key("driver.provider"));
    }

    #[test]
    fn this_machine_reports_its_code_integrity_and_its_drivers_package() {
        // One real read (spec F02, A-F02-66, A-F02-68): the development machine runs Windows 10
        // with no application-control policy, and an Intel adapter with a Standard package
        // carrying Intel's name. Another machine may differ; the assertions say what must hold
        // anywhere, then what this one is.
        let mut facts = OsFacts::default();
        let mut log = FactLog::new("os");
        code_integrity(
            &mut facts,
            &mut log,
            ffi::code_integrity_options(),
            &Registry,
        );
        let block = facts
            .code_integrity
            .expect("the options are readable without elevation");
        assert!(block.user_mode.is_some());
        let drivers = windows_facts::display_drivers(&Registry);
        if let Some(intel) = drivers.get(&(0x8086, 0x0152)) {
            assert_eq!(
                intel.packaging,
                Some(Ok(fire_types::DriverPackaging::Standard))
            );
            assert_eq!(
                windows_facts::provider(
                    intel.provider_name.as_deref().unwrap_or_default(),
                    GpuVendor::Intel,
                    None
                ),
                fire_types::DriverProvider::CardMaker
            );
            assert_eq!(block.user_mode, Some(fire_types::UserModeIntegrity::Off));
            assert_eq!(block.smart_app_control, None);
        }
    }

    #[test]
    fn this_machine_reports_its_processor_memory_and_adapters() {
        let mut collector = Collector::new();
        let options = crate::ProbeOptions::new("0.0.0-test");
        let parts = read(&mut collector, &options);
        assert_eq!(parts.os.family, OsFamily::Windows);
        assert!(parts.os.build.is_some());
        assert!(parts.cpu.cores.logical >= 1);
        assert!(parts.memory.total_bytes > 0);
        // Installed memory is the firmware's, a whole number of mebibytes and at least what the
        // system reports (spec F02, A-F02-63).
        let installed = parts
            .memory
            .installed_bytes
            .expect("the firmware's table is readable");
        assert!(installed >= parts.memory.total_bytes);
        assert_eq!(installed % (1024 * 1024), 0);
        assert_eq!(
            parts.memory.firmware_reserved_bytes,
            Some(installed - parts.memory.total_bytes)
        );
        assert_ne!(parts.storage.len(), 0);
        assert!(
            parts
                .storage
                .iter()
                .any(|volume| volume.holds.contains(&StorageRole::System))
        );
    }
}
