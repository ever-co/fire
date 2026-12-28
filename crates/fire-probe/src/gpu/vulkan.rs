// SPDX-License-Identifier: Apache-2.0
//! The cross-vendor reader: what the Vulkan loader lists, and how it fills the adapters the
//! platform enumerated (spec F02, D-F02-39).
//!
//! The calls live in `gpu::ffi::vulkan` and produce a [`Reading`]; this module is the merge, and it
//! is plain Rust, so it is tested with recorded readings on every platform. The loader never wins
//! over a vendor's management library or over the platform's own reading: it only fills what is
//! still empty — and it is the only reader that lists memory heaps.

use fire_types::facts::{Confidence, Source, UnknownReason};
use fire_types::{GpuKind, GpuMemoryHeap, IgnoredAdapter, IgnoredReason};
use serde::{Deserialize, Serialize};

use crate::gpu::{Adapter, Backend, normalise_pci_address, vendor_from_pci};

/// What the loader's device type says a device is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DeviceType {
    /// Anything the interface calls "other".
    Other,
    /// Part of the processor package.
    Integrated,
    /// A card of its own.
    Discrete,
    /// A share of a host's device.
    Virtual,
    /// A renderer that runs on the processor.
    Processor,
}

impl DeviceType {
    /// The interface's own numbering of device types.
    pub fn from_raw(value: i32) -> Self {
        match value {
            1 => Self::Integrated,
            2 => Self::Discrete,
            3 => Self::Virtual,
            4 => Self::Processor,
            _ => Self::Other,
        }
    }

    fn kind(self) -> Option<GpuKind> {
        match self {
            Self::Integrated => Some(GpuKind::Integrated),
            Self::Discrete => Some(GpuKind::Discrete),
            Self::Virtual => Some(GpuKind::Virtual),
            Self::Other | Self::Processor => None,
        }
    }
}

/// One device the loader listed, as plain values. It crosses from a reader's child to the probe
/// as JSON (spec F02, D-F02-57).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Device {
    /// Its name. Display only.
    pub name: Option<String>,
    /// Its vendor identifier. A PCI vendor id for a PCI device; larger values are the
    /// interface's own ids for devices that are not on a bus.
    pub vendor_id: u32,
    /// Its device identifier.
    pub device_id: u32,
    /// What the device type says it is.
    pub device_type: DeviceType,
    /// The device's own Vulkan version, `major.minor.patch`.
    pub api_version: String,
    /// The driver's own version string, where the device offers the driver properties.
    pub driver_info: Option<String>,
    /// The adapter's locally unique id, where the device offers it (Windows).
    pub luid: Option<[u8; 8]>,
    /// The device's id in the loader's list (`deviceUUID`), where the device offers it.
    pub uuid: Option<[u8; 16]>,
    /// The bus address, `0000:01:00.0`, where the device offers it.
    pub pci_address: Option<String>,
    /// Its memory heaps.
    pub heaps: Vec<GpuMemoryHeap>,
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
    /// The reason a device this reading did not list is not known to the backend, with a
    /// sentence for a person.
    pub fn unlisted(&self) -> (UnknownReason, &'static str) {
        match self {
            Self::Absent => (
                UnknownReason::LibraryAbsent,
                "the Vulkan loader is not installed",
            ),
            Self::Failed(_) => (
                UnknownReason::ApiFailed,
                "the Vulkan loader is installed and could not be used",
            ),
            Self::Listed(_) => (
                UnknownReason::ApiFailed,
                "the Vulkan loader lists no device for this adapter",
            ),
        }
    }
}

/// The version number the interface packs into 32 bits, as text.
pub fn version_text(packed: u32) -> String {
    format!(
        "{}.{}.{}",
        (packed >> 22) & 0x7f,
        (packed >> 12) & 0x3ff,
        packed & 0xfff
    )
}

