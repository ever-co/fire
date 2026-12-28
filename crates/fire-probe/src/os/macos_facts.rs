// SPDX-License-Identifier: Apache-2.0
//! Parsing what macOS answers about itself.
//!
//! The facts come from the system's own key-value interface. Its **values** are read on macOS by
//! [`crate::os::macos`]; the parsing of them is here, so it compiles and is tested on every
//! platform (spec F02, plan.md "Testing").
//!
//! The graphics facts that need a framework at link time — the device's core count, its
//! recommended working-set size, its device family — are not here and not anywhere: the six
//! cross-builds have no Apple kit, so they are `not_implemented_on_platform` until Q-F17-3 says
//! how a framework may be linked or loaded (spec F02, D-F02-28).

// A size written as "2048.00M" is a real number that becomes a count of bytes.
#![allow(
    clippy::cast_precision_loss,
    clippy::cast_sign_loss,
    clippy::cast_possible_truncation
)]

use fire_types::{CpuVendor, FormFactor, MemoryPressure};

/// What the machine's model identifier says it is.
///
/// The identifier itself is never kept: it names a model, and a model string is the kind of fact
/// the profile does not carry (spec F02, D-F02-10).
pub fn form_factor(model_identifier: &str) -> FormFactor {
    let model = model_identifier.to_ascii_lowercase();
    if model.contains("book") {
        FormFactor::Laptop
    } else if model.contains("macmini")
        || model.contains("imac")
        || model.contains("macstudio")
        || model.contains("macpro")
    {
        FormFactor::Desktop
    } else if model.contains("virtualmac") || model.contains("vmware") {
        FormFactor::Vm
    } else {
        FormFactor::Unknown
    }
}

/// Who made the processor, from the name it gives for itself.
pub fn vendor(brand: &str) -> CpuVendor {
    crate::cpu::vendor_from_model(brand)
}

/// The number a key answers with.
pub fn number(value: &str) -> Option<u64> {
    value.trim().parse().ok()
}

/// Whether a key that answers `0` or `1` is on.
pub fn flag(value: &str) -> Option<bool> {
    match value.trim() {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    }
}

/// The marketing version of the system, cut to its first two parts: `14.6.1` is reported as
/// `14.6`, because the knowledge base's minimum is a major and a minor.
pub fn product_version(value: &str) -> Option<String> {
    let text = value.trim();
    if text.is_empty() {
        return None;
    }
    let mut parts = text.split('.');
    let major = parts.next()?;
    match parts.next() {
        Some(minor) => Some(format!("{major}.{minor}")),
        None => Some(major.to_owned()),
    }
}

/// How the graphics processor's memory limit is written, in bytes.
///
/// The key counts mebibytes and answers `0` when the system has not been told otherwise, which
/// means "the system's own default" and not "no memory".
pub fn wired_limit_bytes(value: &str) -> Option<u64> {
    let megabytes = number(value)?;
    (megabytes > 0).then(|| megabytes * 1024 * 1024)
}

/// The swap figures, from a line such as `total = 2048.00M  used = 512.00M  free = 1536.00M`.
pub fn swap_total_bytes(value: &str) -> Option<u64> {
    let total = value.split("total =").nth(1)?.split_whitespace().next()?;
    let (digits, unit) = total.split_at(total.find(|c: char| c.is_alphabetic())?);
    let amount: f64 = digits.parse().ok()?;
    let multiplier = match unit.trim().to_ascii_uppercase().as_str() {
        "K" | "KB" => 1024.0,
        "M" | "MB" => 1024.0 * 1024.0,
        "G" | "GB" => 1024.0 * 1024.0 * 1024.0,
        "T" | "TB" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => 1.0,
    };
    Some((amount * multiplier) as u64)
}

/// The memory a new program could have without pushing anything out: the free pages (with the
/// speculative pages the kernel counts among them) and the inactive pages, times the page size.
pub fn available_bytes(free_pages: u64, inactive_pages: u64, page_bytes: u64) -> Option<u64> {
    (page_bytes > 0).then(|| (free_pages + inactive_pages).saturating_mul(page_bytes))
}

/// The kernel's memory-pressure level: 1 normal, 2 warning, 4 critical.
pub fn pressure(value: &str) -> Option<MemoryPressure> {
    match number(value)? {
        1 => Some(MemoryPressure::Normal),
        2 => Some(MemoryPressure::Warning),
        4 => Some(MemoryPressure::Critical),
        _ => None,
    }
}

