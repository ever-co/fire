// SPDX-License-Identifier: Apache-2.0
//! What the machine has to choose from for one slot (spec F09, D-F09-8).
//!
//! The ladder works on identifiers. It does not know what a candidate *is* — an engine, a model,
//! a file — only that each has an identifier Fire ranked, and one line of numbers a brain may
//! read. Everything a candidate means stays with the ranked list it came from.

/// One candidate as the ladder sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offered {
    /// The candidate's identifier.
    pub id: String,
    /// The few numbers the choice needs, on one line, for the brain to read.
    pub line: String,
}

impl Offered {
    /// A candidate with its line.
    pub fn new(id: impl Into<String>, line: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            line: line.into(),
        }
    }
}

/// Every candidate of one slot, best first.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SlotOffer {
    /// The slot.
    pub slot: String,
    /// The candidates the ranking passed, best first. The first is the knowledge base's default.
    pub candidates: Vec<Offered>,
}

impl SlotOffer {
    /// The offer for a slot.
    pub fn new(slot: impl Into<String>, candidates: Vec<Offered>) -> Self {
        Self {
            slot: slot.into(),
            candidates,
        }
    }

    /// The candidates one call offers: the best `limit` of those that `keep` lets through.
    ///
    /// Order is kept. The brain with no model takes the first, so a set that reordered itself
    /// would quietly change which default Fire falls back to.
    pub fn offered(&self, limit: usize, keep: impl Fn(&str) -> bool) -> Vec<Offered> {
        self.candidates
            .iter()
            .filter(|candidate| keep(&candidate.id))
            .take(limit)
            .cloned()
            .collect()
    }

    /// Whether the slot holds this candidate.
    pub fn holds(&self, candidate: &str) -> bool {
        self.candidates.iter().any(|held| held.id == candidate)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_offers_the_best_few_in_rank_order() {
        let offer = SlotOffer::new(
            "text",
            (1..=9)
                .map(|n| Offered::new(format!("cand.{n}"), ""))
                .collect(),
        );
        let offered = offer.offered(6, |_| true);
        assert_eq!(
            offered.iter().map(|it| it.id.as_str()).collect::<Vec<_>>(),
            ["cand.1", "cand.2", "cand.3", "cand.4", "cand.5", "cand.6"]
        );
        let without = offer.offered(2, |id| id != "cand.1");
        assert_eq!(
            without.iter().map(|it| it.id.as_str()).collect::<Vec<_>>(),
            ["cand.2", "cand.3"]
        );
        assert!(offer.holds("cand.9"));
        assert!(!offer.holds("cand.10"));
    }
}
