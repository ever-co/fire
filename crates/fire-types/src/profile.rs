// SPDX-License-Identifier: Apache-2.0
//! `MachineProfile`: everything Fire knows about one machine (spec F02, architecture §5).
//!
//! The document is written by `fire-probe` and read by everything else: the knowledge-base client
//! classifies it, the estimator does arithmetic with it, the agent plans from it, a recipe branches
//! on it, a benchmark row carries its [`MachineProfile::profile_hash`].
//!
//! Four rules shape every type here, and breaking any of them breaks a consumer:
//!
//! 1. **Units in field names, integers where possible** (`_bytes`, `_gbps`, `_mts`). No field holds
//!    a string with a unit in it.
//! 2. **Closed enumerations for anything a predicate branches on.** Free text exists in exactly
//!    three places, all for display: [`CpuFacts::model`], [`GpuFacts::name`] and the `detail` of a
//!    warning or a missing fact.
//! 3. **A fact that could not be read is `null`, with an entry in
//!    [`MachineProfile::unknown`]** saying why. Nothing is silently absent.
//! 4. **No threshold, no class, no decision.** [`MachineProfile::summary`] is derived by the
//!    knowledge-base client from `classes/rules.yaml`; the probe always leaves it empty.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::facts::{DeviceId, Provenance, UnknownFact, Warning};
use crate::ids::{KbRef, MachineId};
use crate::inventory::{EngineInventory, ModelStore, ScanSpecSource};
use crate::time::Timestamp;

/// The `schema` field of every machine profile.
pub const PROFILE_SCHEMA: &str = "ever-fire/machine-profile";

/// How deep a probe went (spec F02, D-F02-2).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ProbeDepth {
    /// Facts only, no measurement. Budgeted under a second.
    #[default]
    Fast,
    /// The facts plus the quick measurements. Budgeted at about fifteen seconds.
    Full,
}

impl ProbeDepth {
    /// The depth as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fast => "fast",
            Self::Full => "full",
        }
    }
}

/// One machine, as read.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MachineProfile {
    /// Always [`PROFILE_SCHEMA`]. It is in the document so a loose JSON file can be identified.
    #[serde(default = "profile_schema")]
    pub schema: String,
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// When the swinging values (free memory, free disk, battery) were read.
    pub captured_at: Timestamp,
    /// The version of Fire that produced it.
    pub probe_version: String,
    /// How deep the probe went.
    pub depth: ProbeDepth,
    /// The machine, when a state root exists to take the id from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<MachineId>,
    /// Hash over the hardware-identity fields only (spec F02, D-F02-11).
    pub profile_hash: String,
    /// Operating system, architecture and virtualisation.
    pub os: OsFacts,
    /// The processor.
    pub cpu: CpuFacts,
    /// Main memory.
    pub memory: MemoryFacts,
    /// The graphics processors that could run inference, in device-id order.
    #[serde(default)]
    pub gpus: Vec<GpuFacts>,
    /// Adapters that were left out of `gpus`, and why.
    #[serde(default)]
    pub ignored_adapters: Vec<IgnoredAdapter>,
    /// Accelerators that are not graphics processors.
    #[serde(default)]
    pub accelerators: Vec<Accelerator>,
    /// The volumes Fire cares about.
    #[serde(default)]
    pub storage: Vec<StorageVolume>,
    /// Power and form factor.
    pub power: PowerFacts,
    /// The network, without making a request.
    pub network: NetworkFacts,
    /// Engines found on the machine.
    #[serde(default)]
    pub engines: Vec<EngineInventory>,
    /// Model stores found on the machine.
    #[serde(default)]
    pub model_stores: Vec<ModelStore>,
    /// Where the scan specification behind `engines` and `model_stores` came from.
    #[serde(default)]
    pub scan_spec_source: ScanSpecSource,
    /// What the release's scan specifications found (spec F02, D-F02-83; the knowledge base's
    /// `KR-FPROBE-8`). Left out of the document when nothing was looked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<FoundFacts>,
    /// The quick measurements. Absent for a fast probe.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measurements: Option<Measurements>,
    /// Every fact that is `null`, and why.
    #[serde(default)]
    pub unknown: Vec<UnknownFact>,
    /// What the probe observed that an article may key on.
    #[serde(default)]
    pub warnings: Vec<Warning>,
    /// **Derived elsewhere.** The knowledge-base client fills this from `classes/rules.yaml`;
    /// `fire-probe` always leaves it `None` (spec F02, D-F02-12).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<DerivedSummary>,
}

fn profile_schema() -> String {
    PROFILE_SCHEMA.to_owned()
}

/// What the release's scan specifications found on the machine (spec F02, D-F02-83). A member
/// that is `null` has an entry in `unknown[]` saying why.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FoundFacts {
    /// The ids of the `shared-library` specifications whose library is there. `[]`: none of
    /// them is.
    pub libraries: Option<Vec<KbRef>>,
    /// The ids of those looked for and not there, so that an absence is a fact.
    pub libraries_missing: Option<Vec<KbRef>>,
    /// The ids of the release's `engine-install` specifications whose install is here (spec
    /// F03, D-F03-51). Absent: the release names none, or none was looked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installs: Option<Vec<KbRef>>,
    /// The ids of those installs whose server answered the one request its liveness names
    /// (spec F02, D-F02-73; F03, D-F03-51). Absent: nothing was asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answering: Option<Vec<KbRef>>,
    /// The ids of the release's `model-store` specifications whose store is here (spec F03,
    /// D-F03-51). Absent: the release names none, or none was looked for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stores: Option<Vec<KbRef>>,
}

/// The operating-system family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OsFamily {
    /// Windows.
    Windows,
    /// Any Linux.
    Linux,
    /// macOS.
    Macos,
    /// Something else, which Fire reports and does not support.
    #[default]
    Other,
}

/// The processor architecture the probe itself runs as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
pub enum Arch {
    /// 64-bit x86.
    #[serde(rename = "x86_64")]
    X86_64,
    /// 32-bit x86.
    #[serde(rename = "x86")]
    X86,
    // Written `arm64`: the word the knowledge base's signed schema uses for it
    // (`schema/1/common.schema.json`, `arch`), and the one its class rules and engine articles
    // are keyed on. The toolchain calls the same thing `aarch64`; that word is never written
    // into a profile, because a profile is read by rules that would not match it. The comment
    // for readers of a profile stays one line: it is shown beside the word in the view.
    /// 64-bit ARM.
    #[serde(rename = "arm64")]
    Aarch64,
    /// 32-bit ARM.
    #[serde(rename = "arm")]
    Arm,
    /// Something else.
    #[serde(rename = "other")]
    #[default]
    Other,
}

