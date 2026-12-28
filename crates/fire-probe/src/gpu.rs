// SPDX-License-Identifier: Apache-2.0
//! Graphics processors: the adapter list, the vendor readers, and the assembly into `gpus[]`
//! (spec F02, D-F02-8, D-F02-14, D-F02-15 and D-F02-16).
//!
//! Each operating system reader produces [`Adapter`] values — what the platform's own enumeration
//! knows. This module gives each one a stable id, merges the vendor facts over it, decides which
//! backends enumerated it, and records a missing fact for everything still `null`.
//!
//! The adapter memory field of the Windows management interface is never read: it is 32 bits
//! wide, so it is wrong at and above 4 GiB and inexact below it (D-F02-15).

use std::collections::{BTreeMap, BTreeSet};

use fire_types::facts::{Confidence, Source, UnknownReason, Warning, WarningCode};
use fire_types::{
    BackendStatus, ComputeMode, DeviceId, GpuFacts, GpuKind, GpuLink, GpuMemoryHeap, GpuProcess,
    GpuVendor, OsFamily,
};

use crate::collect::{Collector, FactLog};

pub mod amd;
pub mod apple;
pub mod ffi;
pub mod level_zero;
pub mod nvidia_smi;
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub mod nvml;
pub mod one_pool;
pub mod usage;
pub mod vulkan;

/// A compute stack whose loader can list a device (spec F02, D-F02-16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Backend {
    /// NVIDIA's, through its management library.
    Cuda,
    /// AMD's, through its management library.
    Rocm,
    /// The cross-vendor interface, through its loader.
    Vulkan,
    /// Intel's, through Level Zero.
    Sycl,
    /// Apple's, through the framework.
    Metal,
}

