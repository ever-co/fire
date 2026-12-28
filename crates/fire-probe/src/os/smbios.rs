// SPDX-License-Identifier: Apache-2.0
//! The firmware's description of the memory modules and the chassis (spec F02, D-F02-17).
//!
//! Reading the firmware table needs no administrator rights on Windows and costs about a
//! millisecond, so it is where the memory kind, the configured transfer rate and the data width
//! come from. Bounds are checked at every step: a malformed table is "could not be parsed", never
//! a panic.
//!
//! **Privacy.** The table holds serial numbers, asset tags and part numbers. This parser reads
//! none of them. It reads the system manufacturer and product strings only to answer "is this a
//! virtual machine, or a rented one, and whose", keeps the recognised answer and discards the
//! strings (spec F02, D-F02-10) — and the manufacturer's first word, held in memory only, to
//! answer "did the computer's maker provide this driver" (D-F02-78), which is never written.

use fire_types::{CloudProvider, FormFactor, HypervisorVendor, MemoryKind};

/// What the parser keeps.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Firmware {
    /// What the modules are.
    pub memory_kind: Option<MemoryKind>,
    /// The transfer rate they run at.
    pub configured_mts: Option<u32>,
    /// The transfer rate they are rated for.
    pub rated_mts: Option<u32>,
    /// The sum of the modules' data widths, which is what bandwidth is computed from.
    pub bus_width_bits: Option<u32>,
    /// How many modules are fitted.
    pub modules: Option<u32>,
    /// The sum of the fitted modules' sizes (spec F02, D-F02-77).
    pub installed_bytes: Option<u64>,
    /// How many of them sit in a socket rather than being soldered down.
    pub socketed_modules: Option<u32>,
    /// What the machine is.
    pub form_factor: Option<FormFactor>,
    /// Whether the system strings identify a virtual machine.
    pub is_vm: Option<bool>,
    /// Which hypervisor, where the strings name one.
    pub hypervisor: Option<HypervisorVendor>,
    /// Whether the system strings identify a rented machine.
    pub is_cloud: Option<bool>,
    /// Which provider, where the strings name one.
    pub cloud: Option<CloudProvider>,
    /// The first word of the system manufacturer's string, folded (see [`maker_word`]), for one
    /// comparison with a driver's provider (spec F02, D-F02-78). Never written anywhere.
    pub maker_word: Option<String>,
}

impl Firmware {
    /// Whether the sum of the modules' widths is the width the memory bus really carries.
    ///
    /// The firmware lists modules, not channels. Soldered memory reports the lanes it has, so its
    /// widths add up to the truth, and a single module is its own channel. But two modules in
    /// sockets may share one channel's data lines, and then the sum counts those lines twice: a
    /// desktop with four modules on two channels reads as twice the bus it has. Nothing in the
    /// table says which case this is, so with more than one socketed module the sum is an upper
    /// bound and has to be reported as one (spec F02, D-F02-17).
    pub fn bus_width_is_certain(&self) -> bool {
        self.socketed_modules.unwrap_or(0) <= 1
    }
}

/// Parses the raw firmware table as Windows hands it over: a four-byte header, a length, then the
/// structures.
pub fn parse_raw(raw: &[u8]) -> Option<Firmware> {
    if raw.len() < 8 {
        return None;
    }
    let length = u32::from_le_bytes([raw[4], raw[5], raw[6], raw[7]]) as usize;
    let table = raw.get(8..8 + length.min(raw.len() - 8))?;
    Some(parse_table(table))
}