/// A hypervisor the firmware or the processor names.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum HypervisorVendor {
    /// Microsoft's hypervisor, which also runs under an ordinary Windows desktop.
    Microsoft,
    /// The Linux kernel's hypervisor.
    Kvm,
    /// VMware.
    Vmware,
    /// Xen.
    Xen,
    /// QEMU without acceleration.
    Qemu,
    /// Parallels.
    Parallels,
    /// VirtualBox.
    Virtualbox,
    /// Apple's virtualisation.
    Apple,
    /// Present and not recognised.
    Other,
}

/// A provider whose rented machines the firmware strings identify.
///
/// Read from the machine's own firmware, never from a metadata service: those endpoints can hand
/// out credentials and identity, and the probe does not call them (spec F02, D-F02-10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CloudProvider {
    /// Amazon Web Services.
    Aws,
    /// Microsoft Azure.
    Azure,
    /// Google Cloud.
    Gcp,
    /// Oracle Cloud.
    OracleCloud,
    /// Hetzner.
    Hetzner,
    /// DigitalOcean.
    DigitalOcean,
    /// Scaleway.
    Scaleway,
    /// A rented machine whose provider is not recognised.
    Other,
}

/// A container runtime the probe can tell it is inside.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContainerRuntime {
    /// The marker file of the most common runtime.
    Docker,
    /// Podman's marker file.
    Podman,
    /// A control-group path that names the runtime.
    Containerd,
    /// The environment of a cluster's pod.
    Kubernetes,
    /// Inside a container of a runtime the probe does not recognise.
    Other,
}

/// Which C library a Linux system runs on (spec F02, D-F02-43).
///
/// An engine's prebuilt Linux archive is linked against one of them, at a minimum version, so a
/// recipe asks for both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LibcFamily {
    /// The GNU C library.
    Glibc,
    /// musl.
    Musl,
    /// Neither of the two.
    Other,
}

/// Operating system, architecture and virtualisation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OsFacts {
    /// The family.
    pub family: OsFamily,
    /// The marketing version (`11`, `14.6`, `24.04`). On macOS it is cut to a major and a minor,
    /// which is what an engine's minimum system version is compared with.
    pub version: Option<String>,
    /// The build (`26300`).
    pub build: Option<String>,
    /// The architecture this build of Fire runs as.
    pub arch: Arch,
    /// The kernel version, where the system has one of its own.
    pub kernel: Option<String>,
    /// The distribution's identifier, on Linux.
    pub distro: Option<String>,
    /// The distribution's version, on Linux.
    pub distro_version: Option<String>,
    /// The C library, on Linux (spec F02, D-F02-43).
    pub libc: Option<LibcFamily>,
    /// The C library's version (`2.39`), on Linux.
    pub libc_version: Option<String>,
    /// Whether this is a virtual machine. Read from the firmware strings only, never from the
    /// processor's hypervisor bit (spec F02, D-F02-13).
    pub is_vm: Option<bool>,
    /// Whether a hypervisor is present. True on an ordinary Windows machine that runs a
    /// subsystem guest, a container runtime or virtualisation-based security.
    pub hypervisor_present: Option<bool>,
    /// Which hypervisor, where it is recognised.
    pub hypervisor_vendor: Option<HypervisorVendor>,
    /// Whether this is a rented machine at a cloud provider, from the firmware strings. A
    /// provider's image usually carries the driver it wants, which is why the knowledge base
    /// asks.
    pub is_cloud: Option<bool>,
    /// Which provider, where the firmware names one.
    pub cloud_provider: Option<CloudProvider>,
    /// Whether secure boot is on.
    pub secure_boot: Option<bool>,
    /// Whether this user is in the group that the AMD and Intel compute runtimes need in order
    /// to open a device. `null` where the system has no such group.
    pub user_in_render_group: Option<bool>,
    /// Whether this user is in the `video` group, read as `user_in_render_group` is (spec F02,
    /// D-F02-78; the knowledge base's `KR-FPROBE-2`). Linux; left out of the document when not
    /// read, with an entry in `unknown[]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_in_video_group: Option<bool>,
    /// Whether this account may open AMD's compute device node (`/dev/kfd`) for reading and
    /// writing, asked of the system without opening it (spec F02, D-F02-76; `KR-FPROBE-3`).
    /// Linux; left out of the document when not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compute_device_access: Option<bool>,
    /// Whether Windows will start a program its publisher did not sign (spec F02, D-F02-79;
    /// `KR-FPROBE-6`). Windows; left out of the document when not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code_integrity: Option<CodeIntegrity>,
    /// Whether this process runs under instruction translation.
    pub translated: Option<bool>,
    /// The Windows Subsystem for Linux.
    pub wsl: WslFacts,
    /// Containers.
    pub container: ContainerFacts,
    /// The identity of this boot (spec F02, D-F02-54): it changes when, and only when, the
    /// machine starts again. Compare two with [`crate::facts::same_boot`], never as text alone.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boot: Option<String>,
    /// The package managers the system has at their own places (spec F02, D-F02-55). `null`:
    /// a place could not be read; `[]`: none is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub package_managers: Option<Vec<crate::recipe::PkgManager>>,
    /// The shared runtimes an engine build loads from the system (spec F02, D-F02-56).
    #[serde(default, skip_serializing_if = "SharedRuntimes::is_empty")]
    pub runtimes: SharedRuntimes,
    /// Where each field of this block came from.
    #[serde(default, skip_serializing_if = "Provenance::is_empty")]
    pub sources: Provenance,
}

/// Whether a library the system provides is there (spec F02, D-F02-56). A fact: `missing` is
/// what installing it changes. A runtime that could not be looked for is `null`, not this.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeStatus {
    /// It is where the system keeps it.
    Present,
    /// It is not.
    Missing,
}

/// One shared runtime, as the probe found it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SharedRuntime {
    /// Whether it is there.
    pub status: RuntimeStatus,
    /// Its version, as the runtime states it (`14.50.35719.0`, `1.3.280`). `null`: not stated,
    /// or not there.
    pub version: Option<String>,
}

/// The shared runtimes an engine build loads and the system provides (spec F02, D-F02-56). A
/// field that is `null` has an entry in `unknown[]` saying why.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SharedRuntimes {
    /// The Visual C++ runtime in the system folder, on Windows.
    pub vc_runtime: Option<SharedRuntime>,
    /// The Vulkan loader, on Windows and Linux.
    pub vulkan_loader: Option<SharedRuntime>,
    /// AMD's HIP runtime library, with the install's own version where it writes one (spec F02,
    /// D-F02-76; `KR-FPROBE-4`). Linux; left out of the document when not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rocm: Option<SharedRuntime>,
}

