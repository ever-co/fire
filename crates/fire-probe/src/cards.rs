// SPDX-License-Identifier: Apache-2.0
//! One reading per card, every tick (spec F02, D-F02-72; F18, D-F18-47).
//!
//! The telemetry sampler asks every ten seconds how busy each card is, how much of its memory is
//! in use and how much it has, how hot it is and what it draws. The sources are the ones the probe
//! already reads — NVIDIA's management library, the graphics performance counters on Windows, the
//! kernel's device folder on Linux, the I/O registry on macOS — each behind a [`CardSource`] and
//! opened once, so a tick opens no library. Each card is keyed through `gpu::device_id`, as the
//! profile keys it. **A figure a source does not give is absent, never nought.**
//!
//! What each source hands out is text or numbers; every parser here is a pure function tested on
//! fixtures written from the source's documented format, on every platform. The same parsers read
//! a replay folder (`fire serve --telemetry-replay`, F18 D-F18-48), whose files are the sources'
//! own text.

use std::collections::BTreeMap;
use std::path::Path;

use fire_types::DeviceId;
use fire_types::telemetry::DeviceReading;

use crate::gpu::normalise_pci_address;

/// One source of card readings, opened once and asked every tick.
pub trait CardSource: Send {
    /// One reading per card the source gave any figure for.
    fn read(&mut self) -> Vec<DeviceReading>;
}

/// The machine's card sources, asked in order: a card two sources read takes each figure from
/// the first that gives it, and the vendor's library is first.
pub struct Cards {
    sources: Vec<Box<dyn CardSource>>,
}

impl std::fmt::Debug for Cards {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cards")
            .field("sources", &self.sources.len())
            .finish()
    }
}

impl Cards {
    /// These sources, in this order.
    pub fn of(sources: Vec<Box<dyn CardSource>>) -> Self {
        Self { sources }
    }

    /// The sources this machine has, each opened now. One that cannot be opened — no library, no
    /// counters — is left out until the next start (D-F18-47).
    pub fn open() -> Self {
        Self {
            sources: live::sources(),
        }
    }

    /// One reading of every card, its figures merged across the sources.
    pub fn read(&mut self) -> Vec<DeviceReading> {
        merge(self.sources.iter_mut().map(|source| source.read()))
    }
}

/// A reading of `id` with no figure yet.
pub fn reading(id: DeviceId) -> DeviceReading {
    DeviceReading {
        id_not_stable: id.is_counted(),
        id,
        utilization_percent: None,
        memory_used_bytes: None,
        memory_total_bytes: None,
        temperature_celsius: None,
        power_watts: None,
    }
}

/// Whether a reading gives any figure.
fn gives(reading: &DeviceReading) -> bool {
    reading.utilization_percent.is_some()
        || reading.memory_used_bytes.is_some()
        || reading.memory_total_bytes.is_some()
        || reading.temperature_celsius.is_some()
        || reading.power_watts.is_some()
}

/// The readings of several sources, in their order, as one per card: each figure from the first
/// source that gives it, the cards in the order they were first met. A card no source gave a
/// figure for is left out.
pub fn merge(sources: impl IntoIterator<Item = Vec<DeviceReading>>) -> Vec<DeviceReading> {
    let mut out: Vec<DeviceReading> = Vec::new();
    for readings in sources {
        for reading in readings {
            match out.iter_mut().find(|known| known.id == reading.id) {
                Some(known) => {
                    known.utilization_percent =
                        known.utilization_percent.or(reading.utilization_percent);
                    known.memory_used_bytes = known.memory_used_bytes.or(reading.memory_used_bytes);
                    known.memory_total_bytes =
                        known.memory_total_bytes.or(reading.memory_total_bytes);
                    known.temperature_celsius =
                        known.temperature_celsius.or(reading.temperature_celsius);
                    known.power_watts = known.power_watts.or(reading.power_watts);
                }
                None => out.push(reading),
            }
        }
    }
    out.retain(gives);
    out
}

/// A percentage as the sampler keeps it: 0 to 100, or absent when it is not a number.
fn percent(value: f64) -> Option<f64> {
    value.is_finite().then(|| value.clamp(0.0, 100.0))
}

// ── NVIDIA's command-line tool's text, for a replay ──────────────────────────────────────────

/// The query whose answer a replay file of NVIDIA's tool holds: bus id, busy, memory used and
/// total (mebibytes), temperature (degrees), power drawn (watts).
pub const NVIDIA_SMI_QUERY: &str = "nvidia-smi --query-gpu=pci.bus_id,utilization.gpu,memory.used,\
memory.total,temperature.gpu,power.draw --format=csv,noheader,nounits";

