// SPDX-License-Identifier: Apache-2.0
//! Where the order of quantisation labels is read from (spec F06, D-F06-20).
//!
//! The intents policy names its floors by label and a model entry names its files by label, and
//! something has to say which label stands above which. That order is knowledge, so it is the
//! knowledge base's, and **this module is the one place that knows where it is kept**: the
//! `quant_ladder` of the intents policy, a list of labels, best first. A file is at or above a
//! floor when its label stands at or before the floor's.
//!
//! The order has moved once already — it began as a rule of a decision guide — and nothing that
//! calls [`quant_ladder`] changed when it did. No label is written anywhere in this crate.

use fire_types::kb::IntentsPolicy;

/// The quantisation labels a release orders, best first, or `None` when it orders none.
///
/// A release from before the ladder was data carries none; no floor can be judged against it,
/// and the ranking says so.
pub fn quant_ladder(intents: &IntentsPolicy) -> Option<&[String]> {
    if intents.quant_ladder.is_empty() {
        None
    } else {
        Some(&intents.quant_ladder)
    }
}

/// How a file's label stands against a floor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FloorVerdict {
    /// The file is at or above the floor.
    AtOrAbove,
    /// The file stands below the floor.
    Below,
    /// The file states no label, so there is nothing to compare.
    NoLabel,
    /// The release orders no labels.
    NoLadder,
    /// The file's label is not on the ladder. The knowledge base's own validator refuses that, so
    /// it is a broken release and not a low rung: the file is kept out as unjudged.
    LabelNotOnLadder,
    /// The floor's label is not on the ladder. Broken in the same way.
    FloorNotOnLadder,
}

