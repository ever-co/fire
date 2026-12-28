// SPDX-License-Identifier: Apache-2.0
//! The per-operating-system fact readers (spec F02, §4).
//!
//! Each platform fills the same [`Parts`]. What a platform cannot answer is `null` with a
//! missing-fact entry, and "not on this platform" is a stated reason, never an omission.
//!
//! Every reader is split into "read the bytes" and "parse the bytes": the parsers live in
//! modules that compile and are tested on **every** platform, so the Linux and macOS parsing is
//! covered from a Windows machine. Only the reading half needs the platform it runs on.

use std::path::Path;

use fire_types::facts::{Confidence, FactSource, Source, UnknownReason};
use fire_types::{
    Accelerator, CpuFacts, DeviceId, GpuFacts, IgnoredAdapter, MemoryFacts, NetworkFacts, OsFacts,
    PowerFacts, StorageRole, StorageVolume,
};

use crate::collect::{Collector, FactLog};
use crate::gpu::Adapter;

pub mod linux_facts;
pub mod macos_facts;
pub mod smbios;
pub mod windows_facts;

#[cfg(target_os = "linux")]
pub mod linux;
#[cfg(target_os = "macos")]
pub mod macos;
#[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
pub mod other;
#[cfg(unix)]
pub mod unix;
#[cfg(windows)]
pub mod windows;

/// Everything a platform reader produces, before the graphics processors are assembled.
#[derive(Debug, Default)]
pub struct Parts {
    /// Operating system, architecture and virtualisation.
    pub os: OsFacts,
    /// The processor.
    pub cpu: CpuFacts,
    /// Main memory.
    pub memory: MemoryFacts,
    /// The adapters the platform enumerated, before ids and vendor facts.
    pub adapters: Vec<Adapter>,
    /// The assembled graphics processors; empty until `gpu::assemble` runs.
    pub gpus: Vec<GpuFacts>,
    /// The adapters that were left out, and why.
    pub ignored_adapters: Vec<IgnoredAdapter>,
    /// Accelerators that are not graphics processors.
    pub accelerators: Vec<Accelerator>,
    /// The volumes Fire cares about.
    pub storage: Vec<StorageVolume>,
    /// Power and form factor.
    pub power: PowerFacts,
    /// The network.
    pub network: NetworkFacts,
    /// Why a device a vendor library did not list is unknown to that library's backend.
    pub libraries: crate::gpu::Libraries,
}

/// The file name of a process's program, without its folder; `None` where the system would not
/// say (spec F02, D-F02-50). Never a path and never an argument.
pub fn process_name(pid: u32) -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string(format!("/proc/{pid}/comm"))
            .ok()
            .and_then(|name| crate::text::non_empty(&name))
    }
    #[cfg(windows)]
    {
        windows::ffi::process_image_name(pid)
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    {
        let _ = pid;
        None
    }
}

/// The operating-system family this build runs on.
pub const fn family() -> fire_types::OsFamily {
    if cfg!(windows) {
        fire_types::OsFamily::Windows
    } else if cfg!(target_os = "linux") {
        fire_types::OsFamily::Linux
    } else if cfg!(target_os = "macos") {
        fire_types::OsFamily::Macos
    } else {
        fire_types::OsFamily::Other
    }
}

/// Reads every fact this platform can answer.
pub fn read_facts(collector: &mut Collector, options: &crate::ProbeOptions) -> Parts {
    #[cfg(windows)]
    let mut parts = windows::read(collector, options);
    #[cfg(target_os = "linux")]
    let mut parts = linux::read(collector, options);
    #[cfg(target_os = "macos")]
    let mut parts = macos::read(collector, options);
    #[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
    let mut parts = other::read(collector, options);

    parts.network = network(collector);
    software(&mut parts.os, collector);
    assign_roles(&mut parts.storage, options);
    parts
}