/// Reads the tool's lines for [`NVIDIA_SMI_QUERY`]. A field the tool could not answer (`[N/A]`,
/// `[Not Supported]`) is absent; a line without the six fields is skipped.
pub fn nvidia_smi(text: &str) -> Vec<DeviceReading> {
    let number = |field: &str| field.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    text.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(',').map(str::trim).collect();
            let [address, busy, used, total, temperature, power] = fields.as_slice() else {
                return None;
            };
            if address.is_empty() || address.starts_with('[') {
                return None;
            }
            let mib = |field: &str| {
                number(field)
                    .filter(|value| *value >= 0.0)
                    .map(mib_to_bytes)
            };
            let mut reading = reading(DeviceId::gpu_pci(&normalise_pci_address(address)));
            reading.utilization_percent = number(busy).and_then(percent);
            reading.memory_used_bytes = mib(used);
            reading.memory_total_bytes = mib(total);
            reading.temperature_celsius = number(temperature);
            reading.power_watts = number(power).filter(|watts| *watts >= 0.0);
            Some(reading)
        })
        .collect()
}

#[allow(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss
)]
fn mib_to_bytes(mib: f64) -> u64 {
    // Not negative and far below where a double loses a whole number of bytes.
    (mib * 1_048_576.0).round() as u64
}

// ── Windows: the graphics performance counters ──────────────────────────────────────────────

/// The adapter and the engine an instance of `GPU Engine(*)\Utilization Percentage` names:
/// `pid_<pid>_luid_0x<high>_0x<low>_phys_<n>_eng_<e>_engtype_<type>`. `None` for any other name.
pub fn engine_instance(name: &str) -> Option<([u8; 8], String)> {
    let (_, luid) = crate::gpu::usage::counter_instance(name)?;
    let rest = &name[name.find("_phys_")?..];
    let engine = rest.split("_engtype_").next()?.to_owned();
    rest.contains("_eng_").then_some((luid, engine))
}

/// The adapter an instance of `GPU Adapter Memory(*)\…` names: `luid_0x<high>_0x<low>_phys_<n>`.
pub fn adapter_instance(name: &str) -> Option<[u8; 8]> {
    crate::gpu::usage::counter_instance(&format!("pid_0_{name}")).map(|(_, luid)| luid)
}

/// Each adapter's busy share from the engine counter's instances: the processes' shares summed per
/// engine, and the busiest engine is the adapter's figure.
pub fn adapter_busy(engines: &[(String, f64)]) -> BTreeMap<[u8; 8], f64> {
    let mut per_engine: BTreeMap<([u8; 8], String), f64> = BTreeMap::new();
    for (name, value) in engines {
        if let Some(key) = engine_instance(name)
            && value.is_finite()
        {
            *per_engine.entry(key).or_default() += value.max(0.0);
        }
    }
    let mut busiest: BTreeMap<[u8; 8], f64> = BTreeMap::new();
    for ((luid, _), share) in per_engine {
        let figure = busiest.entry(luid).or_default();
        *figure = figure.max(share);
    }
    busiest
        .into_iter()
        .filter_map(|(luid, share)| percent(share).map(|share| (luid, share)))
        .collect()
}

/// Each adapter's dedicated and shared memory in use, summed over its physical instances.
pub fn adapter_memory(
    dedicated: &[(String, u64)],
    shared: &[(String, u64)],
) -> BTreeMap<[u8; 8], (Option<u64>, Option<u64>)> {
    let mut out: BTreeMap<[u8; 8], (Option<u64>, Option<u64>)> = BTreeMap::new();
    for (name, bytes) in dedicated {
        if let Some(luid) = adapter_instance(name) {
            let entry = out.entry(luid).or_default();
            entry.0 = Some(entry.0.unwrap_or(0).saturating_add(*bytes));
        }
    }
    for (name, bytes) in shared {
        if let Some(luid) = adapter_instance(name) {
            let entry = out.entry(luid).or_default();
            entry.1 = Some(entry.1.unwrap_or(0).saturating_add(*bytes));
        }
    }
    out
}

/// One adapter the counters read, as the graphics interface lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CountedAdapter {
    /// Its id, as the profile gives it.
    pub id: DeviceId,
    /// Its locally unique id.
    pub luid: [u8; 8],
    /// Whether it is a discrete card, with memory of its own.
    pub discrete: bool,
    /// Its own memory, as the graphics interface lists it. `None`: not listed.
    pub own_memory_bytes: Option<u64>,
}

