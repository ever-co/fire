// SPDX-License-Identifier: Apache-2.0
//! Small parsing helpers shared by the readers.
//!
//! Every per-operating-system reader is split into "read the bytes" and "parse the bytes"; the
//! parsers live in modules that compile everywhere and are tested everywhere, which is how the
//! Linux and macOS parsing is covered from a Windows machine (spec F02, plan.md "Testing").

/// The value of `key` in text of the form `key=value` or `key: value`, one pair per line.
///
/// Quotation marks around a value are removed, which is what `/etc/os-release` needs.
pub fn field(text: &str, key: &str) -> Option<String> {
    for line in text.lines() {
        let line = line.trim();
        let Some((name, value)) = line.split_once(['=', ':']) else {
            continue;
        };
        if name.trim() != key {
            continue;
        }
        let value = value.trim().trim_matches('"').trim();
        if !value.is_empty() {
            return Some(value.to_owned());
        }
    }
    None
}

/// The first whole number in `text`, ignoring anything around it.
pub fn number(text: &str) -> Option<u64> {
    let digits: String = text
        .chars()
        .skip_while(|c| !c.is_ascii_digit())
        .take_while(char::is_ascii_digit)
        .collect();
    digits.parse().ok()
}

/// The value of `key` in text of the form `key: 12345 kB`, in bytes.
///
/// The unit is read, not assumed: `/proc/meminfo` writes kibibytes for most keys and bytes for a
/// few.
pub fn size_field(text: &str, key: &str) -> Option<u64> {
    let value = field(text, key)?;
    let amount = number(&value)?;
    let unit = value
        .trim_start_matches(|c: char| c.is_ascii_digit() || c.is_whitespace())
        .trim()
        .to_ascii_lowercase();
    Some(match unit.as_str() {
        "kb" | "kib" => amount.saturating_mul(1024),
        "mb" | "mib" => amount.saturating_mul(1024 * 1024),
        "gb" | "gib" => amount.saturating_mul(1024 * 1024 * 1024),
        _ => amount,
    })
}

/// `text` with whitespace trimmed, or `None` when nothing is left.
pub fn non_empty(text: &str) -> Option<String> {
    let text = text.trim().trim_end_matches('\0').trim();
    (!text.is_empty()).then(|| text.to_owned())
}

/// A hexadecimal value, with or without a `0x` prefix.
pub fn hex(text: &str) -> Option<u64> {
    let text = text.trim();
    let text = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    u64::from_str_radix(text, 16).ok()
}

/// Whether a list of counts covers more than one kind of core.
pub fn truncate_for_display(text: &str, limit: usize) -> String {
    if text.chars().count() <= limit {
        return text.to_owned();
    }
    let kept: String = text.chars().take(limit.saturating_sub(1)).collect();
    format!("{kept}…")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_field_is_read_from_either_separator_and_loses_its_quotes() {
        let text = "NAME=\"Ubuntu\"\nVERSION_ID=\"24.04\"\nmodel name\t: Intel(R) Core(TM)\n";
        assert_eq!(field(text, "NAME").as_deref(), Some("Ubuntu"));
        assert_eq!(field(text, "VERSION_ID").as_deref(), Some("24.04"));
        assert_eq!(
            field(text, "model name").as_deref(),
            Some("Intel(R) Core(TM)")
        );
        assert_eq!(field(text, "ABSENT"), None);
    }

    #[test]
    fn a_size_field_reads_its_own_unit() {
        let text = "MemTotal:       32836068 kB\nHugepagesize:       2048 kB\nPlain: 17\n";
        assert_eq!(size_field(text, "MemTotal"), Some(32_836_068 * 1024));
        assert_eq!(size_field(text, "Plain"), Some(17));
        assert_eq!(size_field(text, "Absent"), None);
    }

    #[test]
    fn a_number_is_found_wherever_it_sits() {
        assert_eq!(number("  4096 MiB"), Some(4096));
        assert_eq!(number("cpu12"), Some(12));
        assert_eq!(number("none"), None);
    }

    #[test]
    fn hexadecimal_is_read_with_or_without_a_prefix() {
        assert_eq!(hex("0x10de"), Some(0x10de));
        assert_eq!(hex("10DE"), Some(0x10de));
        assert_eq!(hex("zz"), None);
    }

    #[test]
    fn empty_text_is_none_even_when_it_is_padding() {
        assert_eq!(non_empty("  \0\0 "), None);
        assert_eq!(non_empty(" x \0").as_deref(), Some("x"));
    }

    #[test]
    fn display_text_is_cut_with_an_ellipsis() {
        assert_eq!(truncate_for_display("abcdef", 10), "abcdef");
        assert_eq!(truncate_for_display("abcdef", 4), "abc…");
    }
}
