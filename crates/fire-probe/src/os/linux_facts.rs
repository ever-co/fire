// SPDX-License-Identifier: Apache-2.0
//! Parsing what Linux writes about itself.
//!
//! These functions take bytes and return facts; the module that reads the files is
//! [`crate::os::linux`], which only exists on Linux. Splitting them that way is what lets the
//! parsing be compiled and tested on every platform, including the Windows machine this was
//! written on (spec F02, plan.md "Testing").

use fire_types::facts::UnknownReason;
use fire_types::{
    ContainerRuntime, CpuVendor, GpuKind, GpuVendor, MemoryKind, MemoryStall, StorageMedia,
    ThermalState,
};

/// What `/etc/os-release` says the distribution is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Distro {
    /// The identifier, `ubuntu`.
    pub id: Option<String>,
    /// The version, `24.04`.
    pub version: Option<String>,
}

/// Reads the distribution's own description of itself.
pub fn os_release(text: &str) -> Distro {
    Distro {
        id: crate::text::field(text, "ID"),
        version: crate::text::field(text, "VERSION_ID"),
    }
}

/// Reads `/proc/pressure/memory`, the kernel's pressure-stall figures for memory (spec F02,
/// D-F02-61): a `some` line and a `full` line, each `avg10=… avg60=… avg300=… total=…`. `None`
/// when either line or either average is missing or is not a number in 0 to 100.
pub fn pressure_stall(text: &str) -> Option<MemoryStall> {
    let averages = |kind: &str| -> Option<(f64, f64)> {
        let line = text
            .lines()
            .find(|line| line.split_whitespace().next() == Some(kind))?;
        let field = |name: &str| -> Option<f64> {
            line.split_whitespace()
                .find_map(|part| part.strip_prefix(name)?.strip_prefix('='))
                .and_then(|value| value.parse::<f64>().ok())
                .filter(|value| (0.0..=100.0).contains(value))
        };
        Some((field("avg10")?, field("avg60")?))
    };
    let (some_avg10, some_avg60) = averages("some")?;
    let (full_avg10, full_avg60) = averages("full")?;
    Some(MemoryStall {
        some_avg10,
        some_avg60,
        full_avg10,
        full_avg60,
    })
}

/// What `/proc/meminfo` says about memory, in bytes.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct MemInfo {
    /// Installed memory.
    pub total_bytes: Option<u64>,
    /// Memory a new process could have without pushing anything out.
    pub available_bytes: Option<u64>,
    /// The swap area.
    pub swap_total_bytes: Option<u64>,
    /// The most the kernel will commit, under its strict accounting.
    pub commit_limit_bytes: Option<u64>,
    /// What is committed now.
    pub committed_bytes: Option<u64>,
}

/// Reads the memory figures.
pub fn meminfo(text: &str) -> MemInfo {
    MemInfo {
        total_bytes: crate::text::size_field(text, "MemTotal"),
        available_bytes: crate::text::size_field(text, "MemAvailable"),
        swap_total_bytes: crate::text::size_field(text, "SwapTotal"),
        commit_limit_bytes: crate::text::size_field(text, "CommitLimit"),
        committed_bytes: crate::text::size_field(text, "Committed_AS"),
    }
}

/// The processor's name and vendor from `/proc/cpuinfo`.
pub fn cpuinfo(text: &str) -> (Option<String>, CpuVendor) {
    let model = crate::text::field(text, "model name")
        .or_else(|| crate::text::field(text, "Model"))
        .or_else(|| crate::text::field(text, "Hardware"))
        .or_else(|| crate::text::field(text, "CPU implementer").map(|id| implementer(&id)));
    let vendor = match crate::text::field(text, "vendor_id").as_deref() {
        Some("GenuineIntel") => CpuVendor::Intel,
        Some("AuthenticAMD") => CpuVendor::Amd,
        _ => model
            .as_deref()
            .map_or(CpuVendor::Other, crate::cpu::vendor_from_model),
    };
    (model, vendor)
}

/// The name of an ARM implementer identifier, for the processors that carry no model string.
fn implementer(id: &str) -> String {
    match crate::text::hex(id) {
        Some(0x41) => "ARM".to_owned(),
        Some(0x51) => "Qualcomm".to_owned(),
        Some(0xc0) => "Ampere".to_owned(),
        Some(0x61) => "Apple".to_owned(),
        _ => format!("implementer {id}"),
    }
}

/// How many cores of each kind a machine has, from the per-core capacity files.
///
/// The highest capacity is the performance kind; everything slower is counted together. Where
/// every core has the same capacity, they are all performance cores and the efficiency count is
/// zero — a fact, not a missing value (spec F02, D-F02-18).
pub fn core_split(capacities: &[u64]) -> (u32, u32) {
    if capacities.is_empty() {
        return (0, 0);
    }
    let highest = capacities.iter().copied().max().unwrap_or(0);
    let performance = capacities.iter().filter(|value| **value == highest).count();
    (
        u32::try_from(performance).unwrap_or(0),
        u32::try_from(capacities.len() - performance).unwrap_or(0),
    )
}

