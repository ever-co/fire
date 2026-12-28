// SPDX-License-Identifier: Apache-2.0
//! Processor facts that are the same on every operating system (spec F02, D-F02-19).
//!
//! The instruction sets come from the processor itself and from the standard library's feature
//! detection, which also checks that the operating system saved the register state — a processor
//! that has a vector set the operating system will not preserve cannot use it.
//!
//! Every field is three-state. Where a platform's query is known to under-report, the answer is
//! `None`, never `false`: a false "no" would make the knowledge base install a slower engine
//! build for ever.

use fire_types::facts::{Confidence, Source, UnknownReason};
use fire_types::{Arch, CpuCache, CpuIsa, CpuVendor, HypervisorVendor};

use crate::collect::FactLog;

/// The architecture this build was compiled for.
pub fn arch() -> Arch {
    match std::env::consts::ARCH {
        "x86_64" => Arch::X86_64,
        "x86" => Arch::X86,
        "aarch64" => Arch::Aarch64,
        "arm" => Arch::Arm,
        _ => Arch::Other,
    }
}

/// Who made the processor, from the name it gives for itself.
pub fn vendor_from_model(model: &str) -> CpuVendor {
    let model = model.to_ascii_lowercase();
    if model.contains("intel") {
        CpuVendor::Intel
    } else if model.contains("amd") || model.contains("ryzen") || model.contains("epyc") {
        CpuVendor::Amd
    } else if model.contains("apple") {
        CpuVendor::Apple
    } else if model.contains("snapdragon") || model.contains("qualcomm") {
        CpuVendor::Qualcomm
    } else if model.contains("ampere") {
        CpuVendor::Ampere
    } else if model.contains("neoverse") || model.contains("cortex") || model.trim() == "arm" {
        CpuVendor::Arm
    } else {
        CpuVendor::Other
    }
}

/// A hypervisor the processor itself reports, with its name where it gives one.
///
/// **Not** the same question as "is this a virtual machine": an ordinary Windows machine running
/// a subsystem guest, a container runtime or virtualisation-based security sets this bit
/// (spec F02, D-F02-13).
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub fn hypervisor() -> (Option<bool>, Option<HypervisorVendor>) {
    let cpuid = raw_cpuid::CpuId::new();
    let present = cpuid
        .get_feature_info()
        .is_some_and(|info| info.has_hypervisor());
    if !present {
        return (Some(false), None);
    }
    let vendor = cpuid
        .get_hypervisor_info()
        .map(|info| match info.identify() {
            raw_cpuid::Hypervisor::Xen => HypervisorVendor::Xen,
            raw_cpuid::Hypervisor::VMware => HypervisorVendor::Vmware,
            raw_cpuid::Hypervisor::HyperV => HypervisorVendor::Microsoft,
            raw_cpuid::Hypervisor::KVM => HypervisorVendor::Kvm,
            raw_cpuid::Hypervisor::QEMU => HypervisorVendor::Qemu,
            _ => HypervisorVendor::Other,
        });
    (Some(true), vendor)
}

/// The processor reports no hypervisor leaf on this architecture.
#[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
pub fn hypervisor() -> (Option<bool>, Option<HypervisorVendor>) {
    (None, None)
}

/// The processor's own name for itself, where the processor carries one.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub fn brand_string() -> Option<String> {
    raw_cpuid::CpuId::new()
        .get_processor_brand_string()
        .map(|brand| brand.as_str().trim().to_owned())
        .filter(|brand| !brand.is_empty())
}

/// ARM processors carry no brand string; the operating system has the name.
#[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
pub fn brand_string() -> Option<String> {
    None
}

/// Cache sizes from the processor's own cache description.
#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
pub fn cache() -> CpuCache {
    let mut cache = CpuCache::default();
    let cpuid = raw_cpuid::CpuId::new();
    let Some(parameters) = cpuid.get_cache_parameters() else {
        return cache;
    };
    for parameter in parameters {
        let size = (parameter.associativity() as u64)
            * (parameter.physical_line_partitions() as u64)
            * (parameter.coherency_line_size() as u64)
            * (parameter.sets() as u64);
        match parameter.level() {
            2 => cache.l2_bytes = Some(cache.l2_bytes.unwrap_or(0).max(size)),
            3 => cache.l3_bytes = Some(cache.l3_bytes.unwrap_or(0).max(size)),
            _ => {}
        }
    }
    cache
}