/// The counters' figures put on the adapters (D-F18-47): busy from the engines; memory in use the
/// dedicated usage on a discrete adapter and both together on any other, as D-F02-60 counts a
/// process; a discrete adapter's own memory as its total.
///
/// The counters and the graphics interface name an adapter by its locally unique id. Where they
/// disagree — one adapter the interface lists matches no id the counters name, and the counters
/// name one id no listed adapter has, as on the development PC for a process outside the
/// person's session — the two are the one adapter; with more than one of either, nothing is
/// guessed and the unmatched adapters have no counter figure.
pub fn counted(
    adapters: &[CountedAdapter],
    busy: &BTreeMap<[u8; 8], f64>,
    memory: &BTreeMap<[u8; 8], (Option<u64>, Option<u64>)>,
) -> Vec<DeviceReading> {
    let named: std::collections::BTreeSet<[u8; 8]> =
        busy.keys().chain(memory.keys()).copied().collect();
    let unmatched_adapters: Vec<&CountedAdapter> = adapters
        .iter()
        .filter(|adapter| !named.contains(&adapter.luid))
        .collect();
    let unmatched_names: Vec<[u8; 8]> = named
        .iter()
        .filter(|luid| !adapters.iter().any(|adapter| adapter.luid == **luid))
        .copied()
        .collect();
    let paired = match (unmatched_adapters.as_slice(), unmatched_names.as_slice()) {
        ([adapter], [name]) => Some((adapter.luid, *name)),
        _ => None,
    };
    adapters
        .iter()
        .map(|adapter| {
            let luid = match paired {
                Some((listed, name)) if listed == adapter.luid => name,
                _ => adapter.luid,
            };
            let mut reading = reading(adapter.id.clone());
            reading.utilization_percent = busy.get(&luid).copied();
            reading.memory_used_bytes = memory.get(&luid).and_then(|(dedicated, shared)| {
                if adapter.discrete {
                    *dedicated
                } else if dedicated.is_none() && shared.is_none() {
                    None
                } else {
                    Some(dedicated.unwrap_or(0).saturating_add(shared.unwrap_or(0)))
                }
            });
            if adapter.discrete {
                reading.memory_total_bytes = adapter.own_memory_bytes.filter(|bytes| *bytes > 0);
            }
            reading
        })
        .collect()
}

// ── Linux: the kernel's device folder ───────────────────────────────────────────────────────

/// The files of one card's device folder a reading is made of, by name: `gpu_busy_percent`,
/// `mem_info_vram_used`, `mem_info_vram_total`, and its `hwmon` folder's `temp1_input`
/// (millidegrees), `power1_average` and `power1_input` (microwatts).
pub const SYSFS_FILES: [&str; 6] = [
    "gpu_busy_percent",
    "mem_info_vram_used",
    "mem_info_vram_total",
    "temp1_input",
    "power1_average",
    "power1_input",
];

/// One card's reading from its files' contents (by the names of [`SYSFS_FILES`]). A file that is
/// not there, or not a number, gives nothing.
#[allow(clippy::cast_precision_loss)]
pub fn sysfs(id: DeviceId, files: &BTreeMap<String, String>) -> DeviceReading {
    let whole = |name: &str| {
        files
            .get(name)
            .and_then(|text| text.trim().parse::<u64>().ok())
    };
    let signed = |name: &str| {
        files
            .get(name)
            .and_then(|text| text.trim().parse::<i64>().ok())
    };
    let mut reading = reading(id);
    reading.utilization_percent = whole("gpu_busy_percent").and_then(|busy| percent(busy as f64));
    reading.memory_used_bytes = whole("mem_info_vram_used");
    reading.memory_total_bytes = whole("mem_info_vram_total").filter(|bytes| *bytes > 0);
    reading.temperature_celsius = signed("temp1_input").map(|milli| milli as f64 / 1_000.0);
    reading.power_watts = whole("power1_average")
        .or_else(|| whole("power1_input"))
        .map(|micro| micro as f64 / 1_000_000.0);
    reading
}

// ── macOS: the I/O registry ─────────────────────────────────────────────────────────────────

/// The registry tool's arguments for the accelerators' entries, with their statistics.
pub const IOREG_ARGS: [&str; 6] = ["-r", "-d", "1", "-w", "0", "-c"];
/// The class asked for.
pub const IOREG_CLASS: &str = "IOAccelerator";

