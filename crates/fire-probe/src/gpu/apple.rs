// SPDX-License-Identifier: Apache-2.0
//! Apple: what Metal and the system's registry say about the graphics device of an Apple-silicon
//! Mac (spec F02, D-F02-42).
//!
//! Metal is loaded at run time (`gpu::ffi::metal`), never linked, so the macOS builds keep
//! cross-building from Linux. The graphics core count and generation are not in Metal's interface;
//! they are properties of the accelerator's entry in the I/O registry, read through the system's
//! own `ioreg`. The parsing here is tested on every platform.

use fire_types::facts::{Confidence, Source, UnknownReason};
use fire_types::{GpuKind, GpuVendor};

use crate::gpu::{Adapter, Backend};

/// What Metal said about the machine's devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MetalReading {
    /// The framework or the runtime is not where the system keeps it.
    Absent,
    /// It is there and gave no device; the text says which step failed.
    Failed(String),
    /// Every device, in the order the system lists them: at least one (spec F02, D-F02-62).
    Devices(Vec<MetalDevice>),
}

/// One Metal device, as plain values.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetalDevice {
    /// Its name. Display only.
    pub name: Option<String>,
    /// How much memory the system recommends one process keep on it at once.
    pub working_set_bytes: Option<u64>,
    /// Whether it shares main memory.
    pub unified: Option<bool>,
    /// Whether it is the low-power device of a Mac that has two.
    pub low_power: Option<bool>,
    /// Whether it can be unplugged: an external card.
    pub removable: Option<bool>,
    /// The highest Apple family it supports (`apple9`), or `mac2` for a Mac family only.
    pub family: Option<String>,
}

impl MetalReading {
    /// Why the device's Metal facts are missing, when they are.
    pub fn unlisted(&self) -> (UnknownReason, &'static str) {
        match self {
            Self::Absent => (
                UnknownReason::LibraryAbsent,
                "Metal is not where the system keeps it",
            ),
            Self::Failed(_) | Self::Devices(_) => {
                (UnknownReason::ApiFailed, "Metal gave no device")
            }
        }
    }
}

/// What the accelerator's registry entry says.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Registry {
    /// The graphics core count.
    pub core_count: Option<u32>,
    /// The generation token after the class name's prefix, lower-cased (`g14x`).
    pub generation: Option<String>,
}

/// The prefix every Apple graphics accelerator's class name starts with.
const CLASS_PREFIX: &str = "AGXAccelerator";

/// Reads `ioreg -r -c AGXAccelerator -d 1`: the entry's class name, and its `gpu-core-count`
/// property.
pub fn ioreg(text: &str) -> Registry {
    let core_count = text.lines().find_map(|line| {
        let (key, value) = line.split_once('=')?;
        (key.trim() == "\"gpu-core-count\"")
            .then(|| value.trim().parse::<u32>().ok())
            .flatten()
    });
    let generation = text.lines().find_map(|line| {
        let start = line.find(CLASS_PREFIX)? + CLASS_PREFIX.len();
        let token: String = line[start..]
            .chars()
            .take_while(char::is_ascii_alphanumeric)
            .collect();
        (!token.is_empty()).then(|| token.to_ascii_lowercase())
    });
    Registry {
        core_count,
        generation,
    }
}

/// The vendor of a Metal device, from the leading word of the name the system gives it, among
/// the vendors whose cards Macs have carried; `other` for anything else (D-F02-62).
fn vendor_of(name: Option<&str>) -> GpuVendor {
    let first = name
        .and_then(|name| name.split_whitespace().next())
        .unwrap_or_default()
        .trim_end_matches("(R)")
        .to_ascii_lowercase();
    match first.as_str() {
        "amd" | "radeon" => GpuVendor::Amd,
        "intel" => GpuVendor::Intel,
        "nvidia" => GpuVendor::Nvidia,
        "apple" => GpuVendor::Apple,
        _ => GpuVendor::Other,
    }
}

