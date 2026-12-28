// SPDX-License-Identifier: Apache-2.0
//! Parsing what Windows answers about itself (spec F02, D-F02-45 and D-F02-47).
//!
//! The values are read on Windows by [`crate::os::windows`]; the mapping of them is here, so it
//! compiles and is tested on every platform. The identifiers mapped below are the operating
//! system's own names for its power schemes and power modes — its vocabulary, like a PCI vendor
//! id — not a table of devices.

use std::collections::BTreeMap;

use fire_types::facts::UnknownReason;
use fire_types::{
    CpuIsa, CpuVendor, DriverPackaging, DriverProvider, GpuVendor, MemoryPressure, PowerPlan,
    SmartAppControl, UserModeIntegrity,
};

/// The system's own judgement of memory, from its two memory notifications (spec F02,
/// D-F02-61): the high-memory one signalled is `normal`, the low-memory one `critical`, and
/// neither `warning`. Both at once cannot happen; it is read as the low one.
pub const fn memory_pressure(low: bool, high: bool) -> MemoryPressure {
    match (low, high) {
        (true, _) => MemoryPressure::Critical,
        (false, true) => MemoryPressure::Normal,
        (false, false) => MemoryPressure::Warning,
    }
}

/// The power scheme a registry identifier names, where it is one Windows ships.
fn scheme(identifier: &str) -> Option<PowerPlan> {
    Some(match identifier.trim().to_ascii_lowercase().as_str() {
        "a1841308-3541-4fab-bc81-f71556f20b4a" => PowerPlan::PowerSaver,
        "381b4222-f694-41f0-9685-ff5bb260df2e" => PowerPlan::Balanced,
        // High performance, and the workstation edition's ultimate performance.
        "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c" | "e9a42b02-d5df-448d-aa00-03f14749eb61" => {
            PowerPlan::Performance
        }
        _ => return None,
    })
}

/// The power mode an overlay identifier names: the position of the slider Windows 10 and 11 show.
fn overlay(identifier: &str) -> Option<PowerPlan> {
    Some(match identifier.trim().to_ascii_lowercase().as_str() {
        "961cc777-2547-4f9d-8174-7d86181b8a7a" => PowerPlan::PowerSaver,
        "00000000-0000-0000-0000-000000000000" => PowerPlan::Balanced,
        "ded574b5-45a0-4f42-8737-46345c09c238" => PowerPlan::Performance,
        _ => return None,
    })
}

/// The power plan in effect: the overlay for the current power source where it is one Windows
/// names, otherwise the active scheme; a scheme of the user's own is `other`.
pub fn power_plan(active_scheme: Option<&str>, active_overlay: Option<&str>) -> Option<PowerPlan> {
    if let Some(plan) = active_overlay.and_then(overlay) {
        return Some(plan);
    }
    let active = active_scheme?;
    Some(scheme(active).unwrap_or(PowerPlan::Other))
}

/// A PCI address from the bus number and the packed address the device-setup interface reports
/// for a PCI device (the device in the upper 16 bits, the function in the lower). The interface
/// gives no segment, so the domain is written as `0000`.
pub fn pci_address(bus: u32, address: u32) -> Option<String> {
    let device = address >> 16;
    let function = address & 0xffff;
    (bus <= 0xff && device <= 0x1f && function <= 0x7)
        .then(|| format!("0000:{bus:02x}:{device:02x}.{function:x}"))
}

/// Who made an accelerator, from its hardware identifier (`PCI\VEN_8086&DEV_7D1D…`,
/// `ACPI\VEN_QCOM&DEV_0D0A…`), and the word its device id uses.
pub fn accelerator_vendor(hardware_id: &str) -> (CpuVendor, &'static str) {
    let id = hardware_id.to_ascii_uppercase();
    let vendor = id.split("VEN_").nth(1).unwrap_or_default();
    if vendor.starts_with("8086") {
        (CpuVendor::Intel, "intel")
    } else if vendor.starts_with("1022") || vendor.starts_with("1002") {
        (CpuVendor::Amd, "amd")
    } else if vendor.starts_with("17CB") || vendor.starts_with("QCOM") {
        (CpuVendor::Qualcomm, "qualcomm")
    } else {
        (CpuVendor::Other, "other")
    }
}

