// SPDX-License-Identifier: Apache-2.0
//! The Linux fact readers (spec F02, §4).
//!
//! Everything here is a file: `/proc` and `/sys` answer the processor, the memory, the graphics
//! devices, the power state, the virtualisation and the container. That is why this module is
//! short and its parsers, which carry the logic, live in [`crate::os::linux_facts`] and are
//! tested on every platform.
//!
//! The firmware's memory table is root-only on most Linux systems, so the memory kind, the
//! transfer rate, the bus width and the installed memory are `needs_admin` there: the probe does
//! not ask for a password to read a memory type (spec F02, Q-F02-11). Where the table is readable
//! — Fire run by the administrator, or a container that maps it — they are read from it
//! (D-F02-77).

use std::path::Path;

use fire_types::facts::{Confidence, Source, UnknownReason, Warning, WarningCode};
use fire_types::{
    Accelerator, AcceleratorKind, CpuCores, CpuFacts, CpuVendor, DeviceId, GpuKind, GpuVendor,
    MemoryFacts, OsFacts, OsFamily, PowerFacts, StorageMedia,
};

use crate::collect::{Collector, FactLog};
use crate::gpu::{self, Adapter};
use crate::os::{Parts, linux_facts, smbios};

/// Reads every fact Linux can answer.
pub fn read(collector: &mut Collector, options: &crate::ProbeOptions) -> Parts {
    let _ = options;
    let mut parts = Parts {
        os: operating_system(collector),
        cpu: processor(collector),
        memory: memory(collector),
        power: power(collector),
        storage: crate::os::volumes(collector),
        ..Parts::default()
    };
    crate::os::mark_system_volume(&mut parts.storage);
    media_from_sysfs(&mut parts.storage);

    // The vendor readers start first, so they run while `sysfs` is read (spec F02, D-F02-38).
    let vendors = gpu::start_vendor_readers(std::time::Duration::from_millis(2_500));
    let mut platform = adapters(collector);
    amd_topology(&mut platform);
    let mut finished = vendors.finish(collector, platform, &mut parts.ignored_adapters, true);
    // Inside a subsystem guest the graphics device is the host's, reached through the paravirtual
    // device (spec F02, D-F02-45).
    let guest = Path::new("/dev/dxg").exists();
    if guest {
        for adapter in &mut finished.adapters {
            adapter.kind = GpuKind::Virtual;
            adapter.vouch("kind", Source::Derived, Confidence::Medium);
        }
    }
    // A device that uses the system's memory and has none of its own (spec F02, D-F02-85).
    let total_bytes = Some(parts.memory.total_bytes);
    if gpu::one_pool::apply(&mut finished.adapters, total_bytes) {
        crate::os::memory_is_unified(collector, &mut parts.memory);
    }
    // Who uses a card no vendor library listed: the kernel's per-client statistics and the
    // compute driver's list (spec F02, D-F02-60).
    gpu::usage::apply_linux(
        &mut finished.adapters,
        &drm_usage(),
        crate::os::process_name,
    );
    // A subsystem guest and a container see the driver's process lists empty whatever runs, so
    // an empty list there is "could not see", never "none" (spec F02, D-F02-50).
    if guest || parts.os.container.inside {
        for adapter in &mut finished.adapters {
            if adapter.processes.as_ref().is_some_and(Vec::is_empty) {
                adapter.processes = None;
                adapter.miss(
                    "processes",
                    UnknownReason::ApiAbsent,
                    "inside a guest or a container the driver lists no process of the host",
                );
            }
        }
    }
    parts.adapters = finished.adapters;
    parts.libraries = finished.libraries;
    parts.accelerators = accelerators(collector);
    // The kernel's accelerator class already lists an Intel NPU on Linux; Level Zero's reading of
    // it is used only where that class lists nothing (spec F02, D-F02-41).
    if parts.accelerators.is_empty()
        && let Some(reading) = &finished.level_zero
    {
        let npus = gpu::level_zero::accelerators(collector, reading, 0);
        if !npus.is_empty() {
            collector.answered("accelerators");
            parts.accelerators = npus;
        }
    }
    parts
}

/// The adapters a start reads (spec F02, D-F02-70, D-F02-71): the kernel's list of cards, with
/// NVIDIA's management library over it and, when `processes` is asked, who uses each from the
/// kernel's per-client statistics — no other reader, each under the probe's deadline.
pub fn quick_adapters(processes: bool) -> Vec<Adapter> {
    const BUDGET: std::time::Duration = std::time::Duration::from_millis(2_500);
    let mut collector = Collector::new();
    let deadline = std::time::Instant::now() + BUDGET;
    let nvml = crate::collect::start(gpu::nvml::read);
    let platform = adapters(&mut collector);
    let mut adapters = match nvml.and_then(|pending| pending.by(deadline)) {
        Some(reading) => gpu::nvml::merge(&mut collector, platform, reading),
        None => platform,
    };
    // Its memory is the system's, which a start checks as main memory (spec F02, D-F02-85).
    gpu::one_pool::apply(
        &mut adapters,
        crate::memory_now::system_memory().total_bytes,
    );
    if processes {
        gpu::usage::apply_linux(&mut adapters, &drm_usage(), crate::os::process_name);
    }
    adapters
}

