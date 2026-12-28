// SPDX-License-Identifier: Apache-2.0
//! The brain catalogue, read as data (spec F07, D-F07-4).
//!
//! Which brains Fire offers, what each one's licence allows, what machine it needs, how much
//! thinking it is allowed and whether it passed Fire's own evaluation — all knowledge-base data.
//! This module types it and refuses to invent any of it: a catalogue that is missing is an error,
//! never an empty list with a built-in default underneath.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::knowledge::{KnowledgeError, KnowledgeSource};

/// What a brain's licence allows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Licence {
    /// The licence's identifier, where it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spdx: Option<String>,
    /// The licence in words, where it has no identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<String>,
    /// Where the licence can be read, where the knowledge base gives an address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Whether commercial use is allowed.
    #[serde(default)]
    pub commercial: Commercial,
    /// What else it restricts, as the knowledge base words it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restricted: Option<String>,
    /// Whether the licence reaches Fire itself, or stops at a process boundary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary: Option<String>,
}

/// Whether a licence allows commercial use.
///
/// The knowledge base's schema makes this one of three words, not a yes-or-no: a licence that
/// allows commercial use only up to a revenue line, or only for some uses, is `limited`, and a
/// brain card has to be able to say so rather than round it to one of the other two.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Commercial {
    /// Commercial use is allowed.
    Yes,
    /// Commercial use is not allowed.
    No,
    /// Commercial use is allowed under conditions the licence states.
    Limited,
    /// The knowledge base did not say.
    #[default]
    #[serde(other)]
    Unstated,
}

impl Licence {
    /// The licence in one phrase, for a brain card.
    pub fn summary(&self) -> String {
        match (&self.spdx, &self.custom) {
            (Some(spdx), _) => spdx.clone(),
            (None, Some(custom)) => custom.clone(),
            (None, None) => "not stated".to_owned(),
        }
    }

    /// Whether this brain may be offered to a machine marked as commercial.
    ///
    /// `limited` counts as allowed, because the condition is the user's to meet and the card
    /// states it; what must never be offered is a licence that says no, or one that says nothing,
    /// since an unstated licence is not permission.
    pub const fn allows_commercial(&self) -> bool {
        matches!(self.commercial, Commercial::Yes | Commercial::Limited)
    }

    /// How the licence answers commercial use, for a card that shows the condition.
    pub const fn commercial(&self) -> Commercial {
        self.commercial
    }
}

/// What a machine must be for a brain to be offered (spec F07, Q-F07-13).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Minimum {
    /// Every term must hold. This is the shape the catalogue uses for a local brain, whose
    /// minimum is a machine's memory, its cores and the room left on its state volume together.
    All {
        /// The terms.
        all: Vec<Minimum>,
    },
    /// One fact against one value.
    Term(Term),
    /// A predicate this version cannot judge.
    ///
    /// The knowledge base's `minimum` is a full predicate, and this type understands the part of
    /// that language the catalogue uses today. Anything else is kept rather than refused, so a
    /// knowledge base that starts using more of the language makes a brain card say "not judged"
    /// instead of making `fire brain list` fail altogether.
    Unjudged(Value),
}

/// One term of a minimum: a fact, and what it must be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Term {
    /// The fact the probe reads.
    pub fact: String,
    /// The value it must equal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eq: Option<Value>,
    /// The value it must be at least.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gte: Option<Value>,
    /// The value it must be at most.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lte: Option<Value>,
}

/// The facts a caller knows about this machine, by name.
///
/// The probe (F02) fills this. Evaluating a knowledge-base predicate in general is F03's work;
/// what is here covers the three comparisons a brain's minimum uses and refuses to guess at
/// anything else.
#[derive(Debug, Clone, Default)]
pub struct Facts(BTreeMap<String, Value>);

impl Facts {
    /// Nothing is known about this machine.
    pub fn new() -> Self {
        Self::default()
    }

    /// Records one fact.
    #[must_use]
    pub fn with(mut self, name: &str, value: Value) -> Self {
        self.0.insert(name.to_owned(), value);
        self
    }

    /// One fact, if it is known.
    pub fn get(&self, name: &str) -> Option<&Value> {
        self.0.get(name)
    }
}

