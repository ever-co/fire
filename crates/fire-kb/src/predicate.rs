// SPDX-License-Identifier: Apache-2.0
//! Evaluating a knowledge-base predicate (spec F03, D-F03-25 … D-F03-29).
//!
//! Three-valued, and **unknown is not true**: a term over a fact the machine does not carry is
//! unknown, `all` and `any` propagate that, and a predicate whose answer is unknown counts as
//! false with the fact paths that were missing reported back. So an article never applies because
//! a fact was absent, and the user and the journal are told why it did not.

use std::collections::BTreeSet;

use fire_types::kb::{
    Computed, FactPath, NumberOrComputed, Operator, Predicate, Scalar, ScalarOrComputed, Term,
};

use crate::facts::{FactValue, Facts, Quantifier, quantifier_of};
use crate::pattern::Pattern;

/// What a predicate answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Truth {
    /// It holds.
    True,
    /// It does not.
    False,
    /// A fact it needs is not there.
    Unknown,
}

impl Truth {
    /// Whether Fire acts on this answer. Unknown never does.
    pub const fn holds(self) -> bool {
        matches!(self, Self::True)
    }

    const fn not(self) -> Self {
        match self {
            Self::True => Self::False,
            Self::False => Self::True,
            Self::Unknown => Self::Unknown,
        }
    }
}

/// A predicate's answer and why it might not be a plain one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The answer.
    pub truth: Truth,
    /// The fact paths that were not there, sorted and without repeats.
    pub unknown: Vec<String>,
}

impl Outcome {
    /// Whether Fire acts on this answer.
    pub const fn holds(&self) -> bool {
        self.truth.holds()
    }

    fn of(truth: Truth) -> Self {
        Self {
            truth,
            unknown: Vec::new(),
        }
    }
}

/// What a comparison against a computed value needs.
#[derive(Debug, Clone, Copy, Default)]
pub struct Context {
    /// The candidate variant's total download size, for `artifacts_total`.
    pub artifacts_total_bytes: Option<u64>,
}

/// Evaluates a predicate.
pub fn evaluate(predicate: &Predicate, facts: &dyn Facts, context: &Context) -> Outcome {
    let mut unknown = BTreeSet::new();
    let truth = eval(predicate, facts, context, &mut unknown);
    Outcome {
        truth,
        unknown: unknown.into_iter().collect(),
    }
}

/// Whether a predicate holds. Unknown counts as false (D-F03-26).
pub fn holds(predicate: &Predicate, facts: &dyn Facts, context: &Context) -> bool {
    evaluate(predicate, facts, context).holds()
}

/// Whether an optional condition holds. An absent condition applies everywhere.
pub fn holds_or_everywhere(
    predicate: Option<&Predicate>,
    facts: &dyn Facts,
    context: &Context,
) -> Outcome {
    predicate.map_or_else(|| Outcome::of(Truth::True), |p| evaluate(p, facts, context))
}

/// The term that decides a predicate's answer, said with the fact's value and what was asked:
/// `gpus[best].driver.vulkan_api 1.1.130 < 1.2`, or `… not reported, asked >= 1.2` (spec F04,
/// D-F04-186; the knowledge base's `R-K15-11`).
///
/// It follows the answer down: under `all` and `any`, the first item that answered as the whole
/// did; under `not`, the item, which answered the opposite. So for a condition that does not
/// hold it names the first term that is false or not known, and for one that holds — a conflict
/// that stands in the way — the first term that makes it hold. What it says is what is true of
/// this machine, never the condition as written.
pub fn deciding_term(predicate: &Predicate, facts: &dyn Facts, context: &Context) -> String {
    let truth = eval(predicate, facts, context, &mut BTreeSet::new());
    decided(predicate, truth, facts, context)
}

