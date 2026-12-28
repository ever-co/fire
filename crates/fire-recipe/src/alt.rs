// SPDX-License-Identifier: Apache-2.0
//! After a failure, only what the recipe declared can follow (spec F04, D-F04-29).
//!
//! [`alternatives`] narrows a variant's `on_failure` for one step to what holds on this
//! machine. F09 decides among them — a brain's choice out of that set, or the default — and
//! the executor carries the decision out. Nothing here invents an alternative: a step with no
//! entry has one, which is stopping.

use fire_kb::{Context, Facts, evaluate};
use fire_types::action::{Alternatives, Binding, DefaultAlternative, ParamValue};
use fire_types::recipe::{AltDo, AltWith, Alternative, ParamType, Recipe, RecipeVariant};

use crate::effects::Limits;

/// The named transform that halves a whole number, rounding down.
pub(crate) const HALF: &str = "half";

/// The beginning of the named transform that takes a whole number away.
pub(crate) const MINUS: &str = "minus_";

/// The value a `retry` gives the one parameter its `with` names, or `None` when the change is
/// not one this parameter can take: the value would leave its range, would not change, or the
/// transform does not fit the parameter's type.
///
/// - an `int`: `half` (halved, rounded down) or `minus_<n>`;
/// - an `enum`: another one of its values, named;
/// - a `bool`: the other boolean, stated.
pub fn retry_value(
    recipe: &Recipe,
    bindings: &[Binding],
    name: &str,
    with: &AltWith,
) -> Option<ParamValue> {
    let param = recipe.params.get(name)?;
    let current = &bindings.iter().find(|binding| binding.name == name)?.value;
    let changed = match (param.kind, current, with) {
        (ParamType::Int, ParamValue::Int(now), AltWith::Word(word)) => {
            let next = if word == HALF {
                now.div_euclid(2)
            } else {
                now.checked_sub(word.strip_prefix(MINUS)?.parse::<i64>().ok()?)?
            };
            let range = param.range?;
            if !(range.min..=range.max).contains(&next) {
                return None;
            }
            ParamValue::Int(next)
        }
        (ParamType::Enum, ParamValue::Enum(_), AltWith::Word(word)) => {
            if !param.values.as_ref()?.contains(word) {
                return None;
            }
            ParamValue::Enum(word.clone())
        }
        (ParamType::Bool, ParamValue::Bool(_), AltWith::Bool(next)) => ParamValue::Bool(*next),
        _ => return None,
    };
    (&changed != current).then_some(changed)
}

/// A value the knowledge base writes for a knob of a tuning (spec F06, D-F06-41), as a value of
/// the recipe's parameter of the same name: of its type, one of its values, inside its range.
/// `None`: the recipe has no such parameter, or the parameter cannot take the value — a
/// tuning tries nothing a recipe would refuse.
///
/// A whole number is an `int`, a word an `enum`, a boolean a `bool`; a reference, a path and
/// anything else is no knob's value.
pub fn tried_value(recipe: &Recipe, name: &str, written: &serde_json::Value) -> Option<ParamValue> {
    let param = recipe.params.get(name)?;
    let value = match (param.kind, written) {
        (ParamType::Int, serde_json::Value::Number(number)) => ParamValue::Int(number.as_i64()?),
        (ParamType::Enum, serde_json::Value::String(word)) => ParamValue::Enum(word.clone()),
        (ParamType::Bool, serde_json::Value::Bool(flag)) => ParamValue::Bool(*flag),
        _ => return None,
    };
    crate::params::fits(name, param, &value).ok()?;
    Some(value)
}

/// Whether one declared alternative may follow this failure.
fn eligible(
    recipe: &Recipe,
    in_verify: bool,
    alternative: &Alternative,
    facts: &dyn Facts,
    bindings: &[Binding],
    retries: u32,
    limits: &Limits,
) -> bool {
    // A condition over a fact that is not known is not true.
    let holds = alternative
        .when
        .as_ref()
        .is_none_or(|when| evaluate(when, facts, &Context::default()).holds());
    if !holds {
        return false;
    }
    match alternative.action {
        AltDo::Retry => {
            retries < limits.retries_per_step
                && alternative.with.as_ref().is_none_or(|with| {
                    with.iter()
                        .all(|(name, change)| retry_value(recipe, bindings, name, change).is_some())
                })
        }
        // A step of `steps` did not do what the rest rests on; only a proof may be skipped.
        AltDo::Skip => in_verify,
        AltDo::Abort | AltDo::AmendPlan | AltDo::SwitchVariant => true,
    }
}

/// What may follow a failure of the step `step` of `variant`.
///
/// The entries of `on_failure` for that step whose `when` is true, in the recipe's order, with
/// the first as the default. A `retry` is eligible while fewer than
/// [`Limits::retries_per_step`] retries of this step were made (`retries` is how many were)
/// and its change leaves the parameter inside its range; `bindings` are the values the step
/// last ran with. A `skip` is eligible only for a step of `verify`. A step with no entry, or
/// with none that is eligible, has one alternative: `abort`.
pub fn alternatives(
    recipe: &Recipe,
    variant: &RecipeVariant,
    step: &str,
    facts: &dyn Facts,
    bindings: &[Binding],
    retries: u32,
    limits: &Limits,
) -> Alternatives {
    let in_verify = variant.verify.iter().any(|found| found.id() == step);
    let eligible: Vec<Alternative> = variant
        .on_failure
        .get(step)
        .into_iter()
        .flatten()
        .filter(|alternative| {
            eligible(
                recipe,
                in_verify,
                alternative,
                facts,
                bindings,
                retries,
                limits,
            )
        })
        .cloned()
        .collect();
    let default = eligible.first().map_or(DefaultAlternative::Abort, |first| {
        DefaultAlternative::Declared(first.alt.clone())
    });
    Alternatives {
        step: step.to_owned(),
        eligible,
        default,
    }
}