/// The id the profile gives the Apple graphics device: no bus address and no vendor id, so the
/// counted form, first of its kind.
pub fn apple_id() -> DeviceId {
    crate::gpu::device_id(
        &crate::gpu::Adapter {
            vendor: fire_types::GpuVendor::Apple,
            ..crate::gpu::Adapter::default()
        },
        &mut BTreeMap::new(),
    )
}

/// The accelerator's `PerformanceStatistics` from the registry tool's text: `Device Utilization %`
/// and `In use system memory`. `None` when the text holds neither.
#[allow(clippy::cast_precision_loss)]
pub fn ioreg(text: &str) -> Option<DeviceReading> {
    let line = text
        .lines()
        .find(|line| line.contains("\"PerformanceStatistics\""))?;
    let figure = |key: &str| -> Option<u64> {
        let quoted = format!("\"{key}\"");
        let start = line.find(&quoted)? + quoted.len();
        let rest = line[start..].trim_start().strip_prefix('=')?.trim_start();
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        digits.parse().ok()
    };
    let busy = figure("Device Utilization %").and_then(|busy| percent(busy as f64));
    let in_use = figure("In use system memory");
    let mut reading = reading(apple_id());
    reading.utilization_percent = busy;
    reading.memory_used_bytes = in_use;
    gives(&reading).then_some(reading)
}

// ── a replay of recorded readings ───────────────────────────────────────────────────────────

/// One recorded tick: its first line names the source, the rest is that source's own text
/// (D-F18-48). A file whose first line names no source gives nothing.
pub fn replayed(text: &str) -> Vec<DeviceReading> {
    let mut lines = text.lines();
    let first = lines.next().unwrap_or_default().trim();
    let rest: String = lines.collect::<Vec<_>>().join("\n");
    if let Some(query) = first.strip_prefix("# nvidia-smi") {
        return if format!("nvidia-smi{query}") == NVIDIA_SMI_QUERY {
            nvidia_smi(&rest)
        } else {
            Vec::new()
        };
    }
    if first.starts_with("# ioreg") {
        return ioreg(&rest).into_iter().collect();
    }
    if let Some(address) = first.strip_prefix("# sysfs ") {
        let files: BTreeMap<String, String> = rest
            .lines()
            .filter_map(|line| {
                let (name, value) = line.split_once(':')?;
                let name = name.trim();
                SYSFS_FILES
                    .contains(&name)
                    .then(|| (name.to_owned(), value.trim().to_owned()))
            })
            .collect();
        let reading = sysfs(
            DeviceId::gpu_pci(&normalise_pci_address(address.trim())),
            &files,
        );
        return [reading].into_iter().filter(gives).collect();
    }
    Vec::new()
}

/// Recorded readings played back in a loop: the `*.txt` files of a folder, in name order, one
/// tick each.
#[derive(Debug, Clone)]
pub struct Replay {
    ticks: Vec<String>,
    next: usize,
}

impl Replay {
    /// Reads the folder's `*.txt` files now.
    ///
    /// # Errors
    ///
    /// The folder cannot be read, or holds no `*.txt` file.
    pub fn open(folder: &Path) -> std::io::Result<Self> {
        let mut names: Vec<std::path::PathBuf> = std::fs::read_dir(folder)?
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.is_file() && path.extension().is_some_and(|extension| extension == "txt")
            })
            .collect();
        names.sort();
        let ticks = names
            .iter()
            .map(std::fs::read_to_string)
            .collect::<std::io::Result<Vec<String>>>()?;
        if ticks.is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "the folder holds no recorded reading (*.txt)",
            ));
        }
        Ok(Self { ticks, next: 0 })
    }
}

impl CardSource for Replay {
    fn read(&mut self) -> Vec<DeviceReading> {
        let tick = &self.ticks[self.next % self.ticks.len()];
        self.next = (self.next + 1) % self.ticks.len();
        replayed(tick)
    }
}

// ── the live sources ────────────────────────────────────────────────────────────────────────

mod live {
    #[cfg(target_os = "linux")]
    use std::collections::BTreeMap;
    #[cfg(target_os = "linux")]
    use std::path::{Path, PathBuf};

    use fire_types::telemetry::DeviceReading;

    use super::CardSource;
    #[allow(unused_imports)]
    use super::{DeviceId, reading};

    /// The sources of this system, each opened now; one that cannot be opened is left out.
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    pub(super) fn sources() -> Vec<Box<dyn CardSource>> {
        let mut sources: Vec<Box<dyn CardSource>> = Vec::new();
        if let Some(nvml) = Nvml::open() {
            sources.push(Box::new(nvml));
        }
        #[cfg(windows)]
        if let Some(counters) = Counters::open() {
            sources.push(Box::new(counters));
        }
        #[cfg(target_os = "linux")]
        sources.push(Box::new(Sysfs::open(Path::new("/sys/class/drm"))));
        sources
    }

