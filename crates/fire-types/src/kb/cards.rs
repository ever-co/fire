// SPDX-License-Identifier: Apache-2.0
//! The card table: what a graphics card's memory is rated to move, keyed by what the probe
//! already reports (spec F03, D-F03-49; the knowledge base's D-K14-11, D-K14-12).
//!
//! `ever-co/fire-kb/schema/1/class-cards.schema.json#/$defs/card` is the contract. The table is
//! `classes/cards.yaml`, compiled into `index/classes.json` as `cards`. Fire reads the four
//! members a lookup needs and the figure; every other member of a row is kept and not read, and
//! not typed closed, because a row's `memory.type` and its basis will gain words.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// One row of the card table: one part, or the parts that one id and one memory size cannot
/// tell apart, with the figure its memory is rated for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CardRow {
    /// The ids the part is sold under, as the probe writes them.
    pub pci: CardPci,
    /// Only where one device id answers for memories of different rated bandwidth: the row
    /// answers for a device whose total memory, in GiB, is in this range.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vram_gib: Option<GibRange>,
    /// The maker's name of the part, or of each part the row answers for: the fact's source as
    /// a person reads it.
    pub name: String,
    /// What the part is built for: `desktop`, `laptop` or `workstation`. Read as a word: a
    /// `laptop` row answers only on a laptop, and a row of any other word never does
    /// ([`CardRow::LAPTOP`]).
    pub form: String,
    /// The gigabytes per second its memory is rated to move. Where the row answers for several
    /// parts, the lowest of their figures.
    pub rated_bandwidth_gbps: f64,
    /// Every other member the row states — its memory, its basis, its sources, its note. Kept,
    /// never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl CardRow {
    /// The one word of `form` the lookup reads.
    pub const LAPTOP: &'static str = "laptop";

    /// Whether the row is a laptop part's.
    pub fn is_laptop(&self) -> bool {
        self.form == Self::LAPTOP
    }

    /// Whether the row names this pair of ids. Compared without regard to letter case: the
    /// table writes them in lower case, as the probe does, and a probe of another platform that
    /// wrote them in upper case is still the same device.
    pub fn names(&self, vendor_id: &str, device_id: &str) -> bool {
        self.pci.vendor_id.eq_ignore_ascii_case(vendor_id)
            && self
                .pci
                .device_ids
                .iter()
                .any(|id| id.eq_ignore_ascii_case(device_id))
    }

    /// Whether the row's memory range, where it states one, holds a device of this total
    /// memory: at least `min` and below `max`. A row that states no range holds every device;
    /// one that states a range holds no device whose memory is not known.
    pub fn holds_memory(&self, total_gib: Option<f64>) -> bool {
        match (&self.vram_gib, total_gib) {
            (None, _) => true,
            (Some(range), Some(gib)) => gib >= range.min && gib < range.max,
            (Some(_), None) => false,
        }
    }
}

/// The ids a card row is keyed by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CardPci {
    /// Four hexadecimal digits, lower case.
    pub vendor_id: String,
    /// Every device id the part is sold under: a list, because one part is sold under up to six.
    pub device_ids: Vec<String>,
}

/// A range of a card's total memory, in GiB: at least `min` and below `max`.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct GibRange {
    /// The lowest total memory the row answers for, included.
    pub min: f64,
    /// The total memory the row answers below, excluded.
    pub max: f64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn row(value: Value) -> CardRow {
        serde_json::from_value(value).unwrap()
    }

    #[test]
    fn a_row_reads_its_four_members_and_keeps_the_rest() {
        let card = row(json!({
            "pci": { "vendor_id": "10de", "device_ids": ["2c02", "2c05"] },
            "name": "Example 9070", "form": "desktop",
            "memory": { "type": "gddr9", "bus_bits": 256, "gbps_per_pin": 30 },
            "rated_bandwidth_gbps": 960, "basis": "published",
            "sources": [{ "url": "https://example.com/spec", "read": "2026-11-20" }]
        }));
        assert_eq!(card.pci.device_ids, ["2c02", "2c05"]);
        assert!(card.names("10de", "2c05"), "the second id of the list");
        assert!(card.names("10DE", "2C02"), "letter case does not matter");
        assert!(!card.names("1002", "2c02"), "another vendor's id");
        assert!(!card.is_laptop());
        assert!(
            card.holds_memory(None),
            "a row with no range holds every device"
        );
        // A memory type a later table adds is kept, not refused.
        assert_eq!(card.extra["memory"]["type"], "gddr9");
        assert_eq!(card.extra["basis"], "published");
    }

    #[test]
    fn a_range_holds_its_lower_bound_and_not_its_upper() {
        let card = row(json!({
            "pci": { "vendor_id": "1002", "device_ids": ["73ff"] }, "name": "Example",
            "form": "laptop", "vram_gib": { "min": 6.0, "max": 10.0 },
            "rated_bandwidth_gbps": 256.0
        }));
        assert!(card.is_laptop());
        assert!(card.holds_memory(Some(6.0)));
        assert!(card.holds_memory(Some(9.99)));
        assert!(!card.holds_memory(Some(10.0)));
        assert!(!card.holds_memory(Some(5.99)));
        assert!(
            !card.holds_memory(None),
            "a device whose memory is not known is not in a range"
        );
    }

    #[test]
    fn a_row_without_its_ids_or_its_figure_is_no_row() {
        for missing in ["pci", "name", "form", "rated_bandwidth_gbps"] {
            let mut value = json!({
                "pci": { "vendor_id": "10de", "device_ids": ["2c02"] }, "name": "Example",
                "form": "desktop", "rated_bandwidth_gbps": 448
            });
            value.as_object_mut().unwrap().remove(missing);
            assert!(
                serde_json::from_value::<CardRow>(value).is_err(),
                "{missing}"
            );
        }
    }
}
