// SPDX-License-Identifier: Apache-2.0
//! `GET /fire/v1/brain`: the brains the knowledge base offers, and which one is chosen
//! (spec F12, D-F12-22).
//!
//! The document `fire brain list --json` prints — and since there is one place that writes it,
//! this is that place: the command calls [`list_from`] and [`machine_facts`] and prints what
//! comes back, so the resource and the command cannot come to disagree.
//!
//! Nothing here decides anything about a brain: the entries are the release's own catalogue read
//! through `fire-brain`'s reader, each minimum is judged by `fire-brain` against facts that come
//! out of the same adapter the class rules read the machine with, and the selection is the one
//! stored in the settings.
//!
//! A minimum is served twice over: as the sentence the catalogue's own type writes, and as its
//! terms — a fact, a comparison and a value each — so that a view can say it in its own words
//! and format a byte count itself. Saying it nicely is presentation and is not done here.

use std::path::Path;

use fire_brain::BrainKind;
use fire_brain::catalogue::{BrainCatalogue, Facts};
use fire_brain::knowledge::compiled;
use fire_brain::selection::BrainSelection;
use fire_brain::{KnowledgeError, Minimum};
use fire_kb::Kb;
use fire_probe::ProbeOptions;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::documents::machine::settings;
use crate::error::{ApiError, ErrorClass};
use crate::route::Reader;
use crate::view::ReadView;

/// The document of `GET /fire/v1/brain` and of `fire brain list --json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BrainList {
    /// Where the catalogue was read from, in words.
    pub source: String,
    /// The brain a person chose, as the settings store it (D-F12-96). Absent while they store
    /// none: Fire then plans with no brain until one is chosen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<BrainSelection>,
    /// The brains, in the order the knowledge base lists them.
    pub brains: Vec<BrainRow>,
    /// The brains this machine is below the minimum of. Absent when there is none, which is
    /// also what a machine nothing could be checked on looks like: an unchecked minimum is not
    /// a failed one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub below_minimum: Vec<String>,
}

/// One brain the knowledge base offers, as a card shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BrainRow {
    /// The knowledge base's identifier.
    pub id: String,
    /// Its name for a person.
    pub title: String,
    /// The knowledge base's own word for what it is.
    pub kind: String,
    /// Its licence, in words.
    pub licence: String,
    /// Whether the licence allows commercial use.
    pub commercial: bool,
    /// What it needs and what it limits, in words.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub limits: Option<String>,
    /// What a machine must be for it to be offered, as the catalogue's own sentence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum: Option<String>,
    /// The same minimum as its terms, every one of which must hold. Absent when there is no
    /// minimum, and when any part of it is one this version of Fire cannot judge: a list that
    /// left a part out would read as a smaller minimum than the catalogue states.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub minimum_terms: Option<Vec<MinimumTerm>>,
    /// Whether this machine meets that minimum. Absent when it could not be checked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub meets_minimum: Option<bool>,
    /// Whether Fire's evaluation recorded a result for it.
    pub evaluated: bool,
    /// The kind a choice of it is, as `POST /fire/v1/brain/selection` and `fire brain set` take
    /// it (D-F12-86). Absent for a word of the knowledge base this Fire does not map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<BrainKind>,
    /// What choosing it needs that a person must give. Absent: nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<BrainNeed>,
    /// With `needs: terminal`, the command that chooses it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
}

/// What choosing a brain needs that a person must give (D-F12-86).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BrainNeed {
    /// A sign-in to Ever, which the page can start (`POST /fire/v1/auth/device`).
    SignIn,
    /// A key of the person's own, which only the command line takes (Q-F12-15).
    Terminal,
}

/// What a choice of `kind` needs, and the command that makes it where the page cannot.
fn needs_of(kind: Option<BrainKind>) -> (Option<BrainNeed>, Option<String>) {
    match kind {
        Some(BrainKind::Ever) => (Some(BrainNeed::SignIn), None),
        Some(BrainKind::Byok) => (
            Some(BrainNeed::Terminal),
            Some("fire brain set byok".to_owned()),
        ),
        _ => (None, None),
    }
}

/// One term of a minimum: a fact of the machine, and what it must be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MinimumTerm {
    /// The fact, by the name the probe gives it: `memory.total_bytes`, `cpu.cores.logical`.
    /// The name says the unit where there is one.
    pub fact: String,
    /// How the fact is compared with the value.
    pub comparison: Comparison,
    /// The value, as the knowledge base wrote it: a number, a word or a flag.
    pub value: Value,
}