/// Whether there is a route out, from the network-list interface's connectivity flags: traffic on a
/// subnet, a local network or the internet, over either IP version. Whether the internet answers
/// is the system's own probe's opinion, which a blocked check makes wrong, so it is not what this
/// fact says — the same meaning as a default route on Linux.
pub fn online_from_connectivity(flags: u32) -> bool {
    /// Subnet, local network and internet, for IPv4 and then IPv6.
    const ROUTED: u32 = 0x10 | 0x20 | 0x40 | 0x100 | 0x200 | 0x400;
    flags & ROUTED != 0
}

/// Whether a connection's cost flags say it is metered: a fixed or a variable cost is, an
/// unrestricted one is not, and no flags at all is not knowing.
pub fn metered_from_cost(cost: u32) -> Option<bool> {
    /// The connection costs nothing more as it is used.
    const UNRESTRICTED: u32 = 0x1;
    /// The connection has a data limit.
    const FIXED: u32 = 0x2;
    /// The connection is charged by use.
    const VARIABLE: u32 = 0x4;
    if cost & (UNRESTRICTED | FIXED | VARIABLE) == 0 {
        return None;
    }
    Some(cost & (FIXED | VARIABLE) != 0)
}

/// The processor-feature number of the 8-bit integer matrix instructions on ARM
/// (`PF_ARM_V82_I8MM_INSTRUCTIONS_AVAILABLE`), which Windows 11 24H2 and later answer.
pub const ARM_I8MM_FEATURE: u32 = 66;

/// The instruction-set answers Windows on ARM gives that may be trusted both ways (spec F02,
/// D-F02-47): the system's feature query covers `neon` and `dotprod` and nothing else this
/// document asks about, so for every other feature a "not reported" is not a "no".
pub const WINDOWS_ARM_ANSWERED_BOTH_WAYS: &[&str] = &["neon", "dotprod"];

/// Turns a `false` the platform could not mean into `None` for Windows on ARM: a feature the
/// query reports present stays `true`; one it does not cover becomes unknown rather than absent.
/// Returns the fields that became unknown.
pub fn windows_arm_gaps(isa: &mut CpuIsa) -> Vec<&'static str> {
    let mut unknown = Vec::new();
    for (name, slot) in [
        ("i8mm", &mut isa.i8mm),
        ("bf16", &mut isa.bf16),
        ("fp16", &mut isa.fp16),
        ("sve", &mut isa.sve),
        ("sve2", &mut isa.sve2),
    ] {
        if *slot == Some(false) {
            *slot = None;
            unknown.push(name);
        }
    }
    unknown
}

/// A registry value that is there and could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Unreadable;

/// What one registry read found: `Ok(None)` is "not there", a different answer from
/// [`Unreadable`].
pub type RegistryRead<T> = Result<Option<T>, Unreadable>;

/// The registry reads of spec F02 §14, behind a seam so that what they make of a machine is
/// tested on every system from recorded values (spec F02, A-F02-66, A-F02-68). Every key is under
/// the machine's hive.
pub trait WindowsRegistry {
    /// A string value.
    fn text(&self, key: &str, name: &str) -> RegistryRead<String>;
    /// A list-of-strings value, its empty strings left out.
    fn texts(&self, key: &str, name: &str) -> RegistryRead<Vec<String>>;
    /// A 32- or 64-bit number value.
    fn number(&self, key: &str, name: &str) -> RegistryRead<u64>;
}

/// One value written down for a test.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RecordedValue {
    /// A string.
    Text(String),
    /// A list of strings.
    Texts(Vec<String>),
    /// A number.
    Number(u64),
    /// There, and refused.
    Unreadable,
}

/// A registry written down: what each key holds, by name. A value that is not written down is
/// not there.
#[derive(Debug, Clone, Default)]
pub struct RecordedRegistry {
    values: BTreeMap<(String, String), RecordedValue>,
}

