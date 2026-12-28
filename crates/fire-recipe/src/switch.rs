// SPDX-License-Identifier: Apache-2.0
//! `switch_variant` without a new review (spec F04, D-F04-89, D-F04-133).
//!
//! A selected variant may declare, for a step that fails, an alternative that switches to
//! another variant of the same recipe. Nothing is switched to that the person was not shown, so
//! every such alternative that holds on this machine is resolved when the plan is made — with
//! the same values, by the same `select` rules for that one variant and the same `resolve` — and
//! the review lists it with its actions. One that cannot be listed says why, and a run that
//! chooses it goes back to its review, as in M3.

use fire_kb::{Context, Release, evaluate};
use fire_types::action::Action;
use fire_types::recipe::{AltDo, Recipe, RecipeVariant};

use crate::params::Sources;
use crate::resolve::resolve;
use crate::select::{Capabilities, select_variant};

/// One variant a failed step may switch to, resolved.
#[derive(Debug, Clone, PartialEq)]
pub struct Switch {
    /// The id of the step whose failure it follows.
    pub step: String,
    /// The id of the declared alternative.
    pub alt: String,
    /// The variant it switches to.
    pub variant: String,
    /// Its actions, numbered from the number that was asked for.
    pub actions: Vec<Action>,
}

/// A declared `switch_variant` alternative that is not listed, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotListed {
    /// The id of the step whose failure it follows.
    pub step: String,
    /// The id of the declared alternative.
    pub alt: String,
    /// Why, in a sentence.
    pub why: String,
}

/// Every `switch_variant` alternative of `selected` — the variant `recipe` was resolved for —
/// whose condition holds on this machine, each resolved into its own list numbered from
/// `first`, or why it is not listed (D-F04-133):
///
/// - its `to` names no variant of this recipe — another recipe, which only a new review may
///   switch to — or names the variant that failed;
/// - that variant does not apply here, holds a step this build does not carry out, or is of a
///   class above what `build` may reach — the grant;
/// - it does not resolve with the same values.
///
/// The order is the variant's: its steps by id, then each step's alternatives as declared.
pub fn switches(
    recipe: &Recipe,
    selected: &RecipeVariant,
    sources: &Sources<'_>,
    release: &Release,
    build: &Capabilities,
    first: u32,
) -> (Vec<Switch>, Vec<NotListed>) {
    let mut listed = Vec::new();
    let mut left = Vec::new();
    for (step, declared) in &selected.on_failure {
        for alternative in declared {
            if alternative.action != AltDo::SwitchVariant {
                continue;
            }
            // A condition over a fact that is not known is not true (D-F04-29).
            let holds = alternative
                .when
                .as_ref()
                .is_none_or(|when| evaluate(when, sources.facts, &Context::default()).holds());
            if !holds {
                continue;
            }
            let not_listed = |why: String| NotListed {
                step: step.clone(),
                alt: alternative.alt.clone(),
                why,
            };
            let Some(to) = alternative.to.as_deref() else {
                left.push(not_listed("it names no variant to switch to".to_owned()));
                continue;
            };
            if to == selected.id {
                left.push(not_listed(format!(
                    "it names the variant `{to}` that failed"
                )));
                continue;
            }
            if !recipe.variants.iter().any(|variant| variant.id == to) {
                left.push(not_listed(format!(
                    "`{to}` is no variant of this recipe; another recipe is switched to only \
                     after a new review"
                )));
                continue;
            }
            let selection = select_variant(recipe, to, release, sources.facts, build);
            if selection.variant().is_none() {
                let why = selection.reasons().first().map_or_else(
                    || format!("the variant `{to}` cannot be selected here"),
                    |reason| {
                        format!(
                            "the variant `{to}` cannot be selected here: {}",
                            reason.detail
                        )
                    },
                );
                left.push(not_listed(why));
                continue;
            }
            match resolve(recipe, &selection, sources, release, first) {
                Ok(resolved) => listed.push(Switch {
                    step: step.clone(),
                    alt: alternative.alt.clone(),
                    variant: to.to_owned(),
                    actions: resolved.actions,
                }),
                Err(refused) => {
                    let why = refused.findings.first().map_or_else(
                        || format!("the variant `{to}` does not resolve with the same values"),
                        |finding| {
                            format!(
                                "the variant `{to}` does not resolve with the same values: {}",
                                finding.detail
                            )
                        },
                    );
                    left.push(not_listed(why));
                }
            }
        }
    }
    (listed, left)
}