/// How a fact is compared with a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Comparison {
    /// The fact must equal the value.
    Equals,
    /// The fact must be the value or more.
    AtLeast,
    /// The fact must be the value or less.
    AtMost,
}

/// A minimum as its terms, or `None` when a part of it cannot be judged by this version.
fn terms_of(minimum: &Minimum) -> Option<Vec<MinimumTerm>> {
    match minimum {
        Minimum::All { all } => {
            let mut terms = Vec::new();
            for part in all {
                terms.extend(terms_of(part)?);
            }
            Some(terms)
        }
        Minimum::Term(term) => Some(
            [
                (Comparison::Equals, &term.eq),
                (Comparison::AtLeast, &term.gte),
                (Comparison::AtMost, &term.lte),
            ]
            .into_iter()
            .filter_map(|(comparison, value)| {
                value.as_ref().map(|value| MinimumTerm {
                    fact: term.fact.clone(),
                    comparison,
                    value: value.clone(),
                })
            })
            .collect(),
        ),
        Minimum::Unjudged(_) => None,
    }
}

/// The list, from a catalogue and what is known of this machine. The one place the document is
/// written: the resource and the command both call it.
pub fn list_from(
    catalogue: &BrainCatalogue,
    source: String,
    facts: &Facts,
    selected: Option<BrainSelection>,
) -> BrainList {
    let brains: Vec<BrainRow> = catalogue
        .brains
        .iter()
        .map(|entry| {
            let choice = entry.choice();
            let (needs, command) = needs_of(choice);
            BrainRow {
                id: entry.id.clone(),
                title: entry.title.clone(),
                kind: entry.kind.clone(),
                licence: entry.licence.summary(),
                commercial: entry.licence.allows_commercial(),
                limits: entry.limits.clone(),
                minimum: entry.minimum.as_ref().map(Minimum::summary),
                minimum_terms: entry.minimum.as_ref().and_then(terms_of),
                meets_minimum: entry.minimum.as_ref().and_then(|it| it.met_by(facts)),
                evaluated: entry.is_evaluated(),
                choice,
                needs,
                command,
            }
        })
        .collect();
    let below_minimum = brains
        .iter()
        .filter(|brain| brain.meets_minimum == Some(false))
        .map(|brain| brain.id.clone())
        .collect();
    BrainList {
        source,
        selected,
        brains,
        below_minimum,
    }
}

/// Builds the list from the release in the state root, the settings and a fast probe.
pub fn brain(view: &ReadView) -> Result<BrainList, ApiError> {
    let root = view.root();
    // The two sentences are the command's own, so that one failure reads the same from both.
    let kb = Kb::open(root).map_err(|error| {
        ApiError::of(
            ErrorClass::KbUnavailable,
            format!(
                "no knowledge base is available in {}: {error}; run `fire kb sync` first, or \
                 pass --kb-source <dir> to read a compiled one",
                root.display()
            ),
        )
    })?;
    let release = kb.release().map_err(|error| {
        ApiError::of(
            ErrorClass::KbNotSynced,
            format!(
                "no knowledge-base release has been accepted yet: {error}; run `fire kb sync` \
                 first, or pass --kb-source <dir> to read a compiled one"
            ),
        )
    })?;
    let source = format!("release {} of the knowledge base", release.release());

    // The release's typed index goes back through the shared reader of the compiled shape, so
    // that this server and the command cannot come to read a catalogue differently.
    let index = serde_json::to_value(release.brains()).map_err(|error| {
        ApiError::from(KnowledgeError::Malformed {
            what: "a compiled index of the release".to_owned(),
            reason: error.to_string(),
        })
    })?;
    let catalogue = BrainCatalogue::from_json(&compiled::brains(&index))?;

    let facts = machine_facts(root, &view.build().version, &catalogue);
    let selected = settings(root).and_then(|config| BrainSelection::chosen(&config));
    Ok(list_from(&catalogue, source, &facts, selected))
}