/// A list of processor numbers as the kernel writes one (`0-3,8,10-11`), in order and without
/// repeats. `None` when the text is not such a list.
pub fn cpu_list(text: &str) -> Option<Vec<u32>> {
    let text = text.trim();
    if text.is_empty() {
        return Some(Vec::new());
    }
    let mut cpus = std::collections::BTreeSet::new();
    for part in text.split(',') {
        let part = part.trim();
        match part.split_once('-') {
            Some((first, last)) => {
                let (first, last): (u32, u32) = (first.parse().ok()?, last.parse().ok()?);
                if last < first || last - first > 65_536 {
                    return None;
                }
                cpus.extend(first..=last);
            }
            None => {
                cpus.insert(part.parse().ok()?);
            }
        }
    }
    Some(cpus.into_iter().collect())
}

/// The processors this process may run on, from `/proc/self/status` (`Cpus_allowed_list`): what
/// a container's or a person's affinity leaves it, which can be fewer than the machine has.
pub fn allowed_cpus(status: &str) -> Option<Vec<u32>> {
    status
        .lines()
        .find_map(|line| line.strip_prefix("Cpus_allowed_list:"))
        .and_then(cpu_list)
}

/// How many processors' worth of time the control group allows, rounded up (spec F02, D-F02-84):
/// the second layout's `cpu.max` (`150000 100000` is two), else the first layout's quota and
/// period. `None` where no limit is set (`max`, `-1`) or nothing could be read.
pub fn cpu_quota(
    cpu_max: Option<&str>,
    cfs_quota: Option<&str>,
    cfs_period: Option<&str>,
) -> Option<u32> {
    let whole = |quota: u64, period: u64| -> Option<u32> {
        (quota > 0 && period > 0).then(|| u32::try_from(quota.div_ceil(period)).unwrap_or(u32::MAX))
    };
    if let Some(text) = cpu_max {
        let mut parts = text.split_whitespace();
        let quota = parts.next()?;
        if quota == "max" {
            return None;
        }
        let period = parts
            .next()
            .and_then(|value| value.parse().ok())
            .unwrap_or(100_000);
        return whole(quota.parse().ok()?, period);
    }
    let quota: i64 = cfs_quota?.trim().parse().ok()?;
    let period: u64 = cfs_period?.trim().parse().ok()?;
    whole(u64::try_from(quota).ok()?, period)
}

/// One logical processor as the kernel's topology describes it.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CpuTopology {
    /// Its number.
    pub cpu: u32,
    /// `topology/physical_package_id`.
    pub package: Option<String>,
    /// `topology/core_id`.
    pub core: Option<String>,
    /// `cpu_capacity`, where the kernel writes one (processors with cores of two kinds).
    pub capacity: Option<u64>,
}

/// The core counts a process can use, and how the split between kinds was known (spec F02,
/// D-F02-18, D-F02-84).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct CoreCounts {
    /// Cores of the fastest kind.
    pub performance: Option<u32>,
    /// Cores of every slower kind.
    pub efficiency: Option<u32>,
    /// Cores of every kind.
    pub physical: Option<u32>,
    /// Whether the kernel separated the kinds (`cpu_capacity`, or the two processor-event
    /// devices of a hybrid Intel processor), as opposed to stating none: then every core is one
    /// kind, which is a fact derived from the absence of a split.
    pub split_by_kernel: bool,
}

/// The core counts this process can use (spec F02, D-F02-18, D-F02-84).
///
/// Only the processors it may run on count (`allowed`, its affinity); a core is its package and
/// its core id. The kinds come from `cpu_capacity`, else from the lists of the hybrid processor's
/// two event devices (`hybrid`: the fast kind's processors, then the other's), else there is one
/// kind and every core is a performance core. Then the control group's quota caps the counts: a
/// container allowed two processors' worth of time runs two threads at once, however many cores
/// the host has, so it reports two. Last, no count exceeds `logical`, the system's own count of the
/// processors this process may use: a core count above the threads that can run is never a fact
/// about this process.
pub fn core_counts(
    cpus: &[CpuTopology],
    allowed: Option<&[u32]>,
    hybrid: Option<(&[u32], &[u32])>,
    quota: Option<u32>,
    logical: u32,
) -> CoreCounts {
    let usable: Vec<&CpuTopology> = cpus
        .iter()
        .filter(|cpu| allowed.is_none_or(|allowed| allowed.contains(&cpu.cpu)))
        .collect();
    if usable.is_empty() {
        return CoreCounts::default();
    }
    // A core's key; without topology each logical processor stands for itself.
    let key = |cpu: &CpuTopology| match (&cpu.package, &cpu.core) {
        (Some(package), Some(core)) => format!("{package}:{core}"),
        _ => format!("cpu{}", cpu.cpu),
    };
    let topology_known = usable
        .iter()
        .all(|cpu| cpu.package.is_some() && cpu.core.is_some());
    let cores: std::collections::BTreeSet<String> = usable.iter().map(|cpu| key(cpu)).collect();
    let count =
        |set: &std::collections::BTreeSet<String>| u32::try_from(set.len()).unwrap_or(u32::MAX);

    let (mut performance, mut efficiency, split_by_kernel) =
        if usable.iter().all(|cpu| cpu.capacity.is_some()) {
            // A core's capacity is its fastest thread's.
            let mut by_core: std::collections::BTreeMap<String, u64> =
                std::collections::BTreeMap::new();
            for cpu in &usable {
                let entry = by_core.entry(key(cpu)).or_insert(0);
                *entry = (*entry).max(cpu.capacity.unwrap_or(0));
            }
            let capacities: Vec<u64> = by_core.into_values().collect();
            let (performance, efficiency) = core_split(&capacities);
            (performance, efficiency, true)
        } else if let Some((fast, slow)) = hybrid {
            let of = |list: &[u32]| -> std::collections::BTreeSet<String> {
                usable
                    .iter()
                    .filter(|cpu| list.contains(&cpu.cpu))
                    .map(|cpu| key(cpu))
                    .collect()
            };
            (count(&of(fast)), count(&of(slow)), true)
        } else {
            (count(&cores), 0, false)
        };
    let ceiling = quota.unwrap_or(u32::MAX).min(logical.max(1));
    performance = performance.min(ceiling);
    efficiency = efficiency.min(ceiling.saturating_sub(performance));
    CoreCounts {
        performance: Some(performance),
        efficiency: Some(efficiency),
        physical: topology_known.then(|| count(&cores).min(ceiling)),
        split_by_kernel,
    }
}