/// Who uses the cards (spec F02, D-F02-60): each process's descriptors that name a graphics
/// device file (`/dev/dri/…`), read through the kernel's per-client statistics; the compute
/// driver's per-process memory; and the bus address of each of its cards.
fn drm_usage() -> gpu::usage::LinuxUsage {
    let mut usage = gpu::usage::LinuxUsage::default();
    let Ok(processes) = std::fs::read_dir("/proc") else {
        usage.unreadable = true;
        return usage;
    };
    for process in processes.flatten() {
        let Ok(pid) = process.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        let Ok(descriptors) = std::fs::read_dir(process.path().join("fd")) else {
            // Another account's, unless it ended since the listing.
            if process.path().exists() {
                usage.unreadable = true;
            }
            continue;
        };
        for descriptor in descriptors.flatten() {
            let graphics = std::fs::read_link(descriptor.path())
                .is_ok_and(|target| target.starts_with("/dev/dri/"));
            if !graphics {
                continue;
            }
            let info = process.path().join("fdinfo").join(descriptor.file_name());
            if let Some(client) = std::fs::read_to_string(info)
                .ok()
                .and_then(|text| gpu::usage::fdinfo(&text))
            {
                usage.clients.push((pid, client));
            }
        }
    }
    if let Ok(nodes) = std::fs::read_dir(gpu::amd::TOPOLOGY) {
        for node in nodes.flatten() {
            let Ok(index) = node.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            let gpu_id = std::fs::read_to_string(node.path().join("gpu_id"))
                .ok()
                .and_then(|text| text.trim().parse::<u32>().ok())
                .filter(|id| *id != 0);
            let address = std::fs::read_to_string(node.path().join("properties"))
                .ok()
                .and_then(|text| gpu::amd::node(index, &text).address());
            if let (Some(gpu_id), Some(address)) = (gpu_id, address) {
                usage.gpu_ids.insert(gpu_id, address);
            }
        }
    }
    if let Ok(processes) = std::fs::read_dir("/sys/class/kfd/kfd/proc") {
        for process in processes.flatten() {
            let Ok(pid) = process.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            let Ok(files) = std::fs::read_dir(process.path()) else {
                continue;
            };
            for file in files.flatten() {
                let name = file.file_name().to_string_lossy().into_owned();
                if let Some((gpu_id, bytes)) = std::fs::read_to_string(file.path())
                    .ok()
                    .and_then(|text| gpu::usage::kfd_vram(&name, &text))
                {
                    usage.compute.push((pid, gpu_id, bytes));
                }
            }
        }
    }
    usage
}

/// The `gfx` target, the compute units and the direct links of each AMD card, from the compute
/// driver's topology files; `rocminfo` only when those cannot be read (spec F02, D-F02-40,
/// D-F02-46).
fn amd_topology(adapters: &mut [Adapter]) {
    if !adapters
        .iter()
        .any(|adapter| adapter.vendor == GpuVendor::Amd)
    {
        return;
    }
    let topology = std::fs::read_dir(gpu::amd::TOPOLOGY).ok().map(|entries| {
        let mut nodes = Vec::new();
        let mut links = Vec::new();
        for entry in entries.flatten() {
            let Ok(index) = entry.file_name().to_string_lossy().parse::<u32>() else {
                continue;
            };
            if let Ok(text) = std::fs::read_to_string(entry.path().join("properties")) {
                nodes.push(gpu::amd::node(index, &text));
            }
            if let Ok(found) = std::fs::read_dir(entry.path().join("io_links")) {
                for link in found.flatten() {
                    if let Some(link) = std::fs::read_to_string(link.path().join("properties"))
                        .ok()
                        .and_then(|text| gpu::amd::link(&text))
                    {
                        links.push(link);
                    }
                }
            }
        }
        (nodes, links)
    });
    let readable = topology
        .as_ref()
        .is_some_and(|(nodes, _)| !nodes.is_empty());
    gpu::amd::apply_topology(
        adapters,
        topology
            .as_ref()
            .filter(|_| readable)
            .map(|(nodes, links)| (nodes.as_slice(), links.as_slice())),
    );
    if !readable
        && let crate::tool::Ran::Output(text) = crate::tool::run(
            std::path::Path::new("/opt/rocm/bin/rocminfo"),
            &[],
            std::time::Duration::from_millis(2_000),
        )
    {
        gpu::amd::apply_rocminfo(adapters, &gpu::amd::rocminfo(&text));
    }
}

fn text(path: &str) -> Option<String> {
    std::fs::read_to_string(path)
        .ok()
        .and_then(|text| crate::text::non_empty(&text))
}