fn decided(predicate: &Predicate, truth: Truth, facts: &dyn Facts, context: &Context) -> String {
    match predicate {
        Predicate::All(items) | Predicate::Any(items) => {
            let any = matches!(predicate, Predicate::Any(_));
            let first = items
                .iter()
                .find(|item| eval(item, facts, context, &mut BTreeSet::new()) == truth);
            match first {
                // An `any` that does not hold: every alternative is false, and the first is named.
                Some(item) if any && truth == Truth::False && items.len() > 1 => {
                    let others = match items.len() - 1 {
                        1 => "the other alternative does not hold either".to_owned(),
                        more => format!("none of the other {more} alternatives holds either"),
                    };
                    format!("{}, and {others}", decided(item, truth, facts, context))
                }
                Some(item) => decided(item, truth, facts, context),
                // Only an empty list answers with no item: an `all` that holds, an `any` that does
                // not.
                None if any => "an `any` of no alternative".to_owned(),
                None => "an `all` of no condition".to_owned(),
            }
        }
        Predicate::Not(inner) => decided(inner, truth.not(), facts, context),
        Predicate::Term(term) => said(term, truth, facts.fact(&term.fact), context),
    }
}

/// One term, as it stands on this machine.
fn said(term: &Term, truth: Truth, found: Option<FactValue>, context: &Context) -> String {
    let fact = term.fact.as_str();
    // `exists` asks only whether the fact is there.
    if matches!(term.op, Operator::Exists(_)) {
        return found.map_or_else(
            || format!("{fact} not reported"),
            |value| format!("{fact} reported ({})", shown(&value)),
        );
    }
    let asked = operator_text(&term.op, true, context);
    let quantified = quantifier_of(&term.fact) != Quantifier::One;
    match found {
        None => format!("{fact} not reported, asked {asked}"),
        Some(FactValue::List(items)) if quantified && items.is_empty() => {
            format!("{fact} not reported by any card, asked {asked}")
        }
        // One value per card: the values, and what each was asked.
        Some(value) if quantified => format!("{fact} {}, asked {asked}", shown(&value)),
        Some(value) => match truth {
            Truth::True => format!("{fact} {} {asked}", shown(&value)),
            Truth::False => format!(
                "{fact} {} {}",
                shown(&value),
                operator_text(&term.op, false, context)
            ),
            Truth::Unknown => format!("{fact} {} cannot be compared, asked {asked}", shown(&value)),
        },
    }
}

/// An operator and its operand, as what holds (`>= 1.2`) or as what is the case when it does not
/// (`< 1.2`).
fn operator_text(operator: &Operator, holds: bool, context: &Context) -> String {
    let list = |items: &[Scalar]| {
        let items: Vec<String> = items.iter().map(ToString::to_string).collect();
        format!("[{}]", items.join(", "))
    };
    let (word, operand) = match operator {
        Operator::Eq(wanted) => (if holds { "=" } else { "!=" }, scalar_text(wanted, context)),
        Operator::Ne(wanted) => (if holds { "!=" } else { "=" }, scalar_text(wanted, context)),
        Operator::In(wanted) => (if holds { "in" } else { "not in" }, list(wanted)),
        Operator::Has(wanted) => (
            if holds { "has" } else { "does not have" },
            wanted.to_string(),
        ),
        Operator::HasAny(wanted) => (
            if holds { "has one of" } else { "has none of" },
            list(wanted),
        ),
        Operator::HasAll(wanted) => (
            if holds {
                "has all of"
            } else {
                "does not have all of"
            },
            list(wanted),
        ),
        Operator::Gt(wanted) => (if holds { ">" } else { "<=" }, number_text(wanted, context)),
        Operator::Gte(wanted) => (if holds { ">=" } else { "<" }, number_text(wanted, context)),
        Operator::Lt(wanted) => (if holds { "<" } else { ">=" }, number_text(wanted, context)),
        Operator::Lte(wanted) => (if holds { "<=" } else { ">" }, number_text(wanted, context)),
        Operator::VerGte(wanted) => (if holds { ">=" } else { "<" }, wanted.clone()),
        Operator::VerLt(wanted) => (if holds { "<" } else { ">=" }, wanted.clone()),
        Operator::Matches(pattern) => (
            if holds { "matches" } else { "does not match" },
            format!("`{pattern}`"),
        ),
        // Said by `said` on its own; here for completeness.
        Operator::Exists(wanted) => ("exists", (*wanted == holds).to_string()),
    };
    format!("{word} {operand}")
}

fn scalar_text(wanted: &ScalarOrComputed, context: &Context) -> String {
    match wanted {
        ScalarOrComputed::Scalar(scalar) => scalar.to_string(),
        ScalarOrComputed::Computed(computed) => computed_text(computed, context),
    }
}

