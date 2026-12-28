// SPDX-License-Identifier: Apache-2.0
//! Which slots stay loaded, and the order the slots of a plan are ranked in (spec F09, D-F09-95,
//! D-F09-96, D-F09-97).
//!
//! The rule that holds is the knowledge base's (`policy/residency.yaml`); this module restricts it
//! to the slots being planned, falls back where the release states none, puts the slots in the
//! three groups, and says what each slot's ranking is told the others hold. It holds no figure:
//! the memory is the rankings' own claims (F06's `MemoryPlan::claim`).

use std::collections::BTreeMap;

use fire_types::kb::Slot;
use fire_types::service::{ClaimedMemory, MemoryClaim};
use fire_types::{RankedCandidate, Residency};

/// The first rule of the release's residency policy that holds on this machine, as the knowledge
/// base wrote it (spec F09, D-F09-95).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HeldRule {
    /// The rule's id.
    pub id: String,
    /// The slots it keeps loaded.
    pub resident: Vec<Slot>,
    /// The slots it loads on demand.
    pub on_demand: Vec<Slot>,
    /// Its idle time before an on-demand model is let go.
    pub idle_unload_s: Option<u64>,
}

/// The plan's residency (D-F09-95), and whether the fallback applied.
///
/// The rule restricted to `slots`: a slot it keeps loaded is resident, any other — one it loads
/// on demand, or one it does not list — on demand, the side that never holds memory nobody asked
/// for. With no rule, `text` is resident and every other slot on demand, with no idle time and no
/// rule's id. A single slot is always resident. Its plan has no budget for a cold load (D-F09-116).
pub fn residency_of(rule: Option<&HeldRule>, slots: &[String]) -> (Residency, bool) {
    if slots.len() <= 1 {
        return (Residency::default(), false);
    }
    let named = |held: &[Slot], slot: &str| held.iter().any(|kept| kept.as_str() == slot);
    let (resident, on_demand): (Vec<String>, Vec<String>) = match rule {
        Some(rule) => slots
            .iter()
            .cloned()
            .partition(|slot| named(&rule.resident, slot)),
        None => slots
            .iter()
            .cloned()
            .partition(|slot| slot == Slot::Text.as_str()),
    };
    (
        Residency {
            resident,
            on_demand,
            idle_unload_s: rule.and_then(|rule| rule.idle_unload_s),
            rule: rule.map(|rule| rule.id.clone()),
        },
        rule.is_none(),
    )
}

/// Whether the plan keeps `slot` loaded (D-F09-64): resident unless it is on demand.
pub fn is_resident(residency: &Residency, slot: &str) -> bool {
    !residency.on_demand.iter().any(|held| held == slot)
}

/// Which of the three groups of D-F09-96 a slot is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Group {
    /// A resident slot other than `text`.
    Resident,
    /// An on-demand slot other than `text`.
    OnDemand,
    /// `text`, ranked last: it takes whatever room it is given.
    Text,
}

/// The group of `slot` under `residency`.
pub fn group_of(residency: &Residency, slot: &str) -> Group {
    if slot == Slot::Text.as_str() {
        Group::Text
    } else if is_resident(residency, slot) {
        Group::Resident
    } else {
        Group::OnDemand
    }
}

/// The order the slots are ranked and decided in (D-F09-96, amending D-F09-8): resident slots
/// other than `text`, then on-demand ones, then `text`, each in the order the person gave
/// within its group. One slot is one group, and the order is what it was.
pub fn ranking_order(residency: &Residency, slots: &[String]) -> Vec<String> {
    let mut ordered: Vec<String> = slots.to_vec();
    // A stable sort keeps the person's order within a group.
    ordered.sort_by_key(|slot| group_of(residency, slot));
    ordered
}