#[allow(
    clippy::too_many_lines,
    reason = "the operating-system block is one `put` per field; helpers would scatter it"
)]
fn operating_system(collector: &mut Collector) -> OsFacts {
    let mut facts = OsFacts {
        family: OsFamily::Linux,
        arch: crate::cpu::arch(),
        ..OsFacts::default()
    };
    let mut log = FactLog::new("os");
    log.got("family", Source::Derived, Confidence::High);
    log.got("arch", Source::Derived, Confidence::High);

    let distro = text("/etc/os-release")
        .map(|text| linux_facts::os_release(&text))
        .unwrap_or_default();
    log.put(
        "distro",
        &mut facts.distro,
        distro.id.clone(),
        Source::Sysfs,
        Confidence::High,
        UnknownReason::FileAbsent,
    );
    log.put(
        "distro_version",
        &mut facts.distro_version,
        distro.version.clone(),
        Source::Sysfs,
        Confidence::High,
        UnknownReason::FileAbsent,
    );
    log.put(
        "version",
        &mut facts.version,
        distro.version,
        Source::Sysfs,
        Confidence::High,
        UnknownReason::FileAbsent,
    );
    log.put(
        "kernel",
        &mut facts.kernel,
        text("/proc/sys/kernel/osrelease"),
        Source::Procfs,
        Confidence::High,
        UnknownReason::FileAbsent,
    );
    log.missing("build", UnknownReason::NotApplicable);
    c_library(&mut facts, &mut log);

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
        log.warn(Warning::new(WarningCode::HypervisorPresent));
    }

    // The firmware's system strings decide "virtual machine", never the processor's bit.
    let vendor = text("/sys/class/dmi/id/sys_vendor").unwrap_or_default();
    let product = text("/sys/class/dmi/id/product_name").unwrap_or_default();
    let identity = smbios::identify_system(&vendor, &product);
    log.put(
        "is_vm",
        &mut facts.is_vm,
        identity.is_vm,
        Source::Sysfs,
        Confidence::High,
        UnknownReason::FileAbsent,
    );
    log.put(
        "hypervisor_vendor",
        &mut facts.hypervisor_vendor,
        identity.hypervisor.or(cpuid_vendor),
        Source::Sysfs,
        Confidence::Medium,
        UnknownReason::NotApplicable,
    );
    if identity.is_vm == Some(true) {
        log.warn(Warning::new(WarningCode::InsideVm));
    }
    log.put(
        "is_cloud",
        &mut facts.is_cloud,
        identity.is_cloud,
        Source::Sysfs,
        Confidence::Medium,
        UnknownReason::FileAbsent,
    );
    log.put(
        "cloud_provider",
        &mut facts.cloud_provider,
        identity.cloud,
        Source::Sysfs,
        Confidence::Medium,
        UnknownReason::NotApplicable,
    );

    log.put(
        "secure_boot",
        &mut facts.secure_boot,
        secure_boot(),
        Source::Sysfs,
        Confidence::High,
        UnknownReason::FileAbsent,
    );
    facts.translated = Some(false);
    log.got("translated", Source::Derived, Confidence::High);

    facts.wsl.inside =
        text("/proc/version").is_some_and(|version| linux_facts::inside_wsl(&version));
    log.got("wsl.inside", Source::Procfs, Confidence::High);
    if facts.wsl.inside {
        log.warn(Warning::new(WarningCode::InsideWsl));
    }
    log.missing("wsl.available", UnknownReason::NotApplicable);
    log.missing("wsl.guests", UnknownReason::NotApplicable);

    let runtime = linux_facts::container_runtime(
        Path::new("/.dockerenv").exists(),
        Path::new("/run/.containerenv").exists(),
        std::env::var_os("KUBERNETES_SERVICE_HOST").is_some(),
        &std::fs::read_to_string("/proc/self/cgroup").unwrap_or_default(),
    );
    facts.container.inside = runtime.is_some();
    facts.container.runtime = runtime;
    log.got("container.inside", Source::Procfs, Confidence::Medium);
    if runtime.is_some() {
        log.got("container.runtime", Source::Procfs, Confidence::Medium);
        log.warn(Warning::new(WarningCode::InsideContainer));
    } else {
        log.missing("container.runtime", UnknownReason::NotApplicable);
    }

    // The groups the AMD and Intel compute runtimes and the kernel's graphics devices need
    // (spec F02, D-F02-78): `true`, `false`, or why neither can be said.
    let status = std::fs::read_to_string("/proc/self/status");
    let group_file = std::fs::read_to_string("/etc/group");
    for (field, name) in [
        ("user_in_render_group", "render"),
        ("user_in_video_group", "video"),
    ] {
        let answer = match (&status, &group_file) {
            (Ok(status), Ok(groups)) => linux_facts::in_group(status, groups, name),
            _ => Err(UnknownReason::FileAbsent),
        };
        let slot = if name == "render" {
            &mut facts.user_in_render_group
        } else {
            &mut facts.user_in_video_group
        };
        match answer {
            Ok(member) => {
                *slot = Some(member);
                log.got(field, Source::Procfs, Confidence::Medium);
            }
            Err(UnknownReason::NotApplicable) => log.missing_detailed(
                field,
                UnknownReason::NotApplicable,
                "the system's group file defines no such group",
            ),
            Err(reason) => log.missing(field, reason),
        }
    }
    // Whether this account may open AMD's compute device node, asked without opening it
    // (spec F02, D-F02-76).
    match linux_facts::compute_device_access(
        crate::os::unix::may_read_and_write(Path::new("/dev/kfd")),
        has_amd_card(),
    ) {
        Ok(allowed) => {
            facts.compute_device_access = Some(allowed);
            log.got("compute_device_access", Source::Api, Confidence::High);
        }
        Err(reason) => log.missing("compute_device_access", reason),
    }
    log.missing_detailed(
        "code_integrity",
        UnknownReason::NotApplicable,
        "a Windows policy",
    );

    facts.sources = collector.absorb(log);
    facts
}

