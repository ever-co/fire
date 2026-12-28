// SPDX-License-Identifier: Apache-2.0
//! Every platform Fire does not support (spec F02, §4).
//!
//! The probe still runs and still produces a valid document: every fact is `null` with
//! `not_implemented_on_platform`, which is a stated decision and not a crash. A platform that
//! reaches this module is one Fire will not install on — and the profile says exactly that, in
//! the same shape every other machine's does.

use fire_types::facts::{Confidence, Source, UnknownReason};
use fire_types::{CpuCores, CpuFacts, MemoryFacts, OsFacts, OsFamily, PowerFacts};

use crate::collect::{Collector, FactLog};
use crate::os::Parts;

/// Reads the two facts that need no platform at all, and declares the rest missing.
pub fn read(collector: &mut Collector, options: &crate::ProbeOptions) -> Parts {
    let _ = options;
    let mut os = OsFacts {
        family: OsFamily::Other,
        arch: crate::cpu::arch(),
        ..OsFacts::default()
    };
    let mut log = FactLog::new("os");
    log.got("family", Source::Derived, Confidence::High);
    log.got("arch", Source::Derived, Confidence::High);
    log.got("wsl.inside", Source::Derived, Confidence::High);
    log.got("container.inside", Source::Derived, Confidence::High);
    log.all_missing(
        &[
            "version",
            "build",
            "kernel",
            "distro",
            "distro_version",
            "libc",
            "libc_version",
            "is_vm",
            "hypervisor_present",
            "hypervisor_vendor",
            "is_cloud",
            "cloud_provider",
            "secure_boot",
            "translated",
            "user_in_render_group",
            "user_in_video_group",
            "compute_device_access",
            "code_integrity",
            "wsl.available",
            "wsl.guests",
            "container.runtime",
        ],
        UnknownReason::NotImplementedOnPlatform,
    );
    os.sources = collector.absorb(log);

    let mut cpu = CpuFacts::default();
    let mut log = FactLog::new("cpu");
    cpu.isa = crate::cpu::isa(&mut log);
    cpu.cores = CpuCores {
        logical: u32::try_from(
            std::thread::available_parallelism()
                .map(std::num::NonZero::get)
                .unwrap_or(1),
        )
        .unwrap_or(1),
        ..CpuCores::default()
    };
    log.got("vendor", Source::Derived, Confidence::Low);
    log.got("cores.logical", Source::Api, Confidence::Medium);
    log.all_missing(
        &[
            "model",
            "sockets",
            "numa_nodes",
            "emulated",
            "cache.l2_bytes",
            "cache.l3_bytes",
            "cores.performance",
            "cores.efficiency",
            "cores.physical",
            "cores.smt",
        ],
        UnknownReason::NotImplementedOnPlatform,
    );
    cpu.sources = collector.absorb(log);

    let mut memory = MemoryFacts::default();
    let mut log = FactLog::new("memory");
    log.got("total_bytes", Source::Derived, Confidence::Low);
    log.all_missing(
        &[
            "available_bytes",
            "kind",
            "configured_mts",
            "rated_mts",
            "bus_width_bits",
            "modules",
            "swap_total_bytes",
            "cgroup_limit_bytes",
            "unified",
            "gpu_wired_limit_bytes",
            "theoretical_bandwidth_gbps",
            "measured_bandwidth_gbps",
            "pressure",
            "commit_limit_bytes",
            "commit_used_bytes",
            "stall",
        ],
        UnknownReason::NotImplementedOnPlatform,
    );
    memory.sources = collector.absorb(log);

    let mut power = PowerFacts::default();
    let mut log = FactLog::new("power");
    log.got("form_factor", Source::Derived, Confidence::Low);
    log.all_missing(
        &[
            "ac_online",
            "battery_present",
            "battery_percent",
            "battery_saver",
            "plan",
            "thermal_state",
        ],
        UnknownReason::NotImplementedOnPlatform,
    );
    power.sources = collector.absorb(log);

    for fact in ["gpus", "accelerators", "storage"] {
        collector.unknown(fact, UnknownReason::NotImplementedOnPlatform);
    }

    Parts {
        os,
        cpu,
        memory,
        power,
        ..Parts::default()
    }
}