impl SharedRuntimes {
    /// Whether no runtime is stated: a profile written before these facts, or a system that has
    /// none to look for. Such a block is not written, as a field absent from a profile written
    /// before it reads as `null` (spec F02, D-F02-56).
    pub const fn is_empty(&self) -> bool {
        self.vc_runtime.is_none() && self.vulkan_loader.is_none() && self.rocm.is_none()
    }
}

/// Whether the system's code-integrity policy covers programs (spec F02, D-F02-79).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UserModeIntegrity {
    /// No policy covers programs.
    Off,
    /// A policy covers programs and logs what it would refuse, without refusing it.
    Audit,
    /// A policy covers programs and refuses one it does not allow — a program nobody signed,
    /// among others.
    Enforced,
}

/// The Smart App Control setting (spec F02, D-F02-79).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SmartAppControl {
    /// Turned off. It is turned on again only by reinstalling Windows.
    Off,
    /// The system is watching what runs, to decide whether to turn it on.
    Evaluation,
    /// Turned on: a program without a signature or a reputation is refused.
    On,
}

/// Whether Windows will start a program its publisher did not sign (spec F02, D-F02-79). Each
/// member is left out when it was not read, with an entry in `unknown[]`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CodeIntegrity {
    /// The system's code-integrity options for programs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub user_mode: Option<UserModeIntegrity>,
    /// The Smart App Control setting, on a Windows that has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub smart_app_control: Option<SmartAppControl>,
}

impl CodeIntegrity {
    /// Whether neither member was read.
    pub const fn is_empty(&self) -> bool {
        self.user_mode.is_none() && self.smart_app_control.is_none()
    }
}

/// The Windows Subsystem for Linux, from either side of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct WslFacts {
    /// Whether this process is inside a guest.
    pub inside: bool,
    /// Whether the subsystem is installed, seen from Windows.
    pub available: Option<bool>,
    /// The guests, seen from Windows.
    #[serde(default)]
    pub guests: Vec<String>,
}

/// Containers, from inside one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContainerFacts {
    /// Whether this process is inside a container.
    pub inside: bool,
    /// Which runtime, where it is recognised.
    pub runtime: Option<ContainerRuntime>,
    /// The container runtimes the machine has, by kind (spec F02, D-F02-55): `docker`,
    /// `podman`. Never a path. `null`: a place could not be read; `[]`: none is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed: Option<Vec<ContainerRuntime>>,
    /// The vendors whose cards an installed runtime has a registered way to hand to a container
    /// (spec F02, D-F02-74; the knowledge base's `KR-FREQ-11`). Linux only. `null`: a place
    /// could not be read, or the system runs no container for Fire; `[]`: a runtime is there and
    /// no way was found. It says nothing of a card's driver.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_vendors: Option<Vec<GpuVendor>>,
}

/// Who made the processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CpuVendor {
    /// Intel.
    Intel,
    /// AMD.
    Amd,
    /// Apple.
    Apple,
    /// Qualcomm.
    Qualcomm,
    /// An ARM design from someone else.
    Arm,
    /// Ampere.
    Ampere,
    /// Not recognised.
    #[default]
    Other,
}

/// The processor.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CpuFacts {
    /// Who made it.
    pub vendor: CpuVendor,
    /// Its own name for itself. Display only.
    pub model: Option<String>,
    /// How many sockets.
    pub sockets: Option<u32>,
    /// The core counts.
    pub cores: CpuCores,
    /// The instruction sets.
    pub isa: CpuIsa,
    /// The caches.
    pub cache: CpuCache,
    /// How many memory nodes the machine presents.
    pub numa_nodes: Option<u32>,
    /// Whether the processor the probe sees is emulated or translated. When this is `true`, every
    /// field of `isa` describes the emulation and not the silicon.
    pub emulated: Option<bool>,
    /// Where each field of this block came from.
    #[serde(default, skip_serializing_if = "Provenance::is_empty")]
    pub sources: Provenance,
}

/// Core counts. `performance` and `efficiency` are the operating system's own split, not a guess
/// from the model string (spec F02, D-F02-18).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CpuCores {
    /// Cores of the fastest kind the operating system reports.
    pub performance: Option<u32>,
    /// Cores of every slower kind, summed.
    pub efficiency: Option<u32>,
    /// Physical cores of every kind.
    pub physical: Option<u32>,
    /// Logical processors, which is what a thread count is set from.
    pub logical: u32,
    /// Whether more than one thread shares a core.
    pub smt: Option<bool>,
}

/// Instruction sets that decide which engine build and which thread count the knowledge base
/// chooses.
///
/// Every field is a three-state value on purpose: `None` means the platform's query could not
/// answer, and a `false` there would make the knowledge base install a slower build
/// (spec F02, D-F02-19).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CpuIsa {
    /// x86: 256-bit integer and floating-point vectors.
    pub avx2: Option<bool>,
    /// x86: the second bit-manipulation set, which some engine builds are compiled for beside
    /// AVX2 (spec F02, D-F02-75; the knowledge base's `R-K11-5`). Left out of the document when
    /// not read, with an entry in `unknown[]`, so a profile written before it reads back the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bmi2: Option<bool>,
    /// x86: fused multiply-add.
    pub fma: Option<bool>,
    /// x86: half-precision conversion.
    pub f16c: Option<bool>,
    /// x86: the 512-bit foundation.
    pub avx512f: Option<bool>,
    /// x86: 512-bit byte and word instructions.
    pub avx512bw: Option<bool>,
    /// x86: 512-bit vector length extensions.
    pub avx512vl: Option<bool>,
    /// x86: 512-bit neural-network instructions.
    pub avx512vnni: Option<bool>,
    /// x86: 512-bit brain-float instructions.
    pub avx512bf16: Option<bool>,
    /// x86: 512-bit half-precision instructions.
    pub avx512fp16: Option<bool>,
    /// x86: 256-bit neural-network instructions, on hybrid parts that fuse off the 512-bit set.
    pub avx_vnni: Option<bool>,
    /// x86: the matrix extension's tile configuration.
    pub amx_tile: Option<bool>,
    /// x86: 8-bit integer matrix multiply.
    pub amx_int8: Option<bool>,
    /// x86: brain-float matrix multiply.
    pub amx_bf16: Option<bool>,
    /// ARM: the base vector set.
    pub neon: Option<bool>,
    /// ARM: 8-bit dot product.
    pub dotprod: Option<bool>,
    /// ARM: 8-bit integer matrix multiply.
    pub i8mm: Option<bool>,
    /// ARM: brain-float.
    pub bf16: Option<bool>,
    /// ARM: half-precision arithmetic.
    pub fp16: Option<bool>,
    /// ARM: scalable vectors.
    pub sve: Option<bool>,
    /// ARM: scalable vectors, second version.
    pub sve2: Option<bool>,
    /// ARM: the scalable matrix extension.
    pub sme: Option<bool>,
}

