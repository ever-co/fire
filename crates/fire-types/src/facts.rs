// SPDX-License-Identifier: Apache-2.0
//! Provenance, missing facts and coded warnings (spec F02, D-F02-3, D-F02-4 and D-F02-9).
//!
//! The machine profile is read from a dozen different interfaces, several of which lie, several of
//! which are absent, and none of which is available on every machine. So a fact is never worth
//! only its value: it is worth its value plus where that value came from, and a fact that could
//! not be read has to be visible rather than silently missing.
//!
//! The provenance sits *beside* the facts, in a per-block [`Provenance`] map, rather than wrapping
//! each value. A knowledge-base predicate then still reads `memory.total_bytes` and not
//! `memory.total_bytes.value` (knowledge-base design §3.3 fixes those fact roots).

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// Where a fact came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// An operating-system or vendor interface that was called directly.
    Api,
    /// A file under Linux's `/sys`.
    Sysfs,
    /// A file under Linux's `/proc`.
    Procfs,
    /// The Windows registry.
    Registry,
    /// A firmware table (SMBIOS), read without administrator rights.
    Firmware,
    /// A vendor command-line tool, parsed from its machine-readable output.
    Cli,
    /// One of the probe's own quick measurements.
    Measured,
    /// Computed from other facts in the same document; the field says from which.
    Derived,
    /// A table in the knowledge base.
    KbTable,
    /// A value that is probably right and has nothing better behind it.
    Guess,
}

/// How much a fact can be trusted.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    /// The interface is authoritative for this fact.
    High,
    /// The interface is right in the common case and known to be wrong in named ones.
    Medium,
    /// A heuristic, a fallback, or a measurement taken in bad conditions.
    Low,
}

/// Where one fact came from and how much it can be trusted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FactSource {
    /// Where the value came from.
    pub source: Source,
    /// How much it can be trusted.
    pub confidence: Confidence,
}

impl FactSource {
    /// A fact from `source`, trusted at `confidence`.
    pub const fn new(source: Source, confidence: Confidence) -> Self {
        Self { source, confidence }
    }
}

/// Field path (relative to the block it sits in) → where that field's value came from.
///
/// `gpus[0].sources["vram_total_bytes"]` describes `gpus[0].vram_total_bytes`.
pub type Provenance = BTreeMap<String, FactSource>;

/// Why a fact is `null`.
///
/// A sentence would be unusable for a knowledge-base predicate, so the reason is closed and the
/// free text goes in [`UnknownFact::detail`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnknownReason {
    /// This build of the probe cannot read the fact on this operating system yet.
    NotImplementedOnPlatform,
    /// The fact does not exist on this machine (a battery level with no battery).
    NotApplicable,
    /// Reading it would need administrator rights, which the probe never asks for.
    NeedsAdmin,
    /// The interface that carries the fact is not present.
    ApiAbsent,
    /// The interface is present and refused.
    ApiFailed,
    /// A vendor library could not be loaded.
    LibraryAbsent,
    /// A file that carries the fact does not exist.
    FileAbsent,
    /// A file or interface exists and this process may not read it.
    PermissionDenied,
    /// The bytes were read and could not be understood.
    ParseFailed,
    /// The reader hit its time budget.
    TimedOut,
    /// A measurement that only the full probe takes.
    NotMeasured,
    /// The measurement ran and did not produce a usable number.
    MeasurementFailed,
    /// Skipped because the machine is on battery.
    SkippedOnBattery,
    /// Skipped because the connection is metered.
    SkippedMetered,
    /// Skipped because the machine is offline.
    SkippedOffline,
    /// The vendor is not supported by this build yet.
    VendorNotSupportedYet,
}

/// One fact that is `null`, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UnknownFact {
    /// The dotted path of the field from the root of the document, `gpus[0].compute.cuda_cc`.
    pub fact: String,
    /// Why it is missing.
    pub reason: UnknownReason,
    /// Free text for a person. The only field of this record nothing may branch on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl UnknownFact {
    /// A missing fact with no further detail.
    pub fn new(fact: impl Into<String>, reason: UnknownReason) -> Self {
        Self {
            fact: fact.into(),
            reason,
            detail: None,
        }
    }

    /// A missing fact with a sentence for a person.
    pub fn detailed(
        fact: impl Into<String>,
        reason: UnknownReason,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            fact: fact.into(),
            reason,
            detail: Some(detail.into()),
        }
    }
}

