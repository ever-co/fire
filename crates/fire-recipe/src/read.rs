// SPDX-License-Identifier: Apache-2.0
//! The one door from `index/recipes.json` to a [`Recipe`] (spec F04, D-F04-5).
//!
//! F03 carries a recipe as an open object, because the shape is this spec's. Nothing else in
//! the workspace reads that object: a caller that wants a step, a parameter or a variant asks
//! [`read`], and gets the type that follows the signed schema field for field — or a refusal.

use fire_types::ActionCode;
use fire_types::kb::RecipeEntry;
use fire_types::recipe::{Recipe, ShapeError, Value as Written};
use serde_json::Value;

use crate::finding::Finding;

/// Reads the recipe an index entry carries.
///
/// A recipe that does not fit the schema — an unknown field, a missing required one, an
/// unknown enumeration member, a path that is not one — is refused with `RECIPE_INVALID`. An
/// argument or an environment value that mixes text and a reference is refused with
/// `ARG_MIXED_TEMPLATE` and the place it stands (D-F04-13): the type cannot hold a mixture, so
/// it is found here and not later.
pub fn read(entry: &RecipeEntry) -> Result<Recipe, Finding> {
    let document = Value::Object(
        entry
            .recipe
            .iter()
            .map(|(key, value)| (key.clone(), value.clone()))
            .collect(),
    );
    serde_json::from_value::<Recipe>(document.clone()).map_err(|error| {
        mixed(&document, "recipe").unwrap_or_else(|| Finding::invalid("recipe", error.to_string()))
    })
}

/// The first argument or environment value under `value` that mixes text and a reference.
fn mixed(value: &Value, at: &str) -> Option<Finding> {
    let refused = |field: String, text: &str| {
        Finding::new(
            ActionCode::ArgMixedTemplate,
            field,
            format!("`{text}` is neither a literal nor exactly one reference"),
        )
    };
    match value {
        Value::Object(fields) => fields.iter().find_map(|(key, inner)| {
            let here = format!("{at}.{key}");
            match (key.as_str(), inner) {
                ("args", Value::Array(items)) => {
                    items.iter().enumerate().find_map(|(position, item)| {
                        let field = format!("{here}.{position}");
                        match item {
                            Value::String(text) => is_mixed(text).then(|| refused(field, text)),
                            // A conditional element adds a literal or one whole reference
                            // (D-F04-105), never the two mixed.
                            Value::Object(conditional) => conditional
                                .get("then")
                                .and_then(Value::as_str)
                                .filter(|text| is_mixed(text))
                                .map(|text| refused(format!("{field}.then"), text)),
                            _ => None,
                        }
                    })
                }
                ("env", Value::Object(names)) => names.iter().find_map(|(name, item)| {
                    item.as_str()
                        .filter(|text| is_mixed(text))
                        .map(|text| refused(format!("{here}.{name}"), text))
                }),
                _ => mixed(inner, &here),
            }
        }),
        Value::Array(items) => items
            .iter()
            .enumerate()
            .find_map(|(position, item)| mixed(item, &format!("{at}.{position}"))),
        _ => None,
    }
}

fn is_mixed(text: &str) -> bool {
    matches!(text.parse::<Written>(), Err(ShapeError::MixedTemplate(_)))
}