/// Cache sizes, which is what the bandwidth measurement sizes its buffers from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CpuCache {
    /// Second-level cache, summed over the cores that have one.
    pub l2_bytes: Option<u64>,
    /// Last-level cache.
    pub l3_bytes: Option<u64>,
}

/// What the memory modules are.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryKind {
    /// DDR3.
    Ddr3,
    /// DDR4.
    Ddr4,
    /// DDR5.
    Ddr5,
    /// Low-power DDR4.
    Lpddr4,
    /// Low-power DDR4X.
    Lpddr4x,
    /// Low-power DDR5.
    Lpddr5,
    /// Low-power DDR5X.
    Lpddr5x,
    /// High-bandwidth memory, second generation.
    Hbm2,
    /// High-bandwidth memory, third generation.
    Hbm3,
    /// Reported by the firmware and not in this list.
    Other,
}

/// Main memory. The bandwidth fields are what a decode-speed estimate is built on.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MemoryFacts {
    /// Installed memory, as the system reports it.
    pub total_bytes: u64,
    /// The memory the firmware's table lists as fitted, summed over its modules (spec F02,
    /// D-F02-77; `KR-FPROBE-1`). Left out of the document when not read, with an entry in
    /// `unknown[]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installed_bytes: Option<u64>,
    /// `installed_bytes` less `total_bytes`: memory the system does not count, such as what the
    /// firmware gave an integrated graphics processor before the system started. How much,
    /// never why (spec F02, D-F02-77).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub firmware_reserved_bytes: Option<u64>,
    /// Memory that is free right now, which swings with whatever the user has open.
    pub available_bytes: Option<u64>,
    /// What the modules are.
    pub kind: Option<MemoryKind>,
    /// The transfer rate the modules actually run at.
    pub configured_mts: Option<u32>,
    /// The transfer rate they are rated for, which can be higher.
    pub rated_mts: Option<u32>,
    /// The total data width of the modules, which is what bandwidth is computed from — the sum of
    /// the modules' widths, not "channels × 64", because low-power memory reports many narrow
    /// modules (spec F02, D-F02-17).
    pub bus_width_bits: Option<u32>,
    /// How many modules.
    pub modules: Option<u32>,
    /// The page file or swap area.
    pub swap_total_bytes: Option<u64>,
    /// The control-group limit, which is the real memory bound inside a container and is lower
    /// than `total_bytes` when there is one (architecture §5).
    pub cgroup_limit_bytes: Option<u64>,
    /// Whether the graphics processor shares this memory.
    pub unified: Option<bool>,
    /// On a unified-memory machine, the memory the graphics processor may hold at once.
    pub gpu_wired_limit_bytes: Option<u64>,
    /// Derived from `bus_width_bits` and `configured_mts`.
    pub theoretical_bandwidth_gbps: Option<f64>,
    /// From the probe's own measurement; absent in a fast probe.
    pub measured_bandwidth_gbps: Option<f64>,
    /// How hard the system says it is pressed for memory right now (macOS's own level).
    pub pressure: Option<MemoryPressure>,
    /// The most memory the system will commit — main memory plus the page file or swap — which
    /// bounds how far mapped model weights can spill (spec F02, D-F02-52).
    pub commit_limit_bytes: Option<u64>,
    /// The memory committed right now, against that limit.
    pub commit_used_bytes: Option<u64>,
    /// How much of the recent time tasks stalled waiting for memory (Linux's pressure-stall
    /// figures, spec F02, D-F02-61). Left out of the document when it holds nothing, so a
    /// profile written before it reads back byte for byte; listed in `unknown[]` when not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stall: Option<MemoryStall>,
    /// Where each field of this block came from.
    #[serde(default, skip_serializing_if = "Provenance::is_empty")]
    pub sources: Provenance,
}

/// The share of recent time in which some, or all, runnable tasks waited for memory, in per
/// cent, as Linux's `/proc/pressure/memory` writes it (spec F02, D-F02-61). It is not a level:
/// which figures matter is the knowledge base's.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MemoryStall {
    /// Some task waited, over the last ten seconds.
    pub some_avg10: f64,
    /// Some task waited, over the last minute.
    pub some_avg60: f64,
    /// Every runnable task waited at once, over the last ten seconds.
    pub full_avg10: f64,
    /// Every runnable task waited at once, over the last minute.
    pub full_avg60: f64,
}

/// How hard the system says it is pressed for memory, in its own three levels.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryPressure {
    /// Nothing is being reclaimed under pressure.
    Normal,
    /// The system has started reclaiming.
    Warning,
    /// The system is short of memory.
    Critical,
}

/// Who may open a compute context on an NVIDIA device (spec F02, D-F02-51).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ComputeMode {
    /// Any number of processes.
    Default,
    /// One thread of one process at a time (a mode the vendor has withdrawn).
    ExclusiveThread,
    /// One process at a time.
    ExclusiveProcess,
    /// None: the device runs no compute at all.
    Prohibited,
}

/// One process using a graphics processor right now (spec F02, D-F02-50).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GpuProcess {
    /// Its process id.
    pub pid: u32,
    /// The name of its program file, without a folder — never a path or an argument. Display
    /// only; `null` where the system would not say.
    pub name: Option<String>,
    /// Device memory it holds, where the driver reports it.
    pub used_memory_bytes: Option<u64>,
}

/// Who made a graphics processor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GpuVendor {
    /// NVIDIA.
    Nvidia,
    /// AMD.
    Amd,
    /// Intel.
    Intel,
    /// Apple.
    Apple,
    /// Qualcomm.
    Qualcomm,
    /// A compute vendor the probe does not recognise.
    #[default]
    Other,
}

/// What kind of graphics processor it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GpuKind {
    /// Its own memory on its own board.
    Discrete,
    /// Part of the processor package, sharing main memory.
    Integrated,
    /// A share of a host's device, or a paravirtualised device.
    Virtual,
    /// Could not be told.
    #[default]
    Unknown,
}

/// How a driver presents a device on Windows, or which module serves it on Linux.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DriverModel {
    /// The display driver model.
    Wddm,
    /// The compute-only driver model.
    Tcc,
    /// The compute driver model for devices with no display.
    Mcdm,
    /// An open-source kernel module.
    Open,
    /// A proprietary kernel module.
    Proprietary,
}

/// Whether a backend can be used on a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BackendStatus {
    /// The vendor's loader is present and enumerated the device. This is not a promise that a
    /// given engine build runs: that gate is knowledge-base data (spec F02, D-F02-16).
    Ok,
    /// The loader is present and refused; a warning says why.
    Blocked,
    /// The loader was looked for where the probe looks for it and is not installed. A fact, not a
    /// gap: installing the loader is what changes it (spec F02, D-F02-16 as amended in §7).
    Missing,
    /// The backend does not exist for this vendor or this operating system.
    NotApplicable,
    /// Nobody looked, or looking failed.
    #[default]
    Unknown,
}