/// The C library and its version (spec F02, D-F02-43): asked of the library itself on a glibc
/// build, and recognised by its loader's file on a musl system.
fn c_library(facts: &mut OsFacts, log: &mut FactLog) {
    #[cfg(target_env = "gnu")]
    let glibc = crate::os::unix::glibc_version().and_then(|text| linux_facts::libc_version(&text));
    #[cfg(not(target_env = "gnu"))]
    let glibc: Option<String> = None;
    if let Some(version) = glibc {
        facts.libc = Some(fire_types::LibcFamily::Glibc);
        facts.libc_version = Some(version);
        log.got("libc", Source::Api, Confidence::High);
        log.got("libc_version", Source::Api, Confidence::High);
        return;
    }
    let musl = std::fs::read_dir("/lib").is_ok_and(|entries| {
        entries
            .flatten()
            .any(|entry| linux_facts::is_musl_loader(&entry.file_name().to_string_lossy()))
    });
    if musl {
        facts.libc = Some(fire_types::LibcFamily::Musl);
        log.got("libc", Source::Sysfs, Confidence::Medium);
        log.missing_detailed(
            "libc_version",
            UnknownReason::NotImplementedOnPlatform,
            "a glibc build of Fire reads the version of glibc only",
        );
    } else {
        log.all_missing(&["libc", "libc_version"], UnknownReason::ApiFailed);
    }
}

/// Whether secure boot is on, from the firmware variable that records it.
fn secure_boot() -> Option<bool> {
    let folder = std::fs::read_dir("/sys/firmware/efi/efivars").ok()?;
    for entry in folder.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with("SecureBoot-") {
            let bytes = std::fs::read(entry.path()).ok()?;
            // Four bytes of attributes, then the value.
            return bytes.get(4).map(|value| *value == 1);
        }
    }
    None
}

/// Whether the kernel lists an AMD graphics device, by the vendor identifier of each card.
fn has_amd_card() -> bool {
    std::fs::read_dir("/sys/class/drm").is_ok_and(|entries| {
        entries.flatten().any(|entry| {
            let name = entry.file_name().to_string_lossy().into_owned();
            name.starts_with("card")
                && !name.contains('-')
                && text(&format!("/sys/class/drm/{name}/device/vendor"))
                    .and_then(|value| crate::text::hex(&value))
                    == Some(0x1002)
        })
    })
}

