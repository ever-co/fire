// SPDX-License-Identifier: Apache-2.0
//! Who uses a graphics processor, for every vendor (spec F02, D-F02-50 and D-F02-60).
//!
//! The readings are text or numbers the system hands out — the names of the graphics
//! performance counters' instances on Windows, the kernel's per-client statistics and the
//! compute driver's per-process folder on Linux — so every reading is parsed here, by functions
//! tested on written fixtures on every system, and merged onto the adapters by the functions
//! below. The reading halves are in `os::windows` and `os::linux`.

use std::collections::BTreeMap;

use fire_types::GpuKind;
use fire_types::facts::{Confidence, Source, UnknownReason};

use crate::gpu::Adapter;

// ── Windows: the graphics performance counters ──────────────────────────────────────────────

/// One process's memory on one adapter, from the counters `GPU Process Memory(*)\Dedicated
/// Usage` and `…\Shared Usage`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CounterRow {
    /// The process.
    pub pid: u32,
    /// The adapter's locally unique id, as the eight bytes the probe keeps for it.
    pub luid: [u8; 8],
    /// Its memory on the adapter's own memory, in bytes.
    pub dedicated: u64,
    /// Its memory in the shared system memory the adapter uses, in bytes.
    pub shared: u64,
}

/// The process and the adapter an instance of the counters names:
/// `pid_<pid>_luid_0x<high>_0x<low>_phys_<n>`, with whatever suffix the counter set adds after
/// it. `None` for any other name.
pub fn counter_instance(name: &str) -> Option<(u32, [u8; 8])> {
    let rest = name.strip_prefix("pid_")?;
    let (pid, rest) = rest.split_once('_')?;
    let pid = pid.parse::<u32>().ok()?;
    let rest = rest.strip_prefix("luid_0x")?;
    let (high, rest) = rest.split_once('_')?;
    let rest = rest.strip_prefix("0x")?;
    let low = rest.split('_').next()?;
    let high = u32::from_str_radix(high, 16).ok()?;
    let low = u32::from_str_radix(low, 16).ok()?;
    // The low part, then the high part, as the adapter list gives the id (`ffi::luid_bytes`).
    let mut luid = [0_u8; 8];
    luid[..4].copy_from_slice(&low.to_ne_bytes());
    luid[4..].copy_from_slice(&high.to_ne_bytes());
    Some((pid, luid))
}

/// The rows of the two counters, joined by instance: every instance either counter names, its
/// figures summed across the instances of one process on one adapter (a process can hold
/// several physical-adapter instances of one adapter).
pub fn counter_rows(dedicated: &[(String, u64)], shared: &[(String, u64)]) -> Vec<CounterRow> {
    let mut rows: BTreeMap<(u32, [u8; 8]), (u64, u64)> = BTreeMap::new();
    for (name, bytes) in dedicated {
        if let Some(key) = counter_instance(name) {
            let row = rows.entry(key).or_default();
            row.0 = row.0.saturating_add(*bytes);
        }
    }
    for (name, bytes) in shared {
        if let Some(key) = counter_instance(name) {
            let row = rows.entry(key).or_default();
            row.1 = row.1.saturating_add(*bytes);
        }
    }
    rows.into_iter()
        .map(|((pid, luid), (dedicated, shared))| CounterRow {
            pid,
            luid,
            dedicated,
            shared,
        })
        .collect()
}