/// Why a device a library did not list is not known to that library's backend: the reason, and a
/// sentence for a person. `None` for a backend nobody asked on this platform.
#[derive(Debug, Clone, Default)]
pub struct Libraries {
    /// NVIDIA's management library.
    pub cuda: Option<(UnknownReason, &'static str)>,
    /// The `ROCm` management library.
    pub rocm: Option<(UnknownReason, &'static str)>,
    /// The Vulkan loader.
    pub vulkan: Option<(UnknownReason, &'static str)>,
    /// The Level Zero loader.
    pub sycl: Option<(UnknownReason, &'static str)>,
    /// Metal.
    pub metal: Option<(UnknownReason, &'static str)>,
}

/// One adapter as the platform's own enumeration describes it, before ids, vendor facts and
/// backends are worked out.
#[derive(Debug, Clone)]
pub struct Adapter {
    /// Who made it.
    pub vendor: GpuVendor,
    /// Its marketing name. Display only.
    pub name: Option<String>,
    /// Discrete, integrated or virtual.
    pub kind: GpuKind,
    /// Its PCI vendor identifier.
    pub pci_vendor_id: Option<u16>,
    /// Its PCI device identifier.
    pub pci_device_id: Option<u16>,
    /// Its PCI address, where the platform gives one.
    pub pci_address: Option<String>,
    /// The adapter's locally unique id on Windows, which the cross-vendor loader reports too.
    pub luid: Option<[u8; 8]>,
    /// Its own memory.
    pub vram_total_bytes: Option<u64>,
    /// Its free memory right now.
    pub vram_free_bytes: Option<u64>,
    /// Main memory it may address.
    pub shared_memory_bytes: Option<u64>,
    /// The vendor's device identifier.
    pub uuid: Option<String>,
    /// The driver version as the vendor writes it.
    pub driver_version: Option<String>,
    /// The driver version as the operating system stores it.
    pub driver_raw_version: Option<String>,
    /// The driver's date.
    pub driver_date: Option<String>,
    /// The highest version of the vendor's compute stack the driver serves.
    pub max_cuda: Option<String>,
    /// The device's own version of the cross-vendor interface.
    pub vulkan_api: Option<String>,
    /// The kernel module that drives it, on Linux.
    pub kernel_module: Option<String>,
    /// How its driver package is built, on Windows (spec F02, D-F02-78).
    pub packaging: Option<fire_types::DriverPackaging>,
    /// Who its driver package names as its provider, on Windows (spec F02, D-F02-78).
    pub provider: Option<fire_types::DriverProvider>,
    /// The vendor's compute capability.
    pub cuda_cc: Option<String>,
    /// AMD's target name.
    pub amd_gfx: Option<String>,
    /// Apple's device family.
    pub metal_family: Option<String>,
    /// The vendor's own count of compute units.
    pub core_count: Option<u32>,
    /// Apple's graphics generation token.
    pub apple_generation: Option<String>,
    /// Apple's recommended working-set size.
    pub working_set_bytes: Option<u64>,
    /// The link generation in use.
    pub pcie_gen_current: Option<u32>,
    /// The highest link generation.
    pub pcie_gen_max: Option<u32>,
    /// The lane count in use.
    pub pcie_width_current: Option<u32>,
    /// The highest lane count.
    pub pcie_width_max: Option<u32>,
    /// The power limit the driver reports.
    pub power_limit_watts: Option<u32>,
    /// Whether it drives a display.
    pub drives_display: Option<bool>,
    /// Whether it can be unplugged.
    pub removable: Option<bool>,
    /// Whether this entry is a partition of a device rather than the whole of one.
    pub partitioned: Option<bool>,
    /// Its memory heaps; `None` when nothing that lists heaps described it.
    pub memory_heaps: Option<Vec<GpuMemoryHeap>>,
    /// Its direct links; `None` when nothing that knows them was asked.
    pub links: Option<Vec<GpuLink>>,
    /// The processes using it; `None` when nothing could see them, empty when none do.
    pub processes: Option<Vec<GpuProcess>>,
    /// Who may open a compute context on it.
    pub compute_mode: Option<ComputeMode>,
    /// Whether it is split into partitions now.
    pub mig_enabled: Option<bool>,
    /// Whether that changes at the next reset.
    pub mig_pending: Option<bool>,
    /// Its id in the Vulkan loader's list.
    pub vulkan_uuid: Option<[u8; 16]>,
    /// Where the memory and driver facts above came from, unless `vouched` says otherwise.
    pub source: Source,
    /// The fields a later reader filled, with where each came from (`kind`, `vram_free_bytes`,
    /// `driver.version`, …): a field is credited to the reader that wrote it.
    pub vouched: BTreeMap<&'static str, (Source, Confidence)>,
    /// Why a field a reader tried and could not fill is missing, where that is more precise than
    /// the default reason.
    pub missing: BTreeMap<&'static str, (UnknownReason, &'static str)>,
    /// The loaders that listed it, which decides each backend's status.
    pub listed_by: BTreeSet<Backend>,
}

impl Default for Adapter {
    fn default() -> Self {
        Self {
            vendor: GpuVendor::Other,
            name: None,
            kind: GpuKind::Unknown,
            pci_vendor_id: None,
            pci_device_id: None,
            pci_address: None,
            luid: None,
            vram_total_bytes: None,
            vram_free_bytes: None,
            shared_memory_bytes: None,
            uuid: None,
            driver_version: None,
            driver_raw_version: None,
            driver_date: None,
            max_cuda: None,
            vulkan_api: None,
            kernel_module: None,
            packaging: None,
            provider: None,
            cuda_cc: None,
            amd_gfx: None,
            metal_family: None,
            core_count: None,
            apple_generation: None,
            working_set_bytes: None,
            pcie_gen_current: None,
            pcie_gen_max: None,
            pcie_width_current: None,
            pcie_width_max: None,
            power_limit_watts: None,
            drives_display: None,
            removable: None,
            partitioned: None,
            memory_heaps: None,
            links: None,
            processes: None,
            compute_mode: None,
            mig_enabled: None,
            mig_pending: None,
            vulkan_uuid: None,
            // Nothing read it yet, and a value with nothing behind it is a guess by definition.
            source: Source::Guess,
            vouched: BTreeMap::new(),
            missing: BTreeMap::new(),
            listed_by: BTreeSet::new(),
        }
    }
}

impl Adapter {
    /// Credits one field to the reader that filled it.
    pub fn vouch(&mut self, field: &'static str, source: Source, confidence: Confidence) {
        self.vouched.insert(field, (source, confidence));
    }

    /// Says why one field could not be filled, more precisely than the default.
    pub fn miss(&mut self, field: &'static str, reason: UnknownReason, detail: &'static str) {
        self.missing.insert(field, (reason, detail));
    }
}

/// The vendor readers of one probe, started together so that the slowest of them bounds the wait
/// and not their sum (spec F02, D-F02-38).
#[cfg(any(target_os = "windows", target_os = "linux"))]
#[derive(Debug)]
pub struct Started {
    nvml: Option<crate::collect::Pending<nvml::Reading>>,
    vulkan: Option<crate::collect::Pending<Option<vulkan::Reading>>>,
    level_zero: Option<crate::collect::Pending<Option<level_zero::Reading>>>,
    #[cfg(target_os = "linux")]
    rocm: Option<crate::collect::Pending<amd::SmiReading>>,
    deadline: std::time::Instant,
}

/// What the vendor readers came to, once layered over the platform's adapters.
#[cfg(any(target_os = "windows", target_os = "linux"))]
#[derive(Debug)]
pub struct Finished {
    /// The adapters, with every vendor's facts on them.
    pub adapters: Vec<Adapter>,
    /// Why a device a library did not list is unknown to its backend.
    pub libraries: Libraries,
    /// What Level Zero listed, for the NPUs it names; `None` when it did not answer in time.
    pub level_zero: Option<level_zero::Reading>,
}

/// Starts every vendor reader this platform has, each on its own helper thread.
#[cfg(any(target_os = "windows", target_os = "linux"))]
pub fn start_vendor_readers(budget: std::time::Duration) -> Started {
    let deadline = std::time::Instant::now() + budget;
    // A reader's child is ended a little before the probe stops waiting for it, so that it is
    // never left behind a probe that has finished (spec F02, D-F02-57).
    let child_deadline = deadline
        .checked_sub(CHILD_EARLIER)
        .unwrap_or_else(std::time::Instant::now);
    Started {
        nvml: crate::collect::start(nvml::read),
        vulkan: crate::collect::start(move || crate::isolate::vulkan(child_deadline)),
        level_zero: crate::collect::start(move || crate::isolate::level_zero(child_deadline)),
        #[cfg(target_os = "linux")]
        rocm: crate::collect::start(ffi::rocm_smi::read),
        deadline,
    }
}

/// How long before the probe stops waiting a reader's child is ended.
#[cfg(any(target_os = "windows", target_os = "linux"))]
const CHILD_EARLIER: std::time::Duration = std::time::Duration::from_millis(100);

/// What the machine lists now of one kind of device identifier, each device's in the order its
/// runtime lists the devices, `None` for a device that offers none (spec F10, D-F10-63): the
/// UUIDs NVIDIA's management library lists, or each device's Vulkan UUID in the Vulkan loader's
/// list, read in a child as the probe reads it (D-F02-57). An error says why there is no list.
pub fn device_identifiers(
    identifier: fire_types::service::DeviceIdentifier,
    budget: std::time::Duration,
) -> Result<Vec<Option<String>>, String> {
    use fire_types::service::DeviceIdentifier;
    match identifier {
        DeviceIdentifier::Uuid => uuids(),
        DeviceIdentifier::VulkanIndex => {
            match crate::isolate::vulkan(std::time::Instant::now() + budget) {
                Some(vulkan::Reading::Listed(devices)) => Ok(devices
                    .iter()
                    .map(|device| device.uuid.as_ref().map(uuid_text))
                    .collect()),
                Some(vulkan::Reading::Absent) => {
                    Err("the Vulkan loader is not installed".to_owned())
                }
                Some(vulkan::Reading::Failed(why)) => Err(why),
                None => Err("the Vulkan loader did not answer in time".to_owned()),
            }
        }
        DeviceIdentifier::None => Err("the program exposes nothing to select by".to_owned()),
    }
}

/// The bus address of each device the list of `identifier` holds, in that list's order — `None`
/// for a device that reports none — within `budget` (spec F10, D-F10-85). Read for the Vulkan
/// loader's list only, in the same child process as [`device_identifiers`], from the bus
/// information the loader reports for each device; a start finds a card named by its bus
/// address there. Any other list is not read this way.
///
/// # Errors
///
/// Why the list could not be read, in a sentence.
pub fn device_bus_addresses(
    identifier: fire_types::service::DeviceIdentifier,
    budget: std::time::Duration,
) -> Result<Vec<Option<String>>, String> {
    use fire_types::service::DeviceIdentifier;
    if identifier != DeviceIdentifier::VulkanIndex {
        return Err(format!(
            "the bus addresses of the `{}` list are not read",
            identifier.as_str()
        ));
    }
    match crate::isolate::vulkan(std::time::Instant::now() + budget) {
        Some(vulkan::Reading::Listed(devices)) => Ok(devices
            .iter()
            .map(|device| device.pci_address.as_deref().map(normalise_pci_address))
            .collect()),
        Some(vulkan::Reading::Absent) => Err("the Vulkan loader is not installed".to_owned()),
        Some(vulkan::Reading::Failed(why)) => Err(why),
        None => Err("the Vulkan loader did not answer in time".to_owned()),
    }
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
fn uuids() -> Result<Vec<Option<String>>, String> {
    let reading = nvml::read();
    if reading.adapters.is_empty() {
        return Err("NVIDIA's management library lists no device".to_owned());
    }
    Ok(reading
        .adapters
        .into_iter()
        .map(|adapter| adapter.uuid)
        .collect())
}

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
fn uuids() -> Result<Vec<Option<String>>, String> {
    Err("no vendor library lists device UUIDs on this system".to_owned())
}

#[cfg(any(target_os = "windows", target_os = "linux"))]
impl Started {
    /// Waits for the vendor readers and layers what they said over the platform's adapters: the
    /// NVIDIA library first, because it is the authority for its own devices, then the
    /// cross-vendor loader, which only fills what is still empty, then Level Zero and the
    /// `ROCm` management library (spec F02, D-F02-40, D-F02-41).
    ///
    /// `addresses_are_ids` is whether a bus address the loader reports may become an adapter's
    /// address (spec F02, D-F02-39).
    pub fn finish(
        self,
        collector: &mut Collector,
        platform: Vec<Adapter>,
        ignored: &mut Vec<fire_types::IgnoredAdapter>,
        addresses_are_ids: bool,
    ) -> Finished {
        let mut libraries = Libraries::default();
        let late = |collector: &mut Collector, what: &'static str| {
            collector.warn(
                Warning::new(WarningCode::ProbeReaderTimedOut)
                    .with_detail(format!("the {what} did not answer in time")),
            );
            (
                UnknownReason::TimedOut,
                "the library did not answer in time",
            )
        };

        let nvml = self.nvml.and_then(|pending| pending.by(self.deadline));
        let mut adapters = if let Some(reading) = nvml {
            libraries.cuda = Some(match reading.missing {
                Some(reason) if reading.adapters.is_empty() => (
                    reason,
                    "the NVIDIA management library did not describe any device",
                ),
                _ => (
                    UnknownReason::ApiFailed,
                    "the NVIDIA management library lists no device for this adapter",
                ),
            });
            nvml::merge(collector, platform, reading)
        } else {
            libraries.cuda = Some(late(collector, "NVIDIA management library"));
            platform
        };

        // Only when the library route failed and the platform lists an NVIDIA device: its
        // command-line tool, from its fixed place (spec F02, D-F02-46).
        if adapters
            .iter()
            .any(|adapter| adapter.vendor == GpuVendor::Nvidia)
            && !adapters
                .iter()
                .any(|adapter| adapter.listed_by.contains(&Backend::Cuda))
            && let Some(place) = nvidia_smi::location()
        {
            let left = self
                .deadline
                .saturating_duration_since(std::time::Instant::now())
                .max(std::time::Duration::from_millis(1_000));
            match crate::tool::run(&place, nvidia_smi::QUERY, left) {
                crate::tool::Ran::Output(text) => {
                    nvidia_smi::apply(&mut adapters, &nvidia_smi::rows(&text));
                }
                crate::tool::Ran::Late => {
                    let _ = late(collector, "NVIDIA command-line tool");
                }
                crate::tool::Ran::Absent | crate::tool::Ran::Failed => {}
            }
        }

        if let Some(reading) = self
            .vulkan
            .and_then(|pending| pending.by(self.deadline))
            .flatten()
        {
            vulkan::merge(&mut adapters, ignored, &reading, addresses_are_ids);
            libraries.vulkan = Some(reading.unlisted());
        } else {
            libraries.vulkan = Some(late(collector, "Vulkan loader"));
        }

        let level_zero = self
            .level_zero
            .and_then(|pending| pending.by(self.deadline))
            .flatten();
        if let Some(reading) = &level_zero {
            level_zero::merge(&mut adapters, reading);
            libraries.sycl = Some(reading.unlisted());
        } else {
            libraries.sycl = Some(late(collector, "Level Zero loader"));
        }

        #[cfg(target_os = "linux")]
        if let Some(reading) = self.rocm.and_then(|pending| pending.by(self.deadline)) {
            amd::apply_smi(&mut adapters, &reading);
            libraries.rocm = Some(reading.unlisted());
        } else {
            libraries.rocm = Some(late(collector, "ROCm management library"));
        }
        #[cfg(windows)]
        {
            libraries.rocm = Some((
                UnknownReason::NotImplementedOnPlatform,
                "ROCm's management library is not asked on Windows",
            ));
        }
        if !ignored.is_empty() {
            collector.warn(
                Warning::new(WarningCode::DisplayAdapterIgnored).with_detail(format!(
                    "{} adapter(s) are not graphics processors",
                    ignored.len()
                )),
            );
        }
        Finished {
            adapters,
            libraries,
            level_zero,
        }
    }
}

/// Who made a device, from its PCI vendor identifier.
pub fn vendor_from_pci(vendor_id: u16) -> GpuVendor {
    match vendor_id {
        0x10de => GpuVendor::Nvidia,
        0x1002 | 0x1022 => GpuVendor::Amd,
        0x8086 => GpuVendor::Intel,
        0x106b => GpuVendor::Apple,
        0x5143 => GpuVendor::Qualcomm,
        _ => GpuVendor::Other,
    }
}

/// Whether a vendor can run inference at all, which is what decides if an adapter is a graphics
/// processor or a display adapter (spec F02, D-F02-14).
pub fn is_compute_vendor(vendor: GpuVendor) -> bool {
    !matches!(vendor, GpuVendor::Other)
}

/// A PCI address in the form the device id uses: `0000:01:00.0`.
///
/// Management libraries write the domain with eight characters; the rest of the world writes
/// four.
pub fn normalise_pci_address(address: &str) -> String {
    let address = address.trim().to_ascii_lowercase();
    let parts: Vec<&str> = address.split(':').collect();
    if parts.len() == 3 && parts[0].len() > 4 {
        let domain = &parts[0][parts[0].len() - 4..];
        return format!("{domain}:{}:{}", parts[1], parts[2]);
    }
    address
}

/// Turns the adapters into `gpus[]`: stable ids, the backend map, and one missing-fact entry per
/// field that is still `null`.
///
/// `libraries` says, per backend, why a device its loader did not list is not known to it.
#[allow(
    clippy::too_many_lines,
    reason = "one `put` per field of the document; splitting it would hide which field is which"
)]
pub fn assemble(
    collector: &mut Collector,
    adapters: Vec<Adapter>,
    libraries: &Libraries,
) -> Vec<GpuFacts> {
    let mut duplicates: BTreeMap<(u16, u16), u32> = BTreeMap::new();
    let mut gpus = Vec::with_capacity(adapters.len());
    let os = crate::os::family();

    for (index, adapter) in adapters.into_iter().enumerate() {
        let id = device_id(&adapter, &mut duplicates);
        let mut log = FactLog::new(format!("gpus[{index}]"));
        if id.is_counted() {
            log.warn(
                Warning::about(WarningCode::DeviceIdNotStable, id.clone()).with_detail(
                    "two adapters report the same vendor and device identifier and the platform \
                     gives no address, so the id counts them",
                ),
            );
        }
        if adapter.drives_display == Some(true) {
            log.warn(Warning::about(WarningCode::GpuDrivesDisplay, id.clone()));
        }
        if let (Some(current), Some(max)) = (adapter.pcie_gen_current, adapter.pcie_gen_max)
            && current < max
        {
            log.warn(Warning::about(WarningCode::PcieLinkBelowMax, id.clone()));
        }
        if let (Some(current), Some(max)) = (adapter.pcie_width_current, adapter.pcie_width_max)
            && current < max
        {
            log.warn(Warning::about(WarningCode::PcieLinkBelowMax, id.clone()));
        }

        let backends = backends(&adapter, libraries, &mut log);
        let mut gpu = GpuFacts {
            id,
            vendor: adapter.vendor,
            kind: adapter.kind,
            backends,
            ..GpuFacts::default()
        };
        log.got("id", Source::Derived, Confidence::High);
        log.got("vendor", adapter.source, Confidence::High);
        let (source, confidence) = adapter
            .vouched
            .get("kind")
            .copied()
            .unwrap_or((adapter.source, Confidence::Medium));
        log.got("kind", source, confidence);
        log.got("backends", Source::Derived, Confidence::Medium);

        let mut fields = Fields {
            log: &mut log,
            adapter: &adapter,
        };
        fields.put(
            "name",
            &mut gpu.name,
            adapter.name.clone(),
            Confidence::High,
            UnknownReason::ApiFailed,
        );
        fields.put(
            "pci.vendor_id",
            &mut gpu.pci.vendor_id,
            adapter.pci_vendor_id.map(|id| format!("{id:04x}")),
            Confidence::High,
            UnknownReason::ApiFailed,
        );
        fields.put(
            "pci.device_id",
            &mut gpu.pci.device_id,
            adapter.pci_device_id.map(|id| format!("{id:04x}")),
            Confidence::High,
            UnknownReason::ApiFailed,
        );
        fields.put(
            "pci.address",
            &mut gpu.pci.address,
            adapter.pci_address.as_deref().map(normalise_pci_address),
            Confidence::High,
            UnknownReason::NotImplementedOnPlatform,
        );
        fields.put(
            "vram_total_bytes",
            &mut gpu.vram_total_bytes,
            adapter.vram_total_bytes,
            Confidence::High,
            UnknownReason::NotImplementedOnPlatform,
        );
        fields.put(
            "vram_free_bytes",
            &mut gpu.vram_free_bytes,
            adapter.vram_free_bytes,
            Confidence::Medium,
            UnknownReason::NotImplementedOnPlatform,
        );
        fields.put(
            "shared_memory_bytes",
            &mut gpu.shared_memory_bytes,
            adapter.shared_memory_bytes,
            Confidence::Medium,
            UnknownReason::NotApplicable,
        );
        fields.put(
            "uuid",
            &mut gpu.uuid,
            adapter.uuid.clone(),
            Confidence::High,
            UnknownReason::NotImplementedOnPlatform,
        );
        fields.put(
            "driver.version",
            &mut gpu.driver.version,
            adapter.driver_version.clone(),
            Confidence::High,
            UnknownReason::NotImplementedOnPlatform,
        );
        fields.put(
            "driver.raw_version",
            &mut gpu.driver.raw_version,
            adapter.driver_raw_version.clone(),
            Confidence::High,
            UnknownReason::NotApplicable,
        );
        fields.put(
            "driver.date",
            &mut gpu.driver.date,
            adapter.driver_date.clone(),
            Confidence::Medium,
            UnknownReason::NotImplementedOnPlatform,
        );
        let nvidia = adapter.vendor == GpuVendor::Nvidia;
        let only = |vendor: GpuVendor, otherwise: UnknownReason| {
            if adapter.vendor == vendor {
                otherwise
            } else {
                UnknownReason::NotApplicable
            }
        };
        fields.put(
            "driver.max_cuda",
            &mut gpu.driver.max_cuda,
            adapter.max_cuda.clone(),
            Confidence::High,
            only(GpuVendor::Nvidia, UnknownReason::LibraryAbsent),
        );
        let vulkan_reason = libraries
            .vulkan
            .map_or(UnknownReason::NotImplementedOnPlatform, |(reason, _)| {
                reason
            });
        fields.put(
            "driver.vulkan_api",
            &mut gpu.driver.vulkan_api,
            adapter.vulkan_api.clone(),
            Confidence::High,
            vulkan_reason,
        );
        fields.put(
            "driver.kernel_module",
            &mut gpu.driver.kernel_module,
            adapter.kernel_module.clone(),
            Confidence::High,
            if cfg!(target_os = "linux") {
                UnknownReason::FileAbsent
            } else {
                UnknownReason::NotApplicable
            },
        );
        // A Windows driver package's packaging and provider (spec F02, D-F02-78): the registry
        // reader says why it has none; elsewhere there is no such package.
        let windows_only = if cfg!(windows) {
            UnknownReason::ApiFailed
        } else {
            UnknownReason::NotApplicable
        };
        fields.put(
            "driver.packaging",
            &mut gpu.driver.packaging,
            adapter.packaging,
            Confidence::Medium,
            windows_only,
        );
        fields.put(
            "driver.provider",
            &mut gpu.driver.provider,
            adapter.provider,
            Confidence::High,
            windows_only,
        );
        fields.put(
            "compute.cuda_cc",
            &mut gpu.compute.cuda_cc,
            adapter.cuda_cc.clone(),
            Confidence::High,
            only(GpuVendor::Nvidia, UnknownReason::LibraryAbsent),
        );
        fields.put(
            "compute.amd_gfx",
            &mut gpu.compute.amd_gfx,
            adapter.amd_gfx.clone(),
            Confidence::High,
            only(GpuVendor::Amd, UnknownReason::NotImplementedOnPlatform),
        );
        fields.put(
            "compute.metal_family",
            &mut gpu.compute.metal_family,
            adapter.metal_family.clone(),
            Confidence::High,
            only(GpuVendor::Apple, UnknownReason::NotImplementedOnPlatform),
        );
        fields.put(
            "compute.core_count",
            &mut gpu.compute.core_count,
            adapter.core_count,
            Confidence::High,
            UnknownReason::NotImplementedOnPlatform,
        );
        fields.put(
            "compute.apple_generation",
            &mut gpu.compute.apple_generation,
            adapter.apple_generation.clone(),
            Confidence::Medium,
            only(GpuVendor::Apple, UnknownReason::NotImplementedOnPlatform),
        );
        fields.put(
            "recommended_working_set_bytes",
            &mut gpu.recommended_working_set_bytes,
            adapter.working_set_bytes,
            Confidence::High,
            only(GpuVendor::Apple, UnknownReason::NotImplementedOnPlatform),
        );
        fields
            .log
            .missing("driver.model", UnknownReason::NotImplementedOnPlatform);
        let nvidia_library = || {
            if nvidia {
                libraries
                    .cuda
                    .map_or(UnknownReason::NotImplementedOnPlatform, |(reason, _)| {
                        reason
                    })
            } else {
                UnknownReason::NotApplicable
            }
        };
        fields.put(
            "compute_mode",
            &mut gpu.compute_mode,
            adapter.compute_mode,
            Confidence::High,
            nvidia_library(),
        );
        fields.put(
            "mig_enabled",
            &mut gpu.mig_enabled,
            adapter.mig_enabled,
            Confidence::High,
            nvidia_library(),
        );
        fields.put(
            "mig_pending",
            &mut gpu.mig_pending,
            adapter.mig_pending,
            Confidence::High,
            nvidia_library(),
        );
        fields.put(
            "luid",
            &mut gpu.luid,
            adapter.luid.map(|luid| hex(&luid)),
            Confidence::High,
            if os == OsFamily::Windows {
                UnknownReason::ApiFailed
            } else {
                UnknownReason::NotApplicable
            },
        );
        fields.put(
            "vulkan_uuid",
            &mut gpu.vulkan_uuid,
            adapter.vulkan_uuid.map(|uuid| uuid_text(&uuid)),
            Confidence::High,
            vulkan_reason,
        );
        // Who uses it: `null` is "could not be seen", never "none" (spec F02, D-F02-50).
        fields.put(
            "processes",
            &mut gpu.processes,
            adapter.processes.clone(),
            Confidence::High,
            if nvidia {
                nvidia_library()
            } else {
                UnknownReason::NotImplementedOnPlatform
            },
        );
        for (field, slot, value) in [
            (
                "pcie.gen_current",
                &mut gpu.pcie.gen_current,
                adapter.pcie_gen_current,
            ),
            ("pcie.gen_max", &mut gpu.pcie.gen_max, adapter.pcie_gen_max),
            (
                "pcie.width_current",
                &mut gpu.pcie.width_current,
                adapter.pcie_width_current,
            ),
            (
                "pcie.width_max",
                &mut gpu.pcie.width_max,
                adapter.pcie_width_max,
            ),
        ] {
            fields.put(
                field,
                slot,
                value,
                Confidence::High,
                UnknownReason::NotImplementedOnPlatform,
            );
        }
        fields.put(
            "power_limit_watts",
            &mut gpu.power_limit_watts,
            adapter.power_limit_watts,
            Confidence::Medium,
            UnknownReason::ApiFailed,
        );
        fields.put(
            "drives_display",
            &mut gpu.drives_display,
            adapter.drives_display,
            Confidence::High,
            UnknownReason::NotImplementedOnPlatform,
        );
        fields.put(
            "removable",
            &mut gpu.removable,
            adapter.removable,
            Confidence::Medium,
            UnknownReason::NotImplementedOnPlatform,
        );
        fields.put(
            "partitioned",
            &mut gpu.partitioned,
            adapter.partitioned,
            Confidence::High,
            UnknownReason::NotImplementedOnPlatform,
        );

        // The lists: empty and said why when nothing that fills them was asked; otherwise a
        // fact, even when empty.
        if let Some(heaps) = &adapter.memory_heaps {
            fields.got("memory_heaps", Source::Api, Confidence::High);
            for (at, heap) in heaps.iter().enumerate() {
                for (field, value) in [
                    ("budget_bytes", heap.budget_bytes),
                    ("usage_bytes", heap.usage_bytes),
                ] {
                    if value.is_none() {
                        fields.log.missing_detailed(
                            &format!("memory_heaps[{at}].{field}"),
                            UnknownReason::ApiAbsent,
                            "the device does not offer the memory-budget extension",
                        );
                    }
                }
            }
            gpu.memory_heaps.clone_from(heaps);
        } else {
            let (reason, detail) = libraries.vulkan.unwrap_or((
                UnknownReason::NotImplementedOnPlatform,
                "the Vulkan loader is not asked on this platform",
            ));
            fields.missing("memory_heaps", reason, detail);
        }
        if let Some(links) = &adapter.links {
            fields.got("links", adapter.source, Confidence::High);
            gpu.links.clone_from(links);
        } else {
            let reason = if nvidia {
                libraries
                    .cuda
                    .map_or(UnknownReason::NotImplementedOnPlatform, |(reason, _)| {
                        reason
                    })
            } else {
                UnknownReason::NotImplementedOnPlatform
            };
            fields.missing("links", reason, "no reader of this device's links answered");
        }

        gpu.sources = collector.absorb(log);
        gpus.push(gpu);
    }

    gpus.sort_by(|left, right| left.id.cmp(&right.id));
    gpus
}

/// Writes one field of a device: its provenance — the reader that vouched for it, or the adapter's
/// own source — or the reason it is missing, the adapter's own where a reader gave one.
struct Fields<'a> {
    log: &'a mut FactLog,
    adapter: &'a Adapter,
}

impl Fields<'_> {
    fn put<T>(
        &mut self,
        field: &'static str,
        slot: &mut Option<T>,
        value: Option<T>,
        confidence: Confidence,
        missing: UnknownReason,
    ) {
        match value {
            Some(value) => {
                *slot = Some(value);
                let (source, confidence) = self
                    .adapter
                    .vouched
                    .get(field)
                    .copied()
                    .unwrap_or((self.adapter.source, confidence));
                self.log.got(field, source, confidence);
            }
            None => self.missing(field, missing, ""),
        }
    }

