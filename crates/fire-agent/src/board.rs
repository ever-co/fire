// SPDX-License-Identifier: Apache-2.0
//! The ranked candidates of one run (spec F09, D-F09-8).
//!
//! The ranking is F06's and is kept exactly as it was answered: every candidate ranked or kept
//! out, with the reason. This module adds the one thing the machine needs on top of it — an
//! identifier per candidate, so a brain can name one — and reads the few numbers a call shows.
//! It decides nothing and compares nothing.

use std::collections::BTreeMap;
use std::fmt::Write as _;

use fire_types::{Candidate, FilteredCandidate, KbRef, RankedCandidate, Ranking};

use crate::offer::{Offered, SlotOffer};

/// The identifier a brain uses for a candidate: the engine and the model file.
///
/// The ranking has one candidate per model file per engine, and both parts are the knowledge
/// base's own identifiers, so this names exactly one candidate of a slot and is the same on
/// every run.
pub fn candidate_id(candidate: &Candidate) -> String {
    // Defined once, in the shared types (D-F09-41). The run's documents carry it as a string.
    candidate.id().into_string()
}

/// The numbers one call shows for a candidate, on one line. Every one of them is the ranking's.
pub fn line(ranked: &RankedCandidate) -> String {
    let candidate = &ranked.candidate;
    let mut line = format!("model: {}", candidate.model);
    if let Some(quant) = &candidate.quant {
        let _ = write!(line, " | quant: {quant}");
    }
    let word = |level: fire_types::EvidenceLevel| {
        serde_json::to_value(level)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default()
    };
    match (&ranked.speed, &ranked.estimate) {
        (Some(speed), _) => {
            let _ = write!(
                line,
                " | speed_tps: {:.1}-{:.1} ({})",
                speed.tg_tps.low,
                speed.tg_tps.high,
                word(speed.level)
            );
        }
        // A slot's own figure, under its test kind's name, in its own unit (spec F06, D-F06-64).
        (None, Some(estimate)) => {
            let _ = write!(
                line,
                " | {}: {:.3}-{:.3} ({})",
                estimate.metric.as_str(),
                estimate.figure.low,
                estimate.figure.high,
                word(estimate.level)
            );
        }
        (None, None) => {}
    }
    if let Some(context) = ranked.memory.context {
        let _ = write!(line, " | context: {context}");
    }
    let _ = write!(line, " | memory_bytes: {}", ranked.memory.total_bytes);
    // The estimator has already deducted the device's reserves. Show its remaining
    // amounts separately so a caller cannot mistake two pools for a single budget.
    if !ranked.memory.devices.is_empty() {
        line.push_str(" | spare_bytes_per_device (candidate and reserves already deducted): ");
        for (index, device) in ranked.memory.devices.iter().enumerate() {
            if index != 0 {
                line.push_str(", ");
            }
            let _ = write!(line, "{}", device.spare_bytes);
        }
    }
    if let Some(bytes) = candidate.weights_bytes {
        let _ = write!(line, " | download_bytes: {bytes}");
    }
    line
}

/// The rankings of a run, one per slot, in the order the slots are planned.
#[derive(Debug, Clone, PartialEq)]
pub struct Board {
    rankings: Vec<Ranking>,
}

impl Board {
    /// The board over these rankings.
    pub const fn new(rankings: Vec<Ranking>) -> Self {
        Self { rankings }
    }

    /// The rankings, in the order the slots are planned.
    pub fn rankings(&self) -> &[Ranking] {
        &self.rankings
    }

    /// The ranking of one slot.
    pub fn ranking(&self, slot: &str) -> Option<&Ranking> {
        self.rankings
            .iter()
            .find(|ranking| ranking.slot.as_str() == slot)
    }

    /// What the ladder has to choose from for one slot: the candidates that passed every filter,
    /// best first.
    pub fn offer(&self, slot: &str) -> SlotOffer {
        let candidates = self.ranking(slot).map_or_else(Vec::new, |ranking| {
            ranking
                .ranked
                .iter()
                .map(|ranked| Offered::new(candidate_id(&ranked.candidate), line(ranked)))
                .collect()
        });
        SlotOffer::new(slot, candidates)
    }