/// Parses the structures themselves, for a caller that already has them.
pub fn parse_table(table: &[u8]) -> Firmware {
    let mut firmware = Firmware::default();
    let mut width_bits: u32 = 0;
    let mut modules: u32 = 0;
    let mut socketed: u32 = 0;
    let mut installed: u64 = 0;

    for structure in Structures::new(table) {
        match structure.kind {
            1 => system(&structure, &mut firmware),
            3 => {
                if let Some(chassis) = structure.byte(0x05) {
                    firmware.form_factor = Some(form_factor(chassis & 0x7f));
                }
            }
            17 => {
                let size = structure.size_bytes().unwrap_or(0);
                if size == 0 {
                    continue;
                }
                modules += 1;
                installed = installed.saturating_add(size);
                if structure.byte(0x0e).is_some_and(is_socketed) {
                    socketed += 1;
                }
                if let Some(width) = structure.word(0x0a).filter(|width| *width != 0xffff) {
                    width_bits += u32::from(width);
                }
                if let Some(kind) = structure.byte(0x12) {
                    firmware.memory_kind = firmware.memory_kind.or_else(|| Some(memory_kind(kind)));
                }
                if let Some(rated) = structure.word(0x15).filter(|rate| *rate != 0) {
                    firmware.rated_mts =
                        Some(firmware.rated_mts.unwrap_or(0).max(u32::from(rated)));
                }
                if let Some(configured) = structure.word(0x20).filter(|rate| *rate != 0) {
                    firmware.configured_mts = Some(
                        firmware
                            .configured_mts
                            .unwrap_or(0)
                            .max(u32::from(configured)),
                    );
                }
            }
            _ => {}
        }
    }

    if modules > 0 {
        firmware.modules = Some(modules);
        firmware.socketed_modules = Some(socketed);
        firmware.installed_bytes = Some(installed);
    }
    if width_bits > 0 {
        firmware.bus_width_bits = Some(width_bits);
    }
    firmware
}

/// Whether a memory device's form factor is a module that plugs into a socket.
///
/// The firmware table's own codes: 0x09 is a dual in-line module, 0x0d its small-outline form and
/// 0x0f the fully buffered one. Everything else there is a chip, a row of chips or a package fixed
/// to the board, which does not share a channel with a neighbour the way two sockets can.
const fn is_socketed(form_factor: u8) -> bool {
    matches!(form_factor, 0x09 | 0x0d | 0x0f)
}

/// Theoretical read bandwidth from the width of the modules and the rate they run at.
///
/// The sum of the modules' data widths, never "channels × 64 bits": low-power memory reports many
/// narrow modules and the simple formula overstates it fourfold (spec F02, D-F02-17).
pub fn theoretical_bandwidth_gbps(bus_width_bits: u32, configured_mts: u32) -> f64 {
    f64::from(bus_width_bits) / 8.0 * f64::from(configured_mts) / 1_000.0
}

/// Reads the system manufacturer and product strings, keeps what they identify, and drops them.
fn system(structure: &Structure<'_>, firmware: &mut Firmware) {
    let vendor = structure.string(0x04).unwrap_or_default();
    let product = structure.string(0x05).unwrap_or_default();
    let identity = identify_system(&vendor, &product);
    firmware.maker_word = maker_word(&vendor);
    firmware.is_vm = identity.is_vm;
    firmware.hypervisor = identity.hypervisor;
    firmware.is_cloud = identity.is_cloud;
    firmware.cloud = identity.cloud;
}

/// What the system strings identify. The strings themselves are not part of it: they can name a
/// machine, and the profile carries no such thing (spec F02, D-F02-10).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SystemIdentity {
    /// Whether the strings identify a virtual machine.
    pub is_vm: Option<bool>,
    /// Which hypervisor, where they name one.
    pub hypervisor: Option<HypervisorVendor>,
    /// Whether the strings identify a rented machine.
    pub is_cloud: Option<bool>,
    /// Which provider, where they name one.
    pub cloud: Option<CloudProvider>,
}