/// What the ranking of `slot` is told the slots decided before it hold (D-F09-96's table):
///
/// | `slot` is | reserved |
/// |---|---|
/// | resident, not `text` | the claims of the resident slots before it |
/// | on demand, not `text` | the claims of every resident slot other than `text` |
/// | `text` | those claims; and, when `text` is resident, on each device the largest claim of any on-demand slot, so that any one of them can still be loaded beside it |
///
/// `claims` holds each decided slot's claim, by slot; a slot with no choice has none. Pure.
pub fn reserved_for(
    slot: &str,
    residency: &Residency,
    order: &[String],
    claims: &BTreeMap<String, MemoryClaim>,
) -> Vec<MemoryClaim> {
    let group = group_of(residency, slot);
    let before = order.iter().take_while(|held| held.as_str() != slot);
    let residents: Vec<MemoryClaim> = match group {
        Group::Resident => before
            .filter(|held| group_of(residency, held) == Group::Resident)
            .filter_map(|held| claims.get(held).cloned())
            .collect(),
        Group::OnDemand | Group::Text => order
            .iter()
            .filter(|held| group_of(residency, held) == Group::Resident)
            .filter_map(|held| claims.get(held).cloned())
            .collect(),
    };
    let mut reserved = residents;
    if group == Group::Text
        && is_resident(residency, slot)
        && let Some(largest) = largest_on_demand(residency, order, claims)
    {
        reserved.push(largest);
    }
    reserved
}

/// On each device, the largest claim of any on-demand slot other than `text`: the room a
/// resident `text` keeps free beside it (D-F09-96). `None`: no on-demand slot claims anything.
pub fn largest_on_demand(
    residency: &Residency,
    order: &[String],
    claims: &BTreeMap<String, MemoryClaim>,
) -> Option<MemoryClaim> {
    let mut largest: BTreeMap<String, ClaimedMemory> = BTreeMap::new();
    for held in order
        .iter()
        .filter(|held| group_of(residency, held) == Group::OnDemand)
    {
        for part in claims
            .get(held)
            .into_iter()
            .flat_map(|claim| claim.0.iter())
        {
            match largest.get_mut(&part.device) {
                Some(kept) if kept.bytes >= part.bytes => {}
                Some(kept) => *kept = part.clone(),
                None => {
                    largest.insert(part.device.clone(), part.clone());
                }
            }
        }
    }
    (!largest.is_empty()).then(|| MemoryClaim(largest.into_values().collect()))
}

/// The claim of a chosen candidate: what its plan holds on each device (F06, D-F06-27).
pub fn claim_of(ranked: &RankedCandidate) -> Option<MemoryClaim> {
    ranked.memory.claim()
}

