// SPDX-License-Identifier: Apache-2.0
//! The hardware class rules (spec F03, D-F03-31; KB design §4.4).
//!
//! These rules are the *only* place where a memory margin, a tier boundary or a family name
//! exists. Fire evaluates them; it holds none of their values (AGENTS.md rule 2).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::kb::article::SourceRef;
use crate::kb::predicate::{FactPath, Predicate};
use crate::kb::time::KbDate;
use crate::kb::vocab::Tier;

/// `classes/rules.yaml`, as it is compiled into `index/classes.json`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClassRules {
    /// The rule set's own version, raised when its meaning changes.
    pub rules_version: u32,
    /// Which device a model runs on. Applied before everything else, which reads its answer.
    ///
    /// Optional here and required by the knowledge base's own schema, so that a Fire newer than
    /// the release it is reading says what is missing instead of refusing the release.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub best_device: Option<BestDeviceRules>,
    /// How much memory a model may use, first matching rule wins.
    pub usable_model_memory: Vec<UsableMemoryRule>,
    /// The tiers, from smallest; the last may omit `below` and is then the default.
    pub tiers: Vec<TierRule>,
    /// The families, first matching rule wins; the last may omit `when`.
    pub families: Vec<FamilyRule>,
    /// Tags, all of whose conditions are evaluated.
    #[serde(default)]
    pub tags: Vec<TagRule>,
    /// Where the rules' numbers come from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceRef>,
    /// When the rules were last reviewed.
    pub reviewed: KbDate,
}

/// How the device a model runs on is chosen.
///
/// Choosing is not testing, which is why this is not simply a list of predicates. A predicate asks
/// a yes-or-no question about the machine; it cannot say *which* of several cards it is asking
/// about, and it cannot separate two cards that both answer yes. The rule set supplies both: each
/// rule is evaluated once per card with `gpus[candidate]` bound to the card under test, and
/// [`PreferRule::rank_by`] orders the cards one rule claimed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BestDeviceRules {
    /// The device id when no rule claims a card: the machine runs on its processor.
    pub fallback: String,
    /// Preference classes, strongest first. The first rule that claims any card wins.
    pub prefer: Vec<PreferRule>,
}

/// One class of device, and how to choose within it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PreferRule {
    /// The rule's name, published as `summary.best_device_rule` so a later rule can key on what
    /// was decided here rather than deciding it again.
    pub id: String,
    /// When this rule claims a card, evaluated once per card.
    pub when: Predicate,
    /// Which of the cards it claimed to take.
    pub rank_by: RankBy,
}

/// An ordering over the cards a rule claimed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RankBy {
    /// The fact the cards are ordered by. A card that does not report it ranks last.
    pub fact: FactPath,
    /// Which end of that order wins.
    pub order: RankOrder,
}

/// Which end of a ranking wins.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "lowercase")]
pub enum RankOrder {
    /// The card with the largest value.
    Largest,
    /// The card with the smallest value.
    Smallest,
}

/// One way to work out how much memory a model may use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct UsableMemoryRule {
    /// The rule's name, for the explanation Fire shows.
    pub id: String,
    /// When this rule applies.
    pub when: Predicate,
    /// What it works out.
    pub value: MemoryValue,
}

/// A memory figure: a fact, less a margin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MemoryValue {
    /// The fact the figure starts from.
    pub from: FactPath,
    /// A fixed margin in GiB. Exclusive with `minus_max`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minus_gib: Option<f64>,
    /// A margin that is the larger of a fixed and a relative one. Exclusive with `minus_gib`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minus_max: Option<MinusMax>,
}

/// The larger of a fixed and a relative margin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct MinusMax {
    /// The fixed part, in GiB.
    pub gib: f64,
    /// The relative part, as a percentage of the fact.
    pub percent: f64,
}

/// One tier boundary.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TierRule {
    /// The tier.
    pub id: Tier,
    /// The usable memory in GiB this tier is below. Absent on the last tier: the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub below: Option<f64>,
}

/// One hardware family.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FamilyRule {
    /// The family's name, the first half of a hardware class.
    pub id: String,
    /// When the machine belongs to it. Absent on the last family: the default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub when: Option<Predicate>,
}

/// One tag.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TagRule {
    /// The tag.
    pub id: String,
    /// When the machine carries it.
    pub when: Predicate,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trips_the_rule_set_the_compiler_ships() {
        let source = json!({
            "rules_version": 1,
            "best_device": {
                "fallback": "cpu",
                "prefer": [{
                    "id": "discrete",
                    "when": { "fact": "gpus[candidate].vram_total_bytes", "gte": 2_147_483_648.0 },
                    "rank_by": { "fact": "gpus[candidate].vram_free_bytes", "order": "largest" }
                }]
            },
            "usable_model_memory": [{
                "id": "cpu",
                "when": { "fact": "summary.best_device_id", "eq": "cpu" },
                "value": { "from": "memory.available_bytes", "minus_max": { "gib": 4.0, "percent": 15.0 } }
            }],
            "tiers": [{ "id": "s", "below": 12.0 }, { "id": "m", "below": 24.0 }, { "id": "l" }],
            "families": [
                { "id": "example", "when": { "fact": "cpu.vendor", "eq": "other" } },
                { "id": "cpu" }
            ],
            "tags": [{
                "id": "slow-disk",
                "when": { "fact": "storage[model_store].seq_read_mbps", "lt": 500.0 }
            }],
            "sources": [{ "url": "https://example.org/classes", "read": "2026-11-01" }],
            "reviewed": "2026-11-01"
        });
        let rules: ClassRules = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(rules.rules_version, 1);
        let best = rules.best_device.as_ref().expect("the section is there");
        assert_eq!(best.fallback, "cpu");
        assert_eq!(best.prefer[0].rank_by.order, RankOrder::Largest);
        assert_eq!(rules.tiers.last().unwrap().id, Tier::L);
        assert!(rules.tiers.last().unwrap().below.is_none());
        assert!(rules.families.last().unwrap().when.is_none());
        assert_eq!(rules.tags[0].id, "slow-disk");
        assert_eq!(serde_json::to_value(&rules).unwrap(), source);
    }

    #[test]
    fn a_rule_set_compiled_before_best_device_existed_still_loads() {
        // The knowledge base's schema requires the section; Fire does not, so a release older
        // than this build is read and reported on rather than refused whole (D-F03-41). The
        // summary then carries a coded warning instead of a class.
        let older = json!({
            "rules_version": 1,
            "usable_model_memory": [],
            "tiers": [{ "id": "l" }],
            "families": [{ "id": "cpu" }],
            "tags": [],
            "reviewed": "2026-11-01"
        });
        let rules: ClassRules = serde_json::from_value(older).expect("an older release loads");
        assert!(rules.best_device.is_none());
    }

    #[test]
    fn refuses_an_unknown_tier_and_a_broken_predicate() {
        let mut bad_tier = json!({
            "rules_version": 1,
            "usable_model_memory": [],
            "tiers": [{ "id": "huge" }],
            "families": [{ "id": "cpu" }],
            "tags": [],
            "reviewed": "2026-11-01"
        });
        assert!(serde_json::from_value::<ClassRules>(bad_tier.clone()).is_err());

        bad_tier["tiers"] = json!([{ "id": "l" }]);
        bad_tier["tags"] = json!([{ "id": "x", "when": { "fact": "os.family" } }]);
        assert!(serde_json::from_value::<ClassRules>(bad_tier).is_err());
    }
}