/// The performance and efficiency core counts, from the per-level counts the system reports.
///
/// Level zero is the fastest; everything below it is counted together.
pub fn core_levels(levels: &[u64]) -> (Option<u32>, Option<u32>) {
    match levels {
        [] => (None, None),
        [single] => (u32::try_from(*single).ok(), Some(0)),
        [first, rest @ ..] => (
            u32::try_from(*first).ok(),
            u32::try_from(rest.iter().sum::<u64>()).ok(),
        ),
    }
}

/// The core split, or — where the system lists no performance levels (an Intel Mac) — one kind:
/// every core a performance core (spec F02, D-F02-18, D-F02-84). The third value says whether the
/// split was the system's own.
pub fn core_split_or_one_kind(
    levels: &[u64],
    physical: Option<u32>,
) -> (Option<u32>, Option<u32>, bool) {
    match core_levels(levels) {
        (Some(performance), efficiency) => (Some(performance), efficiency, true),
        (None, _) => match physical {
            Some(physical) => (Some(physical), Some(0), false),
            None => (None, None, false),
        },
    }
}

/// Whether the machine runs on mains power, from the battery tool's first line.
pub fn on_ac(value: &str) -> Option<bool> {
    let text = value.to_ascii_lowercase();
    if text.contains("ac power") {
        Some(true)
    } else if text.contains("battery power") {
        Some(false)
    } else {
        None
    }
}

/// How full the battery is, from the same line.
pub fn battery_percent(value: &str) -> Option<u32> {
    let percent = value.split('%').next()?;
    let digits: String = percent
        .chars()
        .rev()
        .take_while(char::is_ascii_digit)
        .collect();
    let digits: String = digits.chars().rev().collect();
    digits.parse().ok().filter(|value| *value <= 100)
}

/// How a key of the system's key-value interface stores its value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyShape {
    /// A NUL-terminated string.
    Text,
    /// A 32- or 64-bit integer.
    Number,
    /// The swap usage structure: total, available and used as 64-bit byte counts, then the page
    /// size and the encryption flag.
    Swap,
}