/// The identity of this boot (spec F02, D-F02-54): the kernel's identifier on Linux, the boot's
/// time on macOS and on Windows. `None`: it could not be read. It is what a run that waits for a
/// restart compares (spec F04, D-F04-84), with [`fire_types::facts::same_boot`].
pub fn boot() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
            .ok()
            .and_then(|text| crate::installed::linux_boot_id(&text))
    }
    #[cfg(target_os = "macos")]
    {
        // `struct timeval`: the seconds first, as a 64-bit number on both macOS targets.
        let bytes = unix::sysctl_bytes("kern.boottime")?;
        let seconds = i64::from_ne_bytes(bytes.get(..8)?.try_into().ok()?);
        crate::installed::boot_time(seconds)
    }
    #[cfg(windows)]
    {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()?
            .as_millis();
        let since = u128::from(windows::ffi::milliseconds_since_start());
        let started = i64::try_from(now.checked_sub(since)? / 1000).ok()?;
        crate::installed::boot_time(started)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        None
    }
}

/// The boot, the package managers and the container runtimes the system has, and the Visual
/// C++ runtime (spec F02, D-F02-54 … D-F02-56). The Vulkan loader is read with the graphics
/// processors ([`vulkan_loader`]).
fn software(os: &mut OsFacts, collector: &mut Collector) {
    use crate::installed::{Disk, Folders, managers, runtimes};
    let mut log = FactLog::new("os");
    let folders = Folders::of_this_process();
    let (source, confidence) = if cfg!(target_os = "linux") {
        (Source::Procfs, Confidence::High)
    } else if cfg!(windows) {
        (Source::Api, Confidence::Medium)
    } else {
        (Source::Api, Confidence::High)
    };
    let reason = if cfg!(any(target_os = "linux", target_os = "macos", windows)) {
        UnknownReason::ApiFailed
    } else {
        UnknownReason::NotImplementedOnPlatform
    };
    log.put("boot", &mut os.boot, boot(), source, confidence, reason);
    log.put(
        "package_managers",
        &mut os.package_managers,
        managers(&Disk, family(), &folders),
        Source::Derived,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    log.put(
        "container.installed",
        &mut os.container.installed,
        runtimes(&Disk, family(), &folders),
        Source::Derived,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    // Whether a runtime can hand a container the cards: Linux only (spec F02, D-F02-74).
    match crate::container_gpus::gpu_vendors_here(
        &crate::container_gpus::Disk,
        os.container.installed.as_deref(),
    ) {
        Ok(vendors) => log.put(
            "container.gpu_vendors",
            &mut os.container.gpu_vendors,
            Some(vendors),
            Source::Derived,
            Confidence::High,
            UnknownReason::ApiFailed,
        ),
        Err(reason) => log.missing("container.gpu_vendors", reason),
    }
    #[cfg(windows)]
    {
        let found = crate::installed::vc_runtime(&Disk, folders.system32().as_deref(), |file| {
            windows::ffi::file_version(file)
        });
        match &found {
            Some(runtime) if runtime.version.is_some() => {}
            Some(runtime) if runtime.status == fire_types::RuntimeStatus::Present => {
                log.missing("runtimes.vc_runtime.version", UnknownReason::ApiFailed);
            }
            Some(_) => log.missing("runtimes.vc_runtime.version", UnknownReason::NotApplicable),
            None => {}
        }
        log.put(
            "runtimes.vc_runtime",
            &mut os.runtimes.vc_runtime,
            found,
            Source::Api,
            Confidence::High,
            UnknownReason::ApiFailed,
        );
    }
    #[cfg(not(windows))]
    log.missing("runtimes.vc_runtime", UnknownReason::NotApplicable);
    // AMD's HIP runtime, on Linux (spec F02, D-F02-76).
    #[cfg(target_os = "linux")]
    match linux::rocm_runtime() {
        Ok(runtime) => {
            match (runtime.status, &runtime.version) {
                (fire_types::RuntimeStatus::Present, None) => log.missing_detailed(
                    "runtimes.rocm.version",
                    UnknownReason::FileAbsent,
                    "a distribution's package writes no version file",
                ),
                (fire_types::RuntimeStatus::Missing, _) => {
                    log.missing("runtimes.rocm.version", UnknownReason::NotApplicable);
                }
                _ => {}
            }
            os.runtimes.rocm = Some(runtime);
            log.got("runtimes.rocm", Source::Api, Confidence::High);
        }
        Err(reason) => log.missing("runtimes.rocm", reason),
    }
    #[cfg(not(target_os = "linux"))]
    log.missing("runtimes.rocm", UnknownReason::NotApplicable);
    let mut provenance = collector.absorb(log);
    os.sources.append(&mut provenance);
}

/// The Vulkan loader, from what the graphics processors' reader found of it (spec F02,
/// D-F02-56): `present` when it opened, `missing` when it is not installed — a fact, which
/// installing it changes — with the instance version the loader reports. Not looked for on
/// macOS, where a Vulkan layer over Metal is no system loader.
pub fn vulkan_loader(
    os: &mut OsFacts,
    libraries: &crate::gpu::Libraries,
    collector: &mut Collector,
) {
    let mut log = FactLog::new("os");
    let field = "runtimes.vulkan_loader";
    match libraries.vulkan.map(|(reason, _)| reason) {
        None => log.missing(field, UnknownReason::NotApplicable),
        Some(UnknownReason::LibraryAbsent) => {
            os.runtimes.vulkan_loader = Some(fire_types::SharedRuntime {
                status: fire_types::RuntimeStatus::Missing,
                version: None,
            });
            log.got(field, Source::Api, Confidence::High);
            // Nothing that is not there has a version: not applicable, never unknown.
            log.missing(
                "runtimes.vulkan_loader.version",
                UnknownReason::NotApplicable,
            );
        }
        Some(UnknownReason::TimedOut) => log.missing(field, UnknownReason::TimedOut),
        Some(_) => {
            #[cfg(any(target_os = "windows", target_os = "linux"))]
            let version = crate::gpu::ffi::vulkan::loader_version();
            #[cfg(not(any(target_os = "windows", target_os = "linux")))]
            let version: Option<u32> = None;
            if version.is_none() {
                log.missing("runtimes.vulkan_loader.version", UnknownReason::ApiAbsent);
            }
            os.runtimes.vulkan_loader = Some(fire_types::SharedRuntime {
                status: fire_types::RuntimeStatus::Present,
                version: version.map(crate::gpu::vulkan::version_text),
            });
            log.got(field, Source::Api, Confidence::High);
        }
    }
    let mut provenance = collector.absorb(log);
    os.sources.append(&mut provenance);
}

/// The network facts that need no outbound request (spec F02, D-F02-21).
fn network(collector: &mut Collector) -> NetworkFacts {
    let mut facts = NetworkFacts::default();
    let mut log = FactLog::new("network");

    let proxy = ["HTTPS_PROXY", "https_proxy", "HTTP_PROXY", "http_proxy"]
        .iter()
        .any(|name| std::env::var_os(name).is_some_and(|value| !value.is_empty()));
    facts.proxy = Some(proxy);
    log.got("proxy", Source::Api, Confidence::High);

    #[cfg(target_os = "linux")]
    {
        let online = linux::online();
        log.put(
            "online",
            &mut facts.online,
            online,
            Source::Procfs,
            Confidence::Medium,
            UnknownReason::FileAbsent,
        );
    }
    #[cfg(windows)]
    windows_network(&mut facts, &mut log);
    #[cfg(not(any(target_os = "linux", windows)))]
    log.missing("online", UnknownReason::NotImplementedOnPlatform);
    #[cfg(not(windows))]
    log.missing("metered", UnknownReason::NotImplementedOnPlatform);
    log.missing("download_mbps", UnknownReason::NotMeasured);

    facts.sources = collector.absorb(log);
    facts
}

/// Whether Windows reaches the internet and whether it calls the connection metered, from the
/// network-list interface on a thread of its own (spec F02, D-F02-45). The system's own record of
/// its connectivity checks: the probe sends nothing.
#[cfg(windows)]
fn windows_network(facts: &mut NetworkFacts, log: &mut FactLog) {
    use fire_types::facts::{Warning, WarningCode};
    let state = crate::collect::with_timeout(
        std::time::Duration::from_millis(1_500),
        windows::ffi::network_state,
    )
    .flatten();
    log.put(
        "online",
        &mut facts.online,
        state
            .and_then(|state| state.connectivity)
            .map(windows_facts::online_from_connectivity),
        Source::Api,
        Confidence::Medium,
        UnknownReason::ApiFailed,
    );
    log.put(
        "metered",
        &mut facts.metered,
        state
            .and_then(|state| state.cost)
            .and_then(windows_facts::metered_from_cost),
        Source::Api,
        Confidence::High,
        UnknownReason::ApiFailed,
    );
    if facts.online == Some(false) {
        log.warn(Warning::new(WarningCode::Offline));
    }
    if facts.metered == Some(true) {
        log.warn(Warning::new(WarningCode::MeteredNetwork));
    }
}

/// Marks the volumes that hold the operating system, the state root, the model store and the
/// temporary folder (spec F02, D-F02-20).
fn assign_roles(volumes: &mut [StorageVolume], options: &crate::ProbeOptions) {
    let mut wanted: Vec<(StorageRole, &Path)> = Vec::new();
    if let Some(root) = options.state_root.as_deref() {
        wanted.push((StorageRole::StateRoot, root));
        wanted.push((StorageRole::Temp, root));
    }
    if let Some(store) = options.model_store.as_deref() {
        wanted.push((StorageRole::ModelStore, store));
    }
    for (role, path) in wanted {
        if let Some(index) = holding(volumes, path) {
            let holds = &mut volumes[index].holds;
            if !holds.contains(&role) {
                holds.push(role);
            }
        }
    }
    for volume in volumes.iter_mut() {
        volume.holds.sort_unstable();
        volume.holds.dedup();
    }
}

/// The volume whose mount point is the longest prefix of `path`.
fn holding(volumes: &[StorageVolume], path: &Path) -> Option<usize> {
    let text = crate::paths::slashes(&path.to_string_lossy()).to_ascii_lowercase();
    let mut best: Option<(usize, usize)> = None;
    for (index, volume) in volumes.iter().enumerate() {
        let mount = crate::paths::slashes(&volume.mount).to_ascii_lowercase();
        let mount = mount.trim_end_matches('/').to_owned();
        let matches = if mount.is_empty() {
            text.starts_with('/')
        } else {
            text == mount || text.starts_with(&format!("{mount}/"))
        };
        if matches && best.is_none_or(|(_, length)| mount.len() > length) {
            best = Some((index, mount.len()));
        }
    }
    best.map(|(index, _)| index)
}

/// The free space of the volume that holds `path`, in bytes: what a new file there could take
/// (`AR-F02-2`). `path` need not exist yet: the nearest folder above it that does is asked.
/// `None`: no folder above it exists, or the system did not say. It is never nought for
/// "unknown".
///
/// This is the one reading of free space: the probe's own volume reader states the same
/// figure for a volume as this does for a path on it.
pub fn free_space(path: &std::path::Path) -> Option<u64> {
    let existing = path.ancestors().find(|folder| folder.exists())?;
    #[cfg(unix)]
    {
        unix::volume_space(existing).map(|(_, free)| free)
    }
    #[cfg(windows)]
    {
        free_of_listed(existing)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = existing;
        None
    }
}

/// The free space of the volume that holds `path`, from a fresh list of the volumes.
#[cfg(windows)]
fn free_of_listed(path: &std::path::Path) -> Option<u64> {
    let disks = sysinfo::Disks::new_with_refreshed_list().ok()?;
    free_in(&disks, path)
}

/// The free space of the volume of `disks` that holds `path`: the one whose mount point is
/// the longest that the path begins with.
#[cfg(windows)]
fn free_in(disks: &sysinfo::Disks, path: &std::path::Path) -> Option<u64> {
    let full = std::fs::canonicalize(path).ok()?;
    let plain = |text: &std::path::Path| {
        text.to_string_lossy()
            .trim_start_matches(r"\\?\")
            .to_ascii_lowercase()
    };
    let wanted = plain(&full);
    disks
        .iter()
        .filter(|disk| {
            let mount = plain(disk.mount_point());
            !mount.is_empty() && wanted.starts_with(&mount)
        })
        .max_by_key(|disk| disk.mount_point().as_os_str().len())
        .map(sysinfo::Disk::available_space)
}

/// A listed volume's free space, read as [`free_space`] reads it for a path on that volume.
#[cfg(any(windows, target_os = "linux"))]
fn volume_free(disks: &sysinfo::Disks, disk: &sysinfo::Disk) -> Option<u64> {
    #[cfg(windows)]
    {
        free_in(disks, disk.mount_point())
    }
    #[cfg(not(windows))]
    {
        let _ = disks;
        unix::volume_space(disk.mount_point()).map(|(_, free)| free)
    }
}

/// The volumes of the machine, from the portable volume reader.
///
/// Used by the Windows and Linux readers; macOS has no such dependency and reads the volumes of
/// the roles it cares about directly (spec F02, D-F02-28).
#[cfg(any(windows, target_os = "linux"))]
pub fn volumes(collector: &mut Collector) -> Vec<StorageVolume> {
    use fire_types::{StorageBus, StorageMedia};

    let Ok(disks) = sysinfo::Disks::new_with_refreshed_list() else {
        collector.unknown("storage", UnknownReason::ApiFailed);
        return Vec::new();
    };
    let mut volumes = Vec::new();
    for (index, disk) in disks.iter().enumerate() {
        let mount = disk.mount_point().to_string_lossy().into_owned();
        if mount.is_empty() {
            continue;
        }
        let mut log = FactLog::new(format!("storage[{index}]"));
        let media = match disk.kind() {
            sysinfo::DiskKind::SSD => StorageMedia::Ssd,
            sysinfo::DiskKind::HDD => StorageMedia::Hdd,
            sysinfo::DiskKind::Unknown(_) => StorageMedia::Unknown,
        };
        let mut volume = StorageVolume {
            id: DeviceId::storage(&mount),
            mount: mount.clone(),
            media,
            bus: StorageBus::Unknown,
            holds: Vec::new(),
            ..StorageVolume::default()
        };
        log.got("id", Source::Derived, Confidence::High);
        log.got("mount", Source::Api, Confidence::High);
        log.got("media", Source::Api, Confidence::Medium);
        log.missing("bus", UnknownReason::NotImplementedOnPlatform);
        log.put_api(
            "filesystem",
            &mut volume.filesystem,
            crate::text::non_empty(&disk.file_system().to_string_lossy()),
        );
        log.put_api(
            "total_bytes",
            &mut volume.total_bytes,
            Some(disk.total_space()),
        );
        log.put_api(
            "free_bytes",
            &mut volume.free_bytes,
            // The one reading of free space (`AR-F02-2`): what `free_space` gives for a
            // path on this volume.
            volume_free(&disks, disk),
        );
        log.put_api(
            "read_only",
            &mut volume.read_only,
            Some(disk.is_read_only()),
        );
        log.put_api(
            "removable",
            &mut volume.removable,
            Some(disk.is_removable()),
        );
        for field in ["seq_read_mbps", "rand_read_4k_iops", "rand_read_64k_mbps"] {
            log.missing(field, UnknownReason::NotMeasured);
        }
        volume.sources = collector.absorb(log);
        volumes.push(volume);
    }
    volumes.sort_by(|left, right| left.mount.cmp(&right.mount));
    volumes
}

/// Each card's free memory as it stands right now (spec F02, D-F02-24, D-F02-70): for the
/// measurement that reads it twice, and for a start's check of a claim on a card (F10,
/// D-F10-76).
///
/// Every vendor the platform's own list reads free memory for — the graphics interface's budget
/// less its usage on Windows, the kernel's `mem_info_vram_*` on Linux — with NVIDIA's management
/// library winning for its cards. Each card is keyed exactly as `gpu::assemble` keys it, so an
/// entry is the profile's id or is not there; a card whose reader gives no figure has no entry.
pub fn free_gpu_memory() -> std::collections::BTreeMap<DeviceId, u64> {
    free_of(quick_adapters(false))
}

/// The process ids each card lists now (spec F02, D-F02-50, D-F02-60, D-F02-71), keyed as
/// [`free_gpu_memory`] keys: for a release that waits until a card no longer lists a process
/// (F10, D-F10-78). `None` for a card whose list cannot be read now — never an empty list.
pub fn gpu_process_ids() -> std::collections::BTreeMap<DeviceId, Option<Vec<u32>>> {
    processes_of(quick_adapters(true))
}

#[cfg(windows)]
fn quick_adapters(processes: bool) -> Vec<crate::gpu::Adapter> {
    windows::quick_adapters(processes)
}

#[cfg(target_os = "linux")]
fn quick_adapters(processes: bool) -> Vec<crate::gpu::Adapter> {
    linux::quick_adapters(processes)
}

/// Elsewhere memory is the system's (unified), and a start checks it as main memory.
#[cfg(not(any(windows, target_os = "linux")))]
fn quick_adapters(_processes: bool) -> Vec<crate::gpu::Adapter> {
    Vec::new()
}

/// The platform's adapters now, each with the id the profile gives it: what the card readings
/// key the graphics counters' adapters by (spec F02, D-F02-72).
#[cfg(windows)]
pub(crate) fn keyed_quick_adapters() -> Vec<(DeviceId, crate::gpu::Adapter)> {
    keyed(quick_adapters(false))
}

/// Each adapter with the id `gpu::assemble` gives it: the ids are made in the list's order, so
/// that two adapters with neither an address nor a UUID are counted as the profile counts them.
fn keyed(adapters: Vec<crate::gpu::Adapter>) -> Vec<(DeviceId, crate::gpu::Adapter)> {
    let mut duplicates = std::collections::BTreeMap::new();
    adapters
        .into_iter()
        .map(|adapter| (crate::gpu::device_id(&adapter, &mut duplicates), adapter))
        .collect()
}

fn free_of(adapters: Vec<crate::gpu::Adapter>) -> std::collections::BTreeMap<DeviceId, u64> {
    keyed(adapters)
        .into_iter()
        .filter_map(|(id, adapter)| adapter.vram_free_bytes.map(|bytes| (id, bytes)))
        .collect()
}

fn processes_of(
    adapters: Vec<crate::gpu::Adapter>,
) -> std::collections::BTreeMap<DeviceId, Option<Vec<u32>>> {
    keyed(adapters)
        .into_iter()
        .map(|(id, adapter)| {
            let pids = adapter
                .processes
                .map(|listed| listed.iter().map(|process| process.pid).collect());
            (id, pids)
        })
        .collect()
}

/// Installed memory and what the firmware holds back (spec F02, D-F02-77), from the sum the
/// firmware's table states — or the reason it was not read — against what the system reports in
/// `total_bytes`. A table that states less than the system has is not believed: both facts are
/// then missing with `parse_failed`.
pub fn installed_memory(
    facts: &mut MemoryFacts,
    log: &mut FactLog,
    installed: Result<u64, UnknownReason>,
) {
    let installed = match installed {
        Ok(installed) => installed,
        Err(reason) => {
            log.all_missing(&["installed_bytes", "firmware_reserved_bytes"], reason);
            return;
        }
    };
    if facts.total_bytes == 0 {
        facts.installed_bytes = Some(installed);
        log.got("installed_bytes", Source::Firmware, Confidence::High);
        log.missing("firmware_reserved_bytes", UnknownReason::ApiFailed);
        return;
    }
    match smbios::firmware_reserved(installed, facts.total_bytes) {
        Ok(reserved) => {
            facts.installed_bytes = Some(installed);
            facts.firmware_reserved_bytes = Some(reserved);
            log.got("installed_bytes", Source::Firmware, Confidence::High);
            log.got("firmware_reserved_bytes", Source::Derived, Confidence::High);
        }
        Err(_) => {
            for field in ["installed_bytes", "firmware_reserved_bytes"] {
                log.missing_detailed(
                    field,
                    UnknownReason::ParseFailed,
                    smbios::TableBelowSystem::DETAIL,
                );
            }
        }
    }
}

/// Says that the graphics processor uses the system's memory, in place of the missing fact the
/// memory reader left before the adapters were read (spec F02, D-F02-85).
pub fn memory_is_unified(collector: &mut Collector, facts: &mut MemoryFacts) {
    facts.unified = Some(true);
    facts.sources.insert(
        "unified".to_owned(),
        FactSource::new(Source::Derived, Confidence::High),
    );
    collector.answered("memory.unified");
}

/// The volume the operating system is on, marked from the path it reports for itself.
#[cfg(any(windows, target_os = "linux"))]
pub fn mark_system_volume(volumes: &mut [StorageVolume]) {
    #[cfg(windows)]
    let system = std::env::var("SystemDrive").unwrap_or_else(|_| "C:".to_owned());
    #[cfg(not(windows))]
    let system = "/".to_owned();
    if let Some(index) = holding(volumes, Path::new(&system)) {
        volumes[index].holds.push(StorageRole::System);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_pool_answers_what_the_memory_reader_left_open() {
        let mut collector = Collector::new();
        let mut log = FactLog::new("memory");
        log.missing("unified", UnknownReason::NotImplementedOnPlatform);
        log.missing("kind", UnknownReason::NeedsAdmin);
        let mut facts = MemoryFacts {
            sources: collector.absorb(log),
            ..MemoryFacts::default()
        };
        memory_is_unified(&mut collector, &mut facts);
        assert_eq!(facts.unified, Some(true));
        assert_eq!(facts.sources["unified"].source, Source::Derived);
        let (unknown, _) = collector.finish();
        let open: Vec<&str> = unknown.iter().map(|fact| fact.fact.as_str()).collect();
        assert_eq!(open, ["memory.kind"]);
    }

    fn installed(
        total: u64,
        read: Result<u64, UnknownReason>,
    ) -> (MemoryFacts, Vec<fire_types::facts::UnknownFact>) {
        let mut facts = MemoryFacts {
            total_bytes: total,
            ..MemoryFacts::default()
        };
        let mut collector = Collector::new();
        let mut log = FactLog::new("memory");
        installed_memory(&mut facts, &mut log, read);
        let _ = collector.absorb(log);
        (facts, collector.finish().0)
    }

    #[test]
    fn installed_memory_and_what_firmware_holds_back() {
        // spec F02, A-F02-63.
        let gib: u64 = 1024 * 1024 * 1024;
        let (facts, unknown) = installed(30 * gib, Ok(32 * gib));
        assert_eq!(facts.installed_bytes, Some(32 * gib));
        assert_eq!(facts.firmware_reserved_bytes, Some(2 * gib));
        assert_eq!(unknown, Vec::new());

        let (facts, _) = installed(16 * gib, Ok(16 * gib));
        assert_eq!(facts.firmware_reserved_bytes, Some(0));

        // A table below the system is not believed.
        let (facts, unknown) = installed(16 * gib, Ok(8 * gib));
        assert_eq!(facts.installed_bytes, None);
        assert_eq!(facts.firmware_reserved_bytes, None);
        assert!(
            unknown
                .iter()
                .all(|fact| fact.reason == UnknownReason::ParseFailed)
        );
        assert_eq!(unknown.len(), 2);

        // Not read: both missing with the reader's reason (Linux's table, administrator only).
        let (facts, unknown) = installed(16 * gib, Err(UnknownReason::NeedsAdmin));
        assert_eq!(facts.installed_bytes, None);
        assert_eq!(
            unknown
                .iter()
                .map(|fact| (fact.fact.as_str(), fact.reason))
                .collect::<Vec<_>>(),
            vec![
                ("memory.installed_bytes", UnknownReason::NeedsAdmin),
                ("memory.firmware_reserved_bytes", UnknownReason::NeedsAdmin)
            ]
        );

        // The system's own figure missing: installed is still a fact, the difference is not.
        let (facts, unknown) = installed(0, Ok(8 * gib));
        assert_eq!(facts.installed_bytes, Some(8 * gib));
        assert_eq!(facts.firmware_reserved_bytes, None);
        assert_eq!(unknown.len(), 1);
    }

    fn volume(mount: &str) -> StorageVolume {
        StorageVolume {
            id: DeviceId::storage(mount),
            mount: mount.to_owned(),
            ..StorageVolume::default()
        }
    }

    fn card(vendor_id: u16, address: Option<&str>, free: Option<u64>) -> crate::gpu::Adapter {
        crate::gpu::Adapter {
            pci_vendor_id: Some(vendor_id),
            pci_device_id: Some(0x1234),
            pci_address: address.map(str::to_owned),
            vram_free_bytes: free,
            ..crate::gpu::Adapter::default()
        }
    }

    /// A-F02-60: a card is keyed as the profile keys it — by its bus address, else by its PCI
    /// identifier and its count — and one whose reader gave no figure has no entry.
    #[test]
    fn a_cards_free_memory_is_keyed_as_the_profile_keys_it() {
        let free = free_of(vec![
            card(0x10de, Some("0000:01:00.0"), Some(6 << 30)),
            card(0x1002, None, Some(2 << 30)),
            card(0x1002, None, None),
            card(0x1002, None, Some(1 << 30)),
        ]);
        let ids: Vec<String> = free.keys().map(ToString::to_string).collect();
        assert_eq!(free.len(), 3, "{ids:?}");
        assert_eq!(free[&DeviceId::gpu_pci("0000:01:00.0")], 6 << 30);
        assert_eq!(free[&DeviceId::gpu_pci_id(0x1002, 0x1234, 0)], 2 << 30);
        // The second card without an address is counted, as `assemble` counts it, though it
        // gave no figure: the third is the profile's third.
        assert_eq!(free[&DeviceId::gpu_pci_id(0x1002, 0x1234, 2)], 1 << 30);
    }

    /// A-F02-60: a card whose list could not be read is `None`, never an empty list.
    #[test]
    fn a_list_that_cannot_be_read_is_unknown_and_not_none() {
        let mut read = card(0x10de, Some("0000:01:00.0"), None);
        read.processes = Some(vec![fire_types::GpuProcess {
            pid: 42,
            name: None,
            used_memory_bytes: None,
        }]);
        let unread = card(0x8086, Some("0000:00:02.0"), None);
        let listed = processes_of(vec![read, unread]);
        assert_eq!(listed[&DeviceId::gpu_pci("0000:01:00.0")], Some(vec![42]));
        assert_eq!(listed[&DeviceId::gpu_pci("0000:00:02.0")], None);
    }

    #[test]
    fn a_folder_is_matched_to_the_longest_mount_point_that_holds_it() {
        let volumes = vec![volume("/"), volume("/home"), volume("/home/sam/models")];
        assert_eq!(holding(&volumes, Path::new("/etc/hosts")), Some(0));
        assert_eq!(holding(&volumes, Path::new("/home/sam/.local")), Some(1));
        assert_eq!(
            holding(&volumes, Path::new("/home/sam/models/a.gguf")),
            Some(2)
        );
    }

    #[test]
    fn a_windows_drive_is_matched_whatever_the_slash_style_and_case() {
        let volumes = vec![volume("C:\\"), volume("D:\\")];
        assert_eq!(holding(&volumes, Path::new("c:\\Users\\sam")), Some(0));
        assert_eq!(holding(&volumes, Path::new("D:/models")), Some(1));
        assert_eq!(holding(&volumes, Path::new("E:/models")), None);
    }

    #[test]
    fn the_roles_land_on_the_volumes_that_hold_them() {
        let mut volumes = vec![volume("C:\\"), volume("D:\\")];
        let options = crate::ProbeOptions::new("0.0.0-test").with_folders(
            Some("C:\\Users\\sam\\.ever\\fire".into()),
            Some("D:\\models".into()),
        );
        assign_roles(&mut volumes, &options);
        assert_eq!(
            volumes[0].holds,
            vec![StorageRole::StateRoot, StorageRole::Temp]
        );
        assert_eq!(volumes[1].holds, vec![StorageRole::ModelStore]);
    }

    #[test]
    fn a_role_whose_folder_is_on_no_known_volume_marks_nothing() {
        let mut volumes = vec![volume("/")];
        let options =
            crate::ProbeOptions::new("0.0.0-test").with_folders(None, Some("Z:\\nowhere".into()));
        assign_roles(&mut volumes, &options);
        assert_eq!(volumes[0].holds.len(), 0);
    }
}