/// AMD's HIP runtime, where `ROCm` installs it or the system's library folders hold it, with the
/// install's own version where it writes one (spec F02, D-F02-76); `permission_denied` when a
/// folder could not be listed and nothing was found.
pub fn rocm_runtime() -> Result<fire_types::SharedRuntime, UnknownReason> {
    let mut installs: Vec<std::path::PathBuf> = vec!["/opt/rocm".into()];
    if let Some(root) = std::env::var_os("ROCM_PATH").map(std::path::PathBuf::from)
        && root.is_absolute()
    {
        installs.insert(0, root);
    }
    let mut unreadable = false;
    for install in &installs {
        match std::fs::read_dir(install.join("lib")) {
            Ok(entries) => {
                if entries
                    .flatten()
                    .any(|entry| linux_facts::is_hip_runtime(&entry.file_name().to_string_lossy()))
                {
                    let version = std::fs::read_to_string(install.join(".info/version"))
                        .ok()
                        .and_then(|text| linux_facts::rocm_version(&text));
                    return Ok(fire_types::SharedRuntime {
                        status: fire_types::RuntimeStatus::Present,
                        version,
                    });
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => unreadable = true,
        }
    }
    let mut system = vec![
        std::path::PathBuf::from("/usr/lib64"),
        std::path::PathBuf::from("/usr/lib"),
    ];
    let triple = format!("/usr/lib/{}-linux-gnu", std::env::consts::ARCH);
    system.push(triple.into());
    for folder in system {
        match std::fs::read_dir(&folder) {
            Ok(entries) => {
                if entries
                    .flatten()
                    .any(|entry| linux_facts::is_hip_runtime(&entry.file_name().to_string_lossy()))
                {
                    // A distribution's package writes no version file.
                    return Ok(fire_types::SharedRuntime {
                        status: fire_types::RuntimeStatus::Present,
                        version: None,
                    });
                }
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => unreadable = true,
        }
    }
    if unreadable {
        Err(UnknownReason::PermissionDenied)
    } else {
        Ok(fire_types::SharedRuntime {
            status: fire_types::RuntimeStatus::Missing,
            version: None,
        })
    }
}

fn processor(collector: &mut Collector) -> CpuFacts {
    let mut facts = CpuFacts::default();
    let mut log = FactLog::new("cpu");

    let cpuinfo = std::fs::read_to_string("/proc/cpuinfo").unwrap_or_default();
    let (model, vendor) = linux_facts::cpuinfo(&cpuinfo);
    facts.vendor = if vendor == CpuVendor::Other {
        crate::cpu::brand_string()
            .as_deref()
            .map_or(CpuVendor::Other, crate::cpu::vendor_from_model)
    } else {
        vendor
    };
    log.got("vendor", Source::Procfs, Confidence::High);
    log.put(
        "model",
        &mut facts.model,
        model.or_else(crate::cpu::brand_string),
        Source::Procfs,
        Confidence::High,
        UnknownReason::FileAbsent,
    );

    facts.isa = crate::cpu::isa(&mut log);
    facts.cache = crate::cpu::cache();
    for (field, value) in [
        ("cache.l2_bytes", facts.cache.l2_bytes),
        ("cache.l3_bytes", facts.cache.l3_bytes),
    ] {
        if value.is_some() {
            log.got(field, Source::Api, Confidence::High);
        } else {
            log.missing(field, UnknownReason::NotImplementedOnPlatform);
        }
    }

    facts.cores = cores(&mut log);
    log.put(
        "sockets",
        &mut facts.sockets,
        sockets(&cpuinfo),
        Source::Procfs,
        Confidence::Medium,
        UnknownReason::FileAbsent,
    );
    log.put(
        "numa_nodes",
        &mut facts.numa_nodes,
        numa_nodes(),
        Source::Sysfs,
        Confidence::High,
        UnknownReason::FileAbsent,
    );
    facts.emulated = Some(false);
    log.got("emulated", Source::Derived, Confidence::High);

    facts.sources = collector.absorb(log);
    facts
}

/// The core counts this process can use (spec F02, D-F02-18, D-F02-84): every processor the
/// kernel's topology lists — not a number guessed from the logical count — narrowed to this
/// process's affinity, split by the kernel's own word for the kinds where it gives one, and capped
/// by the control group's quota.
fn cores(log: &mut FactLog) -> CpuCores {
    let logical = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
    let mut cpus = Vec::new();
    let listed = std::fs::read_dir("/sys/devices/system/cpu");
    let listed_ok = listed.is_ok();
    if let Ok(entries) = listed {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let Some(cpu) = name.strip_prefix("cpu").and_then(|n| n.parse::<u32>().ok()) else {
                continue;
            };
            let base = format!("/sys/devices/system/cpu/{name}");
            cpus.push(linux_facts::CpuTopology {
                cpu,
                package: text(&format!("{base}/topology/physical_package_id")),
                core: text(&format!("{base}/topology/core_id")),
                capacity: text(&format!("{base}/cpu_capacity"))
                    .and_then(|t| crate::text::number(&t)),
            });
        }
    }
    let allowed = std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|status| linux_facts::allowed_cpus(&status));
    // A hybrid Intel processor's two kinds, as its two processor-event devices list them.
    let hybrid = match (
        text("/sys/devices/cpu_core/cpus").and_then(|t| linux_facts::cpu_list(&t)),
        text("/sys/devices/cpu_atom/cpus").and_then(|t| linux_facts::cpu_list(&t)),
    ) {
        (Some(fast), Some(slow)) => Some((fast, slow)),
        _ => None,
    };
    let quota = linux_facts::cpu_quota(
        text("/sys/fs/cgroup/cpu.max").as_deref(),
        text("/sys/fs/cgroup/cpu/cpu.cfs_quota_us")
            .or_else(|| text("/sys/fs/cgroup/cpu,cpuacct/cpu.cfs_quota_us"))
            .as_deref(),
        text("/sys/fs/cgroup/cpu/cpu.cfs_period_us")
            .or_else(|| text("/sys/fs/cgroup/cpu,cpuacct/cpu.cfs_period_us"))
            .as_deref(),
    );
    let counts = linux_facts::core_counts(
        &cpus,
        allowed.as_deref(),
        hybrid
            .as_ref()
            .map(|(fast, slow)| (fast.as_slice(), slow.as_slice())),
        quota,
        u32::try_from(logical).unwrap_or(u32::MAX),
    );
    let (performance, efficiency) = (counts.performance, counts.efficiency);
    let physical_count = counts.physical;

    let unread = if listed_ok {
        UnknownReason::FileAbsent
    } else {
        UnknownReason::PermissionDenied
    };
    // The kernel's own split is read; "one kind" is derived from its absence (D-F02-18).
    let (source, confidence) = if counts.split_by_kernel {
        (Source::Sysfs, Confidence::High)
    } else {
        (Source::Derived, Confidence::Medium)
    };
    for (field, value) in [
        ("cores.performance", performance.is_some()),
        ("cores.efficiency", efficiency.is_some()),
    ] {
        if value {
            log.got(field, source, confidence);
        } else {
            log.missing(field, unread);
        }
    }
    if physical_count.is_some() {
        log.got("cores.physical", Source::Sysfs, Confidence::High);
    } else {
        log.missing("cores.physical", unread);
    }
    log.got("cores.logical", Source::Api, Confidence::High);

    let smt = text("/sys/devices/system/cpu/smt/active").map(|value| value.trim() == "1");
    let mut counts = CpuCores {
        performance,
        efficiency,
        physical: physical_count,
        logical: u32::try_from(logical).unwrap_or(1),
        smt: None,
    };
    log.put(
        "cores.smt",
        &mut counts.smt,
        smt,
        Source::Sysfs,
        Confidence::High,
        UnknownReason::FileAbsent,
    );
    counts
}

fn sockets(cpuinfo: &str) -> Option<u32> {
    let packages: std::collections::BTreeSet<&str> = cpuinfo
        .lines()
        .filter(|line| line.starts_with("physical id"))
        .filter_map(|line| line.split(':').nth(1))
        .map(str::trim)
        .collect();
    (!packages.is_empty()).then(|| u32::try_from(packages.len()).unwrap_or(1))
}

fn numa_nodes() -> Option<u32> {
    let entries = std::fs::read_dir("/sys/devices/system/node").ok()?;
    let count = entries
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("node"))
        .count();
    (count > 0).then(|| u32::try_from(count).unwrap_or(1))
}