/// Matches a machine's manufacturer and product strings against the virtualisation and cloud
/// vendors Fire knows, and keeps only the answer.
///
/// Shared by the Windows firmware reader and the Linux reader of the same strings.
pub fn identify_system(vendor: &str, product: &str) -> SystemIdentity {
    let vendor = vendor.to_ascii_lowercase();
    let product = product.to_ascii_lowercase();
    let both = format!("{vendor} {product}");

    let hypervisor = if both.contains("vmware") {
        Some(HypervisorVendor::Vmware)
    } else if both.contains("virtualbox") || both.contains("innotek") {
        Some(HypervisorVendor::Virtualbox)
    } else if both.contains("kvm") {
        Some(HypervisorVendor::Kvm)
    } else if both.contains("qemu") || both.contains("bochs") {
        Some(HypervisorVendor::Qemu)
    } else if both.contains("xen") {
        Some(HypervisorVendor::Xen)
    } else if both.contains("parallels") {
        Some(HypervisorVendor::Parallels)
    } else if both.contains("apple virtual") {
        Some(HypervisorVendor::Apple)
    } else if both.contains("virtual machine") || both.contains("hyper-v") {
        Some(HypervisorVendor::Microsoft)
    } else {
        None
    };

    let cloud = if both.contains("amazon") || both.contains("ec2") {
        Some(CloudProvider::Aws)
    } else if both.contains("google") {
        Some(CloudProvider::Gcp)
    } else if both.contains("microsoft corporation") && both.contains("virtual machine") {
        Some(CloudProvider::Azure)
    } else if both.contains("digitalocean") {
        Some(CloudProvider::DigitalOcean)
    } else if both.contains("hetzner") {
        Some(CloudProvider::Hetzner)
    } else if both.contains("scaleway") {
        Some(CloudProvider::Scaleway)
    } else if both.contains("oraclecloud") || both.contains("oracle cloud") {
        Some(CloudProvider::OracleCloud)
    } else {
        None
    };

    SystemIdentity {
        is_vm: Some(hypervisor.is_some()),
        hypervisor,
        is_cloud: Some(cloud.is_some()),
        cloud,
    }
}

/// The first word of a maker's name, folded: lower case, letters and digits only (`Dell Inc.` is
/// `dell`, `LENOVO` is `lenovo`). Two names are the same maker when their words are equal
/// (spec F02, D-F02-78). `None` for a name with no letter or digit in its first word.
pub fn maker_word(name: &str) -> Option<String> {
    let first = name.split_whitespace().next()?;
    let word: String = first
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .map(|c| c.to_ascii_lowercase())
        .collect();
    (!word.is_empty()).then_some(word)
}

/// What the firmware holds back: installed memory less what the system reports (spec F02,
/// D-F02-77). `Err` when the table states less than the system has — such a table is not
/// believed, and neither fact is reported.
pub fn firmware_reserved(installed: u64, reported: u64) -> Result<u64, TableBelowSystem> {
    installed.checked_sub(reported).ok_or(TableBelowSystem)
}

/// The firmware's table states less memory than the system reports (spec F02, D-F02-77).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TableBelowSystem;

impl TableBelowSystem {
    /// The sentence for `unknown[]`.
    pub const DETAIL: &'static str =
        "the firmware's table states less memory than the system reports, so it is not believed";
}

fn form_factor(chassis: u8) -> FormFactor {
    match chassis {
        3..=7 | 15 | 16 | 24 | 35 => FormFactor::Desktop,
        8..=10 | 14 | 31 | 32 => FormFactor::Laptop,
        11 => FormFactor::Handheld,
        17 | 22 | 23 | 25 | 28 => FormFactor::Server,
        30 => FormFactor::Tablet,
        _ => FormFactor::Unknown,
    }
}

/// The firmware's memory-type numbers, as the specification of the table defines them.
fn memory_kind(kind: u8) -> MemoryKind {
    match kind {
        24 => MemoryKind::Ddr3,
        26 => MemoryKind::Ddr4,
        30 => MemoryKind::Lpddr4,
        33 => MemoryKind::Hbm2,
        34 => MemoryKind::Ddr5,
        35 => MemoryKind::Lpddr5,
        36 => MemoryKind::Hbm3,
        _ => MemoryKind::Other,
    }
}

/// One structure of the table, with its strings.
struct Structure<'a> {
    kind: u8,
    formatted: &'a [u8],
    strings: &'a [u8],
}