impl Minimum {
    /// Whether this machine meets the minimum. `None` means it cannot be judged — a fact is not
    /// known yet, or the predicate uses more of the language than this version reads — which a
    /// brain card shows as "not checked" rather than as a yes or a no.
    ///
    /// A machine that fails one term of an `all` fails the whole minimum, even when another term
    /// is unknown: one answered "no" settles it, and waiting for the rest would offer a brain the
    /// machine demonstrably cannot run.
    pub fn met_by(&self, facts: &Facts) -> Option<bool> {
        match self {
            Self::Term(term) => term.met_by(facts),
            Self::All { all } => {
                let mut verdict = Some(true);
                for term in all {
                    match term.met_by(facts) {
                        Some(false) => return Some(false),
                        Some(true) => {}
                        None => verdict = None,
                    }
                }
                verdict
            }
            Self::Unjudged(_) => None,
        }
    }

    /// The facts this minimum reads, so a caller can ask the machine for exactly those.
    ///
    /// A predicate this version cannot judge names none: there is nothing to look up for a
    /// condition that will be reported as not judged whatever the machine says.
    pub fn facts(&self) -> Vec<&str> {
        match self {
            Self::Term(term) => vec![term.fact.as_str()],
            Self::All { all } => all.iter().flat_map(Self::facts).collect(),
            Self::Unjudged(_) => Vec::new(),
        }
    }

    /// The minimum in one phrase.
    pub fn summary(&self) -> String {
        match self {
            Self::Term(term) => term.summary(),
            Self::All { all } => all
                .iter()
                .map(Self::summary)
                .collect::<Vec<_>>()
                .join(" and "),
            Self::Unjudged(_) => "a condition this version cannot read".to_owned(),
        }
    }
}

impl Term {
    /// Whether this machine meets the term, or `None` when the fact is not known.
    pub fn met_by(&self, facts: &Facts) -> Option<bool> {
        let found = facts.get(&self.fact)?;
        if let Some(wanted) = &self.eq {
            return Some(found == wanted);
        }
        let number = found.as_f64()?;
        if let Some(wanted) = &self.gte {
            return Some(number >= wanted.as_f64()?);
        }
        if let Some(wanted) = &self.lte {
            return Some(number <= wanted.as_f64()?);
        }
        None
    }

    /// The term in one phrase.
    pub fn summary(&self) -> String {
        let (word, value) = match (&self.eq, &self.gte, &self.lte) {
            (Some(value), _, _) => ("is", value),
            (_, Some(value), _) => ("at least", value),
            (_, _, Some(value)) => ("at most", value),
            _ => return self.fact.clone(),
        };
        format!("{} {word} {value}", self.fact)
    }
}

/// What Fire's own evaluation found for a brain, for one schema major.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Eval {
    /// Which schema major it was run for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kb_schema: Option<u32>,
    /// What it found. `None` means the brain has not been through the harness.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<Value>,
}

/// The knowledge base's id of the hosted gateway's brain: the id that gateway's adapter reports as
/// its own (`cloud::compatible`), and — for a release whose entries do not state `reach` — the one
/// `cloud` entry a choice of which is `ever` (spec F07, D-F07-23, D-F07-24).
pub const EVER_BRAIN_ID: &str = "brain.ever-api";

/// One brain the knowledge base offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrainEntry {
    /// The knowledge base's identifier.
    pub id: String,
    /// Its name for a person.
    #[serde(default)]
    pub title: String,
    /// The knowledge base's own word for what it is (`local`, `cloud`, …). Fire's four kinds are
    /// its own vocabulary, and the two are mapped, never assumed to match.
    #[serde(default)]
    pub kind: String,
    /// How a choice of it is reached, as the knowledge base states it (`local`, `ever`, `byok`;
    /// spec F07, D-F07-24). Absent in a release from before the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reach: Option<String>,
    /// What its licence allows.
    #[serde(default)]
    pub licence: Licence,
    /// What it needs and what it limits, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<String>,
    /// What a machine must be for it to be offered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum: Option<Minimum>,
    /// How many thinking tokens it is allowed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking_budget: Option<u32>,
    /// The model that serves it, when the knowledge base names one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// The languages its free text may be shown in (spec F07, D-F07-21).
    #[serde(default)]
    pub languages: Vec<String>,
    /// What Fire's evaluation found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eval: Option<Eval>,
    /// Anything the knowledge base added that this Fire does not know about yet.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl BrainEntry {
    /// The kind a choice of this brain is.
    ///
    /// The entry's `reach` first (spec F07, D-F07-24): `local`, `ever` and `byok` are the three
    /// choices, and a word this Fire does not know is no choice — a new way of reaching a brain is
    /// not a guess at an old one. Without `reach` (a release from before it), the map of D-F07-23:
    /// the knowledge base's `local` is `local`; its `cloud` is `ever` for the hosted gateway's brain
    /// and `byok` for any other; a word this Fire does not know is no choice.
    pub fn choice(&self) -> Option<crate::BrainKind> {
        if let Some(reach) = &self.reach {
            return match reach.as_str() {
                "local" => Some(crate::BrainKind::Local),
                "ever" => Some(crate::BrainKind::Ever),
                "byok" => Some(crate::BrainKind::Byok),
                _ => None,
            };
        }
        match self.kind.as_str() {
            "local" => Some(crate::BrainKind::Local),
            "cloud" if self.id == EVER_BRAIN_ID => Some(crate::BrainKind::Ever),
            "cloud" => Some(crate::BrainKind::Byok),
            _ => None,
        }
    }

    /// Whether Fire's evaluation recorded a result for this brain.
    pub fn is_evaluated(&self) -> bool {
        self.eval
            .as_ref()
            .is_some_and(|eval| eval.result.is_some() && eval.result != Some(Value::Null))
    }

    /// Whether this machine meets its minimum, when the facts are known.
    pub fn meets(&self, facts: &Facts) -> Option<bool> {
        match &self.minimum {
            Some(minimum) => minimum.met_by(facts),
            // No minimum stated is not the same as "any machine will do", but it is the closest
            // thing the catalogue says, and nothing here invents one.
            None => Some(true),
        }
    }
}

