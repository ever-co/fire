// SPDX-License-Identifier: Apache-2.0
//! The profile summary, derived from `classes/rules.yaml` (spec F03, D-F03-31).
//!
//! This is the one place where a memory margin, a tier boundary or a family name could have ended
//! up in Fire's code, so it is the one place to be careful: every number and every name comes out
//! of the signed rule set, and this module only applies them in the order the file gives.

use fire_types::kb::{
    BestDeviceRules, ClassRules, FactPath, MemoryValue, PreferRule, RankOrder, Tier,
};

use crate::facts::{FactValue, Facts};
use crate::predicate::{Context, evaluate};

/// A gibibyte, the unit the rule set states its margins and tier boundaries in.
const GIB: f64 = 1024.0 * 1024.0 * 1024.0;

/// What the class rules say about this machine.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct ProfileSummary {
    /// The device a model should run on: a card's id, or the rules' fallback, which is the
    /// processor. Everything else here was derived with this device in hand.
    pub best_device_id: Option<String>,
    /// Which `best_device` rule claimed that device, absent when none did and the fallback was
    /// used. A later rule keys on this instead of asking what kind of card it is again.
    pub best_device_rule: Option<String>,
    /// The gigabytes per second the best device's own memory is rated to move, from the row of
    /// the release's card table that answers for it (spec F03, D-F03-49): knowledge laid over the
    /// probe's facts, as the rule is. Absent when no row answers, or the release has no table.
    pub best_device_rated_bandwidth_gbps: Option<f64>,
    /// That row, by the maker's name of the part: the fact's source.
    pub best_device_card: Option<String>,
    /// How much memory a model may use, in bytes.
    pub usable_model_memory_bytes: Option<u64>,
    /// Which rule worked that out.
    pub usable_model_memory_rule: Option<String>,
    /// How large this machine is inside its family.
    pub tier: Option<Tier>,
    /// Which family it belongs to.
    pub family: Option<String>,
    /// `<family>.<tier>`, the hardware class the knowledge base filters on.
    pub hardware_class: Option<String>,
    /// Every tag whose condition holds, sorted.
    pub tags: Vec<String>,
    /// The version of the rule set it came from.
    pub rules_version: u32,
    /// What could not be worked out, and why. Coded, so the user is told rather than guessed at.
    pub warnings: Vec<SummaryWarning>,
}

/// Something the rules could not settle.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
pub struct SummaryWarning {
    /// A stable code.
    pub code: &'static str,
    /// What was missing, in a sentence.
    pub detail: String,
}

impl ProfileSummary {
    /// The summary as facts, so `summary.*` can be read by the next predicate.
    ///
    /// This is what closes the loop: the class rules produce the summary, and an article's
    /// `applies_to` then reads `summary.hardware_class` or `summary.tags`.
    pub fn as_facts(&self) -> crate::facts::JsonFacts {
        let mut summary = serde_json::Map::new();
        if let Some(device) = &self.best_device_id {
            summary.insert(
                "best_device_id".to_owned(),
                serde_json::Value::from(device.clone()),
            );
        }
        if let Some(rule) = &self.best_device_rule {
            summary.insert(
                "best_device_rule".to_owned(),
                serde_json::Value::from(rule.clone()),
            );
        }
        if let Some(gbps) = self.best_device_rated_bandwidth_gbps {
            summary.insert(
                "best_device_rated_bandwidth_gbps".to_owned(),
                serde_json::Value::from(gbps),
            );
        }
        if let Some(bytes) = self.usable_model_memory_bytes {
            summary.insert(
                "usable_model_memory_bytes".to_owned(),
                serde_json::Value::from(bytes),
            );
            // The same figure in gibibytes, which the knowledge base's own documents name
            // (`classes/rules.yaml`; the residency rules read it: spec F09, D-F09-117).
            #[allow(clippy::cast_precision_loss)]
            let gib = bytes as f64 / f64::from(1_u32 << 30);
            summary.insert(
                "usable_model_memory_gib".to_owned(),
                serde_json::Value::from(gib),
            );
        }
        if let Some(tier) = self.tier {
            summary.insert("tier".to_owned(), serde_json::Value::from(tier.as_str()));
        }
        if let Some(family) = &self.family {
            summary.insert("family".to_owned(), serde_json::Value::from(family.clone()));
        }
        if let Some(class) = &self.hardware_class {
            summary.insert(
                "hardware_class".to_owned(),
                serde_json::Value::from(class.clone()),
            );
        }
        summary.insert(
            "tags".to_owned(),
            serde_json::Value::from(self.tags.clone()),
        );
        crate::facts::JsonFacts::new(serde_json::json!({ "summary": summary }))
    }
}

