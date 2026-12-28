// SPDX-License-Identifier: Apache-2.0
//! A refusal, said with its code and the field it is about.

use std::fmt;

use fire_types::ActionCode;
use serde::Serialize;

/// One reason a recipe, a variant, a parameter or a substitution is refused.
///
/// Every refusal of this crate is one of these: the code of spec F04 §3.3, the field it is
/// about, and a sentence. A caller shows the code's own sentence
/// ([`ActionCode::sentence`]) and may add the detail; it never has to parse the detail.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    /// Why it is refused.
    pub code: ActionCode,
    /// What it is about, as a dotted path into the recipe: `params.threads.range`,
    /// `variants.any.steps.unpack.dest`. For a refusal about the recipe as a whole: `recipe`.
    pub field: String,
    /// What was found there, in a sentence. It may name identifiers of the recipe and of the
    /// release; it never holds a path of this machine.
    pub detail: String,
}

impl Finding {
    pub(crate) fn new(
        code: ActionCode,
        field: impl Into<String>,
        detail: impl Into<String>,
    ) -> Self {
        Self {
            code,
            field: field.into(),
            detail: detail.into(),
        }
    }

    /// A refusal by Fire's own check of a recipe.
    pub(crate) fn invalid(field: impl Into<String>, detail: impl Into<String>) -> Self {
        Self::new(ActionCode::RecipeInvalid, field, detail)
    }
}

impl fmt::Display for Finding {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = serde_json::to_value(self.code)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        write!(f, "{code} at `{}`: {}", self.field, self.detail)
    }
}

impl std::error::Error for Finding {}

/// The word an enumeration member is written as in a file.
pub(crate) fn word<T: Serialize>(member: &T) -> String {
    serde_json::to_value(member)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}