/// A key's raw bytes written as the system's own command prints them, so the parsers that read
/// the command's text read a direct reading unchanged (spec F02, D-F02-49).
pub fn key_text(shape: KeyShape, bytes: &[u8]) -> Option<String> {
    match shape {
        KeyShape::Text => {
            let end = bytes
                .iter()
                .position(|byte| *byte == 0)
                .unwrap_or(bytes.len());
            crate::text::non_empty(&String::from_utf8_lossy(&bytes[..end]))
        }
        KeyShape::Number => match bytes.len() {
            4 => Some(i32::from_ne_bytes(bytes.try_into().ok()?).to_string()),
            8 => Some(u64::from_ne_bytes(bytes.try_into().ok()?).to_string()),
            _ => None,
        },
        KeyShape::Swap => {
            let field = |at: usize| -> Option<u64> {
                Some(u64::from_ne_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
            };
            let mebibytes = |value: u64| value as f64 / (1024.0 * 1024.0);
            let (total, available, used) = (field(0)?, field(8)?, field(16)?);
            Some(format!(
                "total = {:.2}M  used = {:.2}M  free = {:.2}M",
                mebibytes(total),
                mebibytes(used),
                mebibytes(available)
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mac_without_performance_levels_has_one_kind_of_core() {
        // Apple silicon: the system's own two levels.
        assert_eq!(
            core_split_or_one_kind(&[8, 4], Some(12)),
            (Some(8), Some(4), true)
        );
        // An Intel Mac lists none: every core is a performance core (spec F02, A-F02-72).
        assert_eq!(
            core_split_or_one_kind(&[], Some(6)),
            (Some(6), Some(0), false)
        );
        assert_eq!(core_split_or_one_kind(&[], None), (None, None, false));
    }

    #[test]
    fn the_model_identifier_says_what_the_machine_is_and_is_not_kept() {
        assert_eq!(form_factor("MacBookPro18,3"), FormFactor::Laptop);
        assert_eq!(form_factor("Macmini9,1"), FormFactor::Desktop);
        assert_eq!(form_factor("VirtualMac2,1"), FormFactor::Vm);
        assert_eq!(form_factor("Something17,1"), FormFactor::Unknown);
    }

    #[test]
    fn the_processor_names_its_maker() {
        assert_eq!(vendor("Apple M3 Pro"), CpuVendor::Apple);
        assert_eq!(
            vendor("Intel(R) Core(TM) i9-9980HK CPU @ 2.40GHz"),
            CpuVendor::Intel
        );
    }

    #[test]
    fn the_system_version_is_cut_to_a_major_and_a_minor() {
        assert_eq!(product_version("14.6.1").as_deref(), Some("14.6"));
        assert_eq!(product_version("15").as_deref(), Some("15"));
        assert_eq!(product_version("  26.1 ").as_deref(), Some("26.1"));
        assert_eq!(product_version(""), None);
    }

    #[test]
    fn the_graphics_memory_limit_is_read_in_bytes_and_zero_means_the_default() {
        assert_eq!(wired_limit_bytes("49152"), Some(49_152 * 1024 * 1024));
        assert_eq!(wired_limit_bytes("0"), None);
        assert_eq!(wired_limit_bytes("not a number"), None);
    }

    #[test]
    fn the_swap_line_is_read_with_its_own_unit() {
        assert_eq!(
            swap_total_bytes("total = 2048.00M  used = 512.00M  free = 1536.00M  (encrypted)"),
            Some(2048 * 1024 * 1024)
        );
        assert_eq!(
            swap_total_bytes("total = 4.00G  used = 0.00M"),
            Some(4 * 1024 * 1024 * 1024)
        );
        assert_eq!(swap_total_bytes("nothing here"), None);
    }

    #[test]
    fn the_core_levels_split_into_performance_and_efficiency() {
        assert_eq!(core_levels(&[6, 6]), (Some(6), Some(6)));
        assert_eq!(core_levels(&[8]), (Some(8), Some(0)));
        assert_eq!(core_levels(&[4, 4, 2]), (Some(4), Some(6)));
        assert_eq!(core_levels(&[]), (None, None));
    }

    #[test]
    fn the_power_line_says_whether_the_machine_is_plugged_in() {
        let line = "Now drawing from 'AC Power'\n -InternalBattery-0 (id=123)\t100%; charged;";
        assert_eq!(on_ac(line), Some(true));
        assert_eq!(battery_percent(line), Some(100));

        let unplugged = "Now drawing from 'Battery Power'\n -InternalBattery-0\t87%; discharging;";
        assert_eq!(on_ac(unplugged), Some(false));
        assert_eq!(battery_percent(unplugged), Some(87));
        assert_eq!(on_ac("nothing"), None);
    }

    #[test]
    fn a_direct_reading_is_written_as_the_command_printed_it() {
        assert_eq!(
            key_text(KeyShape::Text, b"14.6.1\0").as_deref(),
            Some("14.6.1")
        );
        assert_eq!(
            key_text(KeyShape::Number, &34_359_738_368u64.to_ne_bytes()).as_deref(),
            Some("34359738368")
        );
        assert_eq!(
            key_text(KeyShape::Number, &8i32.to_ne_bytes()).as_deref(),
            Some("8")
        );
        assert_eq!(key_text(KeyShape::Number, &[1, 2, 3]), None);
        let mut swap = Vec::new();
        for value in [2048u64 << 20, 1536 << 20, 512 << 20] {
            swap.extend_from_slice(&value.to_ne_bytes());
        }
        swap.extend_from_slice(&16_384u32.to_ne_bytes());
        swap.extend_from_slice(&1u32.to_ne_bytes());
        let text = key_text(KeyShape::Swap, &swap).unwrap();
        assert_eq!(text, "total = 2048.00M  used = 512.00M  free = 1536.00M");
        assert_eq!(swap_total_bytes(&text), Some(2048 * 1024 * 1024));
        assert_eq!(key_text(KeyShape::Swap, &[0; 4]), None);
    }

    #[test]
    fn the_pressure_level_is_one_of_the_three_the_kernel_names() {
        assert_eq!(pressure("1"), Some(MemoryPressure::Normal));
        assert_eq!(pressure("2"), Some(MemoryPressure::Warning));
        assert_eq!(pressure("4"), Some(MemoryPressure::Critical));
        assert_eq!(pressure("3"), None);
    }

    #[test]
    fn available_memory_is_free_and_inactive_pages() {
        assert_eq!(
            available_bytes(100_000, 50_000, 16_384),
            Some(150_000 * 16_384)
        );
        assert_eq!(available_bytes(1, 1, 0), None);
    }

    #[test]
    fn a_flag_key_answers_yes_or_no_and_nothing_else() {
        assert_eq!(flag("1"), Some(true));
        assert_eq!(flag("0"), Some(false));
        assert_eq!(flag("maybe"), None);
        assert_eq!(number(" 34359738368 "), Some(34_359_738_368));
    }
}