fn number_text(wanted: &NumberOrComputed, context: &Context) -> String {
    match wanted {
        NumberOrComputed::Number(number) => number.to_string(),
        NumberOrComputed::Computed(computed) => computed_text(computed, context),
    }
}

fn computed_text(computed: &Computed, context: &Context) -> String {
    computed_value(computed, context).map_or_else(
        || {
            format!(
                "{} times the download, whose size is not known",
                computed.artifacts_total
            )
        },
        |value| format!("{value} ({} times the download)", computed.artifacts_total),
    )
}

/// A fact's value as it is written.
fn shown(value: &FactValue) -> String {
    match value {
        FactValue::Text(text) => text.clone(),
        FactValue::Number(number) => number.to_string(),
        FactValue::Bool(value) => value.to_string(),
        FactValue::List(items) => {
            let items: Vec<String> = items.iter().map(shown).collect();
            format!("[{}]", items.join(", "))
        }
        FactValue::Present => "(an object)".to_owned(),
    }
}

fn eval(
    predicate: &Predicate,
    facts: &dyn Facts,
    context: &Context,
    unknown: &mut BTreeSet<String>,
) -> Truth {
    match predicate {
        Predicate::All(items) => {
            let mut answer = Truth::True;
            for item in items {
                match eval(item, facts, context, unknown) {
                    Truth::False => return Truth::False,
                    Truth::Unknown => answer = Truth::Unknown,
                    Truth::True => {}
                }
            }
            answer
        }
        Predicate::Any(items) => {
            let mut answer = Truth::False;
            for item in items {
                match eval(item, facts, context, unknown) {
                    Truth::True => return Truth::True,
                    Truth::Unknown => answer = Truth::Unknown,
                    Truth::False => {}
                }
            }
            answer
        }
        Predicate::Not(inner) => eval(inner, facts, context, unknown).not(),
        Predicate::Term(term) => {
            let answer = term_truth(term, facts, context);
            if answer == Truth::Unknown {
                unknown.insert(term.fact.as_str().to_owned());
            }
            answer
        }
    }
}

fn term_truth(term: &Term, facts: &dyn Facts, context: &Context) -> Truth {
    let found = facts.fact(&term.fact);
    // `exists` is the one operator that answers without a value.
    if let Operator::Exists(wanted) = &term.op {
        return truth(found.is_some() == *wanted);
    }
    let Some(value) = found else {
        return Truth::Unknown;
    };
    match quantifier_of(&term.fact) {
        Quantifier::One => compare(&value, &term.op, context),
        Quantifier::Any | Quantifier::All => {
            let FactValue::List(per_device) = value else {
                return compare(&value, &term.op, context);
            };
            if per_device.is_empty() {
                return Truth::Unknown;
            }
            let answers: Vec<Truth> = per_device
                .iter()
                .map(|one| compare(one, &term.op, context))
                .collect();
            quantify(&answers, quantifier_of(&term.fact))
        }
    }
}

fn quantify(answers: &[Truth], quantifier: Quantifier) -> Truth {
    match quantifier {
        Quantifier::All | Quantifier::One => {
            if answers.contains(&Truth::False) {
                Truth::False
            } else if answers.contains(&Truth::Unknown) {
                Truth::Unknown
            } else {
                Truth::True
            }
        }
        Quantifier::Any => {
            if answers.contains(&Truth::True) {
                Truth::True
            } else if answers.contains(&Truth::Unknown) {
                Truth::Unknown
            } else {
                Truth::False
            }
        }
    }
}

const fn truth(answer: bool) -> Truth {
    if answer { Truth::True } else { Truth::False }
}