fn memory(collector: &mut Collector) -> MemoryFacts {
    let info = linux_facts::meminfo(&std::fs::read_to_string("/proc/meminfo").unwrap_or_default());
    // Installed and available memory come from the one reading every start is checked
    // against (spec F10, AR-F02-1).
    let now = crate::memory_now::system_memory();
    let mut facts = MemoryFacts {
        total_bytes: now.total_bytes.unwrap_or(0),
        ..MemoryFacts::default()
    };
    let mut log = FactLog::new("memory");
    if now.total_bytes.is_some() {
        log.got("total_bytes", Source::Procfs, Confidence::High);
    } else {
        log.missing("total_bytes", UnknownReason::FileAbsent);
    }
    log.put(
        "available_bytes",
        &mut facts.available_bytes,
        now.available_bytes,
        Source::Procfs,
        Confidence::High,
        UnknownReason::FileAbsent,
    );
    log.put(
        "swap_total_bytes",
        &mut facts.swap_total_bytes,
        info.swap_total_bytes,
        Source::Procfs,
        Confidence::High,
        UnknownReason::FileAbsent,
    );

    // The firmware's memory table, which most systems let only the administrator read
    // (spec F02, Q-F02-11, D-F02-77).
    firmware_memory(&mut facts, &mut log);
    log.missing("unified", UnknownReason::NotImplementedOnPlatform);
    log.missing("gpu_wired_limit_bytes", UnknownReason::NotApplicable);
    log.missing("measured_bandwidth_gbps", UnknownReason::NotMeasured);
    // The kernel's commit limit and what is committed (spec F02, D-F02-52). The limit is
    // enforced only under strict accounting; it is reported as the kernel states it either way.
    log.put(
        "commit_limit_bytes",
        &mut facts.commit_limit_bytes,
        info.commit_limit_bytes,
        Source::Procfs,
        Confidence::Medium,
        UnknownReason::FileAbsent,
    );
    log.put(
        "commit_used_bytes",
        &mut facts.commit_used_bytes,
        info.committed_bytes,
        Source::Procfs,
        Confidence::High,
        UnknownReason::FileAbsent,
    );
    // Linux's pressure-stall figures are a share of time, not the enumeration's levels, so
    // they are a field of their own (spec F02, D-F02-61).
    log.missing("pressure", UnknownReason::NotApplicable);
    match std::fs::read_to_string("/proc/pressure/memory") {
        Ok(text) => match linux_facts::pressure_stall(&text) {
            Some(stall) => {
                facts.stall = Some(stall);
                log.got("stall", Source::Procfs, Confidence::High);
            }
            None => log.missing("stall", UnknownReason::ParseFailed),
        },
        // Older than 4.20, or built without it.
        Err(_) => log.missing("stall", UnknownReason::ApiAbsent),
    }

    // Inside a container the control group, not the machine, is the real bound.
    let limit = cgroup_limit(facts.total_bytes);
    log.put(
        "cgroup_limit_bytes",
        &mut facts.cgroup_limit_bytes,
        limit,
        Source::Sysfs,
        Confidence::High,
        UnknownReason::NotApplicable,
    );
    if limit.is_some() {
        log.warn(Warning::new(WarningCode::MemoryLimitedByCgroup));
    }

    facts.sources = collector.absorb(log);
    facts
}

/// The memory facts of the firmware's table where it is readable, and why not where it is not
/// (spec F02, D-F02-77): the same structures Windows hands over, without Windows' header.
fn firmware_memory(facts: &mut MemoryFacts, log: &mut FactLog) {
    let table = match std::fs::read("/sys/firmware/dmi/tables/DMI") {
        Ok(table) => table,
        Err(error) => {
            let reason = linux_facts::firmware_table_unread(error.kind());
            log.all_missing(
                &[
                    "kind",
                    "configured_mts",
                    "rated_mts",
                    "bus_width_bits",
                    "modules",
                    "theoretical_bandwidth_gbps",
                ],
                reason,
            );
            crate::os::installed_memory(facts, log, Err(reason));
            return;
        }
    };
    let firmware = smbios::parse_table(&table);
    for (field, slot, value) in [
        (
            "configured_mts",
            &mut facts.configured_mts,
            firmware.configured_mts,
        ),
        ("rated_mts", &mut facts.rated_mts, firmware.rated_mts),
        (
            "bus_width_bits",
            &mut facts.bus_width_bits,
            firmware.bus_width_bits,
        ),
        ("modules", &mut facts.modules, firmware.modules),
    ] {
        log.put(
            field,
            slot,
            value,
            Source::Firmware,
            Confidence::High,
            UnknownReason::ParseFailed,
        );
    }
    log.put(
        "kind",
        &mut facts.kind,
        firmware.memory_kind,
        Source::Firmware,
        Confidence::High,
        UnknownReason::ParseFailed,
    );
    match (firmware.bus_width_bits, firmware.configured_mts) {
        (Some(width), Some(rate)) => {
            facts.theoretical_bandwidth_gbps =
                Some(smbios::theoretical_bandwidth_gbps(width, rate));
            let confidence = if firmware.bus_width_is_certain() {
                Confidence::High
            } else {
                Confidence::Low
            };
            log.got("theoretical_bandwidth_gbps", Source::Derived, confidence);
        }
        _ => log.missing("theoretical_bandwidth_gbps", UnknownReason::ParseFailed),
    }
    crate::os::installed_memory(
        facts,
        log,
        firmware.installed_bytes.ok_or(UnknownReason::ParseFailed),
    );
}