/// Judges one file's label against a floor's by their places on the ladder, and by nothing else.
///
/// A label that **is** the floor's is at the floor whatever else is known.
pub fn judge_floor(ladder: Option<&[String]>, label: Option<&str>, floor: &str) -> FloorVerdict {
    let Some(label) = label else {
        return FloorVerdict::NoLabel;
    };
    if label == floor {
        return FloorVerdict::AtOrAbove;
    }
    let Some(ladder) = ladder else {
        return FloorVerdict::NoLadder;
    };
    let place = |wanted: &str| ladder.iter().position(|known| known == wanted);
    match (place(label), place(floor)) {
        (None, _) => FloorVerdict::LabelNotOnLadder,
        (Some(_), None) => FloorVerdict::FloorNotOnLadder,
        (Some(file), Some(floor)) if file <= floor => FloorVerdict::AtOrAbove,
        (Some(_), Some(_)) => FloorVerdict::Below,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::memory::tests::{intents, real_catalog};
    use fire_types::Intent;
    use fire_types::kb::ArticleEntry;
    use fire_types::kb::ArticlesIndex;

    /// Every article of a real release, as its compiler wrote them.
    pub(crate) fn real_articles() -> Vec<ArticleEntry> {
        let index: ArticlesIndex = serde_json::from_str(include_str!(
            "../../fire-types/tests/kb/edge-43/index/articles.json"
        ))
        .unwrap();
        index.items
    }

    #[test]
    fn a_real_release_orders_its_labels_and_every_floor_and_every_file_is_on_the_ladder() {
        let policy = intents();
        let ladder = quant_ladder(&policy).expect("the release states a ladder");
        assert!(ladder.len() >= 10);
        // No label twice.
        let mut seen = ladder.to_vec();
        seen.sort();
        seen.dedup();
        assert_eq!(seen.len(), ladder.len());

        // Every floor the published policy names is a rung, so every floor can be judged.
        for intent in &policy.intents {
            for floor in intent.quant_floors.values() {
                assert!(
                    ladder.contains(floor),
                    "the floor `{floor}` is not on the ladder"
                );
            }
        }
        // Every file of the published catalog carries a label that is a rung.
        for entry in &real_catalog().entries {
            for file in &entry.artifacts {
                let label = file
                    .quant
                    .as_deref()
                    .expect("every published file is labelled");
                assert!(
                    ladder.iter().any(|known| known == label),
                    "`{label}` of {} is not on the ladder",
                    file.artifact
                );
            }
        }
    }

    #[test]
    fn the_real_floors_admit_and_refuse_real_files_by_place_alone() {
        let policy = intents();
        let ladder = quant_ladder(&policy).unwrap();
        let catalog = real_catalog();
        let place = |wanted: &str| ladder.iter().position(|known| known == wanted).unwrap();

        let mut admitted = 0;
        let mut refused = 0;
        for intent in [Intent::Balanced, Intent::Smartest] {
            let floors = &policy.intent(intent).unwrap().quant_floors;
            for entry in &catalog.entries {
                let Some(floor) = floors.get(&entry.model.size_class) else {
                    continue;
                };
                for file in &entry.artifacts {
                    let label = file.quant.as_deref().unwrap();
                    let verdict = judge_floor(Some(ladder), Some(label), floor);
                    // The verdict is the two places compared, and nothing else.
                    if place(label) <= place(floor) {
                        assert_eq!(verdict, FloorVerdict::AtOrAbove, "{}", file.artifact);
                        admitted += 1;
                    } else {
                        assert_eq!(verdict, FloorVerdict::Below, "{}", file.artifact);
                        refused += 1;
                    }
                }
            }
        }
        assert!(admitted > 0, "the published floors admit something");
        assert!(refused > 0, "and they refuse something");
    }

    #[test]
    fn the_intent_that_puts_quality_first_admits_files_the_middle_one_refuses() {
        // The published policy lets some size classes go lower under one intent than another.
        // Whatever the labels are, that shows as files that pass one floor and not the other.
        let policy = intents();
        let ladder = quant_ladder(&policy).unwrap();
        let catalog = real_catalog();
        let passes = |intent: Intent| -> Vec<String> {
            let floors = &policy.intent(intent).unwrap().quant_floors;
            catalog
                .entries
                .iter()
                .flat_map(|entry| {
                    let floor = floors.get(&entry.model.size_class);
                    entry.artifacts.iter().filter(move |file| {
                        floor.is_none_or(|floor| {
                            judge_floor(Some(ladder), file.quant.as_deref(), floor)
                                == FloorVerdict::AtOrAbove
                        })
                    })
                })
                .map(|file| file.artifact.to_string())
                .collect()
        };
        let balanced = passes(Intent::Balanced);
        let smartest = passes(Intent::Smartest);
        assert!(smartest.len() > balanced.len());
        assert!(balanced.iter().all(|file| smartest.contains(file)));
    }

    #[test]
    fn lowering_a_floor_only_ever_admits_more() {
        let policy = intents();
        let ladder = quant_ladder(&policy).unwrap();
        for (higher, lower) in ladder.iter().zip(ladder.iter().skip(1)) {
            for label in ladder {
                let strict = judge_floor(Some(ladder), Some(label), higher);
                let loose = judge_floor(Some(ladder), Some(label), lower);
                if strict == FloorVerdict::AtOrAbove {
                    assert_eq!(loose, FloorVerdict::AtOrAbove);
                }
            }
        }
    }

    #[test]
    fn a_release_with_no_ladder_orders_nothing_and_a_label_is_still_at_its_own_floor() {
        let mut policy = intents();
        policy.quant_ladder.clear();
        assert_eq!(quant_ladder(&policy), None);

        assert_eq!(
            judge_floor(None, Some("LABEL_A"), "LABEL_A"),
            FloorVerdict::AtOrAbove
        );
        assert_eq!(
            judge_floor(None, Some("LABEL_B"), "LABEL_A"),
            FloorVerdict::NoLadder,
            "with no order, two different labels cannot be compared"
        );
        assert_eq!(judge_floor(None, None, "LABEL_A"), FloorVerdict::NoLabel);
    }

    #[test]
    fn a_label_that_is_not_on_the_ladder_is_unjudged_never_a_low_rung() {
        let ladder = [
            "LABEL_A".to_owned(),
            "LABEL_B".to_owned(),
            "LABEL_C".to_owned(),
        ];
        let judge = |label, floor| judge_floor(Some(&ladder), Some(label), floor);
        assert_eq!(judge("LABEL_A", "LABEL_B"), FloorVerdict::AtOrAbove);
        assert_eq!(judge("LABEL_B", "LABEL_B"), FloorVerdict::AtOrAbove);
        assert_eq!(judge("LABEL_C", "LABEL_B"), FloorVerdict::Below);
        assert_eq!(judge("LABEL_X", "LABEL_B"), FloorVerdict::LabelNotOnLadder);
        assert_eq!(judge("LABEL_A", "LABEL_X"), FloorVerdict::FloorNotOnLadder);
    }
}
