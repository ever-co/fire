// SPDX-License-Identifier: Apache-2.0
//! The card table's lookup (spec F03, D-F03-49; the knowledge base's D-K14-11 to D-K14-13).
//!
//! After the class rules have chosen the best device, the row of `index/classes.json` `cards`
//! that answers for it states the bandwidth its memory is rated for, which the summary then
//! carries as `summary.best_device_rated_bandwidth_gbps`, with the row as the fact's source. A
//! prior row that is a fraction of that fact can then apply (the knowledge base's
//! `prior.card.rated.fraction`); without the fact it does not, and the groups by memory size
//! answer as before.
//!
//! Every figure, id and range comes out of the signed table: this module compares ids, a memory
//! size and a form factor, and knows no card.

use fire_types::kb::{CardRow, FactPath};

use crate::facts::Facts;
use crate::profile::{ProfileSummary, SummaryWarning};

/// A gibibyte: the unit the table states a card's memory range in.
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// The facts the lookup reads, about the device the facts are bound to and about the machine.
const VENDOR_ID: &str = "gpus[best].pci.vendor_id";
const DEVICE_ID: &str = "gpus[best].pci.device_id";
const TOTAL_MEMORY: &str = "gpus[best].vram_total_bytes";
const FORM_FACTOR: &str = "power.form_factor";

/// The form factor a laptop row answers on, and the word the probe writes for one it could not
/// tell.
const LAPTOP: &str = "laptop";
const UNKNOWN: &str = "unknown";