/// The backends, per device.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GpuBackends {
    /// NVIDIA's compute stack.
    pub cuda: BackendStatus,
    /// AMD's compute stack.
    pub rocm: BackendStatus,
    /// The cross-vendor graphics and compute interface.
    pub vulkan: BackendStatus,
    /// Intel's compute stack.
    pub sycl: BackendStatus,
    /// Apple's graphics and compute interface.
    pub metal: BackendStatus,
    /// Windows' machine-learning interface over the graphics interface.
    pub directml: BackendStatus,
}

/// The identifiers of a device on the bus.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GpuPci {
    /// The vendor identifier, as four hexadecimal characters.
    pub vendor_id: Option<String>,
    /// The device identifier, as four hexadecimal characters.
    pub device_id: Option<String>,
    /// The address, `0000:01:00.0`, where it is known.
    pub address: Option<String>,
}

/// The driver behind a device.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GpuDriver {
    /// The version as the vendor writes it (`537.13`).
    pub version: Option<String>,
    /// The version as the operating system stores it, where the two differ
    /// (`31.0.15.3713`).
    pub raw_version: Option<String>,
    /// The driver's date, `YYYY-MM-DD`.
    pub date: Option<String>,
    /// The highest version of the vendor's compute stack this driver serves.
    pub max_cuda: Option<String>,
    /// How the driver presents the device.
    pub model: Option<DriverModel>,
    /// The version of the cross-vendor graphics interface the device's driver offers
    /// (`1.3.280`), as the interface's loader reports it (spec F02, D-F02-39).
    pub vulkan_api: Option<String>,
    /// The kernel module that drives the device on Linux (`amdgpu`, `i915`, `xe`, `nvidia`,
    /// `nouveau`), which tells an open-source module from a vendor's.
    pub kernel_module: Option<String>,
    /// How the driver package is built, on Windows (spec F02, D-F02-78; `KR-FPROBE-5`). Left out
    /// of the document when not read, with an entry in `unknown[]`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub packaging: Option<DriverPackaging>,
    /// Who the driver package names as its provider, on Windows (spec F02, D-F02-78).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<DriverProvider>,
}

/// How a Windows driver package is built (spec F02, D-F02-78).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DriverPackaging {
    /// Its user-mode drivers run from the system's driver store.
    Dch,
    /// Its user-mode drivers are installed into the system folder.
    Standard,
}

/// Who a Windows driver package names as its provider (spec F02, D-F02-78). A computer maker's
/// customised package often names the card's maker, so `card_maker` says whose name the package
/// carries, not that it is the card maker's generic package.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DriverProvider {
    /// The card's vendor.
    CardMaker,
    /// The computer's maker, as the firmware names it.
    ComputerMaker,
    /// The system's own driver.
    Microsoft,
    /// Someone else.
    Other,
}

/// What the device can compute, in the vendor's own terms.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GpuCompute {
    /// NVIDIA's compute capability (`8.6`).
    pub cuda_cc: Option<String>,
    /// AMD's target name (`gfx1100`).
    pub amd_gfx: Option<String>,
    /// Apple's device family (`apple9`): the highest family the device says it supports.
    pub metal_family: Option<String>,
    /// The device's compute units, counted the way its vendor counts them: Apple's graphics
    /// cores, AMD's compute units, Intel's Xe cores. Only comparable within one vendor.
    pub core_count: Option<u32>,
    /// The generation token of an Apple graphics core (`g14x`), as the system's registry names
    /// it. Which chip a token is, is knowledge-base data.
    pub apple_generation: Option<String>,
}

/// One memory heap of a device, as the cross-vendor graphics interface lists it
/// (spec F02, D-F02-39).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GpuMemoryHeap {
    /// Its size.
    pub size_bytes: u64,
    /// Whether it is the device's own memory, which is the memory that is fast for it. On a
    /// shared-memory device that memory is main memory all the same.
    pub device_local: bool,
    /// How much of it the driver says this process could use now.
    pub budget_bytes: Option<u64>,
    /// How much of it this process uses now.
    pub usage_bytes: Option<u64>,
}

/// What kind of direct link joins two graphics processors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum GpuLinkKind {
    /// NVIDIA's link.
    Nvlink,
    /// AMD's link.
    Xgmi,
}

/// A direct link from one graphics processor to another (spec F02, D-F02-44).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct GpuLink {
    /// The device at the far end.
    pub peer: DeviceId,
    /// What kind of link.
    pub kind: GpuLinkKind,
    /// How many links of that kind are active between the two.
    pub count: u32,
}

/// The link between the device and the processor, which bounds partial offload.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PcieLink {
    /// The generation in use now. A link downshifts when idle.
    pub gen_current: Option<u32>,
    /// The highest generation the device and the slot agree on.
    pub gen_max: Option<u32>,
    /// The lane count in use now.
    pub width_current: Option<u32>,
    /// The highest lane count.
    pub width_max: Option<u32>,
}