impl RecordedRegistry {
    /// The same registry with one more value.
    #[must_use]
    pub fn with(mut self, key: &str, name: &str, value: RecordedValue) -> Self {
        self.values
            .insert((key.to_ascii_lowercase(), name.to_ascii_lowercase()), value);
        self
    }

    fn get(&self, key: &str, name: &str) -> Option<&RecordedValue> {
        self.values
            .get(&(key.to_ascii_lowercase(), name.to_ascii_lowercase()))
    }
}

impl WindowsRegistry for RecordedRegistry {
    fn text(&self, key: &str, name: &str) -> RegistryRead<String> {
        match self.get(key, name) {
            None => Ok(None),
            Some(RecordedValue::Text(text)) => Ok(Some(text.clone())),
            Some(_) => Err(Unreadable),
        }
    }

    fn texts(&self, key: &str, name: &str) -> RegistryRead<Vec<String>> {
        match self.get(key, name) {
            None => Ok(None),
            Some(RecordedValue::Texts(texts)) => Ok(Some(texts.clone())),
            Some(_) => Err(Unreadable),
        }
    }

    fn number(&self, key: &str, name: &str) -> RegistryRead<u64> {
        match self.get(key, name) {
            None => Ok(None),
            Some(RecordedValue::Number(number)) => Ok(Some(*number)),
            Some(_) => Err(Unreadable),
        }
    }
}

/// Where Windows keeps one key per installed display driver.
pub const DISPLAY_CLASS: &str =
    r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}";
/// Where Windows keeps the Smart App Control setting.
pub const CODE_INTEGRITY_POLICY: &str = r"SYSTEM\CurrentControlSet\Control\CI\Policy";

/// One installed display driver, as the registry describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DisplayDriver {
    /// The version the system stores.
    pub version: Option<String>,
    /// The driver's date, in the profile's form.
    pub date: Option<String>,
    /// The adapter's memory as the driver states it.
    pub memory_bytes: Option<u64>,
    /// How the package is built, or why that is not known (spec F02, D-F02-78).
    pub packaging: Option<Result<DriverPackaging, UnknownReason>>,
    /// Who the package names as its provider, as written: compared by [`provider`] and dropped,
    /// never written into a profile.
    pub provider_name: Option<String>,
}

/// Every installed display driver, keyed on the device it matches.
///
/// The keys of the display class are numbered from `0000`; the walk stops after three in a row
/// that hold nothing, which is cheaper than enumerating the key and needs no handle.
pub fn display_drivers(registry: &impl WindowsRegistry) -> BTreeMap<(u16, u16), DisplayDriver> {
    let mut drivers = BTreeMap::new();
    let mut misses = 0;
    for index in 0..32u32 {
        let subkey = format!("{DISPLAY_CLASS}\\{index:04}");
        let Ok(Some(matching)) = registry.text(&subkey, "MatchingDeviceId") else {
            misses += 1;
            if misses >= 3 {
                break;
            }
            continue;
        };
        misses = 0;
        let Some(ids) = device_ids(&matching) else {
            continue;
        };
        drivers.entry(ids).or_insert_with(|| DisplayDriver {
            version: registry.text(&subkey, "DriverVersion").ok().flatten(),
            date: registry
                .text(&subkey, "DriverDate")
                .ok()
                .flatten()
                .as_deref()
                .and_then(iso_date),
            memory_bytes: registry
                .number(&subkey, "HardwareInformation.qwMemorySize")
                .ok()
                .flatten(),
            packaging: Some(match registry.texts(&subkey, "UserModeDriverName") {
                Ok(Some(names)) => packaging(&names),
                Ok(None) => Err(UnknownReason::ApiFailed),
                Err(Unreadable) => Err(UnknownReason::PermissionDenied),
            }),
            provider_name: registry.text(&subkey, "ProviderName").ok().flatten(),
        });
    }
    drivers
}