impl Structure<'_> {
    fn byte(&self, offset: usize) -> Option<u8> {
        self.formatted.get(offset).copied()
    }

    fn word(&self, offset: usize) -> Option<u16> {
        let low = *self.formatted.get(offset)?;
        let high = *self.formatted.get(offset + 1)?;
        Some(u16::from_le_bytes([low, high]))
    }

    fn dword(&self, offset: usize) -> Option<u32> {
        let bytes = self.formatted.get(offset..offset + 4)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// The size of a memory device in bytes, following the table's own encoding.
    fn size_bytes(&self) -> Option<u64> {
        let size = self.word(0x0c)?;
        if size == 0xffff {
            return None;
        }
        if size == 0x7fff {
            // The extended field counts mebibytes.
            return Some(u64::from(self.dword(0x1c)?) * 1024 * 1024);
        }
        let amount = u64::from(size & 0x7fff);
        Some(if size & 0x8000 == 0 {
            amount * 1024 * 1024
        } else {
            amount * 1024
        })
    }

    /// The string a field at `offset` points at. Indices count from one.
    fn string(&self, offset: usize) -> Option<String> {
        let index = self.byte(offset)?;
        if index == 0 {
            return None;
        }
        self.strings
            .split(|byte| *byte == 0)
            .nth(usize::from(index) - 1)
            .map(|bytes| String::from_utf8_lossy(bytes).trim().to_owned())
            .filter(|text| !text.is_empty())
    }
}

/// Walks the structures of a table, stopping at the end or at the first malformed header.
struct Structures<'a> {
    table: &'a [u8],
    offset: usize,
}

impl<'a> Structures<'a> {
    fn new(table: &'a [u8]) -> Self {
        Self { table, offset: 0 }
    }
}

impl<'a> Iterator for Structures<'a> {
    type Item = Structure<'a>;

    fn next(&mut self) -> Option<Structure<'a>> {
        let header = self.table.get(self.offset..self.offset + 4)?;
        let kind = header[0];
        let length = usize::from(header[1]);
        if length < 4 {
            return None;
        }
        let formatted = self.table.get(self.offset..self.offset + length)?;