/// One adapter per Metal device of a Mac on x86-64 (spec F02, D-F02-62): its name, the vendor
/// the name gives, integrated when its memory is unified and discrete otherwise, whether it can
/// be unplugged, its working set, and its family. Such a device has no bus address or vendor id
/// here, so its id is the counted form.
pub fn adapters(devices: &[MetalDevice]) -> Vec<Adapter> {
    devices
        .iter()
        .map(|device| {
            let mut adapter = Adapter {
                vendor: vendor_of(device.name.as_deref()),
                name: device.name.clone(),
                kind: match device.unified {
                    Some(true) => GpuKind::Integrated,
                    Some(false) => GpuKind::Discrete,
                    None => GpuKind::Unknown,
                },
                removable: device.removable,
                working_set_bytes: device.working_set_bytes.filter(|bytes| *bytes > 0),
                metal_family: device.family.clone(),
                source: Source::Api,
                ..Adapter::default()
            };
            adapter.listed_by.insert(Backend::Metal);
            adapter.vouch("vendor", Source::Derived, Confidence::Medium);
            adapter.vouch("kind", Source::Api, Confidence::High);
            adapter.vouch("removable", Source::Api, Confidence::High);
            if adapter.working_set_bytes.is_some() {
                adapter.vouch(
                    "recommended_working_set_bytes",
                    Source::Api,
                    Confidence::High,
                );
            }
            if adapter.metal_family.is_some() {
                adapter.vouch("compute.metal_family", Source::Api, Confidence::High);
            }
            for field in ["compute.core_count", "compute.apple_generation"] {
                adapter.miss(
                    field,
                    UnknownReason::NotApplicable,
                    "the graphics core count and generation are Apple silicon's",
                );
            }
            adapter.miss(
                "processes",
                UnknownReason::ApiAbsent,
                "who uses a Mac's graphics device is read only through a framework",
            );
            adapter
        })
        .collect()
}

