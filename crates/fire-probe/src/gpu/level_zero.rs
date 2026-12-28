// SPDX-License-Identifier: Apache-2.0
//! Intel: what the Level Zero loader lists, for the graphics processor and the NPU alike
//! (spec F02, D-F02-41).
//!
//! The calls live in `gpu::ffi::level_zero` and produce a [`Reading`]; this module is the merge,
//! tested with recorded readings on every platform. A graphics device fills what its adapter
//! still lacks and marks Intel's compute backend as listed; an NPU becomes an accelerator.

use fire_types::facts::{Confidence, Source, UnknownReason};
use fire_types::{Accelerator, AcceleratorKind, CpuVendor, DeviceId, GpuKind};

use serde::{Deserialize, Serialize};

use crate::collect::{Collector, FactLog};
use crate::gpu::{Adapter, Backend};

/// What kind of device Level Zero says it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceType {
    /// A graphics processor.
    Gpu,
    /// A neural-processing unit (the interface calls it a vision processing unit).
    Npu,
    /// Anything else.
    Other,
}

impl DeviceType {
    /// The interface's own numbering of device types.
    pub fn from_raw(value: u32) -> Self {
        match value {
            1 => Self::Gpu,
            5 => Self::Npu,
            _ => Self::Other,
        }
    }
}

/// One root device Level Zero listed, as plain values. It crosses from a reader's child to the
/// probe as JSON (spec F02, D-F02-57).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// What kind of device.
    pub device_type: DeviceType,
    /// Its PCI vendor identifier.
    pub vendor_id: u32,
    /// Its PCI device identifier.
    pub device_id: u32,
    /// Whether it is part of the processor package.
    pub integrated: bool,
    /// Its name. Display only.
    pub name: Option<String>,
    /// Slices × sub-slices per slice: Intel's Xe cores.
    pub core_count: Option<u32>,
    /// The sum of its memory properties' sizes.
    pub memory_bytes: Option<u64>,
}

/// What asking the loader came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Reading {
    /// No loader where the probe looks.
    Absent,
    /// The loader is there and could not be used; the text says which step failed.
    Failed(String),
    /// The loader answered.
    Listed(Vec<Device>),
}

impl Reading {
    /// Why an Intel device this reading did not list is not known to the backend.
    pub fn unlisted(&self) -> (UnknownReason, &'static str) {
        match self {
            Self::Absent => (
                UnknownReason::LibraryAbsent,
                "the Level Zero loader is not installed",
            ),
            Self::Failed(_) => (
                UnknownReason::ApiFailed,
                "the Level Zero loader is installed and could not be used",
            ),
            Self::Listed(_) => (
                UnknownReason::ApiFailed,
                "the Level Zero loader lists no device for this adapter",
            ),
        }
    }
}

/// Fills the Intel adapters from the graphics devices the loader listed, matched by vendor and
/// device identifier when exactly one adapter and one device carry them.
pub fn merge(adapters: &mut [Adapter], reading: &Reading) {
    let Reading::Listed(devices) = reading else {
        return;
    };
    let graphics: Vec<&Device> = devices
        .iter()
        .filter(|device| device.device_type == DeviceType::Gpu)
        .collect();
    for device in &graphics {
        let twins = graphics
            .iter()
            .filter(|other| {
                other.vendor_id == device.vendor_id && other.device_id == device.device_id
            })
            .count();
        let same: Vec<usize> = adapters
            .iter()
            .enumerate()
            .filter(|(_, adapter)| {
                adapter.pci_vendor_id.map(u32::from) == Some(device.vendor_id)
                    && adapter.pci_device_id.map(u32::from) == Some(device.device_id)
            })
            .map(|(index, _)| index)
            .collect();
        let ([index], 1) = (same.as_slice(), twins) else {
            continue;
        };
        fill(&mut adapters[*index], device);
    }
}

fn fill(adapter: &mut Adapter, device: &Device) {
    adapter.listed_by.insert(Backend::Sycl);
    if adapter.kind == GpuKind::Unknown {
        adapter.kind = if device.integrated {
            GpuKind::Integrated
        } else {
            GpuKind::Discrete
        };
        adapter.vouch("kind", Source::Api, Confidence::High);
    }
    if let Some(memory) = device.memory_bytes.filter(|bytes| *bytes > 0) {
        // An integrated device's "device memory" is main memory it may use.
        if device.integrated && adapter.shared_memory_bytes.is_none() {
            adapter.shared_memory_bytes = Some(memory);
            adapter.vouch("shared_memory_bytes", Source::Api, Confidence::Medium);
        } else if !device.integrated && adapter.vram_total_bytes.is_none() {
            adapter.vram_total_bytes = Some(memory);
            adapter.vouch("vram_total_bytes", Source::Api, Confidence::High);
        }
    }
    if adapter.core_count.is_none() && device.core_count.is_some() {
        adapter.core_count = device.core_count;
        adapter.vouch("compute.core_count", Source::Api, Confidence::High);
    }
    if adapter.name.is_none() && device.name.is_some() {
        adapter.name.clone_from(&device.name);
        adapter.vouch("name", Source::Api, Confidence::High);
    }
}