fn compare(value: &FactValue, operator: &Operator, context: &Context) -> Truth {
    match operator {
        Operator::Exists(_) => Truth::True,
        Operator::Eq(wanted) => match resolve_scalar(wanted, context) {
            Some(wanted) => truth(same(value, &wanted)),
            None => Truth::Unknown,
        },
        Operator::Ne(wanted) => match resolve_scalar(wanted, context) {
            Some(wanted) => truth(!same(value, &wanted)),
            None => Truth::Unknown,
        },
        Operator::In(wanted) => truth(wanted.iter().any(|one| same(value, one))),
        Operator::Has(wanted) => in_list(value, |item| same(item, wanted)),
        Operator::HasAny(wanted) => in_list(value, |item| wanted.iter().any(|one| same(item, one))),
        Operator::HasAll(wanted) => {
            let FactValue::List(items) = value else {
                return Truth::Unknown;
            };
            truth(
                wanted
                    .iter()
                    .all(|one| items.iter().any(|item| same(item, one))),
            )
        }
        Operator::Gt(wanted) => numeric(value, wanted, context, |found, wanted| found > wanted),
        Operator::Gte(wanted) => numeric(value, wanted, context, |found, wanted| found >= wanted),
        Operator::Lt(wanted) => numeric(value, wanted, context, |found, wanted| found < wanted),
        Operator::Lte(wanted) => numeric(value, wanted, context, |found, wanted| found <= wanted),
        Operator::VerGte(wanted) => version(value, wanted, std::cmp::Ordering::is_ge),
        Operator::VerLt(wanted) => version(value, wanted, std::cmp::Ordering::is_lt),
        Operator::Matches(pattern) => match (value.text(), Pattern::compile(pattern)) {
            (Some(text), Ok(pattern)) => truth(pattern.is_match(text)),
            // A pattern that does not compile is refused when the release is loaded; reaching
            // here means a caller built a predicate by hand, and unknown is the safe answer.
            _ => Truth::Unknown,
        },
    }
}

/// Whether a list contains an item the test accepts. Anything but a list is unknown.
fn in_list(value: &FactValue, test: impl Fn(&FactValue) -> bool) -> Truth {
    match value {
        FactValue::List(items) => truth(items.iter().any(test)),
        _ => Truth::Unknown,
    }
}

fn numeric(
    value: &FactValue,
    wanted: &NumberOrComputed,
    context: &Context,
    test: impl Fn(f64, f64) -> bool,
) -> Truth {
    let Some(found) = value.number() else {
        return Truth::Unknown;
    };
    let wanted = match wanted {
        NumberOrComputed::Number(number) => Some(*number),
        NumberOrComputed::Computed(computed) => computed_value(computed, context),
    };
    wanted.map_or(Truth::Unknown, |wanted| truth(test(found, wanted)))
}

fn version(value: &FactValue, wanted: &str, test: impl Fn(std::cmp::Ordering) -> bool) -> Truth {
    value.text().map_or(Truth::Unknown, |found| {
        truth(test(compare_versions(found, wanted)))
    })
}

/// Compares two dotted version strings component by component (spec F03, D-F03-28).
///
/// Numeric components compare as numbers (`580.9` is below `580.10`), and a component that is not
/// a number compares as text. The whole value is never compared as text, which is the usual
/// driver-version bug.
pub fn compare_versions(left: &str, right: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let mut left_parts = left.split(['.', '-', '_', '+']);
    let mut right_parts = right.split(['.', '-', '_', '+']);
    loop {
        match (left_parts.next(), right_parts.next()) {
            (None, None) => return Ordering::Equal,
            (None, Some(right)) => {
                return if right.chars().all(|c| c == '0') {
                    Ordering::Equal
                } else {
                    Ordering::Less
                };
            }
            (Some(left), None) => {
                return if left.chars().all(|c| c == '0') {
                    Ordering::Equal
                } else {
                    Ordering::Greater
                };
            }
            (Some(left), Some(right)) => {
                let ordering = match (left.parse::<u64>(), right.parse::<u64>()) {
                    (Ok(left), Ok(right)) => left.cmp(&right),
                    _ => compare_mixed(left, right),
                };
                if ordering != Ordering::Equal {
                    return ordering;
                }
            }
        }
    }
}