    fn got(&mut self, field: &str, source: Source, confidence: Confidence) {
        self.log.got(field, source, confidence);
    }

    fn missing(&mut self, field: &str, reason: UnknownReason, detail: &str) {
        match self.adapter.missing.get(field) {
            Some((reason, detail)) => self.log.missing_detailed(field, *reason, detail),
            None if detail.is_empty() => self.log.missing(field, reason),
            None => self.log.missing_detailed(field, reason, detail),
        }
    }
}

/// One entry per process id, with the most memory any listing gave it, named by `name`.
pub fn merge_processes(
    listed: impl IntoIterator<Item = (u32, Option<u64>)>,
    name: impl Fn(u32) -> Option<String>,
) -> Vec<GpuProcess> {
    let mut by_pid: BTreeMap<u32, Option<u64>> = BTreeMap::new();
    for (pid, used) in listed {
        let known = by_pid.entry(pid).or_insert(None);
        *known = match (*known, used) {
            (Some(left), Some(right)) => Some(left.max(right)),
            (left, right) => left.or(right),
        };
    }
    by_pid
        .into_iter()
        .map(|(pid, used_memory_bytes)| GpuProcess {
            pid,
            name: name(pid),
            used_memory_bytes,
        })
        .collect()
}

/// Bytes as lower-case hexadecimal, two characters each.
fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    bytes.iter().fold(String::new(), |mut text, byte| {
        let _ = write!(text, "{byte:02x}");
        text
    })
}