/// The bytes `claims` hold on `device`.
pub fn bytes_on(claims: &[MemoryClaim], device: &str) -> u64 {
    claims
        .iter()
        .flat_map(|claim| claim.0.iter())
        .filter(|held| held.device == device)
        .map(|held| held.bytes)
        .fold(0, u64::saturating_add)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::RAM_DEVICE;
    use fire_types::kb::MemoryPool;

    fn slots(names: &[&str]) -> Vec<String> {
        names.iter().map(|name| (*name).to_owned()).collect()
    }

    fn medium() -> HeldRule {
        HeldRule {
            id: "medium".to_owned(),
            resident: vec![Slot::Text, Slot::Embeddings],
            on_demand: vec![Slot::Rerank, Slot::Stt, Slot::Tts, Slot::Image],
            idle_unload_s: Some(600),
        }
    }

    #[test]
    fn a_single_slot_needs_no_reload_budget_even_when_the_rule_would_unload_it() {
        // A-F09-90. The same applies to a release with no matching rule.
        let rule = medium();
        for name in ["stt", "tts", "image", "embeddings", "video", "rerank"] {
            for policy in [Some(&rule), None] {
                assert_eq!(
                    residency_of(policy, &slots(&[name])),
                    (Residency::default(), false),
                    "{name} with {policy:?}"
                );
            }
        }
    }

    fn claim(device: &str, bytes: u64) -> MemoryClaim {
        MemoryClaim(vec![ClaimedMemory {
            device: device.to_owned(),
            pool: MemoryPool::Ram,
            bytes,
            floor: None,
        }])
    }

    #[test]
    fn the_rule_that_holds_is_restricted_to_the_plans_slots_and_the_fallback_is_said() {
        // A-F09-55.
        let planned = slots(&["text", "embeddings", "stt", "video"]);
        let mut rule = medium();
        rule.on_demand.retain(|slot| *slot != Slot::Stt);
        let (residency, fallback) = residency_of(Some(&rule), &planned);
        assert!(!fallback);
        assert_eq!(residency.resident, slots(&["text", "embeddings"]));
        // `video` is not listed by the rule, `stt` was taken out of it: both on demand.
        assert_eq!(residency.on_demand, slots(&["stt", "video"]));
        assert_eq!(residency.rule.as_deref(), Some("medium"));
        assert_eq!(residency.idle_unload_s, Some(600));

        let (residency, fallback) = residency_of(None, &planned);
        assert!(fallback);
        assert_eq!(residency.resident, slots(&["text"]));
        assert_eq!(residency.on_demand, slots(&["embeddings", "stt", "video"]));
        assert_eq!((residency.rule, residency.idle_unload_s), (None, None));

        // A plan of text alone is written as it was (A-F09-54).
        assert_eq!(
            residency_of(Some(&medium()), &slots(&["text"])),
            (Residency::default(), false)
        );
        assert_eq!(
            residency_of(None, &slots(&["text"])),
            (Residency::default(), false)
        );
    }

    #[test]
    fn the_slots_are_ranked_in_three_groups_and_told_what_the_others_hold() {
        // A-F09-56.
        let planned = slots(&["text", "stt", "embeddings", "image", "rerank"]);
        let (residency, _) = residency_of(Some(&medium()), &planned);
        let order = ranking_order(&residency, &planned);
        assert_eq!(
            order,
            slots(&["embeddings", "stt", "image", "rerank", "text"])
        );
        let mut claims = BTreeMap::new();
        claims.insert("embeddings".to_owned(), claim(RAM_DEVICE, 1_000));
        claims.insert("stt".to_owned(), claim(RAM_DEVICE, 300));
        claims.insert("image".to_owned(), claim(RAM_DEVICE, 4_000));
        claims.insert("rerank".to_owned(), claim(RAM_DEVICE, 700));

        // The first resident slot is told nothing; an on-demand one, every resident one.
        assert_eq!(
            reserved_for("embeddings", &residency, &order, &claims),
            Vec::new()
        );
        let stt = reserved_for("stt", &residency, &order, &claims);
        assert_eq!(bytes_on(&stt, RAM_DEVICE), 1_000);
        let image = reserved_for("image", &residency, &order, &claims);
        assert_eq!(bytes_on(&image, RAM_DEVICE), 1_000);
        // A resident text keeps the largest on-demand claim free beside it.
        let text = reserved_for("text", &residency, &order, &claims);
        assert_eq!(bytes_on(&text, RAM_DEVICE), 1_000 + 4_000);

        // With text on demand, it is told only what the residents hold.
        let mut on_demand = residency.clone();
        on_demand.resident.retain(|slot| slot != "text");
        on_demand.on_demand.push("text".to_owned());
        let order = ranking_order(&on_demand, &planned);
        assert_eq!(order.last().map(String::as_str), Some("text"));
        let text = reserved_for("text", &on_demand, &order, &claims);
        assert_eq!(bytes_on(&text, RAM_DEVICE), 1_000);

        // One slot: one group, nothing reserved.
        let alone = slots(&["text"]);
        let (residency, _) = residency_of(None, &alone);
        assert_eq!(ranking_order(&residency, &alone), alone);
        assert_eq!(
            reserved_for("text", &residency, &alone, &BTreeMap::new()),
            Vec::new()
        );
    }
}