/// Works the summary out of a rule set and a machine's facts.
///
/// The `best_device` rules run first, because everything below reads their answer, and the rest is
/// then evaluated against facts bound to the device they chose. Rule order is the file's order
/// after that: the first `usable_model_memory` rule whose `when` holds *and whose fact the machine
/// reports* wins, the first tier the usable memory is `below` wins, the first family whose `when`
/// holds wins, and a last tier or family with no condition is the default. A rule set whose last
/// tier or family is conditional and matches nothing leaves that part absent with a coded warning,
/// rather than guessing (D-F03-31).
pub fn summarise(rules: &ClassRules, facts: &dyn Facts) -> ProfileSummary {
    let mut warnings = Vec::new();
    let chosen = if let Some(best) = &rules.best_device {
        choose_best_device(best, facts)
    } else {
        // A release older than this Fire. Say so rather than inventing a device: the rules below
        // will not match, and the user is told why instead of seeing an empty class.
        warnings.push(SummaryWarning {
            code: "KB_NO_BEST_DEVICE_RULES",
            detail: "this knowledge-base release has no `best_device` rules, so no device could \
                     be chosen and no class derived"
                .to_owned(),
        });
        Chosen::default()
    };
    summarise_chosen(rules, facts, chosen, warnings)
}

/// Why a device cannot be the one a plan is pinned to (spec F09, D-F09-110).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeviceRefused {
    /// The release has no `best_device` rules, so no device can be judged.
    NoRules,
    /// It is not a device of this machine: none of its cards, and not the rules' fallback.
    Unknown {
        /// The id that was asked for.
        device: String,
        /// The ids the machine has: its cards in the probe's order, then the fallback.
        devices: Vec<String>,
    },
    /// A card of this machine that no `best_device` rule claims: the knowledge base counts it
    /// as no device a model runs on, so no class, no budget and no build can be worked out for
    /// it.
    NotClaimed {
        /// The card.
        device: String,
    },
}

impl DeviceRefused {
    /// A stable code for the refusal.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NoRules => "KB_NO_BEST_DEVICE_RULES",
            Self::Unknown { .. } => "DEVICE_UNKNOWN",
            Self::NotClaimed { .. } => "DEVICE_NOT_CLAIMED",
        }
    }

    /// The summary of a machine whose pinned device was refused: no device, so no class and no
    /// budget, and the refusal as its warning. What an estimate handed such a pin answers with
    /// rather than quietly using another device.
    pub fn summary(&self, rules: &ClassRules) -> ProfileSummary {
        ProfileSummary {
            best_device_id: None,
            best_device_rule: None,
            best_device_rated_bandwidth_gbps: None,
            best_device_card: None,
            usable_model_memory_bytes: None,
            usable_model_memory_rule: None,
            tier: None,
            family: None,
            hardware_class: None,
            tags: Vec::new(),
            rules_version: rules.rules_version,
            warnings: vec![SummaryWarning {
                code: self.code(),
                detail: self.to_string(),
            }],
        }
    }
}

impl std::fmt::Display for DeviceRefused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoRules => write!(
                f,
                "this knowledge-base release has no `best_device` rules, so no device can be \
                 chosen"
            ),
            Self::Unknown { device, devices } => write!(
                f,
                "`{device}` is not a device of this machine; its devices are {}",
                devices.join(", ")
            ),
            Self::NotClaimed { device } => write!(
                f,
                "`{device}` is a card of this machine that the knowledge base's `best_device` \
                 rules do not count as one a model runs on (no rule claims it), so no plan can \
                 be made for it"
            ),
        }
    }
}

/// The ids a plan may be pinned to on this machine: its cards, in the probe's order, then the
/// rules' fallback — the processor (spec F09, D-F09-110). Empty when the release has no
/// `best_device` rules.
pub fn devices(rules: &ClassRules, facts: &dyn Facts) -> Vec<String> {
    let Some(best) = &rules.best_device else {
        return Vec::new();
    };
    let mut ids = card_ids(facts);
    if !ids.contains(&best.fallback) {
        ids.push(best.fallback.clone());
    }
    ids
}

