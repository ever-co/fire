// SPDX-License-Identifier: Apache-2.0
//! What Fire may ask of one model (spec F07, D-F07-13).
//!
//! Three flags per provider and model, read from the knowledge base's capability table. They
//! decide how a request is **built**; they decide nothing about whether the answer is trusted,
//! because Fire validates every answer regardless (D-F07-6). A model with no record gets the safe
//! combination, which is what an unknown model deserves.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::knowledge::KnowledgeError;

/// What one model of one provider costs, as the knowledge base records it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Price {
    /// Millionths of a unit of currency per thousand prompt tokens.
    pub input_micros_per_1k: u64,
    /// Millionths of a unit of currency per thousand completion tokens.
    pub output_micros_per_1k: u64,
}

/// Where a capability record came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CapabilitySource {
    /// The knowledge base carries a record for this model.
    Record,
    /// It does not, so the safe combination is used.
    SafeDefault,
}

/// What a request to one model may contain.
// Four independent flags of the knowledge base's record, each read by its name.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Capability {
    /// The provider enforces the action schema while decoding.
    pub supports_strict: bool,
    /// A tool call can be required, or one named.
    pub supports_forced_tool: bool,
    /// Temperature, top-p and top-k are accepted at all.
    pub accepts_sampling_params: bool,
    /// The decoder holds a schema of alternatives, one branch per action, so the action schema
    /// is sent in its branched form (D-F07-25). False unless a record says so.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub supports_alternatives: bool,
    /// What a call costs, when the knowledge base says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price: Option<Price>,
    /// Whether this is a record or the safe combination.
    pub source: CapabilitySource,
}

impl Capability {
    /// What an unknown model gets: automatic tool choice, a strict schema where the provider
    /// offers one, and no sampling parameters.
    pub const fn safe_default() -> Self {
        Self {
            supports_strict: true,
            supports_forced_tool: false,
            accepts_sampling_params: false,
            supports_alternatives: false,
            price: None,
            source: CapabilitySource::SafeDefault,
        }
    }

    /// The local sidecar's: it constrains decoding to the schema, alternatives included (its
    /// converter turns one branch per action into a grammar, D-F07-25), has no tool-choice
    /// setting Fire uses, and takes sampling parameters. It costs nothing.
    pub const fn local_sidecar() -> Self {
        Self {
            supports_strict: true,
            supports_forced_tool: false,
            accepts_sampling_params: true,
            supports_alternatives: true,
            price: None,
            source: CapabilitySource::Record,
        }
    }

    /// The one that answers without a model at all.
    pub const fn none() -> Self {
        Self {
            supports_strict: true,
            supports_forced_tool: false,
            accepts_sampling_params: false,
            supports_alternatives: false,
            price: None,
            source: CapabilitySource::Record,
        }
    }
}

impl Default for Capability {
    fn default() -> Self {
        Self::safe_default()
    }
}

/// The capability table, by provider and model.
#[derive(Debug, Clone, Default)]
pub struct CapabilityTable {
    providers: BTreeMap<String, BTreeMap<String, Capability>>,
}

/// A provider's short name: `provider.openai` and `openai` both find the same row.
fn short(id: &str) -> &str {
    id.rsplit('.').next().unwrap_or(id)
}

impl CapabilityTable {
    /// An empty table: every model then gets the safe combination.
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads the knowledge base's compiled capability table.
    pub fn from_json(value: &Value) -> Result<Self, KnowledgeError> {
        let malformed = |reason: &str| KnowledgeError::Malformed {
            what: "providers/capabilities.json".to_owned(),
            reason: reason.to_owned(),
        };
        let Some(rows) = value.get("providers").and_then(Value::as_array) else {
            return Err(malformed("no `providers` array"));
        };
        let mut providers: BTreeMap<String, BTreeMap<String, Capability>> = BTreeMap::new();
        for row in rows {
            let Some(id) = row.get("id").and_then(Value::as_str) else {
                return Err(malformed("a provider without an `id`"));
            };
            let mut models = BTreeMap::new();
            for model in row
                .get("models")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or_default()
            {
                let Some(name) = model.get("model").and_then(Value::as_str) else {
                    return Err(malformed("a model without a `model` name"));
                };
                let flag = |field: &str| model.get(field).and_then(Value::as_bool);
                let price = model.get("price").and_then(|price| {
                    Some(Price {
                        input_micros_per_1k: price.get("input_micros_per_1k")?.as_u64()?,
                        output_micros_per_1k: price.get("output_micros_per_1k")?.as_u64()?,
                    })
                });
                let safe = Capability::safe_default();
                models.insert(
                    name.to_lowercase(),
                    Capability {
                        supports_strict: flag("supports_strict").unwrap_or(safe.supports_strict),
                        supports_forced_tool: flag("supports_forced_tool")
                            .unwrap_or(safe.supports_forced_tool),
                        accepts_sampling_params: flag("accepts_sampling_params")
                            .unwrap_or(safe.accepts_sampling_params),
                        supports_alternatives: flag("supports_alternatives")
                            .unwrap_or(safe.supports_alternatives),
                        price,
                        source: CapabilitySource::Record,
                    },
                );
            }
            providers.insert(short(id).to_lowercase(), models);
        }
        Ok(Self { providers })
    }