/// Puts the counters' processes on the adapters they name (D-F02-60). A process is listed when
/// the memory it holds there is above zero: its dedicated memory on a discrete adapter, and on
/// any other — an integrated one, whose memory is the shared memory, or one whose kind is not
/// known — both together. An adapter a vendor
/// library already listed keeps that list, and a process it lists without memory takes the
/// counters' figure. `None`: the counters could not be read, and every adapter they would have
/// filled says so.
pub fn apply_counters(
    adapters: &mut [Adapter],
    rows: Option<&[CounterRow]>,
    name: impl Fn(u32) -> Option<String>,
) {
    for adapter in adapters.iter_mut() {
        let Some(luid) = adapter.luid else { continue };
        let Some(rows) = rows else {
            if adapter.processes.is_none() {
                adapter.miss(
                    "processes",
                    UnknownReason::ApiFailed,
                    "the system's graphics performance counters could not be read",
                );
            }
            continue;
        };
        let discrete = adapter.kind == GpuKind::Discrete;
        let held = |row: &CounterRow| {
            if discrete {
                row.dedicated
            } else {
                row.dedicated.saturating_add(row.shared)
            }
        };
        let mine: Vec<&CounterRow> = rows.iter().filter(|row| row.luid == luid).collect();
        if let Some(listed) = &mut adapter.processes {
            for process in listed.iter_mut() {
                if process.used_memory_bytes.is_none() {
                    process.used_memory_bytes = mine
                        .iter()
                        .find(|row| row.pid == process.pid)
                        .map(|row| held(row));
                }
            }
        } else {
            let listed = crate::gpu::merge_processes(
                mine.iter()
                    .map(|row| (row.pid, Some(held(row))))
                    .filter(|(_, used)| used.is_some_and(|bytes| bytes > 0)),
                &name,
            );
            adapter.processes = Some(listed);
            adapter.vouch("processes", Source::Api, Confidence::High);
        }
    }
}

// ── Linux: the kernel's per-client statistics and the compute driver's list ─────────────────

/// One client of a kernel graphics driver, from one `/proc/<pid>/fdinfo/<fd>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DrmClient {
    /// The driver's name (`amdgpu`, `i915`, `xe`).
    pub driver: String,
    /// The bus address of the card, `0000:03:00.0`.
    pub pdev: String,
    /// The client's id: two descriptors of one client carry the same.
    pub client_id: u64,
    /// The memory it holds, in bytes, summed over its regions.
    pub memory: u64,
}

/// A size as the statistics write it: a whole number, then nothing (bytes), `KiB` or `MiB`.
fn size(text: &str) -> Option<u64> {
    let mut parts = text.split_whitespace();
    let number = parts.next()?.parse::<u64>().ok()?;
    let scale = match parts.next() {
        None => 1,
        Some("KiB") => 1 << 10,
        Some("MiB") => 1 << 20,
        Some("GiB") => 1 << 30,
        Some(_) => return None,
    };
    number.checked_mul(scale)
}

/// Reads one `fdinfo` file in the kernel's documented format of the per-client statistics: the
/// driver, the card, the client, and its memory — the sum of `drm-resident-<region>` where the
/// driver writes it, else of `drm-total-<region>`, else of the older `drm-memory-<region>`.
/// `None` for a descriptor that is not a graphics client.
pub fn fdinfo(text: &str) -> Option<DrmClient> {
    let mut driver = None;
    let mut pdev = None;
    let mut client_id = None;
    let mut sums: [Option<u64>; 3] = [None; 3];
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let (key, value) = (key.trim(), value.trim());
        match key {
            "drm-driver" => driver = Some(value.to_owned()),
            "drm-pdev" => pdev = Some(value.to_ascii_lowercase()),
            "drm-client-id" => client_id = value.parse::<u64>().ok(),
            _ => {
                let slot = if key.starts_with("drm-resident-") {
                    0
                } else if key.starts_with("drm-total-") {
                    1
                } else if key.starts_with("drm-memory-") {
                    2
                } else {
                    continue;
                };
                if let Some(bytes) = size(value) {
                    sums[slot] = Some(sums[slot].unwrap_or(0).saturating_add(bytes));
                }
            }
        }
    }
    Some(DrmClient {
        driver: driver?,
        pdev: pdev?,
        client_id: client_id?,
        memory: sums.into_iter().flatten().next().unwrap_or(0),
    })
}

/// One entry of the compute driver's per-process folder: `vram_<gpu_id>` and the bytes it holds.
pub fn kfd_vram(file: &str, text: &str) -> Option<(u32, u64)> {
    let gpu_id = file.strip_prefix("vram_")?.parse::<u32>().ok()?;
    Some((gpu_id, text.trim().parse::<u64>().ok()?))
}