/// The memory limit the control group imposes, from either of the two layouts the kernel has.
fn cgroup_limit(total_bytes: u64) -> Option<u64> {
    for path in [
        "/sys/fs/cgroup/memory.max",
        "/sys/fs/cgroup/memory/memory.limit_in_bytes",
    ] {
        if let Some(text) = text(path)
            && let Some(limit) = linux_facts::cgroup_limit(&text, total_bytes)
        {
            return Some(limit);
        }
    }
    None
}

fn power(collector: &mut Collector) -> PowerFacts {
    let mut facts = PowerFacts::default();
    let mut log = FactLog::new("power");

    let chassis = text("/sys/class/dmi/id/chassis_type")
        .and_then(|value| crate::text::number(&value))
        .and_then(|value| u8::try_from(value).ok());
    facts.form_factor = chassis.map_or(fire_types::FormFactor::Unknown, |chassis| {
        // The same numbering as the firmware table uses.
        smbios::parse_table(&[3, 10, 0, 0, 0, chassis, 0, 0, 0, 0, 0, 0])
            .form_factor
            .unwrap_or(fire_types::FormFactor::Unknown)
    });
    if chassis.is_some() {
        log.got("form_factor", Source::Sysfs, Confidence::High);
    } else {
        log.missing("form_factor", UnknownReason::FileAbsent);
    }

    let mut supply = linux_facts::PowerSupply::default();
    let mut found = false;
    if let Ok(entries) = std::fs::read_dir("/sys/class/power_supply") {
        for entry in entries.flatten() {
            found = true;
            let base = entry.path();
            let read = |name: &str| std::fs::read_to_string(base.join(name)).unwrap_or_default();
            linux_facts::power_supply(
                &mut supply,
                &read("type"),
                &read("online"),
                &read("capacity"),
            );
        }
    }
    if found {
        log.put(
            "ac_online",
            &mut facts.ac_online,
            supply.ac_online,
            Source::Sysfs,
            Confidence::High,
            UnknownReason::FileAbsent,
        );
        facts.battery_present = Some(supply.battery_present);
        log.got("battery_present", Source::Sysfs, Confidence::High);
        log.put(
            "battery_percent",
            &mut facts.battery_percent,
            supply.battery_percent,
            Source::Sysfs,
            Confidence::High,
            UnknownReason::NotApplicable,
        );
        if supply.ac_online == Some(false) {
            log.warn(Warning::new(WarningCode::OnBattery));
        }
    } else {
        log.all_missing(
            &["ac_online", "battery_present", "battery_percent"],
            UnknownReason::FileAbsent,
        );
    }
    log.put(
        "plan",
        &mut facts.plan,
        governor(),
        Source::Sysfs,
        Confidence::Medium,
        UnknownReason::FileAbsent,
    );
    log.missing("battery_saver", UnknownReason::NotImplementedOnPlatform);

    let throttles = text("/sys/devices/system/cpu/cpu0/thermal_throttle/core_throttle_count")
        .and_then(|value| crate::text::number(&value));
    log.put(
        "thermal_state",
        &mut facts.thermal_state,
        linux_facts::thermal_state(throttles),
        Source::Sysfs,
        Confidence::Low,
        UnknownReason::FileAbsent,
    );
    if facts.thermal_state == Some(fire_types::ThermalState::Serious) {
        log.warn(Warning::new(WarningCode::ThermalThrottling));
    }

    facts.sources = collector.absorb(log);
    facts
}

/// The power mode, from the scheduler's own name for it.
fn governor() -> Option<fire_types::PowerPlan> {
    let value = text("/sys/devices/system/cpu/cpu0/cpufreq/scaling_governor")?;
    Some(match value.trim() {
        "powersave" => fire_types::PowerPlan::PowerSaver,
        "performance" => fire_types::PowerPlan::Performance,
        "schedutil" | "ondemand" | "conservative" => fire_types::PowerPlan::Balanced,
        _ => fire_types::PowerPlan::Other,
    })
}