    /// The sources of this system: the I/O registry.
    #[cfg(target_os = "macos")]
    pub(super) fn sources() -> Vec<Box<dyn CardSource>> {
        vec![Box::new(Registry)]
    }

    /// A system no source is written for: none.
    #[cfg(not(any(target_os = "windows", target_os = "linux", target_os = "macos")))]
    pub(super) fn sources() -> Vec<Box<dyn CardSource>> {
        Vec::new()
    }

    /// NVIDIA's management library, opened once and kept (D-F18-47).
    #[cfg(any(target_os = "windows", target_os = "linux"))]
    pub(super) struct Nvml(nvml_wrapper::Nvml);

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    impl Nvml {
        pub(super) fn open() -> Option<Self> {
            let nvml = crate::gpu::nvml::open().ok()?;
            (nvml.device_count().ok()? > 0).then_some(Self(nvml))
        }
    }

    #[cfg(any(target_os = "windows", target_os = "linux"))]
    impl CardSource for Nvml {
        fn read(&mut self) -> Vec<DeviceReading> {
            use nvml_wrapper::enum_wrappers::device::TemperatureSensor;
            let count = self.0.device_count().unwrap_or(0);
            (0..count)
                .filter_map(|index| {
                    let device = self.0.device_by_index(index).ok()?;
                    let address = device.pci_info().ok()?.bus_id;
                    let mut found = reading(DeviceId::gpu_pci(&crate::gpu::normalise_pci_address(
                        &address,
                    )));
                    found.utilization_percent = device
                        .utilization_rates()
                        .ok()
                        .and_then(|rates| super::percent(f64::from(rates.gpu)));
                    if let Ok(memory) = device.memory_info() {
                        found.memory_used_bytes = Some(memory.used);
                        found.memory_total_bytes = Some(memory.total).filter(|bytes| *bytes > 0);
                    }
                    found.temperature_celsius = device
                        .temperature(TemperatureSensor::Gpu)
                        .ok()
                        .map(f64::from);
                    found.power_watts = device
                        .power_usage()
                        .ok()
                        .map(|milliwatts| f64::from(milliwatts) / 1_000.0);
                    Some(found)
                })
                .collect()
        }
    }

    /// The graphics performance counters, one query kept open, and the adapters they name.
    #[cfg(windows)]
    pub(super) struct Counters {
        query: crate::os::windows::ffi::GpuCounters,
        adapters: Vec<super::CountedAdapter>,
    }

    #[cfg(windows)]
    impl Counters {
        pub(super) fn open() -> Option<Self> {
            let query = crate::os::windows::ffi::GpuCounters::open()?;
            let adapters = crate::os::keyed_quick_adapters()
                .into_iter()
                .filter_map(|(id, adapter)| {
                    Some(super::CountedAdapter {
                        id,
                        luid: adapter.luid?,
                        discrete: adapter.kind == fire_types::GpuKind::Discrete,
                        own_memory_bytes: adapter.vram_total_bytes,
                    })
                })
                .collect();
            Some(Self { query, adapters })
        }
    }

    #[cfg(windows)]
    impl CardSource for Counters {
        fn read(&mut self) -> Vec<DeviceReading> {
            let Some(read) = self.query.read() else {
                return Vec::new();
            };
            super::counted(
                &self.adapters,
                &super::adapter_busy(&read.engine),
                &super::adapter_memory(&read.dedicated, &read.shared),
            )
        }
    }

    /// Each card's device folder under the kernel's list of cards, found once.
    #[cfg(target_os = "linux")]
    pub(super) struct Sysfs {
        cards: Vec<(DeviceId, PathBuf)>,
    }