/// Fills the platform's adapters from what the loader listed.
///
/// `addresses_are_ids` says whether a bus address the loader reports may become an adapter's
/// address. It is `false` on Windows, where an id must not depend on whether a loader answered in
/// time (spec F02, D-F02-39).
pub fn merge(
    adapters: &mut Vec<Adapter>,
    ignored: &mut Vec<IgnoredAdapter>,
    reading: &Reading,
    addresses_are_ids: bool,
) {
    let Reading::Listed(devices) = reading else {
        return;
    };
    for device in devices {
        if device.device_type == DeviceType::Processor {
            let name = device
                .name
                .clone()
                .unwrap_or_else(|| "software renderer".to_owned());
            if !ignored.iter().any(|known| known.name == name) {
                ignored.push(IgnoredAdapter {
                    name,
                    reason: IgnoredReason::SoftwareRenderer,
                });
            }
            continue;
        }
        match matching(adapters, devices, device) {
            Some(index) => fill(&mut adapters[index], device, addresses_are_ids),
            // Identifiers that several adapters share, with no locally unique id or address to
            // tell them apart: the device is one of them, and which one cannot be told, so it
            // fills none rather than the wrong one — and is not counted a second time.
            None if adapters.iter().any(|adapter| {
                adapter.pci_vendor_id.map(u32::from) == Some(device.vendor_id)
                    && adapter.pci_device_id.map(u32::from) == Some(device.device_id)
            }) => {}
            None => {
                let vendor = u16::try_from(device.vendor_id)
                    .ok()
                    .map_or(fire_types::GpuVendor::Other, vendor_from_pci);
                if !crate::gpu::is_compute_vendor(vendor) {
                    let name = device.name.clone().unwrap_or_default();
                    if !ignored.iter().any(|known| known.name == name) {
                        ignored.push(IgnoredAdapter {
                            name,
                            reason: IgnoredReason::UnknownVendor,
                        });
                    }
                    continue;
                }
                let mut adapter = Adapter {
                    vendor,
                    pci_vendor_id: u16::try_from(device.vendor_id).ok(),
                    pci_device_id: u16::try_from(device.device_id).ok(),
                    source: Source::Api,
                    ..Adapter::default()
                };
                fill(&mut adapter, device, addresses_are_ids);
                adapters.push(adapter);
            }
        }
    }
}

/// The adapter a device is, by locally unique id, then by bus address, then by identifiers when
/// exactly one adapter and exactly one device carry them.
fn matching(adapters: &[Adapter], devices: &[Device], device: &Device) -> Option<usize> {
    if let Some(luid) = device.luid
        && let Some(index) = adapters
            .iter()
            .position(|adapter| adapter.luid == Some(luid))
    {
        return Some(index);
    }
    if let Some(address) = &device.pci_address {
        let wanted = normalise_pci_address(address);
        if let Some(index) = adapters.iter().position(|adapter| {
            adapter
                .pci_address
                .as_deref()
                .is_some_and(|known| normalise_pci_address(known) == wanted)
        }) {
            return Some(index);
        }
    }
    let same_ids = |adapter: &Adapter| {
        adapter.pci_vendor_id.map(u32::from) == Some(device.vendor_id)
            && adapter.pci_device_id.map(u32::from) == Some(device.device_id)
    };
    let candidates: Vec<usize> = adapters
        .iter()
        .enumerate()
        .filter(|(_, adapter)| same_ids(adapter) && !adapter.listed_by.contains(&Backend::Vulkan))
        .map(|(index, _)| index)
        .collect();
    let twins = devices
        .iter()
        .filter(|other| other.vendor_id == device.vendor_id && other.device_id == device.device_id)
        .count();
    match (candidates.as_slice(), twins) {
        ([only], 1) => Some(*only),
        _ => None,
    }
}