/// The graphics devices, from the kernel's own list of them.
fn adapters(collector: &mut Collector) -> Vec<Adapter> {
    let Ok(entries) = std::fs::read_dir("/sys/class/drm") else {
        collector.unknown("gpus", UnknownReason::FileAbsent);
        return Vec::new();
    };
    let mut adapters = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        // `card0`, but not `card0-DP-1`, which is a connector and not a device.
        if !name.starts_with("card") || name.contains('-') {
            continue;
        }
        let device = entry.path().join("device");
        let read = |file: &str| {
            std::fs::read_to_string(device.join(file))
                .ok()
                .and_then(|text| crate::text::non_empty(&text))
        };
        let vendor_id = read("vendor")
            .and_then(|value| crate::text::hex(&value))
            .and_then(|value| u16::try_from(value).ok());
        let device_id = read("device")
            .and_then(|value| crate::text::hex(&value))
            .and_then(|value| u16::try_from(value).ok());
        let Some(vendor_id) = vendor_id else {
            continue;
        };
        let vendor = gpu::vendor_from_pci(vendor_id);
        if !gpu::is_compute_vendor(vendor) {
            continue;
        }
        // The address is the name of the folder the device link points at.
        let address = std::fs::read_link(&device)
            .ok()
            .and_then(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            })
            .filter(|name| name.contains(':'));

        // The module the device's `driver` link points at, and whether the bus says it can be
        // unplugged (spec F02, D-F02-39).
        let kernel_module = std::fs::read_link(device.join("driver"))
            .ok()
            .and_then(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
            });
        let removable = read("removable").and_then(|text| linux_facts::pci_removable(&text));
        let total = read("mem_info_vram_total").and_then(|t| linux_facts::mem_info(&t));
        let used = read("mem_info_vram_used").and_then(|t| linux_facts::mem_info(&t));
        let gtt = read("mem_info_gtt_total").and_then(|t| linux_facts::mem_info(&t));
        let boot_vga = read("boot_vga").map(|value| value.trim() == "1");
        // An AMD card's kind is in its metrics header, read only while the card is awake:
        // reading it would wake a sleeping one (spec F02, D-F02-80, Q-F02-8).
        let suspended =
            read("power/runtime_status").is_some_and(|value| value.trim() == "suspended");
        let metrics = (vendor == GpuVendor::Amd && !suspended)
            .then(|| std::fs::read(device.join("gpu_metrics")).ok())
            .flatten();
        let kind = linux_facts::sysfs_kind(vendor, boot_vga, suspended, metrics.as_deref());
        // Whether any of the card's connectors has a display on it (spec F02, D-F02-44).
        let drives_display = std::fs::read_dir("/sys/class/drm").ok().map(|connectors| {
            connectors.flatten().any(|connector| {
                connector
                    .file_name()
                    .to_string_lossy()
                    .starts_with(&format!("{name}-"))
                    && std::fs::read_to_string(connector.path().join("status"))
                        .is_ok_and(|status| status.trim() == "connected")
            })
        });

        adapters.push(Adapter {
            vendor,
            name: None,
            kind,
            pci_vendor_id: Some(vendor_id),
            pci_device_id: device_id,
            pci_address: address,
            vram_total_bytes: total,
            vram_free_bytes: match (total, used) {
                (Some(total), Some(used)) => Some(total.saturating_sub(used)),
                _ => None,
            },
            shared_memory_bytes: gtt,
            kernel_module,
            removable,
            drives_display,
            source: Source::Sysfs,
            ..Adapter::default()
        });
    }
    adapters
}

/// Accelerators, from the kernel's own class for them.
fn accelerators(collector: &mut Collector) -> Vec<Accelerator> {
    let Ok(entries) = std::fs::read_dir("/sys/class/accel") else {
        collector.unknown("accelerators", UnknownReason::FileAbsent);
        return Vec::new();
    };
    let mut accelerators = Vec::new();
    for (index, entry) in entries.flatten().enumerate() {
        let device = entry.path().join("device");
        let vendor_id = std::fs::read_to_string(device.join("vendor"))
            .ok()
            .and_then(|value| crate::text::hex(&value));
        let vendor = match vendor_id {
            Some(0x8086) => CpuVendor::Intel,
            Some(0x1022) => CpuVendor::Amd,
            Some(0x17cb) => CpuVendor::Qualcomm,
            _ => CpuVendor::Other,
        };
        let mut log = FactLog::new(format!("accelerators[{index}]"));
        let mut accelerator = Accelerator {
            id: DeviceId::npu(
                match vendor {
                    CpuVendor::Intel => "intel",
                    CpuVendor::Amd => "amd",
                    CpuVendor::Qualcomm => "qualcomm",
                    _ => "other",
                },
                u32::try_from(index).unwrap_or(0),
            ),
            kind: AcceleratorKind::Npu,
            vendor,
            name: None,
            driver_version: None,
            runtimes_detected: Vec::new(),
            sources: std::collections::BTreeMap::default(),
        };
        log.got("id", Source::Derived, Confidence::High);
        log.got("kind", Source::Sysfs, Confidence::High);
        log.got("vendor", Source::Sysfs, Confidence::Medium);
        log.put(
            "name",
            &mut accelerator.name,
            std::fs::read_to_string(entry.path().join("device/modalias"))
                .ok()
                .and_then(|value| crate::text::non_empty(&value)),
            Source::Sysfs,
            Confidence::Low,
            UnknownReason::FileAbsent,
        );
        log.missing("driver_version", UnknownReason::NotImplementedOnPlatform);
        accelerator.sources = collector.absorb(log);
        accelerators.push(accelerator);
    }
    accelerators
}

/// What each volume is made of, from the block device behind it.
fn media_from_sysfs(volumes: &mut [fire_types::StorageVolume]) {
    for volume in volumes {
        if volume.media != StorageMedia::Unknown {
            continue;
        }
        // The portable reader already knows the mount point; the device behind it is whatever
        // `/sys/block` says is not rotational.
        let Ok(entries) = std::fs::read_dir("/sys/block") else {
            return;
        };
        for entry in entries.flatten() {
            let rotational =
                std::fs::read_to_string(entry.path().join("queue/rotational")).unwrap_or_default();
            if linux_facts::media_from_rotational(&rotational) == StorageMedia::Ssd {
                volume.media = StorageMedia::Ssd;
                break;
            }
        }
    }
}

/// Whether there is a route out, without making a request.
pub fn online() -> Option<bool> {
    let table = std::fs::read_to_string("/proc/net/route").ok()?;
    Some(linux_facts::default_route(&table))
}