/// Something the probe observed that a knowledge-base article may key on.
///
/// Not one of these says a value is too small, too old or insufficient: that is the knowledge
/// base's decision, over these facts (spec F02, D-F02-9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum WarningCode {
    /// The machine is not on mains power.
    OnBattery,
    /// A battery-saver or low-power mode is on.
    BatterySaverOn,
    /// The operating system or a driver reports a thermal limit in effect.
    ThermalThrottling,
    /// An adapter was left out of `gpus[]`; `ignored_adapters[]` says which and why.
    DisplayAdapterIgnored,
    /// A graphics processor also drives a display, so its free memory is reduced.
    GpuDrivesDisplay,
    /// The current link generation or width is below the device's maximum.
    PcieLinkBelowMax,
    /// A vendor's user space and kernel module are out of step.
    DriverLibraryMismatch,
    /// A vendor's kernel module is not loaded.
    DriverNotLoaded,
    /// A hypervisor is present. This is not "this is a virtual machine" (D-F02-13).
    HypervisorPresent,
    /// The firmware strings identify a virtual machine.
    InsideVm,
    /// The process is inside a container.
    InsideContainer,
    /// The process is inside a Windows Subsystem for Linux guest.
    InsideWsl,
    /// The process runs under instruction translation, so processor facts describe the emulated
    /// processor.
    RunningTranslated,
    /// A control-group limit is lower than the machine's memory.
    MemoryLimitedByCgroup,
    /// The measured memory bandwidth is below half the theoretical figure (architecture §5).
    MeasuredBandwidthBelowHalfTheoretical,
    /// A store in the scan specification exists and could not be read.
    ModelStoreUnreadable,
    /// The operating system reports the connection as metered.
    MeteredNetwork,
    /// There is no route to the network.
    Offline,
    /// A device id that counts duplicates was used, so it can move between captures (D-F02-8).
    DeviceIdNotStable,
    /// A fact reader hit its time budget; the detail names it.
    ProbeReaderTimedOut,
    /// The whole probe went over its budget.
    ProbeBudgetExceeded,
}

/// One coded warning, optionally about one device.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Warning {
    /// What was observed.
    pub code: WarningCode,
    /// The device it is about, where it is about one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<DeviceId>,
    /// Free text for a person. Nothing branches on it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl Warning {
    /// A warning about the machine.
    pub const fn new(code: WarningCode) -> Self {
        Self {
            code,
            device_id: None,
            detail: None,
        }
    }

    /// A warning about one device.
    pub fn about(code: WarningCode, device: DeviceId) -> Self {
        Self {
            code,
            device_id: Some(device),
            detail: None,
        }
    }

    /// The same warning with a sentence for a person.
    #[must_use]
    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }
}

/// A stable identifier for one device of the machine (spec F02, D-F02-8).
///
/// Never an enumeration index: the same device has different indices in different interfaces.
#[derive(
    Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(transparent)]
pub struct DeviceId(String);

impl DeviceId {
    /// The processor, as a compute device. There is exactly one.
    pub fn cpu() -> Self {
        Self("cpu".to_owned())
    }

    /// A graphics processor by its PCI address, `gpu:pci:0000:01:00.0`. The best form.
    pub fn gpu_pci(address: &str) -> Self {
        Self(format!("gpu:pci:{}", address.to_ascii_lowercase()))
    }

    /// A graphics processor by the device identifier its vendor reports.
    pub fn gpu_uuid(uuid: &str) -> Self {
        Self(format!("gpu:uuid:{}", uuid.to_ascii_lowercase()))
    }

    /// A graphics processor by its PCI vendor and device identifiers, with a counter when two
    /// adapters would otherwise collide. The counter is why [`WarningCode::DeviceIdNotStable`]
    /// exists.
    pub fn gpu_pci_id(vendor_id: u16, device_id: u16, duplicate: u32) -> Self {
        let base = format!("gpu:pciid:{vendor_id:04x}:{device_id:04x}");
        Self(if duplicate == 0 {
            base
        } else {
            format!("{base}#{}", duplicate + 1)
        })
    }

    /// An accelerator of one vendor, counted within that vendor.
    pub fn npu(vendor: &str, index: u32) -> Self {
        Self(format!("npu:{}:{index}", vendor.to_ascii_lowercase()))
    }

    /// A volume, by the mount point in the form the operating system reports it.
    pub fn storage(mount: &str) -> Self {
        Self(format!("storage:{mount}"))
    }

    /// The identifier as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether this identifier counts duplicates and can therefore move between captures.
    pub fn is_counted(&self) -> bool {
        self.0.contains('#')
    }
}

impl fmt::Display for DeviceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl From<&str> for DeviceId {
    fn from(id: &str) -> Self {
        Self(id.to_owned())
    }
}

impl From<DeviceId> for String {
    fn from(id: DeviceId) -> Self {
        id.0
    }
}