/// What the device adds to an adapter: always its heaps, its Vulkan version and the backend;
/// anything else only where the adapter has nothing better.
fn fill(adapter: &mut Adapter, device: &Device, addresses_are_ids: bool) {
    adapter.listed_by.insert(Backend::Vulkan);
    adapter.memory_heaps = Some(device.heaps.clone());
    adapter.vulkan_api = Some(device.api_version.clone());
    adapter.vulkan_uuid = adapter.vulkan_uuid.or(device.uuid);

    let local = device.heaps.iter().filter(|heap| heap.device_local);
    let budgets: Option<u64> = local
        .clone()
        .map(|heap| Some(heap.budget_bytes?.saturating_sub(heap.usage_bytes?)))
        .sum();
    if adapter.vram_free_bytes.is_none()
        && let Some(free) = budgets.filter(|_| local.clone().next().is_some())
    {
        adapter.vram_free_bytes = Some(free);
        adapter.vouch("vram_free_bytes", Source::Api, Confidence::Medium);
    }
    if adapter.vram_total_bytes.is_none() && device.device_type == DeviceType::Discrete {
        let total: u64 = local.map(|heap| heap.size_bytes).sum();
        if total > 0 {
            adapter.vram_total_bytes = Some(total);
            adapter.vouch("vram_total_bytes", Source::Api, Confidence::Medium);
        }
    }
    if adapter.kind == GpuKind::Unknown
        && let Some(kind) = device.device_type.kind()
    {
        adapter.kind = kind;
        adapter.vouch("kind", Source::Api, Confidence::Medium);
    }
    if adapter.name.is_none() && device.name.is_some() {
        adapter.name.clone_from(&device.name);
        adapter.vouch("name", Source::Api, Confidence::High);
    }
    if adapter.driver_version.is_none() && device.driver_info.is_some() {
        adapter.driver_version.clone_from(&device.driver_info);
        adapter.vouch("driver.version", Source::Api, Confidence::Medium);
    }
    if addresses_are_ids && adapter.pci_address.is_none() && device.pci_address.is_some() {
        adapter.pci_address.clone_from(&device.pci_address);
        adapter.vouch("pci.address", Source::Api, Confidence::High);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::GpuVendor;

    const GIB: u64 = 1 << 30;

    fn heap(size: u64, local: bool, budget: Option<u64>, usage: Option<u64>) -> GpuMemoryHeap {
        GpuMemoryHeap {
            size_bytes: size,
            device_local: local,
            budget_bytes: budget,
            usage_bytes: usage,
        }
    }

    /// A recorded reading's shape: a discrete card with its own heap and a host heap. The figures
    /// are written for the test, not captured from a machine.
    fn discrete(vendor: u32, device: u32) -> Device {
        Device {
            name: Some("Example discrete card".to_owned()),
            vendor_id: vendor,
            device_id: device,
            device_type: DeviceType::Discrete,
            api_version: version_text((1 << 22) | (3 << 12) | 0x118),
            driver_info: Some("25.8.1".to_owned()),
            luid: None,
            uuid: None,
            pci_address: None,
            heaps: vec![
                heap(16 * GIB, true, Some(15 * GIB), Some(GIB)),
                heap(32 * GIB, false, Some(16 * GIB), Some(0)),
            ],
        }
    }

    fn platform(vendor: u16, device: u16) -> Adapter {
        Adapter {
            vendor: vendor_from_pci(vendor),
            pci_vendor_id: Some(vendor),
            pci_device_id: Some(device),
            source: Source::Registry,
            ..Adapter::default()
        }
    }

    #[test]
    fn every_device_the_loader_listed_carries_its_vulkan_version_and_no_other_does() {
        // spec F02, A-F02-64: `backends.vulkan` is `ok` exactly where the loader listed the
        // device, and the same step writes its version. Three adapters: two the loader lists (one
        // matched, one that matches nothing and is added), one it does not.
        let mut adapters = vec![platform(0x1002, 0x744c), platform(0x8086, 0x56a0)];
        let mut ignored = Vec::new();
        merge(
            &mut adapters,
            &mut ignored,
            &Reading::Listed(vec![discrete(0x1002, 0x744c), discrete(0x10de, 0x2782)]),
            false,
        );
        assert_eq!(adapters.len(), 3);
        for adapter in &adapters {
            assert_eq!(
                adapter.listed_by.contains(&Backend::Vulkan),
                adapter.vulkan_api.is_some(),
                "{:?}",
                adapter.pci_device_id
            );
        }
        assert_eq!(
            adapters
                .iter()
                .filter(|adapter| adapter.vulkan_api.as_deref() == Some("1.3.280"))
                .count(),
            2
        );
        assert_eq!(adapters[1].vulkan_api, None);
    }

    #[test]
    fn the_packed_version_is_written_as_three_numbers() {
        assert_eq!(version_text((1 << 22) | (3 << 12) | 0x118), "1.3.280");
        assert_eq!(version_text(1 << 22), "1.0.0");
    }

    #[test]
    fn a_device_fills_what_the_platform_left_empty_and_lists_its_heaps() {
        let mut adapters = vec![platform(0x1002, 0x744c)];
        let mut ignored = Vec::new();
        merge(
            &mut adapters,
            &mut ignored,
            &Reading::Listed(vec![discrete(0x1002, 0x744c)]),
            false,
        );
        let adapter = &adapters[0];
        assert_eq!(adapter.kind, GpuKind::Discrete);
        assert_eq!(adapter.vram_total_bytes, Some(16 * GIB));
        assert_eq!(adapter.vram_free_bytes, Some(14 * GIB));
        assert_eq!(adapter.vulkan_api.as_deref(), Some("1.3.280"));
        assert_eq!(adapter.driver_version.as_deref(), Some("25.8.1"));
        assert_eq!(adapter.memory_heaps.as_ref().map(Vec::len), Some(2));
        assert!(adapter.listed_by.contains(&Backend::Vulkan));
        assert_eq!(
            adapter.vouched["vram_free_bytes"],
            (Source::Api, Confidence::Medium)
        );
    }

    #[test]
    fn a_vendor_library_reading_is_never_overwritten() {
        let mut nvidia = platform(0x10de, 0x25ab);
        nvidia.vram_total_bytes = Some(4 * GIB);
        nvidia.vram_free_bytes = Some(3 * GIB);
        nvidia.kind = GpuKind::Discrete;
        nvidia.name = Some("From the management library".to_owned());
        nvidia.driver_version = Some("580.76".to_owned());
        let mut adapters = vec![nvidia];
        merge(
            &mut adapters,
            &mut Vec::new(),
            &Reading::Listed(vec![discrete(0x10de, 0x25ab)]),
            false,
        );
        assert_eq!(adapters[0].vram_total_bytes, Some(4 * GIB));
        assert_eq!(adapters[0].vram_free_bytes, Some(3 * GIB));
        assert_eq!(
            adapters[0].name.as_deref(),
            Some("From the management library")
        );
        assert_eq!(adapters[0].driver_version.as_deref(), Some("580.76"));
        assert!(adapters[0].vouched.is_empty());
        assert!(adapters[0].memory_heaps.is_some());
    }

    #[test]
    fn a_device_is_matched_by_its_locally_unique_id_before_its_identifiers() {
        let luid = [1, 2, 3, 4, 0, 0, 0, 0];
        let mut first = platform(0x10de, 0x2684);
        first.luid = Some([9, 9, 9, 9, 0, 0, 0, 0]);
        let mut second = platform(0x10de, 0x2684);
        second.luid = Some(luid);
        let mut device = discrete(0x10de, 0x2684);
        device.luid = Some(luid);
        let mut adapters = vec![first, second];
        merge(
            &mut adapters,
            &mut Vec::new(),
            &Reading::Listed(vec![device]),
            false,
        );
        assert!(adapters[1].listed_by.contains(&Backend::Vulkan));
        assert!(!adapters[0].listed_by.contains(&Backend::Vulkan));
    }

    #[test]
    fn two_identical_cards_with_nothing_to_tell_them_apart_are_not_guessed_at() {
        let mut adapters = vec![platform(0x1002, 0x744c), platform(0x1002, 0x744c)];
        merge(
            &mut adapters,
            &mut Vec::new(),
            &Reading::Listed(vec![discrete(0x1002, 0x744c), discrete(0x1002, 0x744c)]),
            false,
        );
        // Neither adapter can be told from the other, so neither is filled — rather than pinning a
        // device's heaps to the wrong card — and neither device is counted as a third card.
        assert_eq!(adapters.len(), 2);
        assert!(adapters.iter().all(|a| a.memory_heaps.is_none()));
    }

    #[test]
    fn a_device_is_matched_by_bus_address_and_the_address_becomes_an_id_only_where_allowed() {
        let mut card = platform(0x8086, 0x56a0);
        card.pci_address = Some("0000:03:00.0".to_owned());
        let mut device = discrete(0x8086, 0x56a0);
        device.pci_address = Some("0000:03:00.0".to_owned());
        let mut adapters = vec![card];
        merge(
            &mut adapters,
            &mut Vec::new(),
            &Reading::Listed(vec![device.clone()]),
            true,
        );
        assert!(adapters[0].listed_by.contains(&Backend::Vulkan));

        // A device the platform did not list is added, with its address only where an address
        // may become an id.
        let mut adapters = Vec::new();
        merge(
            &mut adapters,
            &mut Vec::new(),
            &Reading::Listed(vec![device.clone()]),
            true,
        );
        assert_eq!(adapters[0].pci_address.as_deref(), Some("0000:03:00.0"));
        assert_eq!(adapters[0].vendor, GpuVendor::Intel);
        let mut adapters = Vec::new();
        merge(
            &mut adapters,
            &mut Vec::new(),
            &Reading::Listed(vec![device]),
            false,
        );
        assert_eq!(adapters[0].pci_address, None);
    }

    #[test]
    fn a_processor_renderer_is_ignored_and_says_why() {
        let mut renderer = discrete(0x10005, 0);
        renderer.device_type = DeviceType::Processor;
        renderer.name = Some("llvmpipe".to_owned());
        let mut adapters = Vec::new();
        let mut ignored = Vec::new();
        merge(
            &mut adapters,
            &mut ignored,
            &Reading::Listed(vec![renderer]),
            true,
        );
        assert!(adapters.is_empty());
        assert_eq!(ignored[0].reason, IgnoredReason::SoftwareRenderer);
    }

    #[test]
    fn a_heap_without_a_budget_gives_no_free_figure() {
        let mut device = discrete(0x1002, 0x744c);
        for heap in &mut device.heaps {
            heap.budget_bytes = None;
            heap.usage_bytes = None;
        }
        let mut adapters = vec![platform(0x1002, 0x744c)];
        merge(
            &mut adapters,
            &mut Vec::new(),
            &Reading::Listed(vec![device]),
            false,
        );
        assert_eq!(adapters[0].vram_free_bytes, None);
        assert_eq!(adapters[0].vram_total_bytes, Some(16 * GIB));
    }

    #[test]
    fn an_absent_loader_changes_nothing_and_says_so() {
        let mut adapters = vec![platform(0x8086, 0x0152)];
        merge(&mut adapters, &mut Vec::new(), &Reading::Absent, false);
        assert!(adapters[0].memory_heaps.is_none());
        assert_eq!(Reading::Absent.unlisted().0, UnknownReason::LibraryAbsent);
        assert_eq!(
            Reading::Listed(Vec::new()).unlisted().0,
            UnknownReason::ApiFailed
        );
    }
}