/// One graphics processor that could run inference.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GpuFacts {
    /// The stable device id (spec F02, D-F02-8).
    pub id: DeviceId,
    /// Who made it.
    pub vendor: GpuVendor,
    /// Its identifiers on the bus.
    pub pci: GpuPci,
    /// The marketing name. Display only.
    pub name: Option<String>,
    /// Discrete, integrated or virtual.
    pub kind: GpuKind,
    /// The device's own memory.
    pub vram_total_bytes: Option<u64>,
    /// Device memory free right now, which the desktop and other software move constantly.
    pub vram_free_bytes: Option<u64>,
    /// Main memory the device may address, on a shared-memory device.
    pub shared_memory_bytes: Option<u64>,
    /// The vendor's device identifier, where it has one.
    pub uuid: Option<String>,
    /// The driver.
    pub driver: GpuDriver,
    /// What it can compute.
    pub compute: GpuCompute,
    /// The link to the processor.
    pub pcie: PcieLink,
    /// The power limit the driver reports, which laptops often do not.
    pub power_limit_watts: Option<u32>,
    /// Whether it also drives a display, which reduces the memory free for inference.
    pub drives_display: Option<bool>,
    /// Whether it can be unplugged.
    pub removable: Option<bool>,
    /// Whether this entry is a partition of a larger device rather than the whole of one — a
    /// slice of a datacentre device, or a share handed to a guest. A partition's memory is its
    /// own, not the card's.
    pub partitioned: Option<bool>,
    /// On a shared-memory device, how much memory the system recommends one process keep on it
    /// at once (Apple's working-set size).
    pub recommended_working_set_bytes: Option<u64>,
    /// Its memory heaps, each with the budget the driver gives this process. Empty with an
    /// entry in `unknown[]` when the interface that lists them could not be asked.
    #[serde(default)]
    pub memory_heaps: Vec<GpuMemoryHeap>,
    /// Its direct links to other graphics processors. Empty is a fact when the vendor's library
    /// was asked; otherwise an entry in `unknown[]` says why.
    #[serde(default)]
    pub links: Vec<GpuLink>,
    /// The processes using it right now. `null` is "could not be seen" and has an entry in
    /// `unknown[]`; an empty list is "none" — the two never stand for each other
    /// (spec F02, D-F02-50).
    pub processes: Option<Vec<GpuProcess>>,
    /// Who may open a compute context on it (NVIDIA).
    pub compute_mode: Option<ComputeMode>,
    /// Whether it is split into partitions now (NVIDIA's multi-instance mode); a card in that
    /// mode cannot be used whole.
    pub mig_enabled: Option<bool>,
    /// Whether that mode changes at the next reset.
    pub mig_pending: Option<bool>,
    /// The adapter's locally unique id on Windows, as sixteen hexadecimal characters: what the
    /// graphics interface and the Vulkan loader enumerate it by. It changes when the machine
    /// starts again, so it maps a device to an engine's index and is never an id
    /// (spec F02, D-F02-53).
    pub luid: Option<String>,
    /// The device's id in the Vulkan loader's list (`deviceUUID`), which a Vulkan engine's own
    /// device list can be matched by (spec F02, D-F02-53).
    pub vulkan_uuid: Option<String>,
    /// Which backends enumerated it.
    pub backends: GpuBackends,
    /// Where each field of this block came from.
    #[serde(default, skip_serializing_if = "Provenance::is_empty")]
    pub sources: Provenance,
}

impl Default for DeviceId {
    fn default() -> Self {
        Self::from("")
    }
}

/// Why an adapter is not in `gpus`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum IgnoredReason {
    /// A renderer that runs on the processor.
    SoftwareRenderer,
    /// An adapter of a remote session.
    RemoteDisplay,
    /// A display adapter on a serial bus, which is not a graphics processor at all.
    UsbDisplayAdapter,
    /// A virtual display driver.
    VirtualDisplay,
    /// Not a vendor that can run inference.
    UnknownVendor,
}

/// One adapter that was left out, so the agent can explain why four "graphics cards" became one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IgnoredAdapter {
    /// What the operating system calls it. Display only.
    pub name: String,
    /// Why it was left out.
    pub reason: IgnoredReason,
}

/// What kind of accelerator it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AcceleratorKind {
    /// A neural-processing unit.
    Npu,
    /// Something else that is neither a processor nor a graphics processor.
    Other,
}

/// One accelerator. Reported from the start; whether it is worth using is a knowledge-base
/// decision.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Accelerator {
    /// The stable device id.
    pub id: DeviceId,
    /// What kind it is.
    pub kind: AcceleratorKind,
    /// Who made it.
    pub vendor: CpuVendor,
    /// What the operating system calls it. Display only.
    pub name: Option<String>,
    /// Its driver version.
    pub driver_version: Option<String>,
    /// Runtimes found on the machine that could use it, as knowledge-base slugs.
    #[serde(default)]
    pub runtimes_detected: Vec<KbRef>,
    /// Where each field of this block came from.
    #[serde(default, skip_serializing_if = "Provenance::is_empty")]
    pub sources: Provenance,
}

/// What a volume is made of.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StorageMedia {
    /// Solid state.
    Ssd,
    /// Spinning.
    Hdd,
    /// Could not be told.
    #[default]
    Unknown,
}

/// How a volume is attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StorageBus {
    /// Non-volatile memory express.
    Nvme,
    /// Serial ATA.
    Sata,
    /// A serial bus.
    Usb,
    /// A memory card.
    Sd,
    /// A file-backed or hypervisor disk.
    Virtual,
    /// A network share, where a 4 KiB read is a different world.
    Network,
    /// Could not be told.
    #[default]
    Unknown,
}

/// What Fire keeps on a volume.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum StorageRole {
    /// The operating system is on it.
    System,
    /// Fire's state root is on it.
    StateRoot,
    /// The model store is on it.
    ModelStore,
    /// Fire's temporary folder is on it.
    Temp,
}

/// One volume.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct StorageVolume {
    /// The stable device id, `storage:<mount>`.
    pub id: DeviceId,
    /// The mount point, in the form the operating system reports it.
    pub mount: String,
    /// The file system.
    pub filesystem: Option<String>,
    /// Its size.
    pub total_bytes: Option<u64>,
    /// Free space right now.
    pub free_bytes: Option<u64>,
    /// What it is made of.
    pub media: StorageMedia,
    /// How it is attached.
    pub bus: StorageBus,
    /// What Fire keeps on it.
    #[serde(default)]
    pub holds: Vec<StorageRole>,
    /// Whether it refuses writes.
    pub read_only: Option<bool>,
    /// Whether it can be unplugged.
    pub removable: Option<bool>,
    /// Measured sequential read speed; absent in a fast probe.
    pub seq_read_mbps: Option<f64>,
    /// Measured 4 KiB random read rate; absent in a fast probe.
    pub rand_read_4k_iops: Option<f64>,
    /// Measured 64 KiB random read speed; absent in a fast probe.
    pub rand_read_64k_mbps: Option<f64>,
    /// Where each field of this block came from.
    #[serde(default, skip_serializing_if = "Provenance::is_empty")]
    pub sources: Provenance,
}

/// What the machine is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FormFactor {
    /// A portable machine with a battery and thermal limits.
    Laptop,
    /// A desktop.
    Desktop,
    /// A server.
    Server,
    /// A tablet.
    Tablet,
    /// A handheld.
    Handheld,
    /// A virtual machine, which has no chassis of its own.
    Vm,
    /// Could not be told.
    #[default]
    Unknown,
}

/// How warm the machine says it is.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum ThermalState {
    /// Nothing is limited.
    Nominal,
    /// Mildly limited.
    Fair,
    /// Seriously limited.
    Serious,
    /// Critically limited.
    Critical,
}

/// The operating system's power mode.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PowerPlan {
    /// Favours battery life.
    PowerSaver,
    /// The middle.
    Balanced,
    /// Favours speed.
    Performance,
    /// Something the probe does not recognise.
    Other,
}