/// Every brain the knowledge base offers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrainCatalogue {
    /// The entries, in the order the knowledge base lists them.
    pub brains: Vec<BrainEntry>,
    /// When the catalogue was last reviewed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reviewed: Option<String>,
}

impl BrainCatalogue {
    /// Types a compiled catalogue.
    pub fn from_json(value: &Value) -> Result<Self, KnowledgeError> {
        serde_json::from_value(value.clone()).map_err(|error| KnowledgeError::Malformed {
            what: "brains/catalogue.json".to_owned(),
            reason: error.to_string(),
        })
    }

    /// Reads the catalogue from a knowledge source.
    pub fn read(source: &dyn KnowledgeSource) -> Result<Self, KnowledgeError> {
        Self::from_json(&source.brains()?)
    }

    /// One entry by its identifier.
    pub fn get(&self, id: &str) -> Option<&BrainEntry> {
        self.brains.iter().find(|entry| entry.id == id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn catalogue() -> BrainCatalogue {
        BrainCatalogue::from_json(&json!({
            "brains": [
                {
                    "id": "brain.hosted",
                    "title": "A hosted brain",
                    "kind": "cloud",
                    "licence": { "custom": "service terms", "commercial": "yes", "restricted": "none" },
                    "limits": "needs a network",
                    "minimum": { "fact": "network.online", "eq": true },
                    "thinking_budget": null,
                    "eval": { "kb_schema": 1, "result": null }
                },
                {
                    "id": "brain.on-machine",
                    "title": "A local brain",
                    "kind": "local",
                    "licence": { "spdx": "Apache-2.0", "commercial": "yes" },
                    "minimum": { "fact": "memory.free_gib", "gte": 4 },
                    "something_new": "a field this Fire does not know"
                }
            ],
            "reviewed": "2026-11-13"
        }))
        .unwrap()
    }

    #[test]
    fn the_catalogue_is_read_as_data() {
        let catalogue = catalogue();
        assert_eq!(catalogue.brains.len(), 2);
        assert_eq!(catalogue.reviewed.as_deref(), Some("2026-11-13"));
        let hosted = catalogue.get("brain.hosted").unwrap();
        assert_eq!(hosted.licence.summary(), "service terms");
        assert!(hosted.licence.allows_commercial());
        assert_eq!(hosted.limits.as_deref(), Some("needs a network"));
        assert!(catalogue.get("brain.invented").is_none());
    }

    #[test]
    fn a_field_this_fire_does_not_know_is_kept_and_not_an_error() {
        let catalogue = catalogue();
        let local = catalogue.get("brain.on-machine").unwrap();
        assert_eq!(
            local.extra.get("something_new"),
            Some(&json!("a field this Fire does not know"))
        );
        assert_eq!(local.licence.summary(), "Apache-2.0");
    }

    #[test]
    fn a_brain_with_no_evaluation_says_so() {
        assert!(!catalogue().get("brain.hosted").unwrap().is_evaluated());
        assert!(!catalogue().get("brain.on-machine").unwrap().is_evaluated());
    }

    #[test]
    fn the_minimum_is_checked_against_the_facts_and_otherwise_unknown() {
        let catalogue = catalogue();
        let local = catalogue.get("brain.on-machine").unwrap();
        assert_eq!(local.meets(&Facts::new()), None, "no facts, no answer");
        assert_eq!(
            local.meets(&Facts::new().with("memory.free_gib", json!(8))),
            Some(true)
        );
        assert_eq!(
            local.meets(&Facts::new().with("memory.free_gib", json!(2))),
            Some(false)
        );

        let hosted = catalogue.get("brain.hosted").unwrap();
        assert_eq!(
            hosted.meets(&Facts::new().with("network.online", json!(false))),
            Some(false)
        );
        assert_eq!(
            hosted.minimum.as_ref().unwrap().summary(),
            "network.online is true"
        );
        assert_eq!(
            local.minimum.as_ref().unwrap().summary(),
            "memory.free_gib at least 4"
        );
    }

    #[test]
    fn a_missing_catalogue_is_an_error_and_never_an_empty_list() {
        use crate::knowledge::StaticSource;
        let source = StaticSource::new();
        assert!(matches!(
            BrainCatalogue::read(&source),
            Err(KnowledgeError::Missing { .. })
        ));
        assert!(BrainCatalogue::from_json(&json!({ "brains": "not a list" })).is_err());
    }

    #[test]
    fn the_knowledge_bases_word_is_mapped_to_the_kind_a_choice_is() {
        let entry = |id: &str, kind: &str| BrainEntry {
            id: id.to_owned(),
            kind: kind.to_owned(),
            ..catalogue().brains[0].clone()
        };
        assert_eq!(
            entry("brain.small", "local").choice(),
            Some(crate::BrainKind::Local)
        );
        assert_eq!(
            entry(EVER_BRAIN_ID, "cloud").choice(),
            Some(crate::BrainKind::Ever)
        );
        assert_eq!(
            entry("brain.own-key", "cloud").choice(),
            Some(crate::BrainKind::Byok)
        );
        assert_eq!(entry("brain.odd", "somewhere-else").choice(), None);
    }

    /// Spec F07 A-F07-21 (D-F07-24): the entry's `reach` is read first, and wins over the id.
    #[test]
    fn how_a_brain_is_reached_is_read_first_and_wins_over_the_id() {
        let entry = |id: &str, kind: &str, reach: &str| BrainEntry {
            id: id.to_owned(),
            kind: kind.to_owned(),
            reach: Some(reach.to_owned()),
            ..catalogue().brains[0].clone()
        };
        assert_eq!(
            entry("brain.small", "local", "local").choice(),
            Some(crate::BrainKind::Local)
        );
        assert_eq!(
            entry("brain.hosted-elsewhere", "cloud", "ever").choice(),
            Some(crate::BrainKind::Ever)
        );
        assert_eq!(
            entry("brain.own-key", "cloud", "byok").choice(),
            Some(crate::BrainKind::Byok)
        );
        // The gateway's id does not decide: the entry says how it is reached.
        assert_eq!(
            entry(EVER_BRAIN_ID, "cloud", "byok").choice(),
            Some(crate::BrainKind::Byok)
        );
        // A way of reaching a brain this Fire does not know is no choice, not the old map's.
        assert_eq!(entry(EVER_BRAIN_ID, "cloud", "managed").choice(), None);
        assert_eq!(entry("brain.small", "local", "elsewhere").choice(), None);
    }

    #[test]
    fn the_field_is_read_from_the_catalogue_and_written_back_as_it_came() {
        let catalogue = BrainCatalogue::from_json(&json!({
            "brains": [
                { "id": "brain.hosted", "kind": "cloud", "reach": "ever" },
                { "id": "brain.before", "kind": "cloud" }
            ]
        }))
        .unwrap();
        let hosted = catalogue.get("brain.hosted").unwrap();
        assert_eq!(hosted.reach.as_deref(), Some("ever"));
        assert!(hosted.extra.is_empty(), "{:?}", hosted.extra);
        assert_eq!(hosted.choice(), Some(crate::BrainKind::Ever));
        let before = catalogue.get("brain.before").unwrap();
        assert_eq!(before.reach, None);
        assert_eq!(before.choice(), Some(crate::BrainKind::Byok));
        let written = serde_json::to_value(&catalogue).unwrap();
        assert_eq!(written["brains"][0]["reach"], "ever");
        assert!(written["brains"][1].get("reach").is_none(), "{written}");
    }
}