/// Puts Metal's reading and the registry's on the one Apple adapter.
pub fn apply(adapter: &mut Adapter, metal: &MetalReading, registry: Option<&Registry>) {
    // Who uses it is read only through a framework (spec F02, D-F02-60).
    adapter.miss(
        "processes",
        UnknownReason::ApiAbsent,
        "who uses a Mac's graphics device is read only through a framework",
    );
    match metal {
        // Apple silicon has one device; the first is the one.
        MetalReading::Devices(devices) if !devices.is_empty() => {
            let device = &devices[0];
            adapter.listed_by.insert(Backend::Metal);
            if let Some(family) = device.family.clone() {
                adapter.metal_family = Some(family);
                adapter.vouch("compute.metal_family", Source::Api, Confidence::High);
            }
            if let Some(bytes) = device.working_set_bytes.filter(|bytes| *bytes > 0) {
                adapter.working_set_bytes = Some(bytes);
                adapter.vouch(
                    "recommended_working_set_bytes",
                    Source::Api,
                    Confidence::High,
                );
            }
            // The chip's name is the processor's; the device's own name is the better label.
            if device.name.is_some() {
                adapter.name.clone_from(&device.name);
                adapter.vouch("name", Source::Api, Confidence::High);
            }
        }
        reading => {
            let (reason, detail) = reading.unlisted();
            adapter.miss("compute.metal_family", reason, detail);
            adapter.miss("recommended_working_set_bytes", reason, detail);
        }
    }
    match registry {
        Some(registry) => {
            if let Some(cores) = registry.core_count {
                adapter.core_count = Some(cores);
                adapter.vouch("compute.core_count", Source::Cli, Confidence::Medium);
            } else {
                adapter.miss(
                    "compute.core_count",
                    UnknownReason::ParseFailed,
                    "the accelerator's registry entry names no core count",
                );
            }
            if let Some(generation) = registry.generation.clone() {
                adapter.apple_generation = Some(generation);
                adapter.vouch("compute.apple_generation", Source::Cli, Confidence::Medium);
            } else {
                adapter.miss(
                    "compute.apple_generation",
                    UnknownReason::ParseFailed,
                    "the accelerator's registry entry has no class name the probe knows",
                );
            }
        }
        None => {
            for field in ["compute.core_count", "compute.apple_generation"] {
                adapter.miss(
                    field,
                    UnknownReason::ApiFailed,
                    "the system's registry tool did not answer",
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::GpuVendor;

    /// `ioreg`'s text for one accelerator entry, written from the tool's documented layout (an
    /// object line, then its properties as `"key" = value` lines). The figures are written for the
    /// test, not captured from a Mac.
    const IOREG: &str = r#"+-o AGXAcceleratorG14X  <class AGXAcceleratorG14X, id 0x100000abc, registered, matched, active, busy 0 (0 ms), retain 80>
    {
      "IOClass" = "AGXAcceleratorG14X"
      "gpu-core-count" = 19
      "IOProviderClass" = "AppleARMIODevice"
    }
"#;

    #[test]
    fn the_registry_entry_gives_the_core_count_and_the_generation() {
        let registry = ioreg(IOREG);
        assert_eq!(registry.core_count, Some(19));
        assert_eq!(registry.generation.as_deref(), Some("g14x"));
        assert_eq!(ioreg("nothing at all"), Registry::default());
    }

    fn apple() -> Adapter {
        Adapter {
            vendor: GpuVendor::Apple,
            name: Some("Apple M2 Pro".to_owned()),
            source: Source::Api,
            ..Adapter::default()
        }
    }

    #[test]
    fn metal_and_the_registry_land_on_the_apple_adapter() {
        let mut adapter = apple();
        let metal = MetalReading::Devices(vec![MetalDevice {
            name: Some("Apple M2 Pro".to_owned()),
            working_set_bytes: Some(22_906_503_168),
            unified: Some(true),
            low_power: Some(false),
            removable: Some(false),
            family: Some("apple8".to_owned()),
        }]);
        apply(&mut adapter, &metal, Some(&ioreg(IOREG)));
        assert!(adapter.listed_by.contains(&Backend::Metal));
        assert_eq!(adapter.metal_family.as_deref(), Some("apple8"));
        assert_eq!(adapter.working_set_bytes, Some(22_906_503_168));
        assert_eq!(adapter.core_count, Some(19));
        assert_eq!(adapter.apple_generation.as_deref(), Some("g14x"));
    }

    /// A Mac on x86-64 with an integrated and a discrete device (A-F02-53): a recorded reading,
    /// written for the test.
    #[test]
    fn every_metal_device_of_an_intel_mac_is_an_adapter() {
        let devices = vec![
            MetalDevice {
                name: Some("Intel(R) UHD Graphics 630".to_owned()),
                working_set_bytes: Some(1_610_612_736),
                unified: Some(true),
                low_power: Some(true),
                removable: Some(false),
                family: Some("mac2".to_owned()),
            },
            MetalDevice {
                name: Some("AMD Radeon Pro 5500M".to_owned()),
                working_set_bytes: Some(4_278_190_080),
                unified: Some(false),
                low_power: Some(false),
                removable: Some(false),
                family: Some("mac2".to_owned()),
            },
            MetalDevice {
                name: Some("Some Card".to_owned()),
                working_set_bytes: Some(0),
                unified: Some(false),
                low_power: Some(false),
                removable: Some(true),
                family: None,
            },
        ];
        let adapters = adapters(&devices);
        assert_eq!(adapters.len(), 3);
        assert_eq!(
            (adapters[0].vendor, adapters[0].kind),
            (GpuVendor::Intel, GpuKind::Integrated)
        );
        assert_eq!(
            (adapters[1].vendor, adapters[1].kind),
            (GpuVendor::Amd, GpuKind::Discrete)
        );
        assert_eq!(adapters[1].working_set_bytes, Some(4_278_190_080));
        assert_eq!(adapters[2].vendor, GpuVendor::Other);
        assert_eq!(adapters[2].removable, Some(true));
        assert_eq!(
            adapters[2].working_set_bytes, None,
            "nought is not a figure"
        );
        assert!(
            adapters
                .iter()
                .all(|a| a.listed_by.contains(&Backend::Metal))
        );
        assert_eq!(adapters[0].missing["processes"].0, UnknownReason::ApiAbsent);
        assert_eq!(vendor_of(Some("NVIDIA GeForce GT 750M")), GpuVendor::Nvidia);
        assert_eq!(vendor_of(None), GpuVendor::Other);
    }

    #[test]
    fn without_metal_or_the_registry_each_fact_says_why() {
        let mut adapter = apple();
        apply(&mut adapter, &MetalReading::Absent, None);
        assert!(adapter.listed_by.is_empty());
        assert_eq!(
            adapter.missing["compute.metal_family"].0,
            UnknownReason::LibraryAbsent
        );
        assert_eq!(
            adapter.missing["compute.core_count"].0,
            UnknownReason::ApiFailed
        );
    }
}