/// Power and form factor. A benchmark taken on battery is not comparable with one taken on mains
/// power, so every measurement carries this too.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PowerFacts {
    /// What the machine is.
    pub form_factor: FormFactor,
    /// Whether it is on mains power.
    pub ac_online: Option<bool>,
    /// Whether it has a battery at all.
    pub battery_present: Option<bool>,
    /// How full the battery is.
    pub battery_percent: Option<u32>,
    /// Whether a battery-saver mode is on.
    pub battery_saver: Option<bool>,
    /// The power mode.
    pub plan: Option<PowerPlan>,
    /// How warm the machine says it is.
    pub thermal_state: Option<ThermalState>,
    /// Where each field of this block came from.
    #[serde(default, skip_serializing_if = "Provenance::is_empty")]
    pub sources: Provenance,
}

/// The network, read without making a request (spec F02, D-F02-21).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NetworkFacts {
    /// Whether there is a route out.
    pub online: Option<bool>,
    /// Whether the operating system calls the connection metered.
    pub metered: Option<bool>,
    /// Whether a proxy is configured. The proxy's address is never recorded.
    pub proxy: Option<bool>,
    /// Measured download speed. Not measured before M3 (spec F02, D-F02-24).
    pub download_mbps: Option<f64>,
    /// Where each field of this block came from.
    #[serde(default, skip_serializing_if = "Provenance::is_empty")]
    pub sources: Provenance,
}

/// What a measurement measured.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementKind {
    /// Read bandwidth of main memory, which bounds decode speed.
    MemoryBandwidth,
    /// Sequential read speed of the model store's volume.
    DiskSequentialRead,
    /// Random read rate of the model store's volume.
    DiskRandomRead,
    /// That a device's reported memory budget is readable and moves.
    GpuMemoryBudget,
    /// Device memory really allocated, against a share of its budget the caller named.
    GpuAllocation,
    /// Download speed from the host a model would come from.
    DownloadSpeed,
}

/// The unit of a measurement's value, so nothing has to parse a unit out of a string.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MeasurementUnit {
    /// Gigabytes per second.
    Gbps,
    /// Megabytes per second.
    Mbps,
    /// Operations per second.
    Iops,
    /// Bytes.
    Bytes,
}

/// One measurement.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Measurement {
    /// What was measured.
    pub kind: MeasurementKind,
    /// The device it was measured on, where it was one device.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device_id: Option<DeviceId>,
    /// The number.
    pub value: f64,
    /// Its unit.
    pub unit: MeasurementUnit,
    /// Whether the machine was on mains power at the time.
    pub on_ac: Option<bool>,
    /// How long the measurement itself took.
    pub duration_ms: u64,
    /// Anything a reader of the number must know, such as a cache that could not be bypassed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// What the machine was doing while this was measured: over the measurement's own
    /// window, the share of the processors that was busy, the share that was busy with
    /// programs other than the one measuring (per cent of all logical processors), and the
    /// memory that was free (bytes) — spec F02; the figures are F10's `LoadSample`.
    /// There is no field that says "busy": whether a reading taken under this load may be
    /// planned from is the knowledge base's threshold. Absent: the load was not sampled —
    /// which is not a statement that the machine was idle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load: Option<crate::measure::LoadSample>,
}

/// The quick measurements of one full probe, with the conditions they were taken in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Measurements {
    /// When they were taken.
    pub taken_at: Timestamp,
    /// Whether the machine was on mains power.
    pub on_ac: Option<bool>,
    /// How full the battery was.
    pub battery_percent: Option<u32>,
    /// The measurements, in the order they were taken.
    #[serde(default)]
    pub entries: Vec<Measurement>,
}

/// The block the knowledge-base client derives from `classes/rules.yaml`.
///
/// It is here because knowledge-base predicates read `summary.*` (knowledge-base design §3.3).
/// `fire-probe` never fills it: every boundary, margin and gate in it is knowledge-base data
/// (spec F02, D-F02-12).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DerivedSummary {
    /// `family.tier`, as the rules name it.
    pub hardware_class: Option<String>,
    /// The situational tags.
    #[serde(default)]
    pub tags: Vec<String>,
    /// The device the rules consider best for inference. Every family rule tests it, so it is
    /// derived first, from the facts the probe reports for each device: vendor, kind, total and
    /// free memory, shared memory, compute capability and which backends enumerated it.
    pub best_device_id: Option<DeviceId>,
    /// How many graphics processors the probe found. Derived from `gpus[]`, because a predicate
    /// cannot count an array.
    pub gpu_count: Option<u32>,
    /// The distinct vendors among them, so a rule can see that they are mixed.
    #[serde(default)]
    pub gpu_vendors: Vec<GpuVendor>,
    /// Memory available for model weights, per placement, as the rules compute it. In gibibytes,
    /// while every fact it is computed from is in bytes — which is why both carry their unit in
    /// the field name.
    #[serde(default)]
    pub usable_model_memory_gib: UsableModelMemory,
    /// Backends the rules consider usable.
    #[serde(default)]
    pub usable_backends: Vec<String>,
    /// Backends the rules consider blocked, each with its reason and the recipe that fixes it,
    /// so a predicate can reach all three.
    #[serde(default)]
    pub blocked_backends: Vec<BlockedBackend>,
    /// Warnings the rules added to the probe's own.
    ///
    /// Every verdict about a driver belongs here, not in [`MachineProfile::warnings`]: codes such
    /// as `DRIVER_TOO_OLD`, `DRIVER_TOO_OLD_FOR_CUDA13` and `DRIVER_BELOW_OLLAMA_MIN` each need a
    /// minimum version, and minimum versions are knowledge-base data (spec F02, D-F02-32). The
    /// probe reports the facts they are decided from: `gpus[].driver.version`,
    /// `gpus[].driver.max_cuda`, `gpus[].driver.date` and `gpus[].compute.cuda_cc`.
    #[serde(default)]
    pub warnings: Vec<String>,
    /// Which knowledge-base release derived this block.
    pub derived_with: Option<DerivedWith>,
}

/// Memory available for model weights, as the rules compute it: one entry per placement, each
/// with the value as memory stands now and the value from the total minus the rules' headroom
/// (architecture §5, rule 7).
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsableModelMemory {
    /// On the best device.
    #[serde(default)]
    pub best_gpu: NowNominal,
    /// In main memory.
    #[serde(default)]
    pub cpu_ram: NowNominal,
    /// On a shared-memory machine, where there is one pool rather than two.
    #[serde(default)]
    pub unified: NowNominal,
}

/// A figure as it stands now and as it stands nominally, in gibibytes.
///
/// "Now" swings with whatever the user has open; "nominal" is the total minus the rules'
/// headroom. Which to plan with — and whether to ask the user to close something — is a
/// knowledge-base decision.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct NowNominal {
    /// As memory stands at the moment of the probe.
    pub now: Option<f64>,
    /// From the total, minus the rules' headroom.
    pub nominal: Option<f64>,
}

