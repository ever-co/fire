// SPDX-License-Identifier: Apache-2.0
//! The NVIDIA management library (spec F02, D-F02-28).
//!
//! The library is loaded **at run time**, from where its driver installs it (D-F02-38), so this
//! dependency costs nothing at link time and nothing on a machine of another vendor:
//! initialisation simply fails there, which is an `unknown[]` entry and not an error.
//!
//! It is the authority for everything about an NVIDIA device — memory, driver, the highest
//! compute version the driver serves, compute capability, link generation and width — so its
//! facts win over the platform's own adapter enumeration.

use std::path::PathBuf;

use fire_types::facts::{Source, UnknownReason, Warning, WarningCode};
use fire_types::{DeviceId, GpuKind, GpuLink, GpuLinkKind, GpuVendor};
use nvml_wrapper::Nvml;
use nvml_wrapper::enum_wrappers::device::Clock;
use nvml_wrapper::error::NvmlError;

use crate::collect::Collector;
use crate::gpu::{Adapter, Backend};

/// What the library said, or why it could not be asked.
#[derive(Debug, Default)]
pub struct Reading {
    /// One adapter per device the library enumerated.
    pub adapters: Vec<Adapter>,
    /// A coded warning about the driver's state, where the library reported one.
    pub warning: Option<WarningCode>,
    /// Why there is nothing, when there is nothing.
    pub missing: Option<UnknownReason>,
}

/// Where the driver installs the library: the system folder, or a folder of its own below the
/// programs' for the drivers of a few years ago. The folder Fire is started from and the search
/// path are not looked in.
#[cfg(windows)]
fn places() -> Vec<PathBuf> {
    use crate::os::windows::ffi::{programs_folder, system_folder};
    let own = programs_folder().map(|programs| programs.join("NVIDIA Corporation").join("NVSMI"));
    [system_folder(), own]
        .into_iter()
        .flatten()
        .map(|folder| folder.join("nvml.dll"))
        .collect()
}

/// The dynamic loader finds the versioned name where the driver's package put it.
#[cfg(not(windows))]
fn places() -> Vec<PathBuf> {
    vec![PathBuf::from("libnvidia-ml.so.1")]
}

/// Opens the library from the first of its places that has it.
pub(crate) fn open() -> Result<Nvml, NvmlError> {
    let mut absent = NvmlError::LibraryNotFound;
    for place in places() {
        match Nvml::builder().lib_path(place.as_os_str()).init() {
            Err(error @ NvmlError::LibloadingError(_)) => absent = error,
            opened => return opened,
        }
    }
    Err(absent)
}

/// Reads every NVIDIA device. Never fails: a machine without the library gets an empty reading.
pub fn read() -> Reading {
    match open() {
        Ok(nvml) => devices(&nvml),
        Err(NvmlError::LibloadingError(_) | NvmlError::LibraryNotFound) => Reading {
            // No library at all: an ordinary machine of another vendor.
            missing: Some(UnknownReason::LibraryAbsent),
            warning: None,
            adapters: Vec::new(),
        },
        Err(NvmlError::LibRmVersionMismatch) => Reading {
            // User space and kernel module are out of step; the fix is a reboot, and the
            // knowledge base is what says so.
            missing: Some(UnknownReason::ApiFailed),
            warning: Some(WarningCode::DriverLibraryMismatch),
            adapters: Vec::new(),
        },
        Err(NvmlError::DriverNotLoaded) => Reading {
            missing: Some(UnknownReason::ApiFailed),
            warning: Some(WarningCode::DriverNotLoaded),
            adapters: Vec::new(),
        },
        Err(_) => Reading {
            missing: Some(UnknownReason::ApiFailed),
            warning: None,
            adapters: Vec::new(),
        },
    }
}