/// No portable cache description on this architecture; the operating system has it.
#[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
pub fn cache() -> CpuCache {
    CpuCache::default()
}

/// The instruction sets, with a provenance entry for each one that could be answered and a
/// missing-fact entry for each one that could not.
#[allow(
    clippy::too_many_lines,
    reason = "one line per instruction set, and a list is clearer here than four helpers"
)]
pub fn isa(log: &mut FactLog) -> CpuIsa {
    let mut isa = CpuIsa::default();
    let known = |log: &mut FactLog, field: &str, slot: &mut Option<bool>, value: bool| {
        *slot = Some(value);
        log.got(&format!("isa.{field}"), Source::Api, Confidence::High);
    };

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        known(log, "avx2", &mut isa.avx2, is_x86_feature_detected!("avx2"));
        known(log, "bmi2", &mut isa.bmi2, is_x86_feature_detected!("bmi2"));
        known(log, "fma", &mut isa.fma, is_x86_feature_detected!("fma"));
        known(log, "f16c", &mut isa.f16c, is_x86_feature_detected!("f16c"));
        known(
            log,
            "avx512f",
            &mut isa.avx512f,
            is_x86_feature_detected!("avx512f"),
        );
        known(
            log,
            "avx512bw",
            &mut isa.avx512bw,
            is_x86_feature_detected!("avx512bw"),
        );
        known(
            log,
            "avx512vl",
            &mut isa.avx512vl,
            is_x86_feature_detected!("avx512vl"),
        );
        known(
            log,
            "avx512vnni",
            &mut isa.avx512vnni,
            is_x86_feature_detected!("avx512vnni"),
        );
        known(
            log,
            "avx512bf16",
            &mut isa.avx512bf16,
            is_x86_feature_detected!("avx512bf16"),
        );
        known(
            log,
            "avx512fp16",
            &mut isa.avx512fp16,
            is_x86_feature_detected!("avx512fp16"),
        );
        known(
            log,
            "avx_vnni",
            &mut isa.avx_vnni,
            is_x86_feature_detected!("avxvnni"),
        );

        // The matrix extension has no stable feature macro; the processor's own leaves have it.
        let extended = raw_cpuid::CpuId::new().get_extended_feature_info();
        match extended {
            Some(info) => {
                known(log, "amx_tile", &mut isa.amx_tile, info.has_amx_tile());
                known(log, "amx_int8", &mut isa.amx_int8, info.has_amx_int8());
                known(log, "amx_bf16", &mut isa.amx_bf16, info.has_amx_bf16());
            }
            None => log.all_missing(
                &["isa.amx_tile", "isa.amx_int8", "isa.amx_bf16"],
                UnknownReason::ApiFailed,
            ),
        }

        log.all_missing(
            &[
                "isa.neon",
                "isa.dotprod",
                "isa.i8mm",
                "isa.bf16",
                "isa.fp16",
                "isa.sve",
                "isa.sve2",
                "isa.sme",
            ],
            UnknownReason::NotApplicable,
        );
    }

    #[cfg(target_arch = "aarch64")]
    {
        known(
            log,
            "neon",
            &mut isa.neon,
            std::arch::is_aarch64_feature_detected!("neon"),
        );
        known(
            log,
            "dotprod",
            &mut isa.dotprod,
            std::arch::is_aarch64_feature_detected!("dotprod"),
        );
        known(
            log,
            "i8mm",
            &mut isa.i8mm,
            std::arch::is_aarch64_feature_detected!("i8mm"),
        );
        known(
            log,
            "bf16",
            &mut isa.bf16,
            std::arch::is_aarch64_feature_detected!("bf16"),
        );
        known(
            log,
            "fp16",
            &mut isa.fp16,
            std::arch::is_aarch64_feature_detected!("fp16"),
        );
        known(
            log,
            "sve",
            &mut isa.sve,
            std::arch::is_aarch64_feature_detected!("sve"),
        );
        known(
            log,
            "sve2",
            &mut isa.sve2,
            std::arch::is_aarch64_feature_detected!("sve2"),
        );

        // The scalable matrix extension has no stable feature macro yet (spec F02, D-F02-19).
        log.missing("isa.sme", UnknownReason::NotImplementedOnPlatform);
        log.all_missing(
            &[
                "isa.avx2",
                "isa.bmi2",
                "isa.fma",
                "isa.f16c",
                "isa.avx512f",
                "isa.avx512bw",
                "isa.avx512vl",
                "isa.avx512vnni",
                "isa.avx512bf16",
                "isa.avx512fp16",
                "isa.avx_vnni",
                "isa.amx_tile",
                "isa.amx_int8",
                "isa.amx_bf16",
            ],
            UnknownReason::NotApplicable,
        );
    }

    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64", target_arch = "aarch64")))]
    {
        let _ = &mut known;
        log.all_missing(&ISA_FIELDS, UnknownReason::NotImplementedOnPlatform);
    }

    isa
}