/// Whether this process is inside a Windows Subsystem for Linux guest.
pub fn inside_wsl(proc_version: &str) -> bool {
    let text = proc_version.to_ascii_lowercase();
    text.contains("microsoft") || text.contains("wsl")
}

/// Which container runtime this process is inside, from the markers each one leaves.
pub fn container_runtime(
    docker_marker: bool,
    container_marker: bool,
    kubernetes_env: bool,
    cgroup: &str,
) -> Option<ContainerRuntime> {
    if kubernetes_env {
        return Some(ContainerRuntime::Kubernetes);
    }
    if container_marker {
        return Some(ContainerRuntime::Podman);
    }
    let cgroup = cgroup.to_ascii_lowercase();
    if cgroup.contains("docker") || docker_marker {
        return Some(ContainerRuntime::Docker);
    }
    if cgroup.contains("containerd") || cgroup.contains("crio") {
        return Some(ContainerRuntime::Containerd);
    }
    None
}

/// The memory limit a control group imposes, which is the real bound inside a container.
///
/// The file holds `max` when there is no limit, and some systems write a number so large it
/// means the same thing.
pub fn cgroup_limit(text: &str, total_bytes: u64) -> Option<u64> {
    let text = text.trim();
    if text.is_empty() || text == "max" {
        return None;
    }
    let value: u64 = text.parse().ok()?;
    (value > 0 && value < total_bytes).then_some(value)
}

/// What a power-supply folder says, from its `type`, `online` and `capacity` files.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PowerSupply {
    /// Whether the machine is on mains power.
    pub ac_online: Option<bool>,
    /// Whether a battery is fitted.
    pub battery_present: bool,
    /// How full it is.
    pub battery_percent: Option<u32>,
}

/// Folds one supply's files into the machine's power state.
pub fn power_supply(into: &mut PowerSupply, kind: &str, online: &str, capacity: &str) {
    match kind.trim() {
        "Mains" | "USB" | "USB_PD" | "USB_PD_DRP" => {
            if let Some(value) = crate::text::number(online) {
                into.ac_online = Some(into.ac_online.unwrap_or(false) || value == 1);
            }
        }
        "Battery" => {
            into.battery_present = true;
            if let Some(value) = crate::text::number(capacity) {
                into.battery_percent = Some(u32::try_from(value.min(100)).unwrap_or(100));
            }
        }
        _ => {}
    }
}

/// Whether a default route exists, from `/proc/net/route`.
///
/// A route is not a working connection, which is why it is recorded at medium confidence; it is,
/// however, the only answer that costs no outbound request.
pub fn default_route(text: &str) -> bool {
    text.lines().skip(1).any(|line| {
        let mut fields = line.split_whitespace();
        let _interface = fields.next();
        fields.next() == Some("00000000")
    })
}

/// What a block device's `rotational` file says it is made of.
pub fn media_from_rotational(text: &str) -> StorageMedia {
    match text.trim() {
        "0" => StorageMedia::Ssd,
        "1" => StorageMedia::Hdd,
        _ => StorageMedia::Unknown,
    }
}

/// Whether a processor has been held back by heat, from its throttle counters.
pub fn thermal_state(core_throttle_count: Option<u64>) -> Option<ThermalState> {
    core_throttle_count.map(|count| {
        if count > 0 {
            ThermalState::Serious
        } else {
            ThermalState::Nominal
        }
    })
}

/// The memory kind a firmware string names, for the systems that expose one.
pub fn memory_kind(text: &str) -> Option<MemoryKind> {
    let text = text.trim().to_ascii_lowercase();
    Some(match text.as_str() {
        "ddr3" => MemoryKind::Ddr3,
        "ddr4" => MemoryKind::Ddr4,
        "ddr5" => MemoryKind::Ddr5,
        "lpddr4" => MemoryKind::Lpddr4,
        "lpddr4x" => MemoryKind::Lpddr4x,
        "lpddr5" => MemoryKind::Lpddr5,
        "lpddr5x" => MemoryKind::Lpddr5x,
        _ => return None,
    })
}

/// The memory a graphics device of the open driver reports, from one of its `mem_info_*` files.
pub fn mem_info(text: &str) -> Option<u64> {
    crate::text::number(text.trim())
}

/// A C library version as the library states it, kept only when it is a dotted number
/// (`2.39`, `1.2.5`), so that a knowledge-base rule can compare it.
pub fn libc_version(text: &str) -> Option<String> {
    let text = text.trim();
    let mut parts = text.split('.');
    let well_formed = parts.clone().count() >= 2
        && parts.all(|part| !part.is_empty() && part.chars().all(|c| c.is_ascii_digit()));
    well_formed.then(|| text.to_owned())
}