/// The vendor and device identifiers inside a hardware identifier such as
/// `pci\ven_10de&dev_25ab&subsys_…`.
pub fn device_ids(matching: &str) -> Option<(u16, u16)> {
    let text = matching.to_ascii_lowercase();
    let vendor = text.split("ven_").nth(1)?.get(..4)?.to_owned();
    let device = text.split("dev_").nth(1)?.get(..4)?.to_owned();
    Some((
        u16::try_from(crate::text::hex(&vendor)?).ok()?,
        u16::try_from(crate::text::hex(&device)?).ok()?,
    ))
}

/// A driver date as the registry writes it (`8-14-2023`) in the form the profile uses.
pub fn iso_date(date: &str) -> Option<String> {
    let mut parts = date.split(['-', '/']);
    let month: u32 = parts.next()?.trim().parse().ok()?;
    let day: u32 = parts.next()?.trim().parse().ok()?;
    let year: u32 = parts.next()?.trim().get(..4)?.parse().ok()?;
    (month <= 12 && day <= 31).then(|| format!("{year:04}-{month:02}-{day:02}"))
}

/// How a display driver package is built, from where its user-mode drivers are (spec F02,
/// D-F02-78): a DCH package runs them from the system's driver store and names each by its full
/// path there; a Standard package installs them into the system folder and names them alone. A
/// mixture cannot be told, and an empty list says nothing.
pub fn packaging(user_mode_drivers: &[String]) -> Result<DriverPackaging, UnknownReason> {
    let in_store = |name: &str| {
        name.to_ascii_lowercase()
            .replace('/', "\\")
            .contains(r"\driverstore\filerepository\")
    };
    let bare = |name: &str| !name.contains(['\\', '/', ':']);
    if user_mode_drivers.is_empty() {
        return Err(UnknownReason::ApiFailed);
    }
    if user_mode_drivers.iter().all(|name| in_store(name)) {
        Ok(DriverPackaging::Dch)
    } else if user_mode_drivers.iter().all(|name| bare(name)) {
        Ok(DriverPackaging::Standard)
    } else {
        Err(UnknownReason::ParseFailed)
    }
}

/// The names a graphics vendor's own driver packages carry as their provider: the vendor's own
/// names, as the probe already knows its PCI vendor ids (spec F02, D-F02-78).
const fn vendor_names(vendor: GpuVendor) -> &'static [&'static str] {
    match vendor {
        GpuVendor::Nvidia => &["nvidia"],
        GpuVendor::Amd => &["advanced micro devices", "amd", "ati technologies", "ati"],
        GpuVendor::Intel => &["intel"],
        GpuVendor::Qualcomm => &["qualcomm"],
        GpuVendor::Apple | GpuVendor::Other => &[],
    }
}

/// Who a driver package names as its provider (spec F02, D-F02-78): the card's vendor, the
/// system's own, the computer's maker (the firmware's manufacturer, compared by its first word),
/// or someone else. Neither name is kept.
pub fn provider(
    provider_name: &str,
    vendor: GpuVendor,
    maker_word: Option<&str>,
) -> DriverProvider {
    let folded = provider_name.trim().to_ascii_lowercase();
    let first = crate::os::smbios::maker_word(provider_name);
    let names_vendor = vendor_names(vendor).iter().any(|name| {
        folded == *name
            || folded.starts_with(&format!("{name} "))
            || folded.starts_with(&format!("{name},"))
            || folded.starts_with(&format!("{name}."))
    });
    if names_vendor {
        DriverProvider::CardMaker
    } else if first.as_deref() == Some("microsoft") {
        DriverProvider::Microsoft
    } else if first.is_some() && first.as_deref() == maker_word {
        DriverProvider::ComputerMaker
    } else {
        DriverProvider::Other
    }
}

/// The code-integrity option that says a policy covers programs (`winternl.h`).
pub const CODE_INTEGRITY_USER_MODE: u32 = 0x04;
/// The option that says that policy only logs.
pub const CODE_INTEGRITY_USER_MODE_AUDIT: u32 = 0x08;