/// Every instruction-set field, for the platforms that can answer none of them.
#[allow(dead_code)]
const ISA_FIELDS: [&str; 22] = [
    "isa.avx2",
    "isa.bmi2",
    "isa.fma",
    "isa.f16c",
    "isa.avx512f",
    "isa.avx512bw",
    "isa.avx512vl",
    "isa.avx512vnni",
    "isa.avx512bf16",
    "isa.avx512fp16",
    "isa.avx_vnni",
    "isa.amx_tile",
    "isa.amx_int8",
    "isa.amx_bf16",
    "isa.neon",
    "isa.dotprod",
    "isa.i8mm",
    "isa.bf16",
    "isa.fp16",
    "isa.sve",
    "isa.sve2",
    "isa.sme",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_vendor_is_read_from_the_processors_own_name() {
        assert_eq!(
            vendor_from_model("13th Gen Intel(R) Core(TM) i7-1360P"),
            CpuVendor::Intel
        );
        assert_eq!(vendor_from_model("AMD Ryzen 9 7950X"), CpuVendor::Amd);
        assert_eq!(vendor_from_model("Apple M3 Pro"), CpuVendor::Apple);
        assert_eq!(vendor_from_model("Ampere Altra"), CpuVendor::Ampere);
        assert_eq!(vendor_from_model("Neoverse-N1"), CpuVendor::Arm);
        assert_eq!(vendor_from_model("Something else"), CpuVendor::Other);
    }

    #[test]
    fn every_instruction_set_field_is_answered_or_listed_as_missing() {
        let mut log = FactLog::new("cpu");
        let isa = isa(&mut log);
        let mut collector = crate::collect::Collector::new();
        let provenance = collector.absorb(log);
        let (unknown, _) = collector.finish();

        let answered: usize = provenance
            .keys()
            .filter(|key| key.starts_with("isa."))
            .count();
        let missing = unknown
            .iter()
            .filter(|fact| fact.fact.starts_with("cpu.isa."))
            .count();
        assert_eq!(answered + missing, ISA_FIELDS.len());

        // Whatever the architecture, a value exists exactly where provenance does.
        let serialised = serde_json::to_value(&isa).unwrap();
        let non_null = serialised
            .as_object()
            .unwrap()
            .values()
            .filter(|value| !value.is_null())
            .count();
        assert_eq!(non_null, answered);
    }

    #[test]
    fn the_architecture_is_the_one_this_build_was_made_for() {
        if cfg!(target_arch = "x86_64") {
            assert_eq!(arch(), Arch::X86_64);
        } else if cfg!(target_arch = "aarch64") {
            assert_eq!(arch(), Arch::Aarch64);
        }
    }

    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    #[test]
    fn an_x86_processor_names_itself_and_its_caches() {
        assert!(brand_string().is_some_and(|brand| !brand.is_empty()));
        let cache = cache();
        assert!(cache.l2_bytes.unwrap_or(0) > 0 || cache.l3_bytes.unwrap_or(0) > 0);
    }
}