/// [`summarise`], with the device a person chose in place of the one the `best_device` rules
/// would (spec F09, D-F09-110). Everything after the choice is derived as it is for the rules'
/// own: the memory a model may use, the tier, the family, the tags.
///
/// The device is a card of this machine by its stable id, or the rules' fallback (the
/// processor). A card stands as the rules would have it stand: `best_device_rule` is the first
/// rule, in the file's order, that claims **that** card, so a later rule that keys on the kind of
/// card reads it right. A card no rule claims is refused, and so is an id the machine does not
/// have: nothing is derived for a device the knowledge base does not count.
pub fn summarise_on(
    rules: &ClassRules,
    facts: &dyn Facts,
    device: &str,
) -> Result<ProfileSummary, DeviceRefused> {
    let best = rules.best_device.as_ref().ok_or(DeviceRefused::NoRules)?;
    let chosen = if device == best.fallback {
        Chosen {
            device: Some(best.fallback.clone()),
            rule: None,
        }
    } else {
        if !card_ids(facts).iter().any(|card| card == device) {
            return Err(DeviceRefused::Unknown {
                device: device.to_owned(),
                devices: devices(rules, facts),
            });
        }
        let context = Context::default();
        let bound = facts.with_device(device);
        let claimed = best.prefer.iter().find(|rule| {
            bound
                .as_deref()
                .is_some_and(|bound| evaluate(&rule.when, bound, &context).holds())
        });
        let Some(rule) = claimed else {
            return Err(DeviceRefused::NotClaimed {
                device: device.to_owned(),
            });
        };
        Chosen {
            device: Some(device.to_owned()),
            rule: Some(rule.id.clone()),
        }
    };
    Ok(summarise_chosen(rules, facts, chosen, Vec::new()))
}

/// Everything the class rules derive once the device is chosen.
fn summarise_chosen(
    rules: &ClassRules,
    facts: &dyn Facts,
    chosen: Chosen,
    mut warnings: Vec<SummaryWarning>,
) -> ProfileSummary {
    let context = Context::default();
    // Everything below reads what was just decided, so it is evaluated against facts that answer
    // for it rather than against the probe's own document, which was written before there was an
    // answer. The decision answers for itself, and the profile behind it answers `gpus[best]`.
    let bound = chosen
        .device
        .as_deref()
        .and_then(|device| facts.with_device(device));
    let profile: &dyn Facts = bound.as_deref().unwrap_or(facts);
    let decided = chosen.as_facts();
    let chain = crate::facts::ChainedFacts::new(vec![&decided, profile]);
    let facts: &dyn Facts = &chain;

    let mut usable_bytes = None;
    let mut usable_rule = None;
    for rule in &rules.usable_model_memory {
        if !evaluate(&rule.when, facts, &context).holds() {
            continue;
        }
        match memory_value(&rule.value, facts) {
            Some(bytes) => {
                usable_bytes = Some(bytes);
                usable_rule = Some(rule.id.clone());
                break;
            }
            // The rule applies but the machine does not report what it reads — a card whose
            // platform gives no free-memory figure, say. Saying so and trying the next rule is
            // more use than stopping with no answer at all.
            None => warnings.push(SummaryWarning {
                code: "KB_RULE_FACT_MISSING",
                detail: format!(
                    "the usable-memory rule `{}` reads `{}`, which this machine does not report",
                    rule.id,
                    rule.value.from.as_str()
                ),
            }),
        }
    }
    if usable_bytes.is_none() && usable_rule.is_none() && warnings.is_empty() {
        warnings.push(SummaryWarning {
            code: "KB_NO_MEMORY_RULE",
            detail: "no usable-memory rule applies to this machine".to_owned(),
        });
    }

    let tier = usable_bytes.and_then(|bytes| pick_tier(rules, bytes));
    if tier.is_none() && usable_bytes.is_some() {
        warnings.push(SummaryWarning {
            code: "KB_NO_TIER",
            detail: "no tier covers this machine's usable memory".to_owned(),
        });
    }

    let family = rules
        .families
        .iter()
        .find(|rule| {
            rule.when
                .as_ref()
                .is_none_or(|when| evaluate(when, facts, &context).holds())
        })
        .map(|rule| rule.id.clone());
    if family.is_none() {
        warnings.push(SummaryWarning {
            code: "KB_NO_FAMILY",
            detail: "no hardware family applies to this machine".to_owned(),
        });
    }

    let mut tags: Vec<String> = rules
        .tags
        .iter()
        .filter(|rule| evaluate(&rule.when, facts, &context).holds())
        .map(|rule| rule.id.clone())
        .collect();
    tags.sort();
    tags.dedup();

    let hardware_class = match (&family, tier) {
        (Some(family), Some(tier)) => Some(format!("{family}.{}", tier.as_str())),
        _ => None,
    };

    ProfileSummary {
        best_device_id: chosen.device,
        best_device_rule: chosen.rule,
        // The card table's figure is laid over afterwards, where the table is at hand
        // (`crate::cards::rate_best_device`).
        best_device_rated_bandwidth_gbps: None,
        best_device_card: None,
        usable_model_memory_bytes: usable_bytes,
        usable_model_memory_rule: usable_rule,
        tier,
        family,
        hardware_class,
        tags,
        rules_version: rules.rules_version,
        warnings,
    }
}

/// The device the `best_device` rules chose, and which rule chose it.
#[derive(Debug, Clone, Default, PartialEq)]
struct Chosen {
    device: Option<String>,
    rule: Option<String>,
}

