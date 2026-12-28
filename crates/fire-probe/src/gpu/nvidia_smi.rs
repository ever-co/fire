// SPDX-License-Identifier: Apache-2.0
//! NVIDIA's command-line tool, asked only when the management library route failed
//! (spec F02, D-F02-46, Q-F02-10).
//!
//! One CSV query of each device's bus id, name, total and free memory (mebibytes), driver
//! version and compute capability. The parser is tested on every platform, with text written from
//! the tool's documented `--format=csv,noheader,nounits` output.

use fire_types::GpuVendor;
use fire_types::facts::{Confidence, Source};

use crate::gpu::{Adapter, normalise_pci_address};

/// The arguments of the one query the probe asks.
pub const QUERY: &[&str] = &[
    "--query-gpu=pci.bus_id,name,memory.total,memory.free,driver_version,compute_cap",
    "--format=csv,noheader,nounits",
];

/// Where the tool is, on each platform. Never looked up on the search path (D-F02-46).
pub fn location() -> Option<std::path::PathBuf> {
    if cfg!(windows) {
        let root = std::env::var_os("SystemRoot")?;
        Some(
            std::path::Path::new(&root)
                .join("System32")
                .join("nvidia-smi.exe"),
        )
    } else if cfg!(target_os = "linux") {
        Some(std::path::PathBuf::from("/usr/bin/nvidia-smi"))
    } else {
        None
    }
}

/// One device, as the tool's line describes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    /// The bus address.
    pub address: String,
    /// The name.
    pub name: Option<String>,
    /// Total memory, in bytes.
    pub total_bytes: Option<u64>,
    /// Free memory, in bytes.
    pub free_bytes: Option<u64>,
    /// The driver version.
    pub driver: Option<String>,
    /// The compute capability.
    pub compute_capability: Option<String>,
}

/// Reads the tool's lines. A line that does not have the six fields is skipped; a field the tool
/// could not answer (`[N/A]`) is missing.
pub fn rows(text: &str) -> Vec<Row> {
    text.lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split(',').map(str::trim).collect();
            let [address, name, total, free, driver, capability] = fields.as_slice() else {
                return None;
            };
            let known = |value: &str| {
                (!value.is_empty() && !value.starts_with('[')).then(|| value.to_owned())
            };
            let mebibytes =
                |value: &str| value.parse::<u64>().ok().map(|count| count * 1024 * 1024);
            Some(Row {
                address: normalise_pci_address(address),
                name: known(name),
                total_bytes: mebibytes(total),
                free_bytes: mebibytes(free),
                driver: known(driver),
                compute_capability: known(capability),
            })
        })
        .filter(|row| row.address.contains(':'))
        .collect()
}

/// Fills the NVIDIA adapters the library did not describe from the tool's rows, matched by bus
/// address, or by the order of the NVIDIA adapters when the platform gives none and the counts
/// agree. Every fact is `source: cli`, `medium`, and never replaces one already there.
pub fn apply(adapters: &mut [Adapter], rows: &[Row]) {
    let nvidia: Vec<usize> = adapters
        .iter()
        .enumerate()
        .filter(|(_, adapter)| adapter.vendor == GpuVendor::Nvidia)
        .map(|(index, _)| index)
        .collect();
    let by_order = nvidia.len() == rows.len()
        && nvidia
            .iter()
            .all(|index| adapters[*index].pci_address.is_none());
    for (position, index) in nvidia.into_iter().enumerate() {
        let adapter = &mut adapters[index];
        let row = match adapter.pci_address.as_deref() {
            Some(address) => {
                let address = normalise_pci_address(address);
                rows.iter().find(|row| row.address == address)
            }
            None if by_order => rows.get(position),
            None => None,
        };
        let Some(row) = row else { continue };
        let mut vouched = Vec::new();
        for (field, slot, value) in [
            ("name", &mut adapter.name, &row.name),
            ("driver.version", &mut adapter.driver_version, &row.driver),
            (
                "compute.cuda_cc",
                &mut adapter.cuda_cc,
                &row.compute_capability,
            ),
        ] {
            if slot.is_none() && value.is_some() {
                slot.clone_from(value);
                vouched.push(field);
            }
        }
        if adapter.vram_total_bytes.is_none() && row.total_bytes.is_some() {
            adapter.vram_total_bytes = row.total_bytes;
            vouched.push("vram_total_bytes");
        }
        if adapter.vram_free_bytes.is_none() && row.free_bytes.is_some() {
            adapter.vram_free_bytes = row.free_bytes;
            vouched.push("vram_free_bytes");
        }
        if adapter.pci_address.is_none() {
            adapter.pci_address = Some(row.address.clone());
            vouched.push("pci.address");
        }
        for field in vouched {
            adapter.vouch(field, Source::Cli, Confidence::Medium);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two lines in the tool's documented `csv,noheader,nounits` form; the figures are written for
    /// the test, not captured.
    const OUTPUT: &str = "00000000:01:00.0, Example Card A, 24564, 23900, 580.76.05, 8.9\n\
        00000000:02:00.0, Example Card B, 24564, [N/A], 580.76.05, 8.9\n";

    fn nvidia(address: Option<&str>) -> Adapter {
        Adapter {
            vendor: GpuVendor::Nvidia,
            pci_vendor_id: Some(0x10de),
            pci_address: address.map(str::to_owned),
            source: Source::Registry,
            ..Adapter::default()
        }
    }

    #[test]
    fn each_line_becomes_a_row_and_a_missing_value_is_missing() {
        let rows = rows(OUTPUT);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].address, "0000:01:00.0");
        assert_eq!(rows[0].total_bytes, Some(24_564 * 1024 * 1024));
        assert_eq!(rows[0].compute_capability.as_deref(), Some("8.9"));
        assert_eq!(rows[1].free_bytes, None);
        assert_eq!(super::rows("garbage, without, enough").len(), 0);
    }

    #[test]
    fn the_rows_fill_the_cards_by_address_and_never_replace_a_reading() {
        let mut adapters = vec![nvidia(Some("0000:02:00.0")), nvidia(Some("0000:01:00.0"))];
        adapters[1].vram_total_bytes = Some(1);
        apply(&mut adapters, &rows(OUTPUT));
        assert_eq!(adapters[0].name.as_deref(), Some("Example Card B"));
        assert_eq!(adapters[0].vram_free_bytes, None);
        assert_eq!(adapters[1].vram_total_bytes, Some(1));
        assert_eq!(adapters[1].cuda_cc.as_deref(), Some("8.9"));
        assert_eq!(
            adapters[1].vouched["compute.cuda_cc"],
            (Source::Cli, Confidence::Medium)
        );
    }

    #[test]
    fn without_addresses_the_cards_are_filled_in_order_only_when_the_counts_agree() {
        let mut adapters = vec![nvidia(None), nvidia(None)];
        apply(&mut adapters, &rows(OUTPUT));
        assert_eq!(adapters[0].pci_address.as_deref(), Some("0000:01:00.0"));
        let mut one = vec![nvidia(None)];
        apply(&mut one, &rows(OUTPUT));
        assert_eq!(one[0].pci_address, None);
    }

    #[test]
    fn the_tool_is_named_by_its_place_and_never_by_the_search_path() {
        if let Some(place) = location() {
            assert!(place.is_absolute());
        }
    }
}