/// Whether a file name in `/lib` is musl's dynamic loader (`ld-musl-x86_64.so.1`).
pub fn is_musl_loader(file_name: &str) -> bool {
    file_name.starts_with("ld-musl-") && file_name.ends_with(".so.1")
}

/// Whether a PCI device's `removable` attribute says it can be unplugged. The kernel writes
/// `removable`, `fixed` or `unknown`.
pub fn pci_removable(text: &str) -> Option<bool> {
    match text.trim() {
        "removable" => Some(true),
        "fixed" => Some(false),
        _ => None,
    }
}

/// Whether this process is a member of the group `name` (spec F02, D-F02-78): its own groups from
/// `/proc/self/status`, the group's ids from `/etc/group`. A group the file does not define is
/// `not_applicable` — one a directory service defines is not seen, and is never "not a member";
/// a status without its groups line is `parse_failed`.
pub fn in_group(status: &str, group_file: &str, name: &str) -> Result<bool, UnknownReason> {
    let wanted: Vec<u32> = group_file
        .lines()
        .filter(|line| line.split(':').next() == Some(name))
        .filter_map(|line| line.split(':').nth(2))
        .filter_map(|id| id.trim().parse().ok())
        .collect();
    if wanted.is_empty() {
        return Err(UnknownReason::NotApplicable);
    }
    let groups = status
        .lines()
        .find_map(|line| line.strip_prefix("Groups:"))
        .ok_or(UnknownReason::ParseFailed)?;
    Ok(groups
        .split_whitespace()
        .filter_map(|id| id.parse::<u32>().ok())
        .any(|id| wanted.contains(&id)))
}

/// What `access(2)` answered for AMD's compute device node, as the fact (spec F02, D-F02-76): with
/// no AMD card the question does not arise; with one, a missing node is the kernel's compute
/// driver not being there.
pub fn compute_device_access(
    answer: Result<(), std::io::ErrorKind>,
    has_amd_card: bool,
) -> Result<bool, UnknownReason> {
    if !has_amd_card {
        return Err(UnknownReason::NotApplicable);
    }
    match answer {
        Ok(()) => Ok(true),
        Err(std::io::ErrorKind::PermissionDenied) => Ok(false),
        Err(std::io::ErrorKind::NotFound) => Err(UnknownReason::FileAbsent),
        Err(_) => Err(UnknownReason::ApiFailed),
    }
}