/// What the Linux reader found of who uses the cards.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinuxUsage {
    /// Each process's graphics clients, by its id.
    pub clients: Vec<(u32, DrmClient)>,
    /// Each process's compute memory per card, by the compute driver's `gpu_id`.
    pub compute: Vec<(u32, u32, u64)>,
    /// The bus address of each `gpu_id` the compute driver's topology names.
    pub gpu_ids: BTreeMap<u32, String>,
    /// Whether some process's descriptors could not be read (another account's).
    pub unreadable: bool,
}

/// Puts the Linux readings on the cards they match by bus address (D-F02-60), for every card a
/// vendor library did not already list. An empty list met with descriptors that could not be
/// read is `null` — empty would read as free — and a list that is not empty is kept at
/// `medium`, because the programs it names do hold the card and others may too.
pub fn apply_linux(
    adapters: &mut [Adapter],
    usage: &LinuxUsage,
    name: impl Fn(u32) -> Option<String>,
) {
    for adapter in adapters.iter_mut() {
        if adapter.processes.is_some() {
            continue;
        }
        let Some(address) = adapter.pci_address.as_deref().map(str::to_ascii_lowercase) else {
            continue;
        };
        // One figure per client; a process's clients summed.
        let mut per_client: BTreeMap<(u32, u64), u64> = BTreeMap::new();
        for (pid, client) in &usage.clients {
            if client.pdev == address {
                per_client.insert((*pid, client.client_id), client.memory);
            }
        }
        let mut per_process: BTreeMap<u32, u64> = BTreeMap::new();
        for ((pid, _), bytes) in per_client {
            let held = per_process.entry(pid).or_default();
            *held = held.saturating_add(bytes);
        }
        for (pid, gpu_id, bytes) in &usage.compute {
            if usage.gpu_ids.get(gpu_id).map(String::as_str) == Some(address.as_str()) {
                let held = per_process.entry(*pid).or_default();
                *held = (*held).max(*bytes);
            }
        }
        let listed = crate::gpu::merge_processes(
            per_process.into_iter().map(|(pid, b)| (pid, Some(b))),
            &name,
        );
        if listed.is_empty() && usage.unreadable {
            adapter.miss(
                "processes",
                UnknownReason::PermissionDenied,
                "another account's programs could not be looked into",
            );
            continue;
        }
        let confidence = if usage.unreadable {
            Confidence::Medium
        } else {
            Confidence::High
        };
        adapter.processes = Some(listed);
        adapter.vouch("processes", Source::Procfs, confidence);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::{GpuProcess, GpuVendor};

    const LUID: [u8; 8] = [0xb5, 0xd1, 0, 0, 0, 0, 0, 0];

    fn adapter(kind: GpuKind) -> Adapter {
        Adapter {
            vendor: GpuVendor::Intel,
            kind,
            luid: Some(LUID),
            pci_address: Some("0000:00:02.0".to_owned()),
            source: Source::Api,
            ..Adapter::default()
        }
    }

    #[test]
    fn a_counter_instance_names_the_process_and_the_adapter() {
        assert_eq!(
            counter_instance("pid_1234_luid_0x00000000_0x0000D1B5_phys_0"),
            Some((1234, LUID))
        );
        // The engine counters' longer names read the same way.
        assert_eq!(
            counter_instance("pid_8_luid_0x00000000_0x0000d1b5_phys_0_eng_0_engtype_3D"),
            Some((8, LUID))
        );
        for other in ["_Total", "pid_x_luid_0x0_0x1_phys_0", "luid_0x0_0x1", ""] {
            assert_eq!(counter_instance(other), None, "{other}");
        }
    }

    #[test]
    fn the_counters_list_who_holds_memory_on_each_adapter() {
        let dedicated = vec![
            ("pid_10_luid_0x00000000_0x0000d1b5_phys_0".to_owned(), 0),
            ("pid_11_luid_0x00000000_0x0000d1b5_phys_0".to_owned(), 4_096),
            ("pid_12_luid_0x00000000_0x0000ffff_phys_0".to_owned(), 9_999),
        ];
        let shared = vec![
            ("pid_10_luid_0x00000000_0x0000d1b5_phys_0".to_owned(), 1_000),
            ("pid_13_luid_0x00000000_0x0000d1b5_phys_0".to_owned(), 0),
        ];
        let rows = counter_rows(&dedicated, &shared);
        assert_eq!(rows.len(), 4);

        // Integrated (and a kind not known): dedicated and shared together; nothing held, not
        // listed.
        let mut adapters = vec![adapter(GpuKind::Integrated)];
        apply_counters(&mut adapters, Some(&rows), |pid| {
            Some(format!("p{pid}.exe"))
        });
        let listed = adapters[0].processes.clone().unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|p| (p.pid, p.used_memory_bytes))
                .collect::<Vec<_>>(),
            [(10, Some(1_000)), (11, Some(4_096))]
        );
        assert_eq!(listed[0].name.as_deref(), Some("p10.exe"));
        assert_eq!(
            adapters[0].vouched["processes"],
            (Source::Api, Confidence::High)
        );

        let mut unknown = vec![adapter(GpuKind::Unknown)];
        apply_counters(&mut unknown, Some(&rows), |_| None);
        assert_eq!(unknown[0].processes.as_ref().map(Vec::len), Some(2));

        // Discrete: dedicated memory only.
        let mut adapters = vec![adapter(GpuKind::Discrete)];
        apply_counters(&mut adapters, Some(&rows), |_| None);
        let listed = adapters[0].processes.clone().unwrap();
        assert_eq!(listed.iter().map(|p| p.pid).collect::<Vec<_>>(), [11]);

        // Nobody holds anything: a fact, an empty list.
        let mut adapters = vec![adapter(GpuKind::Discrete)];
        apply_counters(&mut adapters, Some(&[]), |_| None);
        assert_eq!(adapters[0].processes, Some(Vec::new()));
    }

    #[test]
    fn a_vendor_list_keeps_its_processes_and_takes_the_counters_memory() {
        let mut nvidia = adapter(GpuKind::Discrete);
        nvidia.vendor = GpuVendor::Nvidia;
        nvidia.processes = Some(vec![
            GpuProcess {
                pid: 11,
                name: Some("server.exe".to_owned()),
                used_memory_bytes: None,
            },
            GpuProcess {
                pid: 99,
                name: None,
                used_memory_bytes: Some(7),
            },
        ]);
        let rows = counter_rows(
            &[("pid_11_luid_0x00000000_0x0000d1b5_phys_0".to_owned(), 512)],
            &[],
        );
        let mut adapters = vec![nvidia];
        apply_counters(&mut adapters, Some(&rows), |_| None);
        let listed = adapters[0].processes.clone().unwrap();
        assert_eq!(listed.len(), 2, "the vendor's list is kept as it is");
        assert_eq!(listed[0].used_memory_bytes, Some(512));
        assert_eq!(listed[1].used_memory_bytes, Some(7));
    }

    #[test]
    fn counters_that_could_not_be_read_say_so() {
        let mut adapters = vec![adapter(GpuKind::Integrated)];
        apply_counters(&mut adapters, None, |_| None);
        assert_eq!(adapters[0].processes, None);
        assert_eq!(adapters[0].missing["processes"].0, UnknownReason::ApiFailed);
    }

    /// Written from the kernel's description of the per-client statistics, in each of the
    /// three forms of memory line a driver writes.
    const RESIDENT: &str = "pos:\t0\nflags:\t02100002\nmnt_id:\t26\nino:\t1068\n\
        drm-driver:\tamdgpu\ndrm-client-id:\t42\ndrm-pdev:\t0000:03:00.0\n\
        drm-total-vram:\t8192 KiB\ndrm-resident-vram:\t4096 KiB\ndrm-resident-gtt:\t1 MiB\n\
        drm-engine-gfx:\t123456 ns\n";
    const TOTAL: &str = "drm-driver: xe\ndrm-client-id: 7\ndrm-pdev: 0000:00:02.0\n\
        drm-total-system0: 2048 KiB\ndrm-total-vram0: 2 MiB\n";
    const OLDER: &str = "drm-driver:\tamdgpu\ndrm-pdev:\t0000:03:00.0\ndrm-client-id:\t43\n\
        drm-memory-vram:\t1024 KiB\ndrm-memory-gtt:\t0 KiB\ndrm-memory-cpu:\t0 KiB\n";

    #[test]
    fn fdinfo_reads_the_client_and_its_memory_in_each_form() {
        let client = fdinfo(RESIDENT).unwrap();
        assert_eq!(client.driver, "amdgpu");
        assert_eq!(client.pdev, "0000:03:00.0");
        assert_eq!(client.client_id, 42);
        assert_eq!(
            client.memory,
            (4_096 + 1_024) * 1_024,
            "resident wins over total"
        );
        assert_eq!(fdinfo(TOTAL).unwrap().memory, 4 * 1_024 * 1_024);
        assert_eq!(fdinfo(OLDER).unwrap().memory, 1_024 * 1_024);
        // A descriptor that is no graphics client.
        assert_eq!(fdinfo("pos:\t0\nflags:\t0100000\n"), None);
        assert_eq!(fdinfo("drm-driver: amdgpu\ndrm-pdev: 0000:03:00.0\n"), None);
        assert_eq!(size("12 TiB"), None);
        assert_eq!(size("3"), Some(3));
    }

    #[test]
    fn the_compute_drivers_folder_names_the_card_and_the_bytes() {
        assert_eq!(
            kfd_vram("vram_53716", "1048576\n"),
            Some((53_716, 1_048_576))
        );
        assert_eq!(kfd_vram("sdma_53716", "1"), None);
        assert_eq!(kfd_vram("vram_x", "1"), None);
    }

    fn amd() -> Adapter {
        Adapter {
            vendor: GpuVendor::Amd,
            kind: GpuKind::Discrete,
            pci_address: Some("0000:03:00.0".to_owned()),
            source: Source::Procfs,
            ..Adapter::default()
        }
    }

    #[test]
    fn on_linux_each_client_counts_once_and_compute_memory_joins_it() {
        let usage = LinuxUsage {
            clients: vec![
                (100, fdinfo(RESIDENT).unwrap()),
                // A second descriptor of the same client: counted once.
                (100, fdinfo(RESIDENT).unwrap()),
                (100, fdinfo(OLDER).unwrap()),
                (200, fdinfo(TOTAL).unwrap()),
            ],
            compute: vec![(300, 53_716, 1 << 30), (100, 99, 5)],
            gpu_ids: BTreeMap::from([(53_716, "0000:03:00.0".to_owned())]),
            unreadable: false,
        };
        let mut adapters = vec![amd()];
        apply_linux(&mut adapters, &usage, |pid| Some(format!("p{pid}")));
        let listed = adapters[0].processes.clone().unwrap();
        assert_eq!(
            listed
                .iter()
                .map(|p| (p.pid, p.used_memory_bytes))
                .collect::<Vec<_>>(),
            [(100, Some((5_120 + 1_024) * 1_024)), (300, Some(1 << 30))]
        );
        assert_eq!(adapters[0].vouched["processes"].1, Confidence::High);
    }

    #[test]
    fn on_linux_an_empty_list_with_unreadable_descriptors_is_unknown() {
        let mut usage = LinuxUsage {
            unreadable: true,
            ..LinuxUsage::default()
        };
        let mut adapters = vec![amd()];
        apply_linux(&mut adapters, &usage, |_| None);
        assert_eq!(adapters[0].processes, None);
        assert_eq!(
            adapters[0].missing["processes"].0,
            UnknownReason::PermissionDenied
        );

        // Not empty: kept, at medium.
        usage.clients.push((7, fdinfo(OLDER).unwrap()));
        let mut adapters = vec![amd()];
        apply_linux(&mut adapters, &usage, |_| None);
        assert_eq!(adapters[0].processes.as_ref().map(Vec::len), Some(1));
        assert_eq!(adapters[0].vouched["processes"].1, Confidence::Medium);

        // Nothing unreadable and nothing found: a fact, an empty list.
        let mut adapters = vec![amd()];
        apply_linux(&mut adapters, &LinuxUsage::default(), |_| None);
        assert_eq!(adapters[0].processes, Some(Vec::new()));

        // A card a vendor library listed keeps its list.
        let mut listed = amd();
        listed.processes = Some(Vec::new());
        let mut adapters = vec![listed];
        apply_linux(&mut adapters, &usage, |_| None);
        assert_eq!(adapters[0].processes, Some(Vec::new()));
    }
}