    /// What may be asked of this model. A model with no record gets the safe combination.
    pub fn get(&self, provider: &str, model: &str) -> Capability {
        self.providers
            .get(short(provider).to_lowercase().as_str())
            .and_then(|models| models.get(model.to_lowercase().as_str()))
            .copied()
            .unwrap_or_else(Capability::safe_default)
    }

    /// The providers the table knows, by their short names.
    pub fn provider_names(&self) -> Vec<&str> {
        self.providers.keys().map(String::as_str).collect()
    }

    /// The models the table knows for one provider.
    pub fn models(&self, provider: &str) -> Vec<&str> {
        self.providers
            .get(short(provider).to_lowercase().as_str())
            .map(|models| models.keys().map(String::as_str).collect())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn table() -> CapabilityTable {
        CapabilityTable::from_json(&json!({
            "providers": [
                {
                    "id": "provider.one",
                    "models": [
                        { "model": "Model-A", "supports_strict": true,
                          "supports_forced_tool": true, "accepts_sampling_params": true },
                        { "model": "model-b", "supports_strict": true,
                          "supports_forced_tool": false, "accepts_sampling_params": false }
                    ]
                }
            ]
        }))
        .unwrap()
    }

    #[test]
    fn a_record_is_read_as_data() {
        let table = table();
        let first = table.get("provider.one", "model-a");
        assert!(first.supports_forced_tool);
        assert!(first.accepts_sampling_params);
        assert_eq!(first.source, CapabilitySource::Record);

        let second = table.get("one", "MODEL-B");
        assert!(!second.supports_forced_tool);
        assert!(!second.accepts_sampling_params);
    }

    #[test]
    fn a_model_with_no_record_gets_the_safe_combination() {
        let table = table();
        let unknown = table.get("provider.one", "model-not-listed");
        assert_eq!(unknown, Capability::safe_default());
        assert_eq!(unknown.source, CapabilitySource::SafeDefault);
        assert!(!unknown.supports_forced_tool, "never force a tool blindly");
        assert!(
            !unknown.accepts_sampling_params,
            "never send sampling parameters blindly"
        );
        assert_eq!(CapabilityTable::new().get("whoever", "whatever"), unknown);
    }

    #[test]
    fn only_the_local_sidecar_and_a_record_that_says_so_hold_alternatives() {
        // D-F07-25: the branched schema goes where the decoder is known to hold it.
        assert!(Capability::local_sidecar().supports_alternatives);
        assert!(!Capability::safe_default().supports_alternatives);
        assert!(!Capability::none().supports_alternatives);
        assert!(!table().get("one", "model-a").supports_alternatives);
        let stated = CapabilityTable::from_json(&json!({
            "providers": [{ "id": "p", "models": [
                { "model": "m", "supports_strict": true, "supports_alternatives": true }
            ] }]
        }))
        .unwrap();
        assert!(stated.get("p", "m").supports_alternatives);
        // An unstated flag is not written, so a record from before it reads as it did.
        let written = serde_json::to_value(Capability::safe_default()).unwrap();
        assert!(written.get("supports_alternatives").is_none());
    }

    #[test]
    fn a_damaged_table_is_refused() {
        assert!(CapabilityTable::from_json(&json!({})).is_err());
        assert!(CapabilityTable::from_json(&json!({ "providers": [{}] })).is_err());
        assert!(
            CapabilityTable::from_json(&json!({ "providers": [{ "id": "p", "models": [{}] }] }))
                .is_err()
        );
    }

    #[test]
    fn the_table_lists_what_it_knows() {
        let table = table();
        assert_eq!(table.provider_names(), ["one"]);
        assert_eq!(table.models("one"), ["model-a", "model-b"]);
        assert_eq!(table.models("absent"), Vec::<&str>::new());
    }

    #[test]
    fn a_price_is_read_when_the_knowledge_base_carries_one() {
        let table = CapabilityTable::from_json(&json!({
            "providers": [{
                "id": "provider.one",
                "models": [{
                    "model": "paid",
                    "supports_strict": true,
                    "supports_forced_tool": true,
                    "accepts_sampling_params": true,
                    "price": { "input_micros_per_1k": 50, "output_micros_per_1k": 400 }
                }]
            }]
        }))
        .unwrap();
        assert_eq!(
            table.get("one", "paid").price,
            Some(Price {
                input_micros_per_1k: 50,
                output_micros_per_1k: 400
            })
        );
        assert_eq!(table.get("one", "unpriced").price, None);
    }
}