    #[cfg(target_os = "linux")]
    impl Sysfs {
        /// The cards of `drm` (`/sys/class/drm`): each `card<n>` whose device folder names a bus
        /// address.
        pub(super) fn open(drm: &Path) -> Self {
            let mut cards = Vec::new();
            let Ok(entries) = std::fs::read_dir(drm) else {
                return Self { cards };
            };
            let mut names: Vec<PathBuf> = entries
                .flatten()
                .map(|entry| entry.path())
                .filter(|path| {
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .and_then(|name| name.strip_prefix("card"))
                        .is_some_and(|rest| {
                            !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit())
                        })
                })
                .collect();
            names.sort();
            for card in names {
                let device = card.join("device");
                let address = std::fs::read_to_string(device.join("uevent"))
                    .ok()
                    .and_then(|text| {
                        text.lines()
                            .find_map(|line| line.strip_prefix("PCI_SLOT_NAME="))
                            .map(str::to_owned)
                    });
                if let Some(address) = address {
                    cards.push((
                        DeviceId::gpu_pci(&crate::gpu::normalise_pci_address(&address)),
                        device,
                    ));
                }
            }
            Self { cards }
        }
    }

    #[cfg(target_os = "linux")]
    impl CardSource for Sysfs {
        fn read(&mut self) -> Vec<DeviceReading> {
            self.cards
                .iter()
                .map(|(id, device)| {
                    let mut files = BTreeMap::new();
                    let mut read = |name: &str, folder: &Path| {
                        if let Ok(text) = std::fs::read_to_string(folder.join(name)) {
                            files.insert(name.to_owned(), text);
                        }
                    };
                    for &name in &super::SYSFS_FILES[..3] {
                        read(name, device);
                    }
                    if let Some(hwmon) = std::fs::read_dir(device.join("hwmon"))
                        .ok()
                        .and_then(|entries| entries.flatten().map(|entry| entry.path()).min())
                    {
                        for &name in &super::SYSFS_FILES[3..] {
                            read(name, &hwmon);
                        }
                    }
                    super::sysfs(id.clone(), &files)
                })
                .collect()
        }
    }

    /// The I/O registry, through the system's own tool, every tick.
    #[cfg(target_os = "macos")]
    pub(super) struct Registry;

    #[cfg(target_os = "macos")]
    impl CardSource for Registry {
        fn read(&mut self) -> Vec<DeviceReading> {
            let mut args: Vec<&str> = super::IOREG_ARGS.to_vec();
            args.push(super::IOREG_CLASS);
            match crate::tool::run(
                std::path::Path::new("/usr/sbin/ioreg"),
                &args,
                std::time::Duration::from_millis(150),
            ) {
                crate::tool::Ran::Output(text) => super::ioreg(&text).into_iter().collect(),
                _ => Vec::new(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::float_cmp)]

    use super::*;

    /// A source that gives what it was given.
    struct Fixed(Vec<DeviceReading>);

    impl CardSource for Fixed {
        fn read(&mut self) -> Vec<DeviceReading> {
            self.0.clone()
        }
    }

    fn card(address: &str) -> DeviceId {
        DeviceId::gpu_pci(address)
    }

    /// A-F18-21: a card two sources read takes each figure from the first that gives it; a card
    /// nobody gave a figure for is not listed; a source that gives nothing changes nothing.
    #[test]
    fn a21_two_sources_merge_figure_by_figure_the_first_winning() {
        let mut library = reading(card("0000:01:00.0"));
        library.utilization_percent = Some(87.0);
        library.memory_used_bytes = Some(7 << 30);
        library.temperature_celsius = Some(64.0);
        let mut counters = reading(card("0000:01:00.0"));
        counters.utilization_percent = Some(80.0);
        counters.memory_total_bytes = Some(12 << 30);
        let mut integrated = reading(DeviceId::gpu_pci_id(0x8086, 0x9bc4, 0));
        integrated.utilization_percent = Some(3.0);
        let silent = reading(card("0000:02:00.0"));
        let mut cards = Cards::of(vec![
            Box::new(Fixed(vec![library])),
            Box::new(Fixed(Vec::new())),
            Box::new(Fixed(vec![counters, integrated, silent])),
        ]);
        let read = cards.read();
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].utilization_percent, Some(87.0), "the library wins");
        assert_eq!(
            read[0].memory_total_bytes,
            Some(12 << 30),
            "the counters fill"
        );
        assert_eq!(read[0].power_watts, None, "absent, never nought");
        assert_eq!(read[1].utilization_percent, Some(3.0));
        assert!(!read[1].id_not_stable);
        assert!(reading(DeviceId::gpu_pci_id(0x8086, 0x9bc4, 1)).id_not_stable);
    }

    /// Written from the tool's documented `csv,noheader,nounits` output for the query; the
    /// figures are the test's, not captured from a card.
    const SMI: &str = "00000000:01:00.0, 87, 7168, 12288, 64, 212.50\n\
                       00000000:02:00.0, [N/A], 512, 24576, [N/A], [Not Supported]\n\
                       not a line\n";

    #[test]
    fn a21_nvidia_smi_lines_turn_mebibytes_into_bytes_and_skip_what_it_could_not_answer() {
        let read = nvidia_smi(SMI);
        assert_eq!(read.len(), 2);
        assert_eq!(read[0].id, card("0000:01:00.0"));
        assert_eq!(read[0].utilization_percent, Some(87.0));
        assert_eq!(read[0].memory_used_bytes, Some(7_168 * 1_048_576));
        assert_eq!(read[0].memory_total_bytes, Some(12_288 * 1_048_576));
        assert_eq!(read[0].temperature_celsius, Some(64.0));
        assert_eq!(read[0].power_watts, Some(212.5));
        assert_eq!(read[1].utilization_percent, None);
        assert_eq!(read[1].temperature_celsius, None);
        assert_eq!(read[1].power_watts, None);
    }

    const LUID: [u8; 8] = [0xb5, 0xd1, 0, 0, 0, 0, 0, 0];

    #[test]
    fn a21_the_counters_busiest_engine_is_the_adapters_figure() {
        let engines = vec![
            // Two processes on the 3D engine: summed.
            (
                "pid_10_luid_0x00000000_0x0000D1B5_phys_0_eng_0_engtype_3D".to_owned(),
                30.0,
            ),
            (
                "pid_11_luid_0x00000000_0x0000D1B5_phys_0_eng_0_engtype_3D".to_owned(),
                25.0,
            ),
            // One on the copy engine: less busy.
            (
                "pid_10_luid_0x00000000_0x0000D1B5_phys_0_eng_3_engtype_Copy".to_owned(),
                40.0,
            ),
            // Another adapter, past a hundred in sum: held to a hundred.
            (
                "pid_12_luid_0x00000000_0x0000FFFF_phys_0_eng_0_engtype_Compute_0".to_owned(),
                70.0,
            ),
            (
                "pid_13_luid_0x00000000_0x0000FFFF_phys_0_eng_0_engtype_Compute_0".to_owned(),
                45.0,
            ),
            ("_Total".to_owned(), 99.0),
        ];
        let busy = adapter_busy(&engines);
        assert_eq!(busy[&LUID], 55.0);
        let mut other = [0_u8; 8];
        other[..4].copy_from_slice(&0xffff_u32.to_ne_bytes());
        assert_eq!(busy[&other], 100.0);
        assert_eq!(busy.len(), 2);
    }

    #[test]
    fn a21_the_counters_memory_by_kind_of_adapter() {
        let dedicated = vec![
            ("luid_0x00000000_0x0000D1B5_phys_0".to_owned(), 1_000),
            ("luid_0x00000000_0x0000D1B5_phys_1".to_owned(), 24),
        ];
        let shared = vec![("luid_0x00000000_0x0000D1B5_phys_0".to_owned(), 500)];
        let memory = adapter_memory(&dedicated, &shared);
        assert_eq!(memory[&LUID], (Some(1_024), Some(500)));
        let busy = BTreeMap::from([(LUID, 12.5)]);
        let adapter = |discrete| CountedAdapter {
            id: DeviceId::gpu_pci_id(0x8086, 0x9bc4, 0),
            luid: LUID,
            discrete,
            own_memory_bytes: Some(128 << 20),
        };
        // Integrated: dedicated and shared together, and no total of its own.
        let integrated = counted(&[adapter(false)], &busy, &memory);
        assert_eq!(integrated[0].memory_used_bytes, Some(1_524));
        assert_eq!(integrated[0].memory_total_bytes, None);
        assert_eq!(integrated[0].utilization_percent, Some(12.5));
        assert_eq!(integrated[0].temperature_celsius, None);
        // Discrete: dedicated only, and its own memory as the total.
        let discrete = counted(&[adapter(true)], &BTreeMap::new(), &memory);
        assert_eq!(discrete[0].memory_used_bytes, Some(1_024));
        assert_eq!(discrete[0].memory_total_bytes, Some(128 << 20));
        assert_eq!(
            discrete[0].utilization_percent, None,
            "the first tick of a rate"
        );
        // The interface and the counters name the one adapter by two ids: they are paired.
        let mut elsewhere = adapter(false);
        elsewhere.luid = [0x94, 0xab, 0, 0, 0, 0, 0, 0];
        let paired = counted(std::slice::from_ref(&elsewhere), &busy, &memory);
        assert_eq!(paired[0].utilization_percent, Some(12.5));
        assert_eq!(paired[0].memory_used_bytes, Some(1_524));
        // Two adapters the counters do not name: nothing is guessed.
        let mut other = elsewhere.clone();
        other.luid = [1, 0, 0, 0, 0, 0, 0, 0];
        let unpaired = counted(&[elsewhere, other], &busy, &memory);
        assert!(
            unpaired
                .iter()
                .all(|read| read.utilization_percent.is_none())
        );
        assert_eq!(adapter_instance("_Total"), None);
        assert_eq!(engine_instance("pid_1_luid_0x0_0x1_phys_0"), None);
    }

    #[test]
    fn a21_a_cards_folder_turns_milli_and_micro_units() {
        let files: BTreeMap<String, String> = [
            ("gpu_busy_percent", "42\n"),
            ("mem_info_vram_used", "1073741824\n"),
            ("mem_info_vram_total", "17163091968\n"),
            ("temp1_input", "61000\n"),
            ("power1_input", "187000000\n"),
        ]
        .into_iter()
        .map(|(name, text)| (name.to_owned(), text.to_owned()))
        .collect();
        let read = sysfs(card("0000:03:00.0"), &files);
        assert_eq!(read.utilization_percent, Some(42.0));
        assert_eq!(read.memory_used_bytes, Some(1 << 30));
        assert_eq!(read.memory_total_bytes, Some(17_163_091_968));
        assert_eq!(read.temperature_celsius, Some(61.0));
        assert_eq!(
            read.power_watts,
            Some(187.0),
            "the input, without an average"
        );
        let mut averaged = files.clone();
        averaged.insert("power1_average".to_owned(), "150000000".to_owned());
        assert_eq!(
            sysfs(card("0000:03:00.0"), &averaged).power_watts,
            Some(150.0)
        );
        // A card whose driver writes none of them (Intel's): nothing.
        let none = sysfs(card("0000:00:02.0"), &BTreeMap::new());
        assert!(!gives(&none));
    }

    /// Written from the registry tool's documented layout; the figures are the test's.
    const IOREG_TEXT: &str = "+-o AGXAcceleratorG14X  <class AGXAcceleratorG14X, id 0x100000abc, registered>\n\
        {\n\
          \"IOClass\" = \"AGXAcceleratorG14X\"\n\
          \"PerformanceStatistics\" = {\"In use system memory\"=2147483648,\"Device Utilization %\"=37,\"Renderer Utilization %\"=30}\n\
        }\n";

    #[test]
    fn a21_the_registry_gives_busy_and_memory_in_use_and_nothing_else() {
        let read = ioreg(IOREG_TEXT).unwrap();
        assert_eq!(read.id, apple_id());
        assert_eq!(read.utilization_percent, Some(37.0));
        assert_eq!(read.memory_used_bytes, Some(2 << 30));
        assert_eq!(read.memory_total_bytes, None);
        assert_eq!(read.temperature_celsius, None);
        assert_eq!(ioreg("nothing here"), None);
    }

    /// A-F18-22: a replay folder gives its ticks in name order and starts again.
    #[test]
    fn a22_a_replay_gives_its_ticks_in_order_round_and_round() {
        let folder = tempfile::tempdir().unwrap();
        let write = |name: &str, text: String| {
            std::fs::write(folder.path().join(name), text).unwrap();
        };
        write("0001.txt", format!("# {NVIDIA_SMI_QUERY}\n{SMI}"));
        write(
            "0002.txt",
            "# sysfs 0000:03:00.0\ngpu_busy_percent: 9\nmem_info_vram_used: 1024\n\
             model_path: /home/someone\n"
                .to_owned(),
        );
        write(
            "0003.txt",
            format!("# ioreg -r -d 1 -w 0 -c IOAccelerator\n{IOREG_TEXT}"),
        );
        write("0004.txt", "# something else\n1, 2, 3\n".to_owned());
        write("notes.md", "not a tick".to_owned());
        let mut replay = Replay::open(folder.path()).unwrap();
        let ticks: Vec<Vec<DeviceReading>> = (0..5).map(|_| replay.read()).collect();
        assert_eq!(ticks[0].len(), 2);
        assert_eq!(ticks[1].len(), 1);
        assert_eq!(ticks[1][0].utilization_percent, Some(9.0));
        assert_eq!(ticks[1][0].memory_used_bytes, Some(1_024));
        assert_eq!(ticks[2][0].id, apple_id());
        assert!(
            ticks[3].is_empty(),
            "a file that names no source is a tick with no card"
        );
        assert_eq!(ticks[4], ticks[0], "round again");
        assert!(Replay::open(&folder.path().join("missing")).is_err());
        let empty = tempfile::tempdir().unwrap();
        assert!(Replay::open(empty.path()).is_err());
    }
}