impl Chosen {
    /// The decision as facts, so the rules that read it can be evaluated against it.
    fn as_facts(&self) -> crate::facts::JsonFacts {
        let mut summary = serde_json::Map::new();
        if let Some(device) = &self.device {
            summary.insert(
                "best_device_id".to_owned(),
                serde_json::Value::from(device.clone()),
            );
        }
        if let Some(rule) = &self.rule {
            summary.insert(
                "best_device_rule".to_owned(),
                serde_json::Value::from(rule.clone()),
            );
        }
        crate::facts::JsonFacts::new(serde_json::json!({ "summary": summary }))
    }
}

/// The fact that lists the machine's cards, one value per card, used to find their ids.
const CARD_IDS: &str = "gpus[all].id";

/// Applies the `best_device` rules: the first rule that claims a card wins, `rank_by` chooses
/// between the cards that rule claimed, and the fallback device answers when none claimed any.
///
/// Nothing here knows what makes one device better than another. It evaluates each rule against
/// each card, in the order the file and the probe give, and reports which rule won; every
/// condition, every margin and the fallback's own name come out of the rule set (D-F03-31).
fn choose_best_device(rules: &BestDeviceRules, facts: &dyn Facts) -> Chosen {
    let context = Context::default();
    let cards = card_ids(facts);
    for rule in &rules.prefer {
        let claimed: Vec<&String> = cards
            .iter()
            .filter(|card| {
                facts
                    .with_device(card)
                    .is_some_and(|bound| evaluate(&rule.when, &*bound, &context).holds())
            })
            .collect();
        if let Some(best) = best_of(&claimed, rule, facts) {
            return Chosen {
                device: Some(best.clone()),
                rule: Some(rule.id.clone()),
            };
        }
    }
    Chosen {
        device: Some(rules.fallback.clone()),
        rule: None,
    }
}

/// The ids of the machine's cards, in the order the probe listed them.
fn card_ids(facts: &dyn Facts) -> Vec<String> {
    let Ok(path) = CARD_IDS.parse::<FactPath>() else {
        return Vec::new();
    };
    match facts.fact(&path) {
        Some(FactValue::List(ids)) => ids
            .iter()
            .filter_map(|id| id.text().map(str::to_owned))
            .collect(),
        _ => Vec::new(),
    }
}

/// The card a rule's `rank_by` prefers among the ones it claimed.
///
/// A card that does not report the ranked fact is kept but ranks last, so a rule still chooses
/// something on a platform that reports no memory figure; cards that tie keep the probe's order.
fn best_of<'a>(claimed: &[&'a String], rule: &PreferRule, facts: &dyn Facts) -> Option<&'a String> {
    let ranked = |card: &str| -> Option<f64> {
        let bound = facts.with_device(card)?;
        bound.fact(&rule.rank_by.fact)?.number()
    };
    claimed
        .iter()
        .copied()
        .enumerate()
        .min_by(|(left_at, left), (right_at, right)| {
            let (left, right) = (ranked(left), ranked(right));
            match (left, right) {
                (Some(left), Some(right)) => match rule.rank_by.order {
                    RankOrder::Largest => right.total_cmp(&left),
                    RankOrder::Smallest => left.total_cmp(&right),
                },
                (Some(_), None) => std::cmp::Ordering::Less,
                (None, Some(_)) => std::cmp::Ordering::Greater,
                (None, None) => std::cmp::Ordering::Equal,
            }
            .then(left_at.cmp(right_at))
        })
        .map(|(_, card)| card)
}

/// The first tier whose `below` the usable memory is under, else the last tier with no `below`.
fn pick_tier(rules: &ClassRules, bytes: u64) -> Option<Tier> {
    // A machine's memory is far below the point where a 64-bit integer stops fitting a double
    // exactly, and a tier boundary is a threshold rather than an accounting figure.
    #[allow(clippy::cast_precision_loss)]
    let gib = bytes as f64 / GIB;
    for rule in &rules.tiers {
        match rule.below {
            Some(below) if gib < below => return Some(rule.id),
            Some(_) => {}
            None => return Some(rule.id),
        }
    }
    None
}