/// Lays the figure of the card-table row that answers for the summary's best device over the
/// summary (D-F03-49).
///
/// A row answers when all four hold: its `pci.vendor_id` is the device's; its `pci.device_ids`
/// hold the device's id; its `vram_gib`, if it states one, holds the device's total memory (at
/// least `min`, below `max`); and its `form` fits the machine — a `laptop` row only where
/// `power.form_factor` is `laptop`, and a row of any other form never there. No row: no fact.
/// Two rows: no fact, and the summary warns (`KB_CARD_ROWS_OVERLAP`), because the table cannot
/// say which. Where a row names the device and the machine's form factor is not known, the
/// machine is taken for no laptop and the summary warns (`KB_FORM_FACTOR_UNKNOWN`): a laptop
/// part shares a name with a desktop card and not its memory.
///
/// `facts` are the machine's facts; the device is bound here. A summary whose best device is
/// not a card (the processor) gets nothing, and neither does one whose card reports no ids.
pub fn rate_best_device(summary: &mut ProfileSummary, cards: &[CardRow], facts: &dyn Facts) {
    summary.best_device_rated_bandwidth_gbps = None;
    summary.best_device_card = None;
    if cards.is_empty() {
        return;
    }
    let Some(device) = summary.best_device_id.clone() else {
        return;
    };
    let Some(bound) = facts.with_device(&device) else {
        return;
    };
    let fact = |path: &str| {
        path.parse::<FactPath>()
            .ok()
            .and_then(|path| bound.fact(&path))
    };
    let text = |path: &str| fact(path).and_then(|value| value.text().map(str::to_owned));
    let (Some(vendor), Some(id)) = (text(VENDOR_ID), text(DEVICE_ID)) else {
        return;
    };
    let named: Vec<&CardRow> = cards.iter().filter(|row| row.names(&vendor, &id)).collect();
    if named.is_empty() {
        return;
    }
    let total_gib = fact(TOTAL_MEMORY)
        .and_then(|value| value.number())
        .map(|bytes| bytes / GIB);
    let form = text(FORM_FACTOR);
    let laptop = form.as_deref() == Some(LAPTOP);
    if form.as_deref().is_none_or(|form| form == UNKNOWN) {
        summary.warnings.push(SummaryWarning {
            code: "KB_FORM_FACTOR_UNKNOWN",
            detail: format!(
                "the card table names this machine's card ({vendor}:{id}), and the machine's form \
                 factor is not known, so it is taken for no laptop: a laptop part shares a name \
                 with a desktop card and not its memory"
            ),
        });
    }
    let answering: Vec<&CardRow> = named
        .into_iter()
        .filter(|row| row.holds_memory(total_gib) && row.is_laptop() == laptop)
        .collect();
    match answering.as_slice() {
        [row] => {
            summary.best_device_rated_bandwidth_gbps =
                Some(row.rated_bandwidth_gbps).filter(|gbps| gbps.is_finite() && *gbps > 0.0);
            summary.best_device_card = summary
                .best_device_rated_bandwidth_gbps
                .map(|_| row.name.clone());
        }
        [] => {}
        many => summary.warnings.push(SummaryWarning {
            code: "KB_CARD_ROWS_OVERLAP",
            detail: format!(
                "{} rows of the card table answer for this machine's card ({vendor}:{id}): {}; \
                 the table cannot say which, so no rated bandwidth is stated",
                many.len(),
                many.iter()
                    .map(|row| row.name.as_str())
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::JsonFacts;
    use serde_json::json;

    /// A summary whose best device is the card `gpu:0`, as the class rules would leave it.
    fn summary() -> ProfileSummary {
        ProfileSummary {
            best_device_id: Some("gpu:0".to_owned()),
            best_device_rule: Some("discrete".to_owned()),
            best_device_rated_bandwidth_gbps: None,
            best_device_card: None,
            usable_model_memory_bytes: None,
            usable_model_memory_rule: None,
            tier: None,
            family: None,
            hardware_class: None,
            tags: Vec::new(),
            rules_version: 1,
            warnings: Vec::new(),
        }
    }

    fn machine(vendor: &str, device: &str, gib: u64, form: Option<&str>) -> JsonFacts {
        let mut document = json!({
            "gpus": [
                { "id": "gpu:0", "vendor": "nvidia",
                  "pci": { "vendor_id": vendor, "device_id": device },
                  "vram_total_bytes": gib << 30 }
            ]
        });
        if let Some(form) = form {
            document["power"] = json!({ "form_factor": form });
        }
        JsonFacts::new(document)
    }

    fn table() -> Vec<CardRow> {
        serde_json::from_value::<Vec<CardRow>>(json!([
            { "pci": { "vendor_id": "10de", "device_ids": ["2c02"] }, "name": "Desktop A",
              "form": "desktop", "rated_bandwidth_gbps": 960 },
            { "pci": { "vendor_id": "10de", "device_ids": ["2d04", "2d05", "2d06"] },
              "name": "Desktop B", "form": "desktop", "rated_bandwidth_gbps": 448 },
            { "pci": { "vendor_id": "1002", "device_ids": ["7480"] }, "name": "Card C 8 GB",
              "form": "desktop", "vram_gib": { "min": 6, "max": 12 }, "rated_bandwidth_gbps": 288 },
            { "pci": { "vendor_id": "1002", "device_ids": ["7480"] }, "name": "Card C 16 GB",
              "form": "desktop", "vram_gib": { "min": 12, "max": 20 }, "rated_bandwidth_gbps": 320 },
            { "pci": { "vendor_id": "1002", "device_ids": ["7480"] }, "name": "Card C laptop",
              "form": "laptop", "vram_gib": { "min": 6, "max": 12 }, "rated_bandwidth_gbps": 224 },
            { "pci": { "vendor_id": "8086", "device_ids": ["e20b"] }, "name": "Twin one",
              "form": "desktop", "rated_bandwidth_gbps": 456 },
            { "pci": { "vendor_id": "8086", "device_ids": ["e20b"] }, "name": "Twin two",
              "form": "workstation", "rated_bandwidth_gbps": 500 }
        ]))
        .unwrap()
    }

    fn rated(facts: &JsonFacts) -> ProfileSummary {
        let mut found = summary();
        rate_best_device(&mut found, &table(), facts);
        found
    }

    fn codes(summary: &ProfileSummary) -> Vec<&str> {
        summary
            .warnings
            .iter()
            .map(|warning| warning.code)
            .collect()
    }

    /// A-F03-33.
    #[test]
    fn the_best_device_ids_find_their_row_and_the_summary_states_the_figure_and_its_source() {
        let found = rated(&machine("10de", "2c02", 16, Some("desktop")));
        assert_eq!(found.best_device_rated_bandwidth_gbps, Some(960.0));
        assert_eq!(found.best_device_card.as_deref(), Some("Desktop A"));
        assert_eq!(found.warnings.len(), 0);
        assert_eq!(
            found
                .as_facts()
                .fact(&"summary.best_device_rated_bandwidth_gbps".parse().unwrap())
                .and_then(|value| value.number()),
            Some(960.0),
            "a predicate reads it"
        );

        // The third id of a row's list finds that row.
        let third = rated(&machine("10de", "2d06", 8, Some("desktop")));
        assert_eq!(third.best_device_rated_bandwidth_gbps, Some(448.0));
    }

    #[test]
    fn a_device_with_no_row_has_no_fact_and_plans_as_before() {
        let found = rated(&machine("10de", "ffff", 8, Some("desktop")));
        assert_eq!(found, summary(), "nothing is added, not even a warning");
        let facts = found.as_facts();
        assert_eq!(
            facts.fact(&"summary.best_device_rated_bandwidth_gbps".parse().unwrap()),
            None
        );
    }

    #[test]
    fn one_id_sold_with_two_memories_finds_the_row_whose_range_holds_it() {
        let small = rated(&machine("1002", "7480", 8, Some("desktop")));
        assert_eq!(small.best_device_card.as_deref(), Some("Card C 8 GB"));
        let large = rated(&machine("1002", "7480", 16, Some("desktop")));
        assert_eq!(large.best_device_rated_bandwidth_gbps, Some(320.0));
        // The lower bound is the row's, the upper bound the next row's.
        let bound = rated(&machine("1002", "7480", 12, Some("desktop")));
        assert_eq!(bound.best_device_card.as_deref(), Some("Card C 16 GB"));
        // A memory no range holds: no row answers.
        let outside = rated(&machine("1002", "7480", 24, Some("desktop")));
        assert_eq!(outside.best_device_rated_bandwidth_gbps, None);
    }

    #[test]
    fn a_laptop_row_answers_on_a_laptop_and_a_desktop_row_never_does() {
        let laptop = rated(&machine("1002", "7480", 8, Some("laptop")));
        assert_eq!(laptop.best_device_card.as_deref(), Some("Card C laptop"));
        assert_eq!(laptop.best_device_rated_bandwidth_gbps, Some(224.0));
        // A desktop card on a laptop: its row does not answer there.
        let desktop_part = rated(&machine("10de", "2c02", 16, Some("laptop")));
        assert_eq!(desktop_part.best_device_rated_bandwidth_gbps, None);
        assert_eq!(desktop_part.warnings.len(), 0);
        // A server is no laptop.
        let server = rated(&machine("1002", "7480", 8, Some("server")));
        assert_eq!(server.best_device_card.as_deref(), Some("Card C 8 GB"));
    }

    #[test]
    fn a_machine_whose_form_is_not_known_is_no_laptop_and_the_summary_says_so() {
        for form in [None, Some("unknown")] {
            let found = rated(&machine("1002", "7480", 8, form));
            assert_eq!(
                found.best_device_card.as_deref(),
                Some("Card C 8 GB"),
                "{form:?}"
            );
            assert_eq!(codes(&found), ["KB_FORM_FACTOR_UNKNOWN"], "{form:?}");
        }
        // Where the table does not name the card, the form does not matter and is not said.
        let unnamed = rated(&machine("10de", "ffff", 8, None));
        assert_eq!(unnamed.warnings.len(), 0);
    }

    #[test]
    fn two_rows_for_one_card_state_no_fact_and_warn() {
        let found = rated(&machine("8086", "e20b", 12, Some("desktop")));
        assert_eq!(found.best_device_rated_bandwidth_gbps, None);
        assert_eq!(found.best_device_card, None);
        assert_eq!(codes(&found), ["KB_CARD_ROWS_OVERLAP"]);
        assert!(found.warnings[0].detail.contains("Twin one"));
    }

    #[test]
    fn a_table_without_cards_or_a_processor_reads_as_today() {
        let mut found = summary();
        rate_best_device(
            &mut found,
            &[],
            &machine("10de", "2c02", 16, Some("desktop")),
        );
        assert_eq!(found, summary());
        // The processor is no card: `gpus[best]` is nothing.
        let mut processor = summary();
        processor.best_device_id = Some("cpu".to_owned());
        rate_best_device(
            &mut processor,
            &table(),
            &machine("10de", "2c02", 16, Some("desktop")),
        );
        assert_eq!(processor.best_device_rated_bandwidth_gbps, None);
        // A summary with no device.
        let mut none = summary();
        none.best_device_id = None;
        rate_best_device(
            &mut none,
            &table(),
            &machine("10de", "2c02", 16, Some("desktop")),
        );
        assert_eq!(none.best_device_rated_bandwidth_gbps, None);
    }
}