/// One backend the rules consider blocked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BlockedBackend {
    /// The backend, as the rules name it.
    pub backend: String,
    /// Why, as a code the rules define.
    pub reason: String,
    /// The recipe that would fix it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fix: Option<String>,
}

/// Which knowledge-base release derived a summary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DerivedWith {
    /// The release number.
    pub kb_release: u64,
    /// The version of the rules file inside it.
    pub rules_version: String,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::{Confidence, FactSource, Source, UnknownReason, WarningCode};
    use serde_json::{Value, json};

    fn minimal() -> MachineProfile {
        MachineProfile {
            schema: PROFILE_SCHEMA.to_owned(),
            schema_version: crate::SCHEMA_VERSION,
            captured_at: "2026-11-13T10:04:11.250Z".parse().unwrap(),
            probe_version: "0.1.0".to_owned(),
            depth: ProbeDepth::Fast,
            machine_id: None,
            profile_hash: "0".repeat(64),
            os: OsFacts::default(),
            cpu: CpuFacts::default(),
            memory: MemoryFacts::default(),
            gpus: Vec::new(),
            ignored_adapters: Vec::new(),
            accelerators: Vec::new(),
            storage: Vec::new(),
            power: PowerFacts::default(),
            network: NetworkFacts::default(),
            engines: Vec::new(),
            model_stores: Vec::new(),
            scan_spec_source: ScanSpecSource::Caller,
            found: None,
            measurements: None,
            unknown: Vec::new(),
            warnings: Vec::new(),
            summary: None,
        }
    }

    #[test]
    fn a_profile_round_trips() {
        let mut profile = minimal();
        profile.os.family = OsFamily::Windows;
        profile.os.arch = Arch::X86_64;
        profile.os.version = Some("11".to_owned());
        profile.os.sources.insert(
            "family".to_owned(),
            FactSource::new(Source::Registry, Confidence::High),
        );
        profile.memory.total_bytes = 34_027_192_320;
        profile
            .unknown
            .push(UnknownFact::new("memory.kind", UnknownReason::NeedsAdmin));
        profile
            .warnings
            .push(Warning::new(WarningCode::HypervisorPresent));

        let json = serde_json::to_value(&profile).unwrap();
        assert_eq!(json["schema"], json!("ever-fire/machine-profile"));
        assert_eq!(json["os"]["family"], json!("windows"));
        assert_eq!(json["os"]["arch"], json!("x86_64"));
        assert_eq!(
            json["os"]["sources"]["family"],
            json!({ "source": "registry", "confidence": "high" })
        );
        let back: MachineProfile = serde_json::from_value(json).unwrap();
        assert_eq!(back, profile);
    }

    #[test]
    fn a_fact_that_was_not_read_is_null_and_not_absent() {
        let json = serde_json::to_value(minimal()).unwrap();
        for path in [
            "version",
            "build",
            "kernel",
            "distro",
            "is_vm",
            "secure_boot",
            "translated",
        ] {
            assert_eq!(json["os"][path], Value::Null, "os.{path}");
        }
        assert_eq!(json["memory"]["kind"], Value::Null);
        assert_eq!(json["cpu"]["isa"]["avx2"], Value::Null);
        assert_eq!(json["power"]["ac_online"], Value::Null);
    }

    #[test]
    fn what_a_probe_never_fills_is_absent_rather_than_null() {
        let json = serde_json::to_value(minimal()).unwrap();
        for absent in ["summary", "measurements", "machine_id"] {
            assert!(json.get(absent).is_none(), "{absent}");
        }
        assert!(json["os"].get("sources").is_none());
    }

    #[test]
    fn an_unknown_enumeration_value_is_refused_and_an_unknown_field_is_ignored() {
        let mut json = serde_json::to_value(minimal()).unwrap();
        json["os"]["family"] = json!("plan9");
        assert!(serde_json::from_value::<MachineProfile>(json).is_err());

        let mut json = serde_json::to_value(minimal()).unwrap();
        json["os"]["invented_later"] = json!(true);
        assert!(serde_json::from_value::<MachineProfile>(json).is_ok());
    }

    #[test]
    fn the_depth_is_in_the_document() {
        let mut profile = minimal();
        profile.depth = ProbeDepth::Full;
        let json = serde_json::to_value(&profile).unwrap();
        assert_eq!(json["depth"], json!("full"));
        assert_eq!(ProbeDepth::Full.as_str(), "full");
    }

    #[test]
    fn a_measurement_carries_its_unit_its_duration_and_the_power_state() {
        let measurements = Measurements {
            taken_at: "2026-11-13T10:04:11.250Z".parse().unwrap(),
            on_ac: Some(true),
            battery_percent: Some(100),
            entries: vec![Measurement {
                kind: MeasurementKind::MemoryBandwidth,
                device_id: None,
                value: 42.5,
                unit: MeasurementUnit::Gbps,
                on_ac: Some(true),
                duration_ms: 2_100,
                note: None,
                load: None,
            }],
        };
        let json = serde_json::to_value(&measurements).unwrap();
        assert_eq!(json["entries"][0]["kind"], json!("memory_bandwidth"));
        assert_eq!(json["entries"][0]["unit"], json!("gbps"));
        assert!(json["entries"][0].get("note").is_none());
    }

    #[test]
    fn the_derived_summary_is_optional_and_names_the_release_that_made_it() {
        let summary = DerivedSummary {
            hardware_class: Some("nvidia.xs".to_owned()),
            tags: vec!["laptop".to_owned()],
            best_device_id: Some(DeviceId::gpu_pci("0000:01:00.0")),
            gpu_count: Some(2),
            gpu_vendors: vec![GpuVendor::Nvidia, GpuVendor::Intel],
            usable_model_memory_gib: UsableModelMemory {
                best_gpu: NowNominal {
                    now: Some(2.3),
                    nominal: Some(3.5),
                },
                ..UsableModelMemory::default()
            },
            usable_backends: vec!["cuda12".to_owned()],
            blocked_backends: vec![BlockedBackend {
                backend: "cuda13".to_owned(),
                reason: "DRIVER_TOO_OLD".to_owned(),
                fix: Some("driver.nvidia/update".to_owned()),
            }],
            warnings: Vec::new(),
            derived_with: Some(DerivedWith {
                kb_release: 412,
                rules_version: "1".to_owned(),
            }),
        };
        let mut profile = minimal();
        profile.summary = Some(summary.clone());
        let json = serde_json::to_value(&profile).unwrap();
        assert_eq!(json["summary"]["hardware_class"], json!("nvidia.xs"));
        let back: MachineProfile = serde_json::from_value(json).unwrap();
        assert_eq!(back.summary, Some(summary));
    }
}