fn devices(nvml: &Nvml) -> Reading {
    let driver_version = nvml.sys_driver_version().ok();
    let max_cuda = nvml.sys_cuda_driver_version().ok().map(|version| {
        // The library reports 12 020 for "12.2".
        format!("{}.{}", version / 1_000, (version % 1_000) / 10)
    });
    let count = nvml.device_count().unwrap_or(0);
    let mut adapters = Vec::new();
    for index in 0..count {
        let Ok(device) = nvml.device_by_index(index) else {
            continue;
        };
        let memory = device.memory_info().ok();
        let pci = device.pci_info().ok();
        let capability = device.cuda_compute_capability().ok();
        let links = nvlinks(&device);
        let mig = device.mig_mode();
        adapters.push(Adapter {
            vendor: GpuVendor::Nvidia,
            name: device.name().ok(),
            kind: GpuKind::Discrete,
            pci_vendor_id: Some(0x10de),
            pci_device_id: pci
                .as_ref()
                .map(|pci| u16::try_from(pci.pci_device_id >> 16).unwrap_or(0)),
            pci_address: pci.as_ref().map(|pci| pci.bus_id.clone()),
            vram_total_bytes: memory.as_ref().map(|memory| memory.total),
            vram_free_bytes: memory.as_ref().map(|memory| memory.free),
            shared_memory_bytes: None,
            uuid: device.uuid().ok(),
            driver_version: driver_version.clone(),
            driver_raw_version: None,
            driver_date: None,
            max_cuda: max_cuda.clone(),
            cuda_cc: capability.map(|cc| format!("{}.{}", cc.major, cc.minor)),
            pcie_gen_current: device.current_pcie_link_gen().ok(),
            pcie_gen_max: device.max_pcie_link_gen().ok(),
            pcie_width_current: device.current_pcie_link_width().ok(),
            pcie_width_max: device.max_pcie_link_width().ok(),
            power_limit_watts: device
                .enforced_power_limit()
                .ok()
                .map(|milliwatts| milliwatts / 1_000),
            drives_display: device.is_display_active().ok(),
            removable: None,
            // A partition of a datacentre device reports itself as one; reading that needs the
            // library's own partition interface, which is M4 (spec F02, D-F02-32).
            partitioned: None,
            links,
            compute_mode: device.compute_mode().ok().map(|mode| match mode {
                nvml_wrapper::enum_wrappers::device::ComputeMode::Default => {
                    fire_types::ComputeMode::Default
                }
                nvml_wrapper::enum_wrappers::device::ComputeMode::ExclusiveThread => {
                    fire_types::ComputeMode::ExclusiveThread
                }
                nvml_wrapper::enum_wrappers::device::ComputeMode::Prohibited => {
                    fire_types::ComputeMode::Prohibited
                }
                nvml_wrapper::enum_wrappers::device::ComputeMode::ExclusiveProcess => {
                    fire_types::ComputeMode::ExclusiveProcess
                }
            }),
            // A card that cannot be split answers "not supported": it is not split, a fact.
            mig_enabled: match &mig {
                Ok(mode) => Some(mode.current != 0),
                Err(NvmlError::NotSupported) => Some(false),
                Err(_) => None,
            },
            mig_pending: match &mig {
                Ok(mode) => Some(mode.pending != 0),
                Err(NvmlError::NotSupported) => Some(false),
                Err(_) => None,
            },
            processes: processes(&device),
            source: Source::Api,
            listed_by: std::collections::BTreeSet::from([Backend::Cuda]),
            ..Adapter::default()
        });
    }
    // A link's far end can be a switch rather than a card; only the cards are peers.
    let cards: Vec<String> = adapters
        .iter()
        .filter_map(|adapter| adapter.pci_address.as_deref())
        .map(crate::gpu::normalise_pci_address)
        .collect();
    for adapter in &mut adapters {
        if let Some(links) = adapter.links.as_mut() {
            links.retain(|link| {
                cards
                    .iter()
                    .any(|card| link.peer.as_str() == DeviceId::gpu_pci(card).as_str())
            });
        }
    }
    Reading {
        adapters,
        warning: None,
        missing: (count == 0).then_some(UnknownReason::NotApplicable),
    }
}

/// The processes using a device, compute and graphics together, each once with the most memory
/// either list gives it, and named by the system (spec F02, D-F02-50). `None` when either list
/// could not be read: a partial list would read as "these and no others".
fn processes(device: &nvml_wrapper::Device<'_>) -> Option<Vec<fire_types::GpuProcess>> {
    let compute = device.running_compute_processes().ok()?;
    let graphics = device.running_graphics_processes().ok()?;
    Some(crate::gpu::merge_processes(
        compute.into_iter().chain(graphics).map(|process| {
            let used = match process.used_gpu_memory {
                nvml_wrapper::enums::device::UsedGpuMemory::Used(bytes) => Some(bytes),
                nvml_wrapper::enums::device::UsedGpuMemory::Unavailable => None,
            };
            (process.pid, used)
        }),
        crate::os::process_name,
    ))
}