/// A memory figure: a fact, less whichever margin the rule states.
fn memory_value(value: &MemoryValue, facts: &dyn Facts) -> Option<u64> {
    let from = facts.fact(&value.from)?.number()?;
    if from <= 0.0 {
        return Some(0);
    }
    let margin = match (&value.minus_gib, &value.minus_max) {
        (Some(gib), _) => gib * GIB,
        (None, Some(max)) => (max.gib * GIB).max(from * max.percent / 100.0),
        (None, None) => 0.0,
    };
    // The figure is a byte count the rules worked out from a byte count: it is never negative
    // after the `max`, and it is far below what a 64-bit integer holds.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
    Some((from - margin).max(0.0) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::{ChainedFacts, JsonFacts};
    use serde_json::json;

    fn rules() -> ClassRules {
        serde_json::from_value(json!({
            "rules_version": 3,
            "best_device": {
                "fallback": "cpu",
                "prefer": [{
                    "id": "card",
                    "when": {
                        "fact": "gpus[candidate].vram_total_bytes",
                        "gte": 2_147_483_648.0
                    },
                    "rank_by": {
                        "fact": "gpus[candidate].vram_total_bytes",
                        "order": "largest"
                    }
                }]
            },
            "usable_model_memory": [
                {
                    "id": "graphics",
                    "when": { "fact": "summary.best_device_id", "ne": "cpu" },
                    "value": { "from": "gpus[best].vram_bytes", "minus_gib": 1.0 }
                },
                {
                    "id": "cpu",
                    "when": { "fact": "summary.best_device_id", "eq": "cpu" },
                    "value": {
                        "from": "memory.available_bytes",
                        "minus_max": { "gib": 4.0, "percent": 15.0 }
                    }
                }
            ],
            "tiers": [
                { "id": "s", "below": 12.0 },
                { "id": "m", "below": 24.0 },
                { "id": "l" }
            ],
            "families": [
                { "id": "example", "when": { "fact": "cpu.vendor", "eq": "other" } },
                { "id": "cpu" }
            ],
            "tags": [
                { "id": "slow-disk", "when": { "fact": "storage[model_store].seq_read_mbps", "lt": 500.0 } },
                { "id": "container", "when": { "fact": "os.container", "eq": true } }
            ],
            "sources": [{ "url": "https://example.org/classes", "read": "2026-11-01" }],
            "reviewed": "2026-11-01"
        }))
        .unwrap_or_else(|error| panic!("{error}"))
    }

    fn graphics_machine() -> JsonFacts {
        JsonFacts::new(json!({
            "os": { "family": "linux", "container": false },
            "cpu": { "vendor": "other" },
            "memory": { "available_bytes": 25_769_803_776_u64 },
            "gpus": [{
                "id": "gpu:1",
                "vram_bytes": 17_179_869_184_u64,
                "vram_total_bytes": 17_179_869_184_u64
            }],
            "storage": { "model_store": { "seq_read_mbps": 420 } }
        }))
    }

    fn processor_machine() -> JsonFacts {
        JsonFacts::new(json!({
            "os": { "family": "linux", "container": true },
            "cpu": { "vendor": "intel" },
            "memory": { "available_bytes": 25_769_803_776_u64 },
            "gpus": [],
            "storage": { "model_store": { "seq_read_mbps": 3000 } }
        }))
    }

    #[test]
    fn derives_the_class_the_rules_say_and_nothing_fire_decided() {
        let summary = summarise(&rules(), &graphics_machine());
        // 16 GiB of video memory, less the rule's 1 GiB margin.
        assert_eq!(summary.usable_model_memory_bytes, Some(16_106_127_360));
        assert_eq!(
            summary.usable_model_memory_rule.as_deref(),
            Some("graphics")
        );
        assert_eq!(summary.tier, Some(Tier::M));
        assert_eq!(summary.family.as_deref(), Some("example"));
        assert_eq!(summary.hardware_class.as_deref(), Some("example.m"));
        assert_eq!(summary.tags, vec!["slow-disk".to_owned()]);
        assert_eq!(summary.rules_version, 3);
        assert_eq!(summary.warnings.len(), 0);
    }

    #[test]
    fn the_other_rule_and_the_default_family_are_used_where_they_apply() {
        let summary = summarise(&rules(), &processor_machine());
        // 24 GiB available, less the larger of 4 GiB and 15 per cent (3.6 GiB).
        assert_eq!(summary.usable_model_memory_bytes, Some(21_474_836_480));
        assert_eq!(summary.usable_model_memory_rule.as_deref(), Some("cpu"));
        assert_eq!(summary.tier, Some(Tier::M));
        assert_eq!(
            summary.family.as_deref(),
            Some("cpu"),
            "the last family has no condition"
        );
        assert_eq!(summary.hardware_class.as_deref(), Some("cpu.m"));
        assert_eq!(summary.tags, vec!["container".to_owned()]);
    }

    #[test]
    fn changing_only_the_rules_changes_the_answer() {
        let machine = graphics_machine();
        let before = summarise(&rules(), &machine);

        let mut moved = rules();
        moved.tiers[1].below = Some(14.0);
        let after = summarise(&moved, &machine);

        assert_eq!(before.tier, Some(Tier::M));
        assert_eq!(after.tier, Some(Tier::L), "the boundary lives in the rules");
        assert_eq!(after.hardware_class.as_deref(), Some("example.l"));
    }

    #[test]
    fn a_missing_fact_is_a_coded_warning_and_not_a_guess() {
        // A card the rules do claim, on a machine that reports no memory figure for it.
        let bare = JsonFacts::new(
            json!({ "gpus": [{ "id": "gpu:1", "vram_total_bytes": 17_179_869_184_u64 }] }),
        );
        let summary = summarise(&rules(), &bare);
        assert_eq!(summary.best_device_id.as_deref(), Some("gpu:1"));
        assert_eq!(summary.usable_model_memory_bytes, None);
        assert_eq!(summary.tier, None);
        assert_eq!(summary.hardware_class, None);
        assert_eq!(summary.warnings.len(), 1);
        assert_eq!(summary.warnings[0].code, "KB_RULE_FACT_MISSING");
        assert!(summary.warnings[0].detail.contains("gpus[best].vram_bytes"));
    }

    #[test]
    fn a_rule_set_that_covers_nothing_says_so_rather_than_inventing_a_class() {
        let mut narrow = rules();
        narrow.tiers = serde_json::from_value(json!([{ "id": "xs", "below": 1.0 }]))
            .unwrap_or_else(|error| panic!("{error}"));
        narrow.families = serde_json::from_value(
            json!([{ "id": "nothing", "when": { "fact": "os.family", "eq": "plan9" } }]),
        )
        .unwrap_or_else(|error| panic!("{error}"));

        let summary = summarise(&narrow, &graphics_machine());
        assert_eq!(summary.tier, None);
        assert_eq!(summary.family, None);
        assert_eq!(summary.hardware_class, None);
        let codes: Vec<&str> = summary.warnings.iter().map(|w| w.code).collect();
        assert!(codes.contains(&"KB_NO_TIER"));
        assert!(codes.contains(&"KB_NO_FAMILY"));
    }

    /// A rule set whose `best_device` has two classes and a rank, as the knowledge base's does.
    fn two_class_rules() -> ClassRules {
        let mut rules = rules();
        rules.best_device = serde_json::from_value(json!({
            "fallback": "cpu",
            "prefer": [
                {
                    "id": "card",
                    "when": { "fact": "gpus[candidate].vram_total_bytes", "gte": 2_147_483_648.0 },
                    "rank_by": { "fact": "gpus[candidate].vram_total_bytes", "order": "largest" }
                },
                {
                    "id": "shared",
                    "when": { "fact": "gpus[candidate].shared_bytes", "gte": 8_589_934_592.0 },
                    "rank_by": { "fact": "gpus[candidate].shared_bytes", "order": "largest" }
                }
            ]
        }))
        .unwrap_or_else(|error| panic!("{error}"));
        rules
    }

    #[test]
    fn an_earlier_rule_wins_and_rank_by_chooses_inside_it() {
        // Three cards: a small one, a larger one, and one only the second rule can claim. The
        // first rule claims two of them and `rank_by` takes the larger; the big shared pool of
        // the third never gets a say, because its rule is weaker.
        let machine = JsonFacts::new(json!({
            "gpus": [
                { "id": "gpu:small", "vram_total_bytes": 4_294_967_296_u64 },
                { "id": "gpu:large", "vram_total_bytes": 25_769_803_776_u64 },
                { "id": "gpu:shared", "shared_bytes": 68_719_476_736_u64 }
            ]
        }));
        let summary = summarise(&two_class_rules(), &machine);
        assert_eq!(summary.best_device_id.as_deref(), Some("gpu:large"));
        assert_eq!(summary.best_device_rule.as_deref(), Some("card"));
    }

    /// Spec F09, D-F09-110: a plan pinned to a card stands on that card as the rules would have
    /// it stand — the first rule that claims it, then everything derived from it; the fallback
    /// is the processor; an id the machine does not have, and a card no rule claims, are
    /// refused with what the machine has.
    #[test]
    fn a_pinned_device_is_derived_as_the_rules_would_derive_it() {
        let machine = JsonFacts::new(json!({
            "os": { "family": "linux", "container": false },
            "memory": { "available_bytes": 25_769_803_776_u64 },
            "gpus": [
                { "id": "gpu:small", "vram_bytes": 4_294_967_296_u64,
                  "vram_total_bytes": 4_294_967_296_u64 },
                { "id": "gpu:large", "vram_bytes": 25_769_803_776_u64,
                  "vram_total_bytes": 25_769_803_776_u64 },
                { "id": "gpu:shared", "shared_bytes": 68_719_476_736_u64 },
                { "id": "gpu:tiny", "vram_total_bytes": 1_073_741_824_u64 }
            ]
        }));
        let rules = two_class_rules();
        // Nothing pinned: the rules' own choice, and pinning it changes nothing.
        let best = summarise(&rules, &machine);
        assert_eq!(best.best_device_id.as_deref(), Some("gpu:large"));
        assert_eq!(summarise_on(&rules, &machine, "gpu:large").unwrap(), best);

        let small = summarise_on(&rules, &machine, "gpu:small").unwrap();
        assert_eq!(small.best_device_id.as_deref(), Some("gpu:small"));
        assert_eq!(small.best_device_rule.as_deref(), Some("card"));
        // 4 GiB, less the rule's 1 GiB margin: derived from the pinned card, not the best one.
        assert_eq!(small.usable_model_memory_bytes, Some(3_221_225_472));
        let shared = summarise_on(&rules, &machine, "gpu:shared").unwrap();
        assert_eq!(shared.best_device_rule.as_deref(), Some("shared"));
        let processor = summarise_on(&rules, &machine, "cpu").unwrap();
        assert_eq!(processor.best_device_id.as_deref(), Some("cpu"));
        assert_eq!(processor.best_device_rule, None);
        assert_eq!(processor.usable_model_memory_rule.as_deref(), Some("cpu"));

        let unknown = summarise_on(&rules, &machine, "gpu:elsewhere").unwrap_err();
        assert_eq!(
            unknown,
            DeviceRefused::Unknown {
                device: "gpu:elsewhere".to_owned(),
                devices: ["gpu:small", "gpu:large", "gpu:shared", "gpu:tiny", "cpu"]
                    .map(str::to_owned)
                    .to_vec(),
            }
        );
        assert!(unknown.to_string().contains("gpu:small, gpu:large"));
        let tiny = summarise_on(&rules, &machine, "gpu:tiny").unwrap_err();
        assert_eq!(tiny.code(), "DEVICE_NOT_CLAIMED");
        let refused = tiny.summary(&rules);
        assert_eq!(refused.best_device_id, None);
        assert_eq!(refused.warnings[0].code, "DEVICE_NOT_CLAIMED");

        let mut old = rules;
        old.best_device = None;
        assert_eq!(
            summarise_on(&old, &machine, "gpu:large").unwrap_err(),
            DeviceRefused::NoRules
        );
        assert_eq!(devices(&old, &machine).len(), 0);
    }

    #[test]
    fn rank_by_runs_either_way_and_a_card_that_cannot_be_ranked_comes_last() {
        let machine = JsonFacts::new(json!({
            "gpus": [
                { "id": "gpu:unranked", "vram_total_bytes": 8_589_934_592_u64 },
                { "id": "gpu:small", "vram_total_bytes": 8_589_934_592_u64,
                  "vram_free_bytes": 4_294_967_296_u64 },
                { "id": "gpu:large", "vram_total_bytes": 8_589_934_592_u64,
                  "vram_free_bytes": 6_442_450_944_u64 }
            ]
        }));
        let mut rules = rules();
        let prefer = |order: &str| {
            serde_json::from_value(json!({
                "fallback": "cpu",
                "prefer": [{
                    "id": "card",
                    "when": { "fact": "gpus[candidate].vram_total_bytes", "gte": 2_147_483_648.0 },
                    "rank_by": { "fact": "gpus[candidate].vram_free_bytes", "order": order }
                }]
            }))
            .unwrap_or_else(|error| panic!("{error}"))
        };

        rules.best_device = prefer("largest");
        assert_eq!(
            summarise(&rules, &machine).best_device_id.as_deref(),
            Some("gpu:large")
        );
        rules.best_device = prefer("smallest");
        assert_eq!(
            summarise(&rules, &machine).best_device_id.as_deref(),
            Some("gpu:small"),
            "the card that reports no free memory does not win by reporting nothing"
        );
    }

    #[test]
    fn a_later_rule_claims_what_the_first_would_not() {
        let machine = JsonFacts::new(json!({
            "gpus": [
                { "id": "gpu:tiny", "vram_total_bytes": 33_554_432_u64 },
                { "id": "gpu:shared", "shared_bytes": 68_719_476_736_u64 }
            ]
        }));
        let summary = summarise(&two_class_rules(), &machine);
        assert_eq!(summary.best_device_id.as_deref(), Some("gpu:shared"));
        assert_eq!(summary.best_device_rule.as_deref(), Some("shared"));
    }

    #[test]
    fn a_machine_whose_cards_no_rule_claims_runs_on_its_processor() {
        // Graphics that report 32 MiB of their own and a pool of 1.7 GiB: both below the rules'
        // lines, so the fallback device wins and no rule is named.
        let machine = JsonFacts::new(json!({
            "os": { "family": "linux", "container": false },
            "cpu": { "vendor": "intel" },
            "memory": { "available_bytes": 16_275_091_456_u64 },
            "gpus": [{
                "id": "gpu:integrated",
                "vram_total_bytes": 33_554_432_u64,
                "shared_bytes": 1_845_493_760_u64,
                "drives_display": true
            }],
            "storage": { "model_store": { "seq_read_mbps": 3000 } }
        }));
        let summary = summarise(&two_class_rules(), &machine);
        assert_eq!(summary.best_device_id.as_deref(), Some("cpu"));
        assert_eq!(summary.best_device_rule, None);
        assert_eq!(summary.usable_model_memory_rule.as_deref(), Some("cpu"));
        assert_eq!(summary.family.as_deref(), Some("cpu"));
        assert_eq!(summary.warnings, Vec::new());
    }

    #[test]
    fn a_rule_that_cannot_read_its_fact_falls_through_to_the_next() {
        // The card is claimed, so the graphics rule applies — but this machine reports no
        // `vram_bytes`, which is what Windows does for a card no vendor library described.
        let mut rules = rules();
        rules.usable_model_memory = serde_json::from_value(json!([
            {
                "id": "graphics-free",
                "when": { "fact": "summary.best_device_rule", "eq": "card" },
                "value": { "from": "gpus[best].vram_bytes", "minus_gib": 0.5 }
            },
            {
                "id": "graphics-total",
                "when": { "fact": "summary.best_device_rule", "eq": "card" },
                "value": { "from": "gpus[best].vram_total_bytes", "minus_gib": 1.5 }
            }
        ]))
        .unwrap_or_else(|error| panic!("{error}"));

        let machine = JsonFacts::new(json!({
            "cpu": { "vendor": "other" },
            "gpus": [{ "id": "gpu:1", "vram_total_bytes": 17_179_869_184_u64 }]
        }));
        let summary = summarise(&rules, &machine);
        assert_eq!(
            summary.usable_model_memory_rule.as_deref(),
            Some("graphics-total"),
            "the second rule answers when the first cannot read its fact"
        );
        // 16 GiB less 1.5 GiB.
        assert_eq!(summary.usable_model_memory_bytes, Some(15_569_256_448));
        assert_eq!(summary.warnings.len(), 1);
        assert_eq!(summary.warnings[0].code, "KB_RULE_FACT_MISSING");
    }

    #[test]
    fn a_release_with_no_best_device_rules_says_so_rather_than_choosing() {
        let mut rules = rules();
        rules.best_device = None;
        let summary = summarise(&rules, &graphics_machine());
        assert_eq!(summary.best_device_id, None);
        assert_eq!(summary.hardware_class, None);
        let codes: Vec<&str> = summary.warnings.iter().map(|w| w.code).collect();
        assert!(codes.contains(&"KB_NO_BEST_DEVICE_RULES"));
    }

    #[test]
    fn moving_only_a_best_device_boundary_moves_the_class() {
        // The same machine, and the only change is the line in the rule set: nothing in Fire
        // knows what a card is (D-F03-31).
        let machine = JsonFacts::new(json!({
            "cpu": { "vendor": "other" },
            "memory": { "available_bytes": 16_275_091_456_u64 },
            "gpus": [{ "id": "gpu:1", "vram_total_bytes": 1_073_741_824_u64,
                       "vram_bytes": 1_073_741_824_u64 }]
        }));
        let strict = summarise(&rules(), &machine);
        assert_eq!(strict.best_device_id.as_deref(), Some("cpu"));

        let mut lenient = rules();
        lenient.best_device = serde_json::from_value(json!({
            "fallback": "cpu",
            "prefer": [{
                "id": "card",
                "when": { "fact": "gpus[candidate].vram_total_bytes", "gte": 1_073_741_824.0 },
                "rank_by": { "fact": "gpus[candidate].vram_total_bytes", "order": "largest" }
            }]
        }))
        .unwrap_or_else(|error| panic!("{error}"));
        let relaxed = summarise(&lenient, &machine);
        assert_eq!(relaxed.best_device_id.as_deref(), Some("gpu:1"));
        assert_eq!(relaxed.best_device_rule.as_deref(), Some("card"));
    }

    #[test]
    fn the_summary_is_itself_a_source_of_facts() {
        let machine = graphics_machine();
        let summary = summarise(&rules(), &machine);
        let derived = summary.as_facts();
        let chain = ChainedFacts::new(vec![&derived, &machine]);

        let applies: fire_types::kb::Predicate = serde_json::from_value(json!({
            "all": [
                { "fact": "summary.hardware_class", "matches": "^example\\." },
                { "fact": "summary.tags", "has": "slow-disk" },
                { "fact": "os.family", "eq": "linux" }
            ]
        }))
        .unwrap_or_else(|error| panic!("{error}"));
        assert!(crate::predicate::holds(
            &applies,
            &chain,
            &Context::default()
        ));
    }
}