/// Whether a file name is AMD's HIP runtime library by its versioned name (`libamdhip64.so.6`,
/// `libamdhip64.so.6.2.60204`), which is what a program built against it loads (spec F02,
/// D-F02-76).
pub fn is_hip_runtime(file_name: &str) -> bool {
    file_name
        .strip_prefix("libamdhip64.so.")
        .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// The version a `ROCm` install writes in its `.info/version` file (`6.2.4-120` is `6.2.4`): the
/// first line, without its build number (spec F02, D-F02-76).
pub fn rocm_version(text: &str) -> Option<String> {
    let line = text.lines().next()?.trim();
    let version = line.split('-').next()?.trim();
    (version.starts_with(|c: char| c.is_ascii_digit())
        && version.chars().all(|c| c.is_ascii_digit() || c == '.'))
    .then(|| version.to_owned())
}

/// What the header of AMD's metrics file says the card is (spec F02, D-F02-80): its format
/// revision is 1 for a discrete card's metrics and 2 or 3 for an APU's, as the driver's interface
/// header defines them. The header is a 16-bit size, then the format and the content revision.
pub fn amd_metrics_kind(bytes: &[u8]) -> Option<GpuKind> {
    match bytes.get(..4)?[2] {
        1 => Some(GpuKind::Discrete),
        2 | 3 => Some(GpuKind::Integrated),
        _ => None,
    }
}

/// A card's kind from what the kernel says of it (spec F02, D-F02-80). An AMD card's comes from
/// its metrics header only — `boot_vga` marks the firmware's boot display, which on a desktop is
/// its one discrete card — and a sleeping one is left to the readers that follow, because reading
/// its metrics would wake it. NVIDIA's cards on this bus are discrete. Intel's boot display is its
/// integrated graphics; Level Zero corrects it later where it knows better.
pub fn sysfs_kind(
    vendor: GpuVendor,
    boot_vga: Option<bool>,
    suspended: bool,
    metrics: Option<&[u8]>,
) -> GpuKind {
    match vendor {
        GpuVendor::Amd if suspended => GpuKind::Unknown,
        GpuVendor::Amd => metrics
            .and_then(amd_metrics_kind)
            .unwrap_or(GpuKind::Unknown),
        GpuVendor::Nvidia => GpuKind::Discrete,
        _ if boot_vga == Some(true) => GpuKind::Integrated,
        _ => GpuKind::Unknown,
    }
}

/// What reading the firmware's table on Linux tells, when it could not be read (spec F02,
/// D-F02-77): most systems let only the administrator read it, and a board described by a
/// device tree has none.
pub fn firmware_table_unread(kind: std::io::ErrorKind) -> UnknownReason {
    match kind {
        std::io::ErrorKind::PermissionDenied => UnknownReason::NeedsAdmin,
        std::io::ErrorKind::NotFound => UnknownReason::FileAbsent,
        _ => UnknownReason::ApiFailed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GROUPS: &str = "root:x:0:\nvideo:x:44:alice\nrender:x:109:\nalice:x:1000:\n";

    /// Eight logical processors on four cores of one package, as an ordinary x86 machine's
    /// topology files say, with no `cpu_capacity` (spec F02, A-F02-72).
    fn plain_machine() -> Vec<CpuTopology> {
        (0..8)
            .map(|cpu| CpuTopology {
                cpu,
                package: Some("0".to_owned()),
                core: Some((cpu % 4).to_string()),
                capacity: None,
            })
            .collect()
    }

    #[test]
    fn a_processor_list_is_read_as_the_kernel_writes_it() {
        assert_eq!(cpu_list("0-3,8,10-11\n"), Some(vec![0, 1, 2, 3, 8, 10, 11]));
        assert_eq!(cpu_list("5"), Some(vec![5]));
        assert_eq!(cpu_list(""), Some(Vec::new()));
        assert_eq!(cpu_list("3-1"), None);
        assert_eq!(cpu_list("a-b"), None);
        assert_eq!(
            allowed_cpus("Name:\tfire\nCpus_allowed:\tff\nCpus_allowed_list:\t0-1,4\n"),
            Some(vec![0, 1, 4])
        );
        assert_eq!(allowed_cpus("Name:\tfire\n"), None);
    }

    #[test]
    fn the_control_groups_quota_is_whole_processors_rounded_up() {
        // The second layout: `cpu.max`.
        assert_eq!(cpu_quota(Some("max 100000\n"), None, None), None);
        assert_eq!(cpu_quota(Some("200000 100000\n"), None, None), Some(2));
        assert_eq!(cpu_quota(Some("150000 100000"), None, None), Some(2));
        assert_eq!(cpu_quota(Some("50000 100000"), None, None), Some(1));
        // The first layout: quota and period, `-1` for none.
        assert_eq!(cpu_quota(None, Some("-1\n"), Some("100000\n")), None);
        assert_eq!(cpu_quota(None, Some("400000\n"), Some("100000\n")), Some(4));
        assert_eq!(cpu_quota(None, None, None), None);
    }

    #[test]
    fn an_ordinary_processor_has_one_kind_and_every_core_is_a_performance_core() {
        // The bug the nightly's container met: no `cpu_capacity`, so no split, so `null` — where
        // D-F02-18 says every core is then a performance core.
        let counts = core_counts(&plain_machine(), None, None, None, 8);
        assert_eq!(counts.performance, Some(4));
        assert_eq!(counts.efficiency, Some(0));
        assert_eq!(counts.physical, Some(4));
        assert!(!counts.split_by_kernel);
    }

    #[test]
    fn a_container_reports_what_its_affinity_and_its_quota_leave_it() {
        // An affinity of two cores' four threads.
        let counts = core_counts(&plain_machine(), Some(&[0, 1, 4, 5]), None, None, 4);
        assert_eq!((counts.performance, counts.physical), (Some(2), Some(2)));
        // A quota of one processor's worth on the whole machine: one thread at a time, and no
        // more cores than that.
        let counts = core_counts(&plain_machine(), None, None, Some(1), 1);
        assert_eq!((counts.performance, counts.efficiency), (Some(1), Some(0)));
        assert_eq!(counts.physical, Some(1));
        // A quota larger than the machine changes nothing.
        let counts = core_counts(&plain_machine(), None, None, Some(64), 8);
        assert_eq!(counts.performance, Some(4));
        // Nothing allowed that the topology lists: nothing known.
        assert_eq!(
            core_counts(&plain_machine(), Some(&[99]), None, None, 1),
            CoreCounts::default()
        );
    }

    #[test]
    fn in_a_container_no_core_count_exceeds_what_the_process_may_use() {
        // The pipeline's runner: a host of 72 processors, one thread a core (SMT off), across two
        // packages; the container's affinity is 12 of them. Before D-F02-84 it read
        // `logical: 12, physical: 36, performance: null`.
        let host: Vec<CpuTopology> = (0..72)
            .map(|cpu| CpuTopology {
                cpu,
                package: Some((cpu / 36).to_string()),
                core: Some((cpu % 36).to_string()),
                capacity: None,
            })
            .collect();
        let allowed: Vec<u32> = (24..36).collect();
        let counts = core_counts(&host, Some(&allowed), None, None, 12);
        assert_eq!(counts.performance, Some(12));
        assert_eq!(counts.efficiency, Some(0));
        assert_eq!(counts.physical, Some(12));
        // The same container under a quota of four processors' worth.
        let counts = core_counts(&host, Some(&allowed), None, Some(4), 4);
        assert_eq!((counts.performance, counts.physical), (Some(4), Some(4)));
        // Whatever the inputs, no core count exceeds the processors the process may use.
        for (allowed, quota, logical) in [
            (None, None, 72),
            (Some(allowed.as_slice()), None, 12),
            (Some(allowed.as_slice()), Some(3), 3),
            (None, Some(150), 72),
            (None, None, 10),
        ] {
            let counts = core_counts(&host, allowed, None, quota, logical);
            assert!(counts.physical.unwrap_or(0) <= logical, "{counts:?}");
            assert!(
                counts.performance.unwrap_or(0) + counts.efficiency.unwrap_or(0) <= logical,
                "{counts:?}"
            );
        }
    }

    #[test]
    fn the_kernel_separates_the_kinds_by_capacity_or_by_the_hybrid_event_devices() {
        // Four big cores and four little ones, no threads shared (an ARM phone or laptop).
        let arm: Vec<CpuTopology> = (0..8)
            .map(|cpu| CpuTopology {
                cpu,
                package: Some("0".to_owned()),
                core: Some(cpu.to_string()),
                capacity: Some(if cpu < 4 { 1024 } else { 430 }),
            })
            .collect();
        let counts = core_counts(&arm, None, None, None, 8);
        assert_eq!((counts.performance, counts.efficiency), (Some(4), Some(4)));
        assert!(counts.split_by_kernel);
        // Under a quota of six: four fast ones, then two of the others.
        let counts = core_counts(&arm, None, None, Some(6), 6);
        assert_eq!((counts.performance, counts.efficiency), (Some(4), Some(2)));

        // A hybrid Intel processor: two fast cores with two threads each (0-3), four slow ones
        // (4-7), as the `cpu_core` and `cpu_atom` event devices list them.
        let intel: Vec<CpuTopology> = (0..8)
            .map(|cpu| CpuTopology {
                cpu,
                package: Some("0".to_owned()),
                core: Some(if cpu < 4 {
                    (cpu / 2).to_string()
                } else {
                    (cpu + 4).to_string()
                }),
                capacity: None,
            })
            .collect();
        let counts = core_counts(&intel, None, Some((&[0, 1, 2, 3], &[4, 5, 6, 7])), None, 8);
        assert_eq!((counts.performance, counts.efficiency), (Some(2), Some(4)));
        assert_eq!(counts.physical, Some(6));
    }

    #[test]
    fn group_membership_is_the_processs_own_groups_against_the_group_file() {
        // spec F02, A-F02-67.
        let member_of_both = "Name:\tfire\nUid:\t1000\nGroups:\t44 109 1000 \n";
        assert_eq!(in_group(member_of_both, GROUPS, "video"), Ok(true));
        assert_eq!(in_group(member_of_both, GROUPS, "render"), Ok(true));
        let member_of_one = "Groups:\t44 1000\n";
        assert_eq!(in_group(member_of_one, GROUPS, "video"), Ok(true));
        assert_eq!(in_group(member_of_one, GROUPS, "render"), Ok(false));
        let of_neither = "Groups:\t1000\n";
        assert_eq!(in_group(of_neither, GROUPS, "video"), Ok(false));
        // No groups at all is a member of none.
        assert_eq!(in_group("Groups:\n", GROUPS, "video"), Ok(false));
        // A system that defines no such group.
        assert_eq!(
            in_group(member_of_both, "root:x:0:\n", "video"),
            Err(UnknownReason::NotApplicable)
        );
        // `videos` is not `video`.
        assert_eq!(
            in_group(member_of_both, "videos:x:44:\n", "video"),
            Err(UnknownReason::NotApplicable)
        );
        assert_eq!(
            in_group("Name:\tfire\n", GROUPS, "video"),
            Err(UnknownReason::ParseFailed)
        );
    }

    #[test]
    fn the_compute_device_nodes_access_is_what_the_system_answered() {
        use std::io::ErrorKind;
        assert_eq!(compute_device_access(Ok(()), true), Ok(true));
        assert_eq!(
            compute_device_access(Err(ErrorKind::PermissionDenied), true),
            Ok(false)
        );
        assert_eq!(
            compute_device_access(Err(ErrorKind::NotFound), true),
            Err(UnknownReason::FileAbsent)
        );
        assert_eq!(
            compute_device_access(Err(ErrorKind::Other), true),
            Err(UnknownReason::ApiFailed)
        );
        // No AMD card: the question does not arise, whatever the node.
        assert_eq!(
            compute_device_access(Ok(()), false),
            Err(UnknownReason::NotApplicable)
        );
    }

    #[test]
    fn the_hip_runtime_is_found_by_its_versioned_name_and_rocms_version_by_its_file() {
        assert!(is_hip_runtime("libamdhip64.so.6"));
        assert!(is_hip_runtime("libamdhip64.so.6.2.60204"));
        assert!(is_hip_runtime("libamdhip64.so.7"));
        assert!(!is_hip_runtime("libamdhip64.so"));
        assert!(!is_hip_runtime("libamdhip64.so.debug"));
        assert!(!is_hip_runtime("libamdhip64_static.a"));
        assert_eq!(rocm_version("6.2.4-120\n").as_deref(), Some("6.2.4"));
        assert_eq!(rocm_version("7.0.1\n").as_deref(), Some("7.0.1"));
        assert_eq!(rocm_version("  6.4.0-15396  ").as_deref(), Some("6.4.0"));
        assert_eq!(rocm_version(""), None);
        assert_eq!(rocm_version("unknown\n"), None);
    }

    #[test]
    fn an_amd_cards_kind_comes_from_its_metrics_header_never_from_boot_vga() {
        // spec F02, A-F02-69. Headers as the driver writes them: size, format, content.
        let discrete = [0x78, 0x00, 1, 3, 0, 0];
        let apu = [0x60, 0x00, 2, 2, 0, 0];
        let newer_apu = [0x90, 0x00, 3, 0, 0, 0];
        assert_eq!(amd_metrics_kind(&discrete), Some(GpuKind::Discrete));
        assert_eq!(amd_metrics_kind(&apu), Some(GpuKind::Integrated));
        assert_eq!(amd_metrics_kind(&newer_apu), Some(GpuKind::Integrated));
        assert_eq!(amd_metrics_kind(&[0x10, 0x00, 9, 0]), None);
        assert_eq!(amd_metrics_kind(&[0x10, 0x00]), None);
        assert_eq!(amd_metrics_kind(&[]), None);

        // The desktop whose only card is an AMD one: the boot display, and discrete.
        assert_eq!(
            sysfs_kind(GpuVendor::Amd, Some(true), false, Some(&discrete)),
            GpuKind::Discrete
        );
        assert_eq!(
            sysfs_kind(GpuVendor::Amd, Some(true), false, Some(&apu)),
            GpuKind::Integrated
        );
        // No metrics file: not told; a sleeping card: not read, not told.
        assert_eq!(
            sysfs_kind(GpuVendor::Amd, Some(true), false, None),
            GpuKind::Unknown
        );
        assert_eq!(
            sysfs_kind(GpuVendor::Amd, Some(false), true, Some(&discrete)),
            GpuKind::Unknown
        );
        assert_eq!(
            sysfs_kind(GpuVendor::Nvidia, Some(true), false, None),
            GpuKind::Discrete
        );
        assert_eq!(
            sysfs_kind(GpuVendor::Intel, Some(true), false, None),
            GpuKind::Integrated
        );
        assert_eq!(
            sysfs_kind(GpuVendor::Intel, Some(false), false, None),
            GpuKind::Unknown
        );
    }

    #[test]
    fn an_unread_firmware_table_says_why() {
        use std::io::ErrorKind;
        assert_eq!(
            firmware_table_unread(ErrorKind::PermissionDenied),
            UnknownReason::NeedsAdmin
        );
        assert_eq!(
            firmware_table_unread(ErrorKind::NotFound),
            UnknownReason::FileAbsent
        );
        assert_eq!(
            firmware_table_unread(ErrorKind::Interrupted),
            UnknownReason::ApiFailed
        );
    }

    /// The kernel's `/proc/pressure/memory`, in its documented layout (A-F02-52).
    #[test]
    fn the_pressure_stall_figures_are_read_and_a_malformed_file_is_refused() {
        let text = "some avg10=1.53 avg60=0.87 avg300=0.25 total=123456\n\
                    full avg10=0.00 avg60=0.12 avg300=0.04 total=2345\n";
        let stall = pressure_stall(text).unwrap();
        assert!((stall.some_avg10 - 1.53).abs() < 1e-9);
        assert!((stall.some_avg60 - 0.87).abs() < 1e-9);
        assert!(stall.full_avg10.abs() < 1e-9);
        assert!((stall.full_avg60 - 0.12).abs() < 1e-9);
        for malformed in [
            "",
            "some avg10=1.0 avg60=1.0 avg300=1.0 total=1\n",
            "some avg10=x avg60=1.0\nfull avg10=0 avg60=0\n",
            "some avg10=101 avg60=1.0\nfull avg10=0 avg60=0\n",
            "some avg60=1.0\nfull avg10=0 avg60=0\n",
        ] {
            assert_eq!(pressure_stall(malformed), None, "{malformed:?}");
        }
    }

    #[test]
    fn a_c_library_version_is_kept_only_when_it_is_a_dotted_number() {
        assert_eq!(libc_version("2.39\n").as_deref(), Some("2.39"));
        assert_eq!(libc_version("1.2.5").as_deref(), Some("1.2.5"));
        assert_eq!(libc_version("2"), None);
        assert_eq!(libc_version("2.39-0ubuntu8"), None);
        assert_eq!(libc_version(""), None);
    }

    #[test]
    fn musl_is_recognised_by_its_loader_file() {
        assert!(is_musl_loader("ld-musl-x86_64.so.1"));
        assert!(is_musl_loader("ld-musl-aarch64.so.1"));
        assert!(!is_musl_loader("ld-linux-x86-64.so.2"));
    }

    #[test]
    fn the_bus_says_whether_a_device_can_be_unplugged() {
        assert_eq!(pci_removable("removable\n"), Some(true));
        assert_eq!(pci_removable("fixed\n"), Some(false));
        assert_eq!(pci_removable("unknown\n"), None);
    }

    #[test]
    fn the_distribution_describes_itself() {
        let text = "PRETTY_NAME=\"Ubuntu 24.04.1 LTS\"\nNAME=\"Ubuntu\"\nID=ubuntu\nVERSION_ID=\"24.04\"\n";
        let distro = os_release(text);
        assert_eq!(distro.id.as_deref(), Some("ubuntu"));
        assert_eq!(distro.version.as_deref(), Some("24.04"));
        assert_eq!(os_release(""), Distro::default());
    }

    #[test]
    fn the_memory_figures_are_read_in_bytes() {
        let text = "MemTotal:       32836068 kB\nMemFree:  1000 kB\nMemAvailable:    4348036 kB\nSwapTotal:  2097148 kB\nCommitLimit:    18515180 kB\nCommitted_AS:   12345678 kB\n";
        let memory = meminfo(text);
        assert_eq!(memory.total_bytes, Some(32_836_068 * 1024));
        assert_eq!(memory.available_bytes, Some(4_348_036 * 1024));
        assert_eq!(memory.swap_total_bytes, Some(2_097_148 * 1024));
        assert_eq!(memory.commit_limit_bytes, Some(18_515_180 * 1024));
        assert_eq!(memory.committed_bytes, Some(12_345_678 * 1024));
    }

    #[test]
    fn the_processor_names_itself_on_x86_and_is_identified_by_number_on_arm() {
        let x86 = "vendor_id\t: GenuineIntel\nmodel name\t: 13th Gen Intel(R) Core(TM) i7-1360P\n";
        let (model, vendor) = cpuinfo(x86);
        assert_eq!(
            model.as_deref(),
            Some("13th Gen Intel(R) Core(TM) i7-1360P")
        );
        assert_eq!(vendor, CpuVendor::Intel);

        let arm = "processor\t: 0\nCPU implementer\t: 0x41\nCPU part\t: 0xd0c\n";
        let (model, vendor) = cpuinfo(arm);
        assert_eq!(model.as_deref(), Some("ARM"));
        assert_eq!(vendor, CpuVendor::Arm);

        let amd = "vendor_id\t: AuthenticAMD\nmodel name\t: AMD Ryzen 9 7950X\n";
        assert_eq!(cpuinfo(amd).1, CpuVendor::Amd);
    }

    #[test]
    fn cores_of_one_kind_are_all_performance_cores() {
        assert_eq!(core_split(&[1024, 1024, 1024, 1024]), (4, 0));
        assert_eq!(core_split(&[1024, 1024, 512, 512, 512, 512]), (2, 4));
        assert_eq!(core_split(&[]), (0, 0));
    }

    #[test]
    fn a_subsystem_guest_is_recognised_from_the_kernel_it_runs() {
        assert!(inside_wsl(
            "Linux version 6.6.1-microsoft-standard-WSL2 (gcc 13)"
        ));
        assert!(!inside_wsl("Linux version 6.8.0-45-generic (gcc 13)"));
    }

    #[test]
    fn each_container_runtime_is_recognised_from_its_own_marker() {
        assert_eq!(
            container_runtime(true, false, false, ""),
            Some(ContainerRuntime::Docker)
        );
        assert_eq!(
            container_runtime(false, true, false, ""),
            Some(ContainerRuntime::Podman)
        );
        assert_eq!(
            container_runtime(false, false, true, ""),
            Some(ContainerRuntime::Kubernetes)
        );
        assert_eq!(
            container_runtime(false, false, false, "0::/system.slice/containerd.service"),
            Some(ContainerRuntime::Containerd)
        );
        assert_eq!(
            container_runtime(false, false, false, "0::/user.slice"),
            None
        );
    }

    #[test]
    fn a_control_group_limit_counts_only_when_it_is_lower_than_the_machine() {
        let total = 32 * 1024 * 1024 * 1024;
        assert_eq!(cgroup_limit("max", total), None);
        assert_eq!(cgroup_limit("", total), None);
        assert_eq!(cgroup_limit("8589934592", total), Some(8_589_934_592));
        assert_eq!(cgroup_limit("9223372036854771712", total), None);
    }

    #[test]
    fn the_power_supplies_fold_into_one_state() {
        let mut power = PowerSupply::default();
        power_supply(&mut power, "Mains", "1", "");
        power_supply(&mut power, "Battery", "", "87");
        assert_eq!(power.ac_online, Some(true));
        assert!(power.battery_present);
        assert_eq!(power.battery_percent, Some(87));

        let mut unplugged = PowerSupply::default();
        power_supply(&mut unplugged, "Mains", "0", "");
        assert_eq!(unplugged.ac_online, Some(false));
        assert!(!unplugged.battery_present);
    }

    #[test]
    fn a_default_route_is_found_in_the_routing_table() {
        let table =
            "Iface\tDestination\tGateway\nenp0s3\t00000000\t0102000A\nenp0s3\t0002000A\t00000000\n";
        assert!(default_route(table));
        let local_only = "Iface\tDestination\tGateway\nlo\t0000007F\t00000000\n";
        assert!(!default_route(local_only));
        assert!(!default_route(""));
    }

    #[test]
    fn a_block_device_says_what_it_is_made_of() {
        assert_eq!(media_from_rotational("0\n"), StorageMedia::Ssd);
        assert_eq!(media_from_rotational("1\n"), StorageMedia::Hdd);
        assert_eq!(media_from_rotational(""), StorageMedia::Unknown);
    }

    #[test]
    fn a_throttle_counter_above_zero_says_the_processor_was_held_back() {
        assert_eq!(thermal_state(Some(0)), Some(ThermalState::Nominal));
        assert_eq!(thermal_state(Some(12)), Some(ThermalState::Serious));
        assert_eq!(thermal_state(None), None);
    }

    #[test]
    fn a_device_memory_file_is_read_as_a_number() {
        assert_eq!(mem_info("4294967296\n"), Some(4_294_967_296));
        assert_eq!(mem_info("not a number"), None);
    }

    #[test]
    fn a_memory_kind_string_maps_to_the_closed_enumeration() {
        assert_eq!(memory_kind("LPDDR5"), Some(MemoryKind::Lpddr5));
        assert_eq!(memory_kind("ddr4"), Some(MemoryKind::Ddr4));
        assert_eq!(memory_kind("something"), None);
    }
}