/// The most links a device has, as the library numbers them.
const NVLINK_MAX_LINKS: u32 = 18;

/// A device's active `NVLink` links, one entry per peer with the count of links to it (spec F02,
/// D-F02-44). A device without `NVLink` answers "not supported", which is a fact: no links.
fn nvlinks(device: &nvml_wrapper::Device<'_>) -> Option<Vec<GpuLink>> {
    let mut links: Vec<GpuLink> = Vec::new();
    let mut answered = false;
    for number in 0..NVLINK_MAX_LINKS {
        let link = device.link_wrapper_for(number);
        match link.is_active() {
            Ok(true) => {
                answered = true;
                let Ok(remote) = link.remote_pci_info() else {
                    continue;
                };
                let peer = DeviceId::gpu_pci(&crate::gpu::normalise_pci_address(&remote.bus_id));
                match links.iter_mut().find(|known| known.peer == peer) {
                    Some(known) => known.count += 1,
                    None => links.push(GpuLink {
                        peer,
                        kind: GpuLinkKind::Nvlink,
                        count: 1,
                    }),
                }
            }
            Ok(false) => answered = true,
            Err(NvmlError::NotSupported) => {
                answered = true;
                break;
            }
            Err(_) => {}
        }
    }
    answered.then_some(links)
}

/// Whether a device is being held below its clocks right now, where the library will say.
///
/// Reported as an observation; what to do about it is the knowledge base's decision.
pub fn thermal_warning(nvml: &Nvml, index: u32) -> Option<WarningCode> {
    let device = nvml.device_by_index(index).ok()?;
    let current = device.clock_info(Clock::SM).ok()?;
    let maximum = device.max_clock_info(Clock::SM).ok()?;
    (current * 2 < maximum).then_some(WarningCode::ThermalThrottling)
}

/// Merges a reading into the adapters the platform enumerated: a device the library knows
/// replaces the platform's entry for it, matched on the bus address or the device identifier.
pub fn merge(collector: &mut Collector, platform: Vec<Adapter>, reading: Reading) -> Vec<Adapter> {
    if let Some(code) = reading.warning {
        collector.warn(Warning::new(code));
    }
    if reading.adapters.is_empty() {
        if let Some(reason) = reading.missing {
            collector.unknown_detailed(
                "gpus[].driver.max_cuda",
                reason,
                "the NVIDIA management library did not describe any device on this machine",
            );
        }
        return platform;
    }

    let mut merged: Vec<Adapter> = Vec::new();
    let mut taken = vec![false; reading.adapters.len()];
    for adapter in platform {
        let found = reading
            .adapters
            .iter()
            .position(|device| same_device(device, &adapter));
        match found {
            Some(index) if !taken[index] => {
                taken[index] = true;
                merged.push(with_platform_extras(
                    reading.adapters[index].clone(),
                    &adapter,
                ));
            }
            _ => merged.push(adapter),
        }
    }
    for (index, device) in reading.adapters.into_iter().enumerate() {
        if !taken[index] {
            merged.push(device);
        }
    }
    merged
}

fn same_device(device: &Adapter, adapter: &Adapter) -> bool {
    if let (Some(left), Some(right)) = (&device.pci_address, &adapter.pci_address) {
        // The bus, device and function: the device-setup interface on Windows gives no segment,
        // so an address read there is written with domain `0000` (spec F02, D-F02-44).
        let bus = |address: &str| {
            let address = crate::gpu::normalise_pci_address(address);
            address
                .split_once(':')
                .map_or(address.clone(), |(_, rest)| rest.to_owned())
        };
        return bus(left) == bus(right);
    }
    adapter.vendor == GpuVendor::Nvidia
        && device.pci_device_id.is_some()
        && device.pci_device_id == adapter.pci_device_id
}