        // The strings follow the formatted area and end with two zero bytes.
        let mut end = self.offset + length;
        loop {
            let pair = self.table.get(end..end + 2)?;
            if pair == [0, 0] {
                end += 2;
                break;
            }
            end += 1;
        }
        let strings = self
            .table
            .get(self.offset + length..end.saturating_sub(2))?;
        self.offset = end;
        // Type 127 ends the table.
        if kind == 127 {
            return None;
        }
        Some(Structure {
            kind,
            formatted,
            strings,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds one structure: a header, a formatted area and its strings.
    fn structure(kind: u8, formatted: &[u8], strings: &[&str]) -> Vec<u8> {
        let mut bytes = vec![kind, u8::try_from(4 + formatted.len()).unwrap(), 0, 0];
        bytes.extend_from_slice(formatted);
        for text in strings {
            bytes.extend_from_slice(text.as_bytes());
            bytes.push(0);
        }
        if strings.is_empty() {
            bytes.push(0);
        }
        bytes.push(0);
        bytes
    }

    /// One memory device, in the layout of the table's type 17.
    fn memory_device(
        data_width: u16,
        size_mib: u16,
        kind: u8,
        rated: u16,
        configured: u16,
    ) -> Vec<u8> {
        memory_device_of(ROW_OF_CHIPS, data_width, size_mib, kind, rated, configured)
    }

    /// The table's form-factor codes for memory soldered to the board and for a module in a socket.
    const ROW_OF_CHIPS: u8 = 0x0b;
    const DIMM: u8 = 0x09;

    /// One memory device of a given form factor.
    fn memory_device_of(
        form_factor: u8,
        data_width: u16,
        size_mib: u16,
        kind: u8,
        rated: u16,
        configured: u16,
    ) -> Vec<u8> {
        // The formatted area starts after the four header bytes, so offset 0x04 here is 0 there.
        let mut area = vec![0u8; 0x22 - 4];
        let put = |area: &mut Vec<u8>, at: usize, value: u16| {
            area[at - 4..at - 2].copy_from_slice(&value.to_le_bytes());
        };
        put(&mut area, 0x0a, data_width);
        put(&mut area, 0x0c, size_mib);
        area[0x0e - 4] = form_factor;
        area[0x12 - 4] = kind;
        put(&mut area, 0x15, rated);
        put(&mut area, 0x20, configured);
        structure(17, &area, &["Controller0-ChannelA", "BANK 0", "A Maker"])
    }

    fn raw(table: &[u8]) -> Vec<u8> {
        let mut bytes = vec![0u8, 3, 7, 0];
        bytes.extend_from_slice(&u32::try_from(table.len()).unwrap().to_le_bytes());
        bytes.extend_from_slice(table);
        bytes
    }

    #[test]
    fn eight_narrow_modules_give_the_sum_of_their_widths() {
        let mut table = Vec::new();
        for _ in 0..8 {
            table.extend(memory_device(16, 4096, 35, 6400, 6000));
        }
        table.extend(structure(127, &[], &[]));

        let firmware = parse_raw(&raw(&table)).unwrap();
        assert_eq!(firmware.modules, Some(8));
        assert_eq!(firmware.bus_width_bits, Some(128));
        assert_eq!(firmware.memory_kind, Some(MemoryKind::Lpddr5));
        assert_eq!(firmware.rated_mts, Some(6400));
        assert_eq!(firmware.configured_mts, Some(6000));

        // 128 bits at 6000 transfers per second is 96 gigabytes per second, not 384.
        let bandwidth = theoretical_bandwidth_gbps(128, 6000);
        assert!((bandwidth - 96.0).abs() < 0.001);
    }

    #[test]
    fn soldered_memory_reports_the_bus_it_has() {
        let mut table = Vec::new();
        for _ in 0..8 {
            table.extend(memory_device(16, 4096, 35, 6400, 6000));
        }
        table.extend(structure(127, &[], &[]));
        let firmware = parse_raw(&raw(&table)).unwrap();
        assert_eq!(firmware.socketed_modules, Some(0));
        assert!(firmware.bus_width_is_certain());
    }

    #[test]
    fn one_module_in_a_socket_is_its_own_channel() {
        let mut table = memory_device_of(DIMM, 64, 16384, 26, 3200, 3200);
        table.extend(structure(127, &[], &[]));
        let firmware = parse_raw(&raw(&table)).unwrap();
        assert_eq!(firmware.socketed_modules, Some(1));
        assert!(firmware.bus_width_is_certain());
    }

    #[test]
    fn several_modules_in_sockets_may_share_a_channel_so_the_sum_is_only_a_ceiling() {
        // A desktop board with all four sockets filled. On two channels the bus is 128 bits wide
        // and on four it is 256; the table reads the same either way, so the sum of the widths
        // cannot be stated as the bus.
        let mut table = Vec::new();
        for _ in 0..4 {
            table.extend(memory_device_of(DIMM, 64, 8192, 24, 1600, 1600));
        }
        table.extend(structure(127, &[], &[]));
        let firmware = parse_raw(&raw(&table)).unwrap();
        assert_eq!(firmware.modules, Some(4));
        assert_eq!(firmware.socketed_modules, Some(4));
        assert_eq!(firmware.bus_width_bits, Some(256));
        assert!(!firmware.bus_width_is_certain());
    }

    #[test]
    fn an_empty_slot_is_not_counted() {
        let mut table = memory_device(64, 16384, 26, 3200, 3200);
        table.extend(memory_device(0, 0, 2, 0, 0));
        table.extend(structure(127, &[], &[]));
        let firmware = parse_raw(&raw(&table)).unwrap();
        assert_eq!(firmware.modules, Some(1));
        assert_eq!(firmware.bus_width_bits, Some(64));
        assert_eq!(firmware.memory_kind, Some(MemoryKind::Ddr4));
    }

    #[test]
    fn the_chassis_says_what_the_machine_is() {
        for (chassis, expected) in [
            (10u8, FormFactor::Laptop),
            (3, FormFactor::Desktop),
            (23, FormFactor::Server),
            (30, FormFactor::Tablet),
            (99, FormFactor::Unknown),
        ] {
            let mut area = vec![0u8; 0x0a - 4];
            area[0x05 - 4] = chassis | 0x80; // The high bit is a lock, not part of the type.
            let mut table = structure(3, &area, &["A Maker"]);
            table.extend(structure(127, &[], &[]));
            let firmware = parse_raw(&raw(&table)).unwrap();
            assert_eq!(firmware.form_factor, Some(expected), "chassis {chassis}");
        }
    }

    #[test]
    fn the_system_strings_identify_a_virtual_machine_and_are_not_kept() {
        let mut area = vec![0u8; 0x1a - 4];
        area[0x04 - 4] = 1; // Manufacturer
        area[0x05 - 4] = 2; // Product name
        area[0x07 - 4] = 3; // Serial number: the parser must not read it.
        let mut table = structure(1, &area, &["VMware, Inc.", "VMware7,1", "SERIAL-123"]);
        table.extend(structure(127, &[], &[]));

        let firmware = parse_raw(&raw(&table)).unwrap();
        assert_eq!(firmware.is_vm, Some(true));
        assert_eq!(firmware.hypervisor, Some(HypervisorVendor::Vmware));
        assert_eq!(firmware.is_cloud, Some(false));
        let rendered = format!("{firmware:?}");
        assert!(!rendered.contains("SERIAL"));
        assert!(!rendered.contains("VMware7"));
    }

    #[test]
    fn a_rented_machine_is_identified_by_its_provider() {
        for (vendor, product, expected) in [
            ("Amazon EC2", "m5.large", CloudProvider::Aws),
            ("Google", "Google Compute Engine", CloudProvider::Gcp),
            ("DigitalOcean", "Droplet", CloudProvider::DigitalOcean),
        ] {
            let mut area = vec![0u8; 0x1a - 4];
            area[0x04 - 4] = 1;
            area[0x05 - 4] = 2;
            let mut table = structure(1, &area, &[vendor, product]);
            table.extend(structure(127, &[], &[]));
            let firmware = parse_raw(&raw(&table)).unwrap();
            assert_eq!(firmware.is_cloud, Some(true), "{vendor}");
            assert_eq!(firmware.cloud, Some(expected));
        }
    }

    #[test]
    fn an_ordinary_machine_is_neither_virtual_nor_rented() {
        let mut area = vec![0u8; 0x1a - 4];
        area[0x04 - 4] = 1;
        area[0x05 - 4] = 2;
        let mut table = structure(1, &area, &["A Laptop Maker", "Model X"]);
        table.extend(structure(127, &[], &[]));
        let firmware = parse_raw(&raw(&table)).unwrap();
        assert_eq!(firmware.is_vm, Some(false));
        assert_eq!(firmware.is_cloud, Some(false));
        assert_eq!(firmware.hypervisor, None);
    }

    /// A memory device whose size is in the extended field, in mebibytes.
    fn memory_device_extended(size_mib: u32) -> Vec<u8> {
        let mut area = vec![0u8; 0x22 - 4];
        area[0x0a - 4..0x0a - 2].copy_from_slice(&64u16.to_le_bytes());
        area[0x0c - 4..0x0c - 2].copy_from_slice(&0x7fffu16.to_le_bytes());
        area[0x0e - 4] = DIMM;
        area[0x12 - 4] = 34;
        area[0x1c - 4..0x1c].copy_from_slice(&size_mib.to_le_bytes());
        structure(17, &area, &["DIMM 0"])
    }

    #[test]
    fn installed_memory_is_the_sum_of_the_fitted_modules() {
        // Two sockets of 16 GiB, one module of 64 GiB in the extended field, one of 512 KiB
        // counted in kibibytes, an empty slot and one of unknown size (spec F02, A-F02-63).
        let mut table = memory_device_of(DIMM, 64, 16_384, 26, 3200, 3200);
        table.extend(memory_device_of(DIMM, 64, 16_384, 26, 3200, 3200));
        table.extend(memory_device_extended(65_536));
        table.extend(memory_device_of(ROW_OF_CHIPS, 16, 0x8000 | 512, 26, 0, 0));
        table.extend(memory_device_of(DIMM, 0, 0, 2, 0, 0));
        table.extend(memory_device_of(DIMM, 64, 0xffff, 2, 0, 0));
        table.extend(structure(127, &[], &[]));
        let firmware = parse_raw(&raw(&table)).unwrap();
        let gib = 1024 * 1024 * 1024;
        assert_eq!(
            firmware.installed_bytes,
            Some(16 * gib + 16 * gib + 64 * gib + 512 * 1024)
        );
        assert_eq!(firmware.modules, Some(4));
    }

    #[test]
    fn a_table_without_modules_states_no_installed_memory() {
        let mut table = structure(3, &[0u8; 0x0a - 4], &["A Maker"]);
        table.extend(structure(127, &[], &[]));
        let firmware = parse_raw(&raw(&table)).unwrap();
        assert_eq!(firmware.installed_bytes, None);
        assert_eq!(firmware.modules, None);
    }

    #[test]
    fn what_firmware_holds_back_is_installed_less_reported_and_never_negative() {
        let gib: u64 = 1024 * 1024 * 1024;
        assert_eq!(
            firmware_reserved(32 * gib, 32 * gib - 113 * 1024 * 1024),
            Ok(113 * 1024 * 1024)
        );
        assert_eq!(firmware_reserved(16 * gib, 16 * gib), Ok(0));
        // A table that states less than the system reports is not believed (A-F02-63).
        assert_eq!(firmware_reserved(8 * gib, 16 * gib), Err(TableBelowSystem));
    }

    #[test]
    fn the_makers_first_word_is_folded_and_kept_alone() {
        assert_eq!(maker_word("Dell Inc.").as_deref(), Some("dell"));
        assert_eq!(maker_word("LENOVO").as_deref(), Some("lenovo"));
        assert_eq!(maker_word("  HP  ").as_deref(), Some("hp"));
        assert_eq!(
            maker_word("Hewlett-Packard").as_deref(),
            Some("hewlettpackard")
        );
        assert_eq!(maker_word(""), None);
        assert_eq!(maker_word("..."), None);

        let mut area = vec![0u8; 0x1a - 4];
        area[0x04 - 4] = 1;
        area[0x05 - 4] = 2;
        let mut table = structure(1, &area, &["Dell Inc.", "Precision 7780"]);
        table.extend(structure(127, &[], &[]));
        let firmware = parse_raw(&raw(&table)).unwrap();
        assert_eq!(firmware.maker_word.as_deref(), Some("dell"));
        // The product is never kept.
        assert!(!format!("{firmware:?}").contains("Precision"));
    }

    #[test]
    fn a_malformed_table_is_refused_and_never_panics() {
        assert_eq!(parse_raw(&[]), None);
        assert_eq!(parse_raw(&[0, 3, 7, 0]), None);
        // A length that claims more than the buffer holds.
        let mut truncated = vec![0u8, 3, 7, 0];
        truncated.extend_from_slice(&1_000_000u32.to_le_bytes());
        truncated.extend_from_slice(&[17, 0x22, 0, 0]);
        let firmware = parse_raw(&truncated).unwrap();
        assert_eq!(firmware.modules, None);

        // A structure whose header says it is shorter than a header.
        let firmware = parse_table(&[17, 2, 0, 0, 0, 0]);
        assert_eq!(firmware, Firmware::default());
    }
}