/// What this machine answers for the facts the catalogue's minimums read.
///
/// A fast probe: it measures nothing and writes nothing. The state root is named so the probe
/// can say which volume holds it: a local brain's minimum asks for room on that volume. Only the
/// facts a minimum names are carried over, through the adapter the class rules read the machine
/// with, so a minimum and a class rule can never see two different machines. A probe that fails,
/// or a fact it could not answer, leaves that fact out; the row then has no `meets_minimum`,
/// which is the truth.
pub fn machine_facts(root: &Path, version: &str, catalogue: &BrainCatalogue) -> Facts {
    let options = ProbeOptions::new(version).with_folders(Some(root.to_path_buf()), None);
    let Ok(profile) = fire_probe::probe(&options) else {
        return Facts::new();
    };
    profile_facts(&profile, catalogue)
}

/// Evaluate the catalogue against exactly the probe used for backend selection.
pub fn profile_facts(
    profile: &fire_types::profile::MachineProfile,
    catalogue: &BrainCatalogue,
) -> Facts {
    let known = fire_kb::profile_facts(profile);

    let mut facts = Facts::new();
    let wanted = catalogue
        .brains
        .iter()
        .filter_map(|entry| entry.minimum.as_ref())
        .flat_map(Minimum::facts);
    for name in wanted {
        let Ok(path) = name.parse::<fire_types::kb::FactPath>() else {
            continue;
        };
        if let Some(value) = fire_kb::Facts::fact(&known, &path).and_then(plain) {
            facts = facts.with(name, value);
        }
    }
    facts
}

/// A fact as the JSON a minimum compares against, or `None` for a list or an object, which no
/// term of a minimum can be compared with.
///
/// A whole number is written as one. The knowledge base writes `gte: 4`, not `4.0`, and an
/// equality between the two would otherwise fail on the spelling rather than on the value.
fn plain(value: fire_kb::FactValue) -> Option<Value> {
    match value {
        fire_kb::FactValue::Bool(found) => Some(Value::Bool(found)),
        fire_kb::FactValue::Text(found) => Some(Value::String(found)),
        fire_kb::FactValue::Number(found) => {
            let whole = found.fract() == 0.0 && (0.0..9_007_199_254_740_992.0).contains(&found);
            if whole {
                // Checked above: a non-negative whole number below 2^53, which a u64 holds exactly.
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
                let number = found as u64;
                Some(Value::from(number))
            } else {
                serde_json::Number::from_f64(found).map(Value::Number)
            }
        }
        fire_kb::FactValue::List(_) | fire_kb::FactValue::Present => None,
    }
}

/// The reader behind `GET /fire/v1/brain`.
pub(crate) struct BrainReader;

impl Reader for BrainReader {
    type Document = BrainList;

    fn read(&self, view: &ReadView) -> Result<BrainList, ApiError> {
        brain(view)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn minimum(document: Value) -> Minimum {
        serde_json::from_value(document).unwrap()
    }

    #[test]
    fn a_minimum_is_its_terms_each_a_fact_a_comparison_and_a_value() {
        let terms = terms_of(&minimum(json!({ "all": [
            { "fact": "memory.total_bytes", "gte": 8_589_934_592_u64 },
            { "fact": "cpu.cores.logical", "gte": 4 },
            { "fact": "network.online", "eq": true },
            { "fact": "cpu.load", "gte": 0, "lte": 1 },
        ] })))
        .unwrap();
        let shown: Vec<_> = terms
            .iter()
            .map(|term| (term.fact.as_str(), term.comparison, term.value.clone()))
            .collect();
        assert_eq!(
            shown,
            [
                (
                    "memory.total_bytes",
                    Comparison::AtLeast,
                    json!(8_589_934_592_u64)
                ),
                ("cpu.cores.logical", Comparison::AtLeast, json!(4)),
                ("network.online", Comparison::Equals, json!(true)),
                ("cpu.load", Comparison::AtLeast, json!(0)),
                ("cpu.load", Comparison::AtMost, json!(1)),
            ]
        );
        // The value is the knowledge base's number, not a sentence: units are the view's.
        let document = serde_json::to_value(&terms[0]).unwrap();
        assert_eq!(
            document,
            json!({ "fact": "memory.total_bytes", "comparison": "at_least", "value": 8_589_934_592_u64 })
        );
    }

    #[test]
    fn a_minimum_with_a_part_that_cannot_be_judged_has_no_terms_rather_than_fewer() {
        let partly = minimum(json!({ "all": [
            { "fact": "memory.total_bytes", "gte": 1 },
            { "any": [{ "fact": "gpu.present", "eq": true }] },
        ] }));
        assert_eq!(terms_of(&partly), None);
    }
}