/// The library's facts, plus the few the platform knows and it does not.
fn with_platform_extras(mut device: Adapter, platform: &Adapter) -> Adapter {
    device
        .driver_raw_version
        .clone_from(&platform.driver_raw_version);
    device.driver_date.clone_from(&platform.driver_date);
    device.removable = device.removable.or(platform.removable);
    device.luid = device.luid.or(platform.luid);
    device.kernel_module = device
        .kernel_module
        .clone()
        .or_else(|| platform.kernel_module.clone());
    device.shared_memory_bytes = device.shared_memory_bytes.or(platform.shared_memory_bytes);
    if device.name.is_none() {
        device.name.clone_from(&platform.name);
    }
    device
}

#[cfg(test)]
mod tests {
    use super::*;

    fn device(address: &str) -> Adapter {
        Adapter {
            vendor: GpuVendor::Nvidia,
            pci_address: Some(address.to_owned()),
            pci_device_id: Some(0x25ab),
            vram_total_bytes: Some(4_294_967_296),
            source: Source::Api,
            listed_by: std::collections::BTreeSet::from([Backend::Cuda]),
            ..Adapter::default()
        }
    }

    #[test]
    fn the_library_wins_over_the_platform_and_keeps_what_only_the_platform_knows() {
        let platform = Adapter {
            vendor: GpuVendor::Nvidia,
            pci_address: Some("0000:01:00.0".to_owned()),
            pci_device_id: Some(0x25ab),
            vram_total_bytes: Some(4_293_918_720),
            driver_raw_version: Some("31.0.15.3713".to_owned()),
            driver_date: Some("2023-08-14".to_owned()),
            source: Source::Registry,
            ..Adapter::default()
        };
        let reading = Reading {
            adapters: vec![device("00000000:01:00.0")],
            warning: None,
            missing: None,
        };
        let mut collector = Collector::new();
        let merged = merge(&mut collector, vec![platform], reading);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].vram_total_bytes, Some(4_294_967_296));
        assert_eq!(
            merged[0].driver_raw_version.as_deref(),
            Some("31.0.15.3713")
        );
        assert_eq!(merged[0].driver_date.as_deref(), Some("2023-08-14"));
        assert!(merged[0].listed_by.contains(&Backend::Cuda));
    }

    #[test]
    fn an_adapter_the_library_does_not_know_is_kept_as_it_is() {
        let other = Adapter {
            vendor: GpuVendor::Intel,
            pci_address: Some("0000:00:02.0".to_owned()),
            source: Source::Registry,
            ..Adapter::default()
        };
        let mut collector = Collector::new();
        let merged = merge(
            &mut collector,
            vec![other],
            Reading {
                adapters: vec![device("00000000:01:00.0")],
                warning: None,
                missing: None,
            },
        );
        assert_eq!(merged.len(), 2);
        assert_eq!(merged[0].vendor, GpuVendor::Intel);
        assert!(!merged[0].listed_by.contains(&Backend::Cuda));
    }

    #[test]
    fn an_absent_library_leaves_the_platform_list_alone_and_says_why() {
        let platform = vec![Adapter {
            vendor: GpuVendor::Nvidia,
            source: Source::Registry,
            ..Adapter::default()
        }];
        let mut collector = Collector::new();
        let merged = merge(
            &mut collector,
            platform,
            Reading {
                adapters: Vec::new(),
                warning: None,
                missing: Some(UnknownReason::LibraryAbsent),
            },
        );
        assert_eq!(merged.len(), 1);
        let (unknown, _) = collector.finish();
        assert_eq!(unknown[0].reason, UnknownReason::LibraryAbsent);
    }

    #[test]
    fn the_library_is_looked_for_where_its_driver_installs_it() {
        let places = places();
        if !cfg!(windows) {
            assert_eq!(places, [PathBuf::from("libnvidia-ml.so.1")]);
            return;
        }
        // Whole paths: a bare name would be looked for along the search path too.
        assert_eq!(places.len(), 2, "{places:?}");
        assert!(places.iter().all(|place| place.is_absolute()), "{places:?}");
        let ends = |place: &PathBuf, end: &str| {
            let place = place.to_string_lossy().to_lowercase();
            place.ends_with(end)
        };
        assert!(ends(&places[0], r"\system32\nvml.dll"), "{places:?}");
        assert!(
            ends(&places[1], r"\nvidia corporation\nvsmi\nvml.dll"),
            "{places:?}"
        );
    }

    #[test]
    fn reading_this_machine_never_fails() {
        let reading = read();
        assert!(reading.adapters.is_empty() || reading.missing.is_none());
    }
}