/// The NPUs the loader listed, as accelerators numbered from `first`.
pub fn accelerators(
    collector: &mut Collector,
    reading: &Reading,
    first: usize,
) -> Vec<Accelerator> {
    let Reading::Listed(devices) = reading else {
        return Vec::new();
    };
    devices
        .iter()
        .filter(|device| device.device_type == DeviceType::Npu)
        .enumerate()
        .map(|(number, device)| {
            let index = first + number;
            let mut log = FactLog::new(format!("accelerators[{index}]"));
            let mut accelerator = Accelerator {
                id: DeviceId::npu("intel", u32::try_from(number).unwrap_or(0)),
                kind: AcceleratorKind::Npu,
                vendor: CpuVendor::Intel,
                name: None,
                driver_version: None,
                runtimes_detected: Vec::new(),
                sources: std::collections::BTreeMap::default(),
            };
            log.got("id", Source::Derived, Confidence::High);
            log.got("kind", Source::Api, Confidence::High);
            log.got("vendor", Source::Api, Confidence::High);
            log.put(
                "name",
                &mut accelerator.name,
                device.name.clone(),
                Source::Api,
                Confidence::High,
                UnknownReason::ApiFailed,
            );
            log.missing("driver_version", UnknownReason::ApiAbsent);
            accelerator.sources = collector.absorb(log);
            accelerator
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::GpuVendor;

    const GIB: u64 = 1 << 30;

    /// A recorded reading's shape; the figures are written for the test, not captured.
    fn card() -> Device {
        Device {
            device_type: DeviceType::Gpu,
            vendor_id: 0x8086,
            device_id: 0x56a0,
            integrated: false,
            name: Some("Example discrete card".to_owned()),
            core_count: Some(32),
            memory_bytes: Some(16 * GIB),
        }
    }

    fn intel(device: u16) -> Adapter {
        Adapter {
            vendor: GpuVendor::Intel,
            pci_vendor_id: Some(0x8086),
            pci_device_id: Some(device),
            source: Source::Sysfs,
            ..Adapter::default()
        }
    }

    #[test]
    fn a_discrete_card_gets_its_memory_cores_kind_and_backend() {
        let mut adapters = vec![intel(0x56a0)];
        merge(&mut adapters, &Reading::Listed(vec![card()]));
        let adapter = &adapters[0];
        assert_eq!(adapter.kind, GpuKind::Discrete);
        assert_eq!(adapter.vram_total_bytes, Some(16 * GIB));
        assert_eq!(adapter.core_count, Some(32));
        assert!(adapter.listed_by.contains(&Backend::Sycl));
    }

    #[test]
    fn an_integrated_device_reports_shared_memory_not_its_own() {
        let mut device = card();
        device.integrated = true;
        device.device_id = 0x7d55;
        let mut adapters = vec![intel(0x7d55)];
        merge(&mut adapters, &Reading::Listed(vec![device]));
        assert_eq!(adapters[0].kind, GpuKind::Integrated);
        assert_eq!(adapters[0].vram_total_bytes, None);
        assert_eq!(adapters[0].shared_memory_bytes, Some(16 * GIB));
    }

    #[test]
    fn an_npu_becomes_an_accelerator_and_never_an_adapter() {
        let npu = Device {
            device_type: DeviceType::Npu,
            vendor_id: 0x8086,
            device_id: 0x7d1d,
            integrated: true,
            name: Some("Example NPU".to_owned()),
            core_count: None,
            memory_bytes: None,
        };
        let reading = Reading::Listed(vec![card(), npu]);
        let mut adapters = vec![intel(0x56a0)];
        merge(&mut adapters, &reading);
        assert_eq!(adapters.len(), 1);
        let mut collector = Collector::new();
        let found = accelerators(&mut collector, &reading, 0);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].id.as_str(), "npu:intel:0");
        assert_eq!(found[0].name.as_deref(), Some("Example NPU"));
    }

    #[test]
    fn two_identical_cards_are_not_guessed_at() {
        let mut adapters = vec![intel(0x56a0), intel(0x56a0)];
        merge(&mut adapters, &Reading::Listed(vec![card(), card()]));
        assert!(adapters.iter().all(|adapter| adapter.listed_by.is_empty()));
        assert_eq!(Reading::Absent.unlisted().0, UnknownReason::LibraryAbsent);
    }
}