    /// One ranked candidate of a slot.
    pub fn ranked(&self, slot: &str, id: &str) -> Option<&RankedCandidate> {
        self.ranking(slot)?
            .ranked
            .iter()
            .find(|ranked| candidate_id(&ranked.candidate) == id)
    }

    /// One candidate of a slot that the ranking kept out.
    pub fn kept_out(&self, slot: &str, id: &str) -> Option<&FilteredCandidate> {
        self.ranking(slot)?
            .filtered
            .iter()
            .find(|filtered| candidate_id(&filtered.candidate) == id)
    }

    /// The best-ranked candidate of one model for a slot: what "pick this model" means.
    pub fn best_of_model(&self, slot: &str, model: &KbRef) -> Option<&RankedCandidate> {
        self.ranking(slot)?
            .ranked
            .iter()
            .find(|ranked| &ranked.candidate.model == model || &ranked.candidate.artifact == model)
    }

    /// The candidates of one model that the ranking kept out, in its order.
    pub fn kept_out_of_model(&self, slot: &str, model: &KbRef) -> Vec<&FilteredCandidate> {
        self.ranking(slot).map_or_else(Vec::new, |ranking| {
            ranking
                .filtered
                .iter()
                .filter(|filtered| {
                    &filtered.candidate.model == model || &filtered.candidate.artifact == model
                })
                .collect()
        })
    }

    /// How many candidates passed every filter, per slot.
    pub fn counts(&self) -> BTreeMap<String, usize> {
        self.rankings
            .iter()
            .map(|ranking| (ranking.slot.as_str().to_owned(), ranking.ranked.len()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::ranking;

    #[test]
    fn a_candidate_is_named_by_its_engine_and_its_file() {
        let board = Board::new(vec![ranking(&["small", "large"], &["huge"])]);
        let offer = board.offer("text");
        assert_eq!(
            offer
                .candidates
                .iter()
                .map(|it| it.id.as_str())
                .collect::<Vec<_>>(),
            ["engine.example/small.file", "engine.example/large.file"],
            "the ranking's order is the offer's order"
        );
        assert!(board.ranked("text", "engine.example/large.file").is_some());
        assert!(board.ranked("text", "engine.example/huge.file").is_none());
        assert!(board.kept_out("text", "engine.example/huge.file").is_some());
        assert_eq!(board.counts()["text"], 2);
        assert_eq!(board.offer("image").candidates.len(), 0);
    }

    #[test]
    fn the_line_shows_the_rankings_numbers_and_the_evidence_level() {
        let board = Board::new(vec![ranking(&["small"], &[])]);
        let shown = &board.offer("text").candidates[0].line;
        assert!(
            shown.starts_with("model: model.small | quant: Q4"),
            "{shown}"
        );
        assert!(shown.contains("speed_tps: 3.0-6.0 (prior)"), "{shown}");
        assert!(shown.contains("context: 32768"), "{shown}");
        assert!(shown.contains("download_bytes: 80"), "{shown}");
    }

    #[test]
    fn the_prompt_preserves_the_estimated_spare_of_each_device_after_reserves() {
        let board = Board::new(vec![crate::testing::ranking_with(
            &[("small", 80, 890)],
            &[],
        )]);
        let mut candidate = board
            .ranked("text", "engine.example/small.file")
            .unwrap()
            .clone();
        // The fixture's 1,000-byte budget leaves ten after 100 reserved and 890 planned.
        let mut second = candidate.memory.devices[0].clone();
        second.spare_bytes = 0;
        candidate.memory.devices.push(second);
        let shown = line(&candidate);
        assert!(
            shown.contains(
                "spare_bytes_per_device (candidate and reserves already deducted): 10, 0 |"
            )
        );
        candidate.memory.devices.clear();
        assert!(!line(&candidate).contains("spare_bytes"));
    }

    #[test]
    fn a_model_is_picked_by_its_best_ranked_file() {
        let board = Board::new(vec![ranking(&["small", "large"], &["huge"])]);
        let small = KbRef::from("model.small");
        assert_eq!(
            board
                .best_of_model("text", &small)
                .map(|ranked| candidate_id(&ranked.candidate)),
            Some("engine.example/small.file".to_owned())
        );
        let huge = KbRef::from("model.huge");
        assert!(board.best_of_model("text", &huge).is_none());
        assert_eq!(board.kept_out_of_model("text", &huge).len(), 1);
    }
}