/// The name under which a block records provenance for a field.
///
/// A helper rather than a convention, so a reader cannot write `vram_total` where the field is
/// `vram_total_bytes` without the test of A-F02-1 noticing.
pub fn provenance_key(field: &str) -> Cow<'_, str> {
    Cow::Borrowed(field)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn sources_and_confidence_serialise_as_the_spec_writes_them() {
        let fact = FactSource::new(Source::KbTable, Confidence::Medium);
        assert_eq!(
            serde_json::to_value(fact).unwrap(),
            json!({ "source": "kb_table", "confidence": "medium" })
        );
        assert_eq!(
            serde_json::to_value(Source::Procfs).unwrap(),
            json!("procfs")
        );
    }

    #[test]
    fn a_warning_code_is_upper_case_and_closed() {
        assert_eq!(
            serde_json::to_value(WarningCode::MeasuredBandwidthBelowHalfTheoretical).unwrap(),
            json!("MEASURED_BANDWIDTH_BELOW_HALF_THEORETICAL")
        );
        assert!(serde_json::from_value::<WarningCode>(json!("NOT_A_CODE")).is_err());
    }

    #[test]
    fn an_unknown_reason_is_closed() {
        assert_eq!(
            serde_json::to_value(UnknownReason::NeedsAdmin).unwrap(),
            json!("needs_admin")
        );
        assert!(serde_json::from_value::<UnknownReason>(json!("because")).is_err());
    }

    #[test]
    fn an_unknown_fact_without_detail_has_no_detail_field() {
        let fact = UnknownFact::new("memory.kind", UnknownReason::NeedsAdmin);
        assert_eq!(
            serde_json::to_value(&fact).unwrap(),
            json!({ "fact": "memory.kind", "reason": "needs_admin" })
        );
    }

    #[test]
    fn device_ids_take_the_forms_of_the_spec() {
        assert_eq!(DeviceId::cpu().as_str(), "cpu");
        assert_eq!(
            DeviceId::gpu_pci("0000:01:00.0").as_str(),
            "gpu:pci:0000:01:00.0"
        );
        assert_eq!(
            DeviceId::gpu_pci_id(0x10de, 0x25ab, 0).as_str(),
            "gpu:pciid:10de:25ab"
        );
        assert_eq!(
            DeviceId::gpu_pci_id(0x10de, 0x25ab, 1).as_str(),
            "gpu:pciid:10de:25ab#2"
        );
        assert_eq!(DeviceId::npu("intel", 0).as_str(), "npu:intel:0");
        assert_eq!(DeviceId::storage("C:").as_str(), "storage:C:");
    }

    #[test]
    fn only_a_counted_device_id_is_unstable() {
        assert!(!DeviceId::gpu_pci("0000:01:00.0").is_counted());
        assert!(!DeviceId::gpu_pci_id(0x10de, 0x25ab, 0).is_counted());
        assert!(DeviceId::gpu_pci_id(0x10de, 0x25ab, 1).is_counted());
    }

    #[test]
    fn a_device_id_is_one_json_string() {
        let id = DeviceId::gpu_pci("0000:01:00.0");
        assert_eq!(
            serde_json::to_string(&id).unwrap(),
            "\"gpu:pci:0000:01:00.0\""
        );
        assert_eq!(
            serde_json::from_str::<DeviceId>("\"gpu:pci:0000:01:00.0\"").unwrap(),
            id
        );
    }

    #[test]
    fn provenance_is_a_plain_map_from_field_name() {
        let mut provenance = Provenance::new();
        provenance.insert(
            provenance_key("total_bytes").into_owned(),
            FactSource::new(Source::Api, Confidence::High),
        );
        assert_eq!(
            serde_json::to_value(&provenance).unwrap(),
            json!({ "total_bytes": { "source": "api", "confidence": "high" } })
        );
    }
}

/// Whether two readings of a boot's identity (spec F02, D-F02-54) are of the same boot: two
/// times within ten seconds of each other are, because a boot time worked out from the time
/// since the start moves by a second between two readings and no machine restarts in ten; and
/// anything else is compared as text.
pub fn same_boot(a: &str, b: &str) -> bool {
    match (a.parse::<crate::Timestamp>(), b.parse::<crate::Timestamp>()) {
        (Ok(a), Ok(b)) => (a.unix_millis() - b.unix_millis()).abs() <= 10_000,
        _ => a == b,
    }
}

#[cfg(test)]
mod boot_tests {
    use super::same_boot;

    #[test]
    fn a_boot_is_the_same_within_ten_seconds_and_text_is_compared_exactly() {
        let at = "2026-11-15T08:00:00.000Z";
        assert!(same_boot(at, "2026-11-15T08:00:09.000Z"));
        assert!(same_boot("2026-11-15T08:00:09.000Z", at));
        assert!(!same_boot(at, "2026-11-15T08:00:11.000Z"));
        let id = "6f9619ff-8b86-d011-b42d-00c04fc964ff";
        assert!(same_boot(id, id));
        assert!(!same_boot("boot-1", "boot-2"));
    }
}
