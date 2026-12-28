// SPDX-License-Identifier: Apache-2.0
//! Graphics processors with no memory of their own on a machine whose processor and graphics
//! processor address one pool (spec F02, D-F02-85).
//!
//! NVIDIA's management library describes such a device like any card and answers "not supported"
//! when it is asked for its memory, so the profile would hold a card of unknown size. What it has
//! is the system's memory, and that is what is written here. The devices are named one by one: an
//! unnamed device that gives no memory figure is reported as it was.

use fire_types::GpuKind;
use fire_types::facts::{Confidence, Source, UnknownReason};

use crate::gpu::Adapter;

/// The devices that are known to share the system's memory, by PCI vendor and device identifier.
const SHARING: &[(u16, u16)] = &[
    // NVIDIA GB10: the DGX Spark and the partner boxes.
    (0x10de, 0x2e12),
];

/// Writes what such a device can hold: the system's memory, `total_bytes`, and no memory of its
/// own, whatever a driver put there. A share of a device a host hands to this machine is left
/// alone. Says whether the machine has such a device.
pub fn apply(adapters: &mut [Adapter], total_bytes: Option<u64>) -> bool {
    let Some(total_bytes) = total_bytes.filter(|bytes| *bytes > 0) else {
        return false;
    };
    let mut found = false;
    for adapter in adapters.iter_mut().filter(|adapter| shares(adapter)) {
        found = true;
        adapter.kind = GpuKind::Integrated;
        adapter.vouch("kind", Source::Derived, Confidence::High);
        adapter.shared_memory_bytes = Some(total_bytes);
        adapter.vouch("shared_memory_bytes", Source::Derived, Confidence::High);
        adapter.vram_total_bytes = None;
        adapter.vram_free_bytes = None;
        for field in ["vram_total_bytes", "vram_free_bytes"] {
            adapter.vouched.remove(field);
            adapter.miss(
                field,
                UnknownReason::NotApplicable,
                "the device has no memory of its own, it uses the system's",
            );
        }
    }
    found
}

fn shares(adapter: &Adapter) -> bool {
    let known = adapter
        .pci_vendor_id
        .zip(adapter.pci_device_id)
        .is_some_and(|ids| SHARING.contains(&ids));
    known && adapter.kind != GpuKind::Virtual
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use fire_types::facts::DeviceId;
    use fire_types::{ComputeMode, GpuFacts, GpuVendor, MachineProfile};

    use super::*;
    use crate::collect::Collector;
    use crate::gpu::{Backend, Libraries, assemble};

    const WRITTEN: &str = include_str!("../../tests/profiles/linux-nvidia-gb10.json");

    fn written() -> MachineProfile {
        serde_json::from_str(WRITTEN).unwrap()
    }

    /// The device as the readers leave it: a discrete card by the management library's reader,
    /// with no answer about its memory or its power limit, and listed by Vulkan too.
    fn as_the_readers_leave_it() -> Adapter {
        Adapter {
            vendor: GpuVendor::Nvidia,
            name: Some("NVIDIA GB10".to_owned()),
            kind: GpuKind::Discrete,
            pci_vendor_id: Some(0x10de),
            pci_device_id: Some(0x2e12),
            pci_address: Some("0000000F:01:00.0".to_owned()),
            driver_version: Some("580.95.05".to_owned()),
            max_cuda: Some("13.0".to_owned()),
            cuda_cc: Some("12.1".to_owned()),
            vulkan_api: Some("1.4.312".to_owned()),
            kernel_module: Some("nvidia".to_owned()),
            compute_mode: Some(ComputeMode::Default),
            mig_enabled: Some(false),
            mig_pending: Some(false),
            links: Some(Vec::new()),
            source: Source::Api,
            listed_by: BTreeSet::from([Backend::Cuda, Backend::Vulkan]),
            ..Adapter::default()
        }
    }

    fn assembled(collector: &mut Collector, adapter: Adapter) -> GpuFacts {
        assemble(collector, vec![adapter], &Libraries::default()).remove(0)
    }

    fn without_sources(mut facts: GpuFacts) -> GpuFacts {
        facts.sources.clear();
        facts
    }

    #[test]
    fn a_gb10_is_an_integrated_device_over_the_systems_memory() {
        let profile = written();
        let mut adapters = vec![as_the_readers_leave_it()];
        assert!(apply(&mut adapters, Some(profile.memory.total_bytes)));

        let mut collector = Collector::new();
        let gpu = assembled(&mut collector, adapters.remove(0));
        assert_eq!(gpu.id, DeviceId::gpu_pci("000f:01:00.0"));
        assert_eq!(gpu.kind, GpuKind::Integrated);
        assert_eq!(gpu.shared_memory_bytes, Some(profile.memory.total_bytes));
        assert_eq!(gpu.vram_total_bytes, None);
        for fact in ["kind", "shared_memory_bytes"] {
            assert_eq!(gpu.sources[fact].source, Source::Derived, "{fact}");
        }
        // The written profile the planning tests use holds the device this code makes. Only the
        // Windows interface depends on the system the test runs on.
        let mut gpu = without_sources(gpu);
        let written = without_sources(profile.gpus[0].clone());
        gpu.backends.directml = written.backends.directml;
        assert_eq!(gpu, written);

        let (unknown, _) = collector.finish();
        let vram = unknown
            .iter()
            .find(|fact| fact.fact == "gpus[0].vram_total_bytes")
            .unwrap();
        assert_eq!(vram.reason, UnknownReason::NotApplicable);
    }

    #[test]
    fn a_memory_figure_a_driver_gives_for_it_is_the_systems_and_not_its_own() {
        let total = written().memory.total_bytes;
        let mut adapters = vec![Adapter {
            vram_total_bytes: Some(total),
            vram_free_bytes: Some(total / 2),
            ..as_the_readers_leave_it()
        }];
        assert!(apply(&mut adapters, Some(total)));
        assert_eq!(adapters[0].vram_total_bytes, None);
        assert_eq!(adapters[0].vram_free_bytes, None);
        assert_eq!(adapters[0].shared_memory_bytes, Some(total));
    }

    #[test]
    fn every_other_device_is_reported_as_it_was() {
        let other = |change: fn(&mut Adapter)| {
            let mut adapter = as_the_readers_leave_it();
            change(&mut adapter);
            adapter
        };
        let untouched = [
            // A card with its own memory.
            other(|adapter| {
                adapter.pci_device_id = Some(0x26b9);
                adapter.vram_total_bytes = Some(51_539_607_552);
            }),
            // A device that gives no memory figure and is not a known one.
            other(|adapter| adapter.pci_device_id = Some(0x2e13)),
            // The same number under another vendor, and a device without an address on the bus.
            other(|adapter| adapter.pci_vendor_id = Some(0x1002)),
            other(|adapter| adapter.pci_device_id = None),
            // The share of a device a host hands to a guest.
            other(|adapter| adapter.kind = GpuKind::Virtual),
        ];
        for adapter in untouched {
            let before = format!("{adapter:?}");
            let mut adapters = vec![adapter];
            assert!(!apply(&mut adapters, Some(130_662_936_576)));
            assert_eq!(format!("{:?}", adapters[0]), before);
        }
    }

    #[test]
    fn without_the_systems_total_nothing_is_claimed() {
        for total in [None, Some(0)] {
            let mut adapters = vec![as_the_readers_leave_it()];
            assert!(!apply(&mut adapters, total));
            assert_eq!(adapters[0].kind, GpuKind::Discrete);
        }
    }
}