/// A sixteen-byte id in the usual `8-4-4-4-12` form.
fn uuid_text(uuid: &[u8; 16]) -> String {
    let text = hex(uuid);
    format!(
        "{}-{}-{}-{}-{}",
        &text[..8],
        &text[8..12],
        &text[12..16],
        &text[16..20],
        &text[20..]
    )
}

/// The stable id of one adapter, in the order of spec F02, D-F02-8.
pub(crate) fn device_id(adapter: &Adapter, duplicates: &mut BTreeMap<(u16, u16), u32>) -> DeviceId {
    if let Some(address) = &adapter.pci_address {
        return DeviceId::gpu_pci(&normalise_pci_address(address));
    }
    if let Some(uuid) = &adapter.uuid {
        return DeviceId::gpu_uuid(uuid);
    }
    let key = (
        adapter.pci_vendor_id.unwrap_or(0),
        adapter.pci_device_id.unwrap_or(0),
    );
    let seen = duplicates.entry(key).or_insert(0);
    let id = DeviceId::gpu_pci_id(key.0, key.1, *seen);
    *seen += 1;
    id
}

/// Which backends enumerated a device, and for each that did not, why.
///
/// `ok` means a loader is present and listed it. Whether a given engine build runs on it is a
/// knowledge-base gate over these facts and the driver version, never a conclusion here
/// (spec F02, D-F02-16). A backend that is `unknown` gets an entry in `unknown[]` saying why
/// (D-F02-4).
fn backends(
    adapter: &Adapter,
    libraries: &Libraries,
    log: &mut FactLog,
) -> fire_types::GpuBackends {
    use BackendStatus::{Missing, NotApplicable, Ok, Unknown};
    let vendor = adapter.vendor;
    let os = crate::os::family();
    // The machine-learning interface over the graphics interface has no loader the probe asks,
    // so on Windows it is `unknown` and says so.
    let directml = if os == OsFamily::Windows {
        log.missing_detailed(
            "backends.directml",
            UnknownReason::NotImplementedOnPlatform,
            "the machine-learning interface over the graphics interface is not asked",
        );
        Unknown
    } else {
        NotApplicable
    };
    let mut status = |backend: Backend,
                      field: &str,
                      applies: bool,
                      asked: Option<(UnknownReason, &'static str)>| {
        if !applies {
            return NotApplicable;
        }
        if adapter.listed_by.contains(&backend) {
            return Ok;
        }
        let (reason, detail) = asked.unwrap_or((
            UnknownReason::NotImplementedOnPlatform,
            "this backend's loader is not asked on this platform",
        ));
        // A loader that is not installed is an answer, which an install can change; only a
        // loader that could not be asked leaves the status unknown (spec F02, D-F02-16).
        if reason == UnknownReason::LibraryAbsent {
            return Missing;
        }
        log.missing_detailed(&format!("backends.{field}"), reason, detail);
        Unknown
    };
    fire_types::GpuBackends {
        cuda: status(
            Backend::Cuda,
            "cuda",
            vendor == GpuVendor::Nvidia,
            libraries.cuda,
        ),
        rocm: status(
            Backend::Rocm,
            "rocm",
            vendor == GpuVendor::Amd,
            libraries.rocm,
        ),
        vulkan: status(Backend::Vulkan, "vulkan", true, libraries.vulkan),
        sycl: status(
            Backend::Sycl,
            "sycl",
            vendor == GpuVendor::Intel,
            libraries.sycl,
        ),
        metal: status(
            Backend::Metal,
            "metal",
            vendor == GpuVendor::Apple && os == OsFamily::Macos,
            libraries.metal,
        ),
        directml,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nvidia() -> Adapter {
        Adapter {
            vendor: GpuVendor::Nvidia,
            name: Some("Example 3050".to_owned()),
            kind: GpuKind::Discrete,
            pci_vendor_id: Some(0x10de),
            pci_device_id: Some(0x25ab),
            pci_address: Some("00000000:01:00.0".to_owned()),
            vram_total_bytes: Some(4_294_967_296),
            listed_by: BTreeSet::from([Backend::Cuda]),
            source: Source::Api,
            ..Adapter::default()
        }
    }

    #[test]
    fn a_management_library_address_becomes_the_four_character_form() {
        assert_eq!(normalise_pci_address("00000000:01:00.0"), "0000:01:00.0");
        assert_eq!(normalise_pci_address("0000:01:00.0"), "0000:01:00.0");
        assert_eq!(normalise_pci_address("not an address"), "not an address");
    }

    #[test]
    fn an_address_gives_the_best_id_and_a_missing_one_counts() {
        let mut collector = Collector::new();
        let anonymous = Adapter {
            pci_address: None,
            vendor: GpuVendor::Intel,
            pci_vendor_id: Some(0x8086),
            pci_device_id: Some(0xa7a0),
            ..Adapter::default()
        };
        let gpus = assemble(
            &mut collector,
            vec![nvidia(), anonymous.clone(), anonymous],
            &Libraries::default(),
        );
        let ids: Vec<&str> = gpus.iter().map(|gpu| gpu.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "gpu:pci:0000:01:00.0",
                "gpu:pciid:8086:a7a0",
                "gpu:pciid:8086:a7a0#2"
            ]
        );
        let (_, warnings) = collector.finish();
        assert!(
            warnings
                .iter()
                .any(|warning| warning.code == WarningCode::DeviceIdNotStable)
        );
    }

    #[test]
    fn every_null_field_of_a_device_is_listed_as_missing() {
        let mut collector = Collector::new();
        let gpus = assemble(&mut collector, vec![nvidia()], &Libraries::default());
        let (unknown, _) = collector.finish();
        let json = serde_json::to_value(&gpus[0]).unwrap();
        let mut nulls = Vec::new();
        collect_nulls("gpus[0]", &json, &mut nulls);
        for path in &nulls {
            assert!(
                unknown.iter().any(|fact| &fact.fact == path),
                "{path} is null and not listed"
            );
        }
        assert_ne!(nulls.len(), 0);
    }

    fn collect_nulls(prefix: &str, value: &serde_json::Value, found: &mut Vec<String>) {
        match value {
            serde_json::Value::Null => found.push(prefix.to_owned()),
            serde_json::Value::Object(fields) => {
                for (name, field) in fields {
                    if name == "sources" {
                        continue;
                    }
                    collect_nulls(&format!("{prefix}.{name}"), field, found);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn the_compute_backend_is_unknown_without_the_vendors_library_and_never_a_judgement() {
        let mut without = nvidia();
        without.listed_by.clear();
        let mut collector = Collector::new();
        let gpus = assemble(
            &mut collector,
            vec![nvidia(), without],
            &Libraries::default(),
        );
        assert_eq!(gpus[0].backends.cuda, BackendStatus::Ok);
        assert_eq!(gpus[1].backends.cuda, BackendStatus::Unknown);
        assert_eq!(gpus[0].backends.rocm, BackendStatus::NotApplicable);
        assert_eq!(gpus[0].backends.vulkan, BackendStatus::Unknown);
    }

    #[test]
    fn a_loader_that_is_not_installed_is_missing_and_one_not_asked_is_unknown() {
        let libraries = Libraries {
            vulkan: Some((
                UnknownReason::LibraryAbsent,
                "the Vulkan loader is not installed",
            )),
            ..Libraries::default()
        };
        let mut collector = Collector::new();
        let gpus = assemble(&mut collector, vec![nvidia()], &libraries);
        assert_eq!(gpus[0].backends.vulkan, BackendStatus::Missing);
        let (unknown, _) = collector.finish();
        assert!(
            !unknown
                .iter()
                .any(|fact| fact.fact == "gpus[0].backends.vulkan")
        );

        let mut collector = Collector::new();
        let gpus = assemble(&mut collector, vec![nvidia()], &Libraries::default());
        assert_eq!(gpus[0].backends.vulkan, BackendStatus::Unknown);
        let (unknown, _) = collector.finish();
        assert!(
            unknown
                .iter()
                .any(|fact| fact.fact == "gpus[0].backends.vulkan")
        );
    }

    #[test]
    fn a_process_in_both_lists_is_one_entry_with_the_most_memory_either_gives() {
        let merged = merge_processes(
            [
                (42, Some(100)),
                (7, None),
                (42, Some(300)),
                (7, None),
                (9, Some(5)),
            ],
            |pid| (pid == 42).then(|| "engine".to_owned()),
        );
        assert_eq!(
            merged,
            vec![
                GpuProcess {
                    pid: 7,
                    name: None,
                    used_memory_bytes: None
                },
                GpuProcess {
                    pid: 9,
                    name: None,
                    used_memory_bytes: Some(5)
                },
                GpuProcess {
                    pid: 42,
                    name: Some("engine".to_owned()),
                    used_memory_bytes: Some(300)
                },
            ]
        );
    }

    #[test]
    fn processes_that_could_not_be_seen_are_null_and_none_is_an_empty_list() {
        let mut seen = nvidia();
        seen.processes = Some(Vec::new());
        let unseen = nvidia();
        let mut collector = Collector::new();
        let gpus = assemble(&mut collector, vec![seen, unseen], &Libraries::default());
        assert_eq!(gpus[0].processes, Some(Vec::new()));
        assert_eq!(gpus[1].processes, None);
        let (unknown, _) = collector.finish();
        assert!(unknown.iter().any(|fact| fact.fact == "gpus[1].processes"));
        assert!(!unknown.iter().any(|fact| fact.fact == "gpus[0].processes"));
    }

    #[test]
    fn the_mapping_ids_are_written_in_their_usual_forms() {
        assert_eq!(hex(&[0x01, 0xab, 0, 0xff]), "01ab00ff");
        assert_eq!(
            uuid_text(&[
                0x12, 0x34, 0x56, 0x78, 0x9a, 0xbc, 0xde, 0xf0, 0, 1, 2, 3, 4, 5, 6, 7
            ]),
            "12345678-9abc-def0-0001-020304050607"
        );
    }

    #[test]
    fn a_narrow_link_is_a_warning_and_not_a_verdict() {
        let mut adapter = nvidia();
        adapter.pcie_gen_current = Some(4);
        adapter.pcie_gen_max = Some(4);
        adapter.pcie_width_current = Some(4);
        adapter.pcie_width_max = Some(16);
        let mut collector = Collector::new();
        assemble(&mut collector, vec![adapter], &Libraries::default());
        let (_, warnings) = collector.finish();
        assert!(
            warnings
                .iter()
                .any(|warning| warning.code == WarningCode::PcieLinkBelowMax)
        );
    }

    #[test]
    fn vendors_are_read_from_the_bus_identifier() {
        assert_eq!(vendor_from_pci(0x10de), GpuVendor::Nvidia);
        assert_eq!(vendor_from_pci(0x1002), GpuVendor::Amd);
        assert_eq!(vendor_from_pci(0x8086), GpuVendor::Intel);
        assert_eq!(vendor_from_pci(0x1414), GpuVendor::Other);
        assert!(!is_compute_vendor(GpuVendor::Other));
        assert!(is_compute_vendor(GpuVendor::Apple));
    }
}