/// A component that is not a plain number: its leading digits compare as a number, the rest as
/// text, so `b12287` is above `b9999`.
fn compare_mixed(left: &str, right: &str) -> std::cmp::Ordering {
    let split = |text: &str| -> (String, u64, String) {
        let prefix: String = text.chars().take_while(|c| !c.is_ascii_digit()).collect();
        let rest = &text[prefix.len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        let suffix = rest[digits.len()..].to_owned();
        (prefix, digits.parse().unwrap_or(0), suffix)
    };
    let (left_prefix, left_number, left_suffix) = split(left);
    let (right_prefix, right_number, right_suffix) = split(right);
    left_prefix
        .cmp(&right_prefix)
        .then(left_number.cmp(&right_number))
        .then(left_suffix.cmp(&right_suffix))
}

fn resolve_scalar(wanted: &ScalarOrComputed, context: &Context) -> Option<Scalar> {
    match wanted {
        ScalarOrComputed::Scalar(scalar) => Some(scalar.clone()),
        ScalarOrComputed::Computed(computed) => {
            computed_value(computed, context).map(Scalar::Number)
        }
    }
}

fn computed_value(computed: &Computed, context: &Context) -> Option<f64> {
    // A download size never comes near the point where a 64-bit integer stops fitting a double
    // exactly (about 9 petabytes), and the comparison is a threshold, not an accounting figure.
    #[allow(clippy::cast_precision_loss)]
    context
        .artifacts_total_bytes
        .map(|total| total as f64 * computed.artifacts_total)
}

/// Whether a fact's value equals a literal.
fn same(value: &FactValue, wanted: &Scalar) -> bool {
    match (value, wanted) {
        (FactValue::Text(found), Scalar::Text(wanted)) => found == wanted,
        (FactValue::Number(found), Scalar::Number(wanted)) => {
            (*found - *wanted).abs() < f64::EPSILON
        }
        (FactValue::Bool(found), Scalar::Bool(wanted)) => found == wanted,
        _ => false,
    }
}

/// Checks that every pattern a predicate carries compiles, so a bad one is a load-time refusal.
pub fn check_patterns(predicate: &Predicate) -> Result<(), String> {
    match predicate {
        Predicate::All(items) | Predicate::Any(items) => {
            for item in items {
                check_patterns(item)?;
            }
            Ok(())
        }
        Predicate::Not(inner) => check_patterns(inner),
        Predicate::Term(term) => match &term.op {
            Operator::Matches(pattern) => Pattern::compile(pattern)
                .map(|_| ())
                .map_err(|error| format!("{}: {error}", term.fact.as_str())),
            _ => Ok(()),
        },
    }
}

/// The fact paths a predicate reads, as text.
pub fn facts_read(predicate: &Predicate) -> Vec<String> {
    predicate
        .facts()
        .into_iter()
        .map(FactPath::as_str)
        .map(str::to_owned)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::facts::JsonFacts;
    use serde_json::json;

    fn facts() -> JsonFacts {
        JsonFacts::new(json!({
            "os": { "family": "linux", "container": false },
            "cpu": { "vendor": "other", "cores": 8 },
            "memory": { "available_bytes": 25_769_803_776_u64 },
            "gpus": [
                { "id": "gpu:1", "vendor": "other", "driver": { "version": "580.0" } },
                { "id": "gpu:2", "vendor": "other", "driver": { "version": "575.0" } }
            ],
            "storage": { "model_store": { "free_bytes": 500_000_000_000_u64, "seq_read_mbps": 420 } },
            "summary": {
                "best_device_id": "gpu:1",
                "tags": ["slow-disk", "laptop"],
                "usable_backends": ["cpu", "vulkan"],
                "hardware_class": "example.m"
            }
        }))
    }

    fn parse(value: serde_json::Value) -> Predicate {
        serde_json::from_value(value).unwrap_or_else(|error| panic!("{error}"))
    }

    fn answer(value: serde_json::Value) -> Outcome {
        evaluate(&parse(value), &facts(), &Context::default())
    }

    #[test]
    fn every_operator_is_evaluated() {
        let cases = [
            (json!({ "fact": "os.family", "eq": "linux" }), Truth::True),
            (
                json!({ "fact": "os.family", "eq": "windows" }),
                Truth::False,
            ),
            (json!({ "fact": "os.family", "ne": "windows" }), Truth::True),
            (
                json!({ "fact": "cpu.vendor", "in": ["intel", "other"] }),
                Truth::True,
            ),
            (
                json!({ "fact": "cpu.vendor", "in": ["intel", "amd"] }),
                Truth::False,
            ),
            (
                json!({ "fact": "summary.tags", "has": "laptop" }),
                Truth::True,
            ),
            (
                json!({ "fact": "summary.tags", "has": "desktop" }),
                Truth::False,
            ),
            (
                json!({ "fact": "summary.tags", "has_any": ["desktop", "laptop"] }),
                Truth::True,
            ),
            (
                json!({ "fact": "summary.tags", "has_all": ["slow-disk", "laptop"] }),
                Truth::True,
            ),
            (
                json!({ "fact": "summary.tags", "has_all": ["slow-disk", "desktop"] }),
                Truth::False,
            ),
            (json!({ "fact": "cpu.cores", "gt": 4.0 }), Truth::True),
            (json!({ "fact": "cpu.cores", "gte": 8.0 }), Truth::True),
            (json!({ "fact": "cpu.cores", "lt": 8.0 }), Truth::False),
            (json!({ "fact": "cpu.cores", "lte": 8.0 }), Truth::True),
            (
                json!({ "fact": "gpus[best].driver.version", "ver_gte": "580.0" }),
                Truth::True,
            ),
            (
                json!({ "fact": "gpus[best].driver.version", "ver_gte": "581.0" }),
                Truth::False,
            ),
            (
                json!({ "fact": "gpus[best].driver.version", "ver_lt": "581" }),
                Truth::True,
            ),
            (
                json!({ "fact": "os.container", "exists": true }),
                Truth::True,
            ),
            (
                json!({ "fact": "os.virtual", "exists": false }),
                Truth::True,
            ),
            (json!({ "fact": "os.container", "eq": false }), Truth::True),
            (
                json!({ "fact": "summary.hardware_class", "matches": "^example\\." }),
                Truth::True,
            ),
            (
                json!({ "fact": "summary.hardware_class", "matches": "^cpu\\." }),
                Truth::False,
            ),
        ];
        for (value, expected) in cases {
            assert_eq!(answer(value.clone()).truth, expected, "{value}");
        }
    }

    #[test]
    fn an_unknown_fact_makes_the_predicate_false_and_says_which() {
        let outcome = answer(json!({ "fact": "network.metered", "eq": true }));
        assert_eq!(outcome.truth, Truth::Unknown);
        assert!(!outcome.holds(), "unknown is not true");
        assert_eq!(outcome.unknown, vec!["network.metered".to_owned()]);

        // `all` of unknown and false is false; `any` of unknown and true is true.
        let outcome = answer(json!({ "all": [
            { "fact": "network.metered", "eq": true },
            { "fact": "os.family", "eq": "windows" }
        ] }));
        assert_eq!(outcome.truth, Truth::False);

        let outcome = answer(json!({ "any": [
            { "fact": "network.metered", "eq": true },
            { "fact": "os.family", "eq": "linux" }
        ] }));
        assert_eq!(outcome.truth, Truth::True);

        // `all` of unknown and true stays unknown, and names the fact.
        let outcome = answer(json!({ "all": [
            { "fact": "network.metered", "eq": true },
            { "fact": "os.family", "eq": "linux" }
        ] }));
        assert_eq!(outcome.truth, Truth::Unknown);
        assert_eq!(outcome.unknown, vec!["network.metered".to_owned()]);

        // `not` of unknown is unknown, so a missing fact never applies by negation either.
        let outcome = answer(json!({ "not": { "fact": "network.metered", "eq": true } }));
        assert_eq!(outcome.truth, Truth::Unknown);
        assert!(!outcome.holds());
    }

    #[test]
    fn a_quantified_root_asks_every_card() {
        assert_eq!(
            answer(json!({ "fact": "gpus[any].driver.version", "ver_gte": "580.0" })).truth,
            Truth::True
        );
        assert_eq!(
            answer(json!({ "fact": "gpus[all].driver.version", "ver_gte": "580.0" })).truth,
            Truth::False
        );
        assert_eq!(
            answer(json!({ "fact": "gpus[all].vendor", "eq": "other" })).truth,
            Truth::True
        );
        assert_eq!(
            answer(json!({ "fact": "gpus[any].vendor", "eq": "nvidia" })).truth,
            Truth::False
        );
    }

    #[test]
    fn the_design_example_is_evaluated_as_written() {
        let predicate = parse(json!({ "all": [
            { "fact": "os.family", "eq": "linux" },
            { "fact": "summary.usable_backends", "has": "vulkan" },
            { "fact": "gpus[best].driver.version", "ver_gte": "580.0" },
            { "not": { "fact": "summary.tags", "has_any": ["container", "wsl2", "vgpu"] } }
        ] }));
        let outcome = evaluate(&predicate, &facts(), &Context::default());
        assert_eq!(outcome.truth, Truth::True);
        assert_eq!(
            facts_read(&predicate),
            [
                "os.family",
                "summary.usable_backends",
                "gpus[best].driver.version",
                "summary.tags"
            ]
        );
    }

    #[test]
    fn a_computed_comparison_needs_its_context() {
        let predicate = parse(json!({
            "fact": "storage[model_store].free_bytes",
            "gte": { "artifacts_total": 1.5 }
        }));
        assert_eq!(
            evaluate(&predicate, &facts(), &Context::default()).truth,
            Truth::Unknown,
            "without a candidate there is nothing to multiply"
        );
        let context = Context {
            artifacts_total_bytes: Some(10_000_000_000),
        };
        assert_eq!(evaluate(&predicate, &facts(), &context).truth, Truth::True);
        let context = Context {
            artifacts_total_bytes: Some(400_000_000_000),
        };
        assert_eq!(evaluate(&predicate, &facts(), &context).truth, Truth::False);
    }

    #[test]
    fn versions_compare_component_by_component() {
        use std::cmp::Ordering;
        assert_eq!(compare_versions("580.0", "580.0"), Ordering::Equal);
        assert_eq!(compare_versions("580.1", "580.0"), Ordering::Greater);
        assert_eq!(compare_versions("580.9", "580.10"), Ordering::Less);
        assert_eq!(compare_versions("581", "580.99"), Ordering::Greater);
        assert_eq!(compare_versions("580", "580.0"), Ordering::Equal);
        assert_eq!(compare_versions("b12287", "b9999"), Ordering::Greater);
        assert_eq!(compare_versions("3.12", "3.9"), Ordering::Greater);
    }

    #[test]
    fn a_kernels_release_string_compares_as_its_version() {
        // `os.kernel` holds the release string as each distribution writes it, and a rule asks
        // `ver_gte` of it (spec F02, D-F02-78 (2), A-F02-65; the knowledge base's R-K15-6).
        use std::cmp::Ordering;
        for (release, against_6_8) in [
            ("6.8.0-45-generic", Ordering::Equal),
            ("6.8.5-301.fc40.x86_64", Ordering::Greater),
            ("6.8.9-arch1-1", Ordering::Greater),
            ("6.10.2", Ordering::Greater),
            ("6.7.12-200.fc39.x86_64", Ordering::Less),
            ("5.15.153.1-microsoft-standard-WSL2", Ordering::Less),
            ("6.6.0-28-generic", Ordering::Less),
        ] {
            assert_eq!(compare_versions(release, "6.8"), against_6_8, "{release}");
        }
        // Stated, not fixed: a release candidate compares as at least its release.
        assert_ne!(compare_versions("6.8.0-rc3", "6.8"), Ordering::Less);
        // And through a rule, as the knowledge base writes it.
        let mut profile = json!({ "os": { "kernel": "6.8.0-45-generic" } });
        let predicate = parse(json!({ "fact": "os.kernel", "ver_gte": "6.8" }));
        assert_eq!(
            evaluate(
                &predicate,
                &JsonFacts::new(profile.clone()),
                &Context::default()
            )
            .truth,
            Truth::True
        );
        profile["os"]["kernel"] = json!("6.5.0-1024-oem");
        assert_eq!(
            evaluate(&predicate, &JsonFacts::new(profile), &Context::default()).truth,
            Truth::False
        );
    }

    #[test]
    fn a_wrongly_typed_comparison_is_unknown_rather_than_false() {
        // A number compared with a string is not "not equal": it is a mistake, and the user is
        // told rather than quietly losing the article.
        assert_eq!(
            answer(json!({ "fact": "cpu.cores", "gt": 4.0 })).truth,
            Truth::True
        );
        assert_eq!(
            answer(json!({ "fact": "os.family", "gt": 4.0 })).truth,
            Truth::Unknown
        );
        assert_eq!(
            answer(json!({ "fact": "cpu.cores", "has": "x" })).truth,
            Truth::Unknown
        );
        assert_eq!(
            answer(json!({ "fact": "cpu.cores", "matches": "^8" })).truth,
            Truth::Unknown
        );
    }

    #[test]
    fn the_deciding_term_is_said_with_the_value_and_what_was_asked() {
        let said =
            |value: serde_json::Value| deciding_term(&parse(value), &facts(), &Context::default());
        // A version under its floor: the value, and the comparison that is the case.
        assert_eq!(
            said(json!({ "fact": "gpus[best].driver.version", "ver_gte": "581.0" })),
            "gpus[best].driver.version 580.0 < 581.0"
        );
        // A fact this machine does not report.
        assert_eq!(
            said(json!({ "fact": "gpus[best].driver.vulkan_api", "ver_gte": "1.2" })),
            "gpus[best].driver.vulkan_api not reported, asked >= 1.2"
        );
        // Under `all`, the first item that does not hold; one that holds before it is passed.
        assert_eq!(
            said(json!({ "all": [
                { "fact": "os.family", "eq": "linux" },
                { "fact": "cpu.cores", "gte": 16.0 },
                { "fact": "os.family", "eq": "windows" }
            ] })),
            "cpu.cores 8 < 16"
        );
        // An unknown item before a false one: false decides the `all`, so the false one is named.
        assert_eq!(
            said(json!({ "all": [
                { "fact": "network.metered", "eq": true },
                { "fact": "os.family", "eq": "windows" }
            ] })),
            "os.family linux != windows"
        );
        // Under `not`, the term that holds.
        assert_eq!(
            said(json!({ "not": { "fact": "summary.tags", "has_any": ["laptop", "vgpu"] } })),
            "summary.tags [slow-disk, laptop] has one of [laptop, vgpu]"
        );
        // An `any` that does not hold names its first alternative and that the others fail too.
        assert_eq!(
            said(json!({ "any": [
                { "fact": "cpu.vendor", "eq": "intel" },
                { "fact": "os.family", "in": ["windows", "macos"] }
            ] })),
            "cpu.vendor other != intel, and the other alternative does not hold either"
        );
        // A value that cannot be compared with what was asked.
        assert_eq!(
            said(json!({ "fact": "os.family", "gt": 4.0 })),
            "os.family linux cannot be compared, asked > 4"
        );
        // `exists` says whether the fact is there, and its value when it is.
        assert_eq!(
            said(json!({ "fact": "os.virtual", "exists": true })),
            "os.virtual not reported"
        );
        assert_eq!(
            said(json!({ "fact": "os.container", "exists": false })),
            "os.container reported (false)"
        );
        // One value per card: every card's, and what each was asked.
        assert_eq!(
            said(json!({ "fact": "gpus[all].driver.version", "ver_gte": "580.0" })),
            "gpus[all].driver.version [580.0, 575.0], asked >= 580.0"
        );
        // A computed comparison: the figure it came to.
        let predicate = parse(json!({
            "fact": "storage[model_store].free_bytes",
            "gte": { "artifacts_total": 1.5 }
        }));
        let context = Context {
            artifacts_total_bytes: Some(400_000_000_000),
        };
        assert_eq!(
            deciding_term(&predicate, &facts(), &context),
            "storage[model_store].free_bytes 500000000000 < 600000000000 (1.5 times the download)"
        );
        assert_eq!(
            deciding_term(&predicate, &facts(), &Context::default()),
            "storage[model_store].free_bytes 500000000000 cannot be compared, asked >= 1.5 \
             times the download, whose size is not known"
        );
    }

    #[test]
    fn an_absent_condition_applies_everywhere() {
        let outcome = holds_or_everywhere(None, &facts(), &Context::default());
        assert!(outcome.holds());
    }

    #[test]
    fn a_pattern_that_does_not_compile_is_found_before_it_is_evaluated() {
        let good = parse(json!({ "fact": "os.family", "matches": "^linux$" }));
        assert!(check_patterns(&good).is_ok());

        // The grammar refuses an unanchored pattern at parse time, so one that compiles as a
        // predicate but not as a pattern has to be built by hand.
        let bad = Predicate::Term(Term {
            fact: "os.family".parse().unwrap_or_else(|e| panic!("{e}")),
            op: Operator::Matches("^(unclosed".to_owned()),
        });
        let error = check_patterns(&bad).unwrap_err();
        assert!(error.contains("os.family"));
        assert_eq!(
            evaluate(&bad, &facts(), &Context::default()).truth,
            Truth::Unknown
        );
    }
}