/// Whether a policy covers programs, from the system's code-integrity options (spec F02,
/// D-F02-79). Every other option is ignored.
pub const fn user_mode_integrity(options: u32) -> UserModeIntegrity {
    match (
        options & CODE_INTEGRITY_USER_MODE != 0,
        options & CODE_INTEGRITY_USER_MODE_AUDIT != 0,
    ) {
        (true, true) => UserModeIntegrity::Audit,
        (true, false) => UserModeIntegrity::Enforced,
        // The audit option alone covers nothing.
        (false, _) => UserModeIntegrity::Off,
    }
}

/// The Smart App Control setting from the value the system keeps it in (spec F02, D-F02-79): no
/// value is a Windows without the setting.
pub const fn smart_app_control(value: RegistryRead<u64>) -> Result<SmartAppControl, UnknownReason> {
    match value {
        Ok(Some(0)) => Ok(SmartAppControl::Off),
        Ok(Some(1)) => Ok(SmartAppControl::On),
        Ok(Some(2)) => Ok(SmartAppControl::Evaluation),
        Ok(Some(_)) => Err(UnknownReason::ParseFailed),
        Ok(None) => Err(UnknownReason::NotApplicable),
        Err(Unreadable) => Err(UnknownReason::PermissionDenied),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const INTEL_KEY: &str =
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0000";
    const NVIDIA_KEY: &str =
        r"SYSTEM\CurrentControlSet\Control\Class\{4d36e968-e325-11ce-bfc1-08002be10318}\0001";

    fn texts(names: &[&str]) -> RecordedValue {
        RecordedValue::Texts(names.iter().map(|name| (*name).to_owned()).collect())
    }

    fn text(value: &str) -> RecordedValue {
        RecordedValue::Text(value.to_owned())
    }

    /// The development machine's Intel adapter as its registry holds it (2026-11-21), and an
    /// NVIDIA card with a DCH package beside it.
    fn two_drivers() -> RecordedRegistry {
        RecordedRegistry::default()
            .with(INTEL_KEY, "MatchingDeviceId", text("pci\\ven_8086&dev_0152&subsys_05771028"))
            .with(INTEL_KEY, "DriverVersion", text("10.18.10.5059"))
            .with(INTEL_KEY, "DriverDate", text("3-19-2018"))
            .with(INTEL_KEY, "ProviderName", text("Intel Corporation"))
            .with(
                INTEL_KEY,
                "UserModeDriverName",
                texts(&["igdumdim64.dll", "igd10iumd64.dll", "igd10iumd64.dll"]),
            )
            .with(NVIDIA_KEY, "MatchingDeviceId", text("PCI\\VEN_10DE&DEV_2782"))
            .with(NVIDIA_KEY, "DriverVersion", text("32.0.15.8070"))
            .with(NVIDIA_KEY, "ProviderName", text("NVIDIA"))
            .with(
                NVIDIA_KEY,
                "UserModeDriverName",
                texts(&[
                    r"C:\WINDOWS\System32\DriverStore\FileRepository\nv_dispi.inf_amd64_0123\nvldumdx.dll",
                    r"C:\WINDOWS\System32\DriverStore\FileRepository\nv_dispi.inf_amd64_0123\nvldumdx.dll",
                ]),
            )
            .with(NVIDIA_KEY, "HardwareInformation.qwMemorySize", RecordedValue::Number(12_884_901_888))
    }

    #[test]
    fn the_display_class_gives_each_drivers_packaging_and_provider() {
        // spec F02, A-F02-66.
        let drivers = display_drivers(&two_drivers());
        let intel = &drivers[&(0x8086, 0x0152)];
        assert_eq!(intel.version.as_deref(), Some("10.18.10.5059"));
        assert_eq!(intel.date.as_deref(), Some("2018-03-19"));
        assert_eq!(intel.packaging, Some(Ok(DriverPackaging::Standard)));
        assert_eq!(
            provider(
                intel.provider_name.as_deref().unwrap(),
                GpuVendor::Intel,
                Some("dell")
            ),
            DriverProvider::CardMaker
        );
        let nvidia = &drivers[&(0x10de, 0x2782)];
        assert_eq!(nvidia.packaging, Some(Ok(DriverPackaging::Dch)));
        assert_eq!(nvidia.memory_bytes, Some(12_884_901_888));
        assert_eq!(
            provider(
                nvidia.provider_name.as_deref().unwrap(),
                GpuVendor::Nvidia,
                None
            ),
            DriverProvider::CardMaker
        );
    }

    #[test]
    fn a_driver_without_its_values_says_why() {
        let registry = RecordedRegistry::default()
            .with(
                INTEL_KEY,
                "MatchingDeviceId",
                text("pci\\ven_8086&dev_0152"),
            )
            .with(
                NVIDIA_KEY,
                "MatchingDeviceId",
                text("pci\\ven_10de&dev_2782"),
            )
            .with(NVIDIA_KEY, "UserModeDriverName", RecordedValue::Unreadable);
        let drivers = display_drivers(&registry);
        assert_eq!(
            drivers[&(0x8086, 0x0152)].packaging,
            Some(Err(UnknownReason::ApiFailed))
        );
        assert_eq!(drivers[&(0x8086, 0x0152)].provider_name, None);
        assert_eq!(
            drivers[&(0x10de, 0x2782)].packaging,
            Some(Err(UnknownReason::PermissionDenied))
        );
    }

    #[test]
    fn packaging_is_where_the_user_mode_drivers_are() {
        let names = |list: &[&str]| {
            list.iter()
                .map(|name| (*name).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            packaging(&names(&[
                r"C:\Windows\System32\DriverStore\FileRepository\u0123.inf_amd64_x\B1\amdxx64.dll",
                "C:/Windows/System32/DriverStore/FileRepository/u0123.inf_amd64_x/B1/amdxc64.dll",
            ])),
            Ok(DriverPackaging::Dch)
        );
        assert_eq!(
            packaging(&names(&["nvldumdx.dll", "nvldumd.dll"])),
            Ok(DriverPackaging::Standard)
        );
        assert_eq!(
            packaging(&names(&[
                "igdumdim64.dll",
                r"C:\Windows\System32\DriverStore\FileRepository\iigd_dch.inf_amd64_x\igdumdim64.dll",
            ])),
            Err(UnknownReason::ParseFailed)
        );
        // A full path that is not in the store is not a DCH package, and not a Standard one.
        assert_eq!(
            packaging(&names(&[r"C:\Windows\System32\igdumdim64.dll"])),
            Err(UnknownReason::ParseFailed)
        );
        assert_eq!(packaging(&[]), Err(UnknownReason::ApiFailed));
    }

    #[test]
    fn the_provider_is_the_card_maker_the_system_the_computer_maker_or_another() {
        for (name, vendor) in [
            ("NVIDIA", GpuVendor::Nvidia),
            ("NVIDIA Corporation", GpuVendor::Nvidia),
            ("Advanced Micro Devices, Inc.", GpuVendor::Amd),
            ("AMD", GpuVendor::Amd),
            ("ATI Technologies Inc.", GpuVendor::Amd),
            ("Intel Corporation", GpuVendor::Intel),
            ("Qualcomm Technologies, Inc.", GpuVendor::Qualcomm),
        ] {
            assert_eq!(
                provider(name, vendor, Some("dell")),
                DriverProvider::CardMaker,
                "{name}"
            );
        }
        // Another vendor's name on this card is not this card's maker.
        assert_eq!(
            provider("NVIDIA", GpuVendor::Intel, None),
            DriverProvider::Other
        );
        // "Atinternal" is not ATI.
        assert_eq!(
            provider("Atinternal Ltd", GpuVendor::Amd, None),
            DriverProvider::Other
        );
        assert_eq!(
            provider("Microsoft", GpuVendor::Intel, None),
            DriverProvider::Microsoft
        );
        assert_eq!(
            provider("Dell", GpuVendor::Intel, Some("dell")),
            DriverProvider::ComputerMaker
        );
        assert_eq!(
            provider("LENOVO", GpuVendor::Amd, Some("lenovo")),
            DriverProvider::ComputerMaker
        );
        assert_eq!(
            provider("HP Inc.", GpuVendor::Nvidia, Some("hp")),
            DriverProvider::ComputerMaker
        );
        // A maker the firmware does not name, or no firmware name at all, is someone else.
        assert_eq!(
            provider("Dell", GpuVendor::Intel, Some("lenovo")),
            DriverProvider::Other
        );
        assert_eq!(
            provider("Dell", GpuVendor::Intel, None),
            DriverProvider::Other
        );
        assert_eq!(provider("", GpuVendor::Intel, None), DriverProvider::Other);
    }

    #[test]
    fn the_code_integrity_options_give_the_three_states() {
        // spec F02, A-F02-68: every combination of the two bits, the others ignored.
        assert_eq!(user_mode_integrity(0), UserModeIntegrity::Off);
        assert_eq!(user_mode_integrity(0x01 | 0x2000), UserModeIntegrity::Off);
        assert_eq!(user_mode_integrity(0x08), UserModeIntegrity::Off);
        assert_eq!(
            user_mode_integrity(0x01 | 0x04),
            UserModeIntegrity::Enforced
        );
        assert_eq!(
            user_mode_integrity(0x04 | 0x08 | 0x400),
            UserModeIntegrity::Audit
        );
    }

    #[test]
    fn the_smart_app_control_value_gives_the_three_settings_or_none() {
        assert_eq!(smart_app_control(Ok(Some(0))), Ok(SmartAppControl::Off));
        assert_eq!(smart_app_control(Ok(Some(1))), Ok(SmartAppControl::On));
        assert_eq!(
            smart_app_control(Ok(Some(2))),
            Ok(SmartAppControl::Evaluation)
        );
        assert_eq!(
            smart_app_control(Ok(Some(7))),
            Err(UnknownReason::ParseFailed)
        );
        assert_eq!(
            smart_app_control(Ok(None)),
            Err(UnknownReason::NotApplicable)
        );
        assert_eq!(
            smart_app_control(Err(Unreadable)),
            Err(UnknownReason::PermissionDenied)
        );
        let registry = RecordedRegistry::default().with(
            CODE_INTEGRITY_POLICY,
            "VerifiedAndReputablePolicyState",
            RecordedValue::Number(2),
        );
        assert_eq!(
            smart_app_control(
                registry.number(CODE_INTEGRITY_POLICY, "VerifiedAndReputablePolicyState")
            ),
            Ok(SmartAppControl::Evaluation)
        );
    }

    #[test]
    fn a_hardware_identifier_gives_the_two_bus_identifiers() {
        assert_eq!(
            device_ids(r"PCI\VEN_10DE&DEV_25AB&SUBSYS_8A161028&REV_A1"),
            Some((0x10de, 0x25ab))
        );
        assert_eq!(device_ids(r"pci\ven_8086&dev_a7a0"), Some((0x8086, 0xa7a0)));
        assert_eq!(device_ids("USB\\VID_17E9&PID_7000"), None);
    }

    #[test]
    fn a_driver_date_becomes_the_form_the_profile_uses() {
        assert_eq!(iso_date("8-14-2023").as_deref(), Some("2023-08-14"));
        assert_eq!(iso_date("12-21-2022").as_deref(), Some("2022-12-21"));
        assert_eq!(iso_date("nonsense"), None);
        assert_eq!(iso_date("99-99-2020"), None);
    }

    #[test]
    fn the_two_memory_notifications_give_the_three_levels() {
        assert_eq!(memory_pressure(false, true), MemoryPressure::Normal);
        assert_eq!(memory_pressure(false, false), MemoryPressure::Warning);
        assert_eq!(memory_pressure(true, false), MemoryPressure::Critical);
        assert_eq!(memory_pressure(true, true), MemoryPressure::Critical);
    }

    #[test]
    fn the_overlay_wins_over_the_scheme_where_windows_names_it() {
        let balanced = "381b4222-f694-41f0-9685-ff5bb260df2e";
        assert_eq!(power_plan(Some(balanced), None), Some(PowerPlan::Balanced));
        assert_eq!(
            power_plan(Some(balanced), Some("DED574B5-45A0-4F42-8737-46345C09C238")),
            Some(PowerPlan::Performance)
        );
        assert_eq!(
            power_plan(Some(balanced), Some("961cc777-2547-4f9d-8174-7d86181b8a7a")),
            Some(PowerPlan::PowerSaver)
        );
        // An overlay Windows does not name leaves the scheme in charge.
        assert_eq!(
            power_plan(Some(balanced), Some("3af9b8d9-7c97-431d-ad78-34a8bfea439f")),
            Some(PowerPlan::Balanced)
        );
        assert_eq!(
            power_plan(Some("8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c"), None),
            Some(PowerPlan::Performance)
        );
        assert_eq!(
            power_plan(Some("12345678-1234-1234-1234-123456789abc"), None),
            Some(PowerPlan::Other)
        );
        assert_eq!(power_plan(None, None), None);
    }

    #[test]
    fn a_bus_number_and_a_packed_address_make_a_pci_address() {
        assert_eq!(pci_address(1, 0).as_deref(), Some("0000:01:00.0"));
        assert_eq!(pci_address(0, 2 << 16).as_deref(), Some("0000:00:02.0"));
        assert_eq!(
            pci_address(0, (31 << 16) | 3).as_deref(),
            Some("0000:00:1f.3")
        );
        assert_eq!(pci_address(0, 40 << 16), None);
        assert_eq!(pci_address(300, 0), None);
    }

    #[test]
    fn a_local_network_is_a_route_out_and_no_traffic_is_not() {
        // A local network on IPv4 and no traffic on IPv6, as the development machine reports.
        assert!(online_from_connectivity(0x22));
        assert!(online_from_connectivity(0x40));
        assert!(!online_from_connectivity(0x1 | 0x2));
        assert!(!online_from_connectivity(0));
    }

    #[test]
    fn a_connection_is_metered_when_it_costs_by_use_or_has_a_limit() {
        assert_eq!(metered_from_cost(0x1), Some(false));
        assert_eq!(metered_from_cost(0x2), Some(true));
        assert_eq!(metered_from_cost(0x4 | 0x0001_0000), Some(true));
        assert_eq!(metered_from_cost(0), None);
    }

    #[test]
    fn an_accelerator_is_named_by_the_vendor_in_its_hardware_identifier() {
        assert_eq!(
            accelerator_vendor(r"PCI\VEN_8086&DEV_7D1D&SUBSYS_00000000&REV_04"),
            (CpuVendor::Intel, "intel")
        );
        assert_eq!(
            accelerator_vendor(r"PCI\VEN_1022&DEV_1502"),
            (CpuVendor::Amd, "amd")
        );
        assert_eq!(
            accelerator_vendor(r"ACPI\VEN_QCOM&DEV_0D0A"),
            (CpuVendor::Qualcomm, "qualcomm")
        );
        assert_eq!(
            accelerator_vendor("ROOT\\SOMETHING"),
            (CpuVendor::Other, "other")
        );
    }

    #[test]
    fn on_windows_on_arm_a_feature_not_reported_is_unknown_and_not_absent() {
        let mut isa = CpuIsa {
            neon: Some(true),
            dotprod: Some(false),
            i8mm: Some(false),
            bf16: Some(true),
            sve: Some(false),
            ..CpuIsa::default()
        };
        let unknown = windows_arm_gaps(&mut isa);
        assert_eq!(unknown, ["i8mm", "sve"]);
        assert_eq!(isa.i8mm, None);
        assert_eq!(isa.bf16, Some(true));
        // The two features the query answers both ways keep their answer.
        assert_eq!(isa.dotprod, Some(false));
        assert!(WINDOWS_ARM_ANSWERED_BOTH_WAYS.contains(&"dotprod"));
    }
}
