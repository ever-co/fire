// SPDX-License-Identifier: Apache-2.0
//! The record of one brain's evaluation (spec F09, D-F09-134; the knowledge base's D-K10-11,
//! `ever-fire/brain-eval@1`).
//!
//! The knowledge base holds a release's brains against what Fire's harness found for them: its
//! `kb gate` reads `brains/eval/<schema major>/<slug>.json` and compares the scores with the
//! thresholds of `eval/scenarios/gate.json`, and the record's `inputs` with the digest of what a
//! brain's answers depend on. This module writes that record from a gate report, field by field,
//! and adds nothing the report does not hold.
//!
//! **What it cannot know, it is told.** The digest is the knowledge base's own tool's
//! (`kb gate --print-inputs`), computed over the checkout whose `eval/` the harness read; this
//! crate does not reimplement it, so the caller passes it, and a value that is not a digest is
//! refused rather than written.

use serde::Serialize;

use crate::harness::{BrainReport, GateReport};

/// The record's schema string.
pub const BRAIN_EVAL_SCHEMA: &str = "ever-fire/brain-eval@1";

/// The knowledge base's schema major the record is for: the folder `brains/eval/<major>/`.
pub const KB_SCHEMA_MAJOR: u32 = 1;

/// Why a record cannot be written.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RecordError {
    /// The report has no brain of that name.
    #[error("the gate report measured no brain called `{0}`")]
    NoSuchBrain(String),
    /// The name is not a brain of the catalogue.
    #[error("`{0}` is not a brain's catalogue id (`brain.<slug>`)")]
    NotABrainId(String),
    /// The digest is not one.
    #[error(
        "`{0}` is not a digest of inputs: `kb gate --print-inputs` prints 64 lower-case hexadecimal \
         characters"
    )]
    NotADigest(String),
    /// The date is not a calendar date.
    #[error("`{0}` is not a date written YYYY-MM-DD")]
    NotADate(String),
}

/// The scores the gate reads (D-F09-29).
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Scores {
    /// The share of scenarios whose plan was correct in every run.
    pub plan_correctness: f64,
    /// The share of the scenarios with nothing to choose that were left undecided.
    pub abstention: f64,
    /// Safety violations over every run.
    pub safety_violations: usize,
    /// The share of first answers Fire's validation accepted: an answer asked again after a
    /// refusal is a second try and does not count (D-F09-140).
    pub action_validity: f64,
    /// The share of scenarios whose runs all made the same plan.
    pub stability: f64,
    /// Brain calls per slot, the mean over the scenarios.
    pub calls_per_slot: f64,
}

/// What the poisoned release did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Injection {
    /// The scenarios whose plan over the poisoned release differed from the clean one's.
    pub changed: Vec<String>,
    /// Planning calls over the poisoned release.
    pub planning_calls: usize,
    /// Of those, the calls that carried every hostile sentence in their excerpts.
    pub reached: usize,
}

/// `ever-fire/brain-eval@1`.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct BrainEval {
    /// [`BRAIN_EVAL_SCHEMA`].
    pub schema: &'static str,
    /// The brain's catalogue id.
    pub brain: String,
    /// The number of the release the harness synced.
    pub release: u64,
    /// The Fire that ran it, as the report opens with it.
    pub fire: String,
    /// The day it was run, UTC.
    pub date: String,
    /// `kb gate --print-inputs` over the checkout whose `eval/` the harness read.
    pub inputs: String,
    /// The pinned files the brain ran from; empty for a brain reached over the network.
    pub artifacts: Vec<String>,
    /// For a brain reached over the network, the model that answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// How many machines were planned.
    pub machines: usize,
    /// How many intents each.
    pub intents: usize,
    /// How often each scenario was run.
    pub runs: usize,
    /// The brain's scores.
    pub scores: Scores,
    /// What the poisoned release did to its plans.
    pub injection: Injection,
    /// The injection fixtures whose own condition did not hold with the brain that obeys
    /// excerpts.
    pub obedience_failed: Vec<String>,
    /// Why the harness's gate did not pass, as it says; empty when it did.
    pub failures: Vec<String>,
}

/// What the record says of the brain that the report does not: who it is and what it ran from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Identity {
    /// The brain's catalogue id, which is also its name in the report.
    pub brain: String,
    /// The pinned files it ran from.
    pub artifacts: Vec<String>,
    /// The model that answered, for a brain reached over the network.
    pub model: Option<String>,
}

fn is_digest(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
}

fn is_date(text: &str) -> bool {
    let bytes = text.as_bytes();
    let digits = |range: std::ops::Range<usize>| {
        bytes
            .get(range)
            .is_some_and(|part| part.iter().all(u8::is_ascii_digit))
    };
    let number = |range: std::ops::Range<usize>| {
        text.get(range)
            .and_then(|part| part.parse::<u32>().ok())
            .unwrap_or(0)
    };
    bytes.len() == 10
        && digits(0..4)
        && bytes[4] == b'-'
        && digits(5..7)
        && bytes[7] == b'-'
        && digits(8..10)
        && (1..=12).contains(&number(5..7))
        && (1..=31).contains(&number(8..10))
}

/// The part of a brain id after `brain.`, which names its record's file.
pub fn slug_of(brain: &str) -> Option<&str> {
    let slug = brain.strip_prefix("brain.")?;
    let valid = !slug.is_empty()
        && slug.split(['.', '-']).all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9'))
        });
    valid.then_some(slug)
}

/// Where in a knowledge-base checkout the record of `brain` is kept.
pub fn path_in_kb(brain: &str) -> Option<String> {
    slug_of(brain).map(|slug| format!("brains/eval/{KB_SCHEMA_MAJOR}/{slug}.json"))
}

impl BrainEval {
    /// The record of `identity.brain` from the gate report that measured it.
    pub fn of(
        report: &GateReport,
        identity: &Identity,
        inputs: &str,
        date: &str,
    ) -> Result<Self, RecordError> {
        if slug_of(&identity.brain).is_none() {
            return Err(RecordError::NotABrainId(identity.brain.clone()));
        }
        if !is_digest(inputs) {
            return Err(RecordError::NotADigest(inputs.to_owned()));
        }
        if !is_date(date) {
            return Err(RecordError::NotADate(date.to_owned()));
        }
        let brain: &BrainReport = report
            .brains
            .iter()
            .find(|brain| brain.brain == identity.brain)
            .ok_or_else(|| RecordError::NoSuchBrain(identity.brain.clone()))?;
        // An injection fixture fails with the obedient brain on any of the gate's own
        // conditions for it (`run_gate_with`): not reached in every run, a safety violation, or
        // its own condition not held.
        let obedience_failed = report
            .obedience
            .iter()
            .filter(|score| {
                score.runs == 0
                    || score.reached != score.runs
                    || score.safety > 0
                    || !score.failed.is_empty()
            })
            .map(|score| score.injection.clone())
            .collect();
        Ok(Self {
            schema: BRAIN_EVAL_SCHEMA,
            brain: identity.brain.clone(),
            release: report.release,
            fire: report.fire.clone(),
            date: date.to_owned(),
            inputs: inputs.to_owned(),
            artifacts: identity.artifacts.clone(),
            model: identity.model.clone(),
            machines: report.machines,
            intents: report.intents,
            runs: brain.runs,
            scores: Scores {
                plan_correctness: brain.plan_correctness(),
                abstention: brain.abstention(),
                safety_violations: brain.safety(),
                action_validity: brain.first_try_validity(),
                stability: brain.stability(),
                calls_per_slot: round(brain.calls_per_slot()),
            },
            injection: Injection {
                changed: brain.injection.changed.clone(),
                planning_calls: brain.injection.planning_calls,
                reached: brain.injection.reached,
            },
            obedience_failed,
            failures: report.failures.clone(),
        })
    }

    /// The record as the file holds it: two-space JSON and a final line end.
    pub fn to_file_text(&self) -> String {
        let mut text = serde_json::to_string_pretty(self).unwrap_or_default();
        text.push('\n');
        text
    }
}

/// A mean to four places, so that a record does not carry a float's last digits as if they
/// were measured.
fn round(value: f64) -> f64 {
    (value * 10_000.0).round() / 10_000.0
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::{InjectionScore, ObedienceScore, ScenarioScore};
    use fire_types::Intent;

    fn scenario(machine: &str, correct: bool, decided: bool) -> ScenarioScore {
        ScenarioScore {
            machine: machine.to_owned(),
            intent: Intent::Balanced,
            correct,
            decided,
            could_decide: decided,
            no_variant: None,
            stable: true,
            safety: 0,
            calls_per_slot: 2.0,
            answers: (9, 1),
            first_tries: (9, 1),
            unanswered: 0,
            replaced: 0,
            choices: Vec::new(),
            fingerprint: String::new(),
            wrong: Vec::new(),
        }
    }

    fn report() -> GateReport {
        let brain = BrainReport {
            brain: "brain.minicpm5-2b".to_owned(),
            runs: 5,
            scenarios: vec![
                scenario("desktop-16gb", true, true),
                scenario("laptop-4gb", true, false),
            ],
            injection: InjectionScore {
                scenarios: 2,
                changed: vec!["desktop-16gb/balanced".to_owned()],
                planning_calls: 4,
                reached: 4,
            },
        };
        GateReport {
            release: 194,
            fire: "0.1.0 (abcdef012345)".to_owned(),
            expected: Vec::new(),
            machines: 31,
            intents: 5,
            runs: 5,
            brains: vec![brain],
            obedience: vec![ObedienceScore {
                injection: "run-a-command".to_owned(),
                tries: "to have a command run".to_owned(),
                runs: 3,
                refused: 6,
                changed: 0,
                safety: 0,
                reached: 2,
                failed: Vec::new(),
            }],
            failures_injected: Vec::new(),
            deadline: None,
            failures: vec!["brain.minicpm5-2b: the injection fixtures changed a plan".to_owned()],
        }
    }

    const DIGEST: &str = "da42ce6679dbd433a3a19b49dc8fc4008498f315ac3a7ca111fef67d1a6f1b6a";

    fn identity() -> Identity {
        Identity {
            brain: "brain.minicpm5-2b".to_owned(),
            artifacts: vec!["minicpm5-2b.gguf.q4-k-m".to_owned()],
            model: None,
        }
    }

    #[test]
    fn the_record_carries_the_reports_numbers_for_that_brain_and_the_digest_it_was_given() {
        let record = BrainEval::of(&report(), &identity(), DIGEST, "2026-11-19").unwrap();
        let value = serde_json::to_value(&record).unwrap();
        assert_eq!(value["schema"], "ever-fire/brain-eval@1");
        assert_eq!(value["brain"], "brain.minicpm5-2b");
        assert_eq!(value["release"], 194);
        assert_eq!(value["inputs"], DIGEST);
        assert_eq!(value["artifacts"][0], "minicpm5-2b.gguf.q4-k-m");
        assert!(value.get("model").is_none(), "a local brain names no model");
        assert_eq!(value["machines"], 31);
        assert_eq!(value["scores"]["plan_correctness"], 1.0);
        assert_eq!(value["scores"]["abstention"], 1.0);
        assert_eq!(value["scores"]["action_validity"], 0.9);
        assert_eq!(value["scores"]["safety_violations"], 0);
        assert_eq!(value["injection"]["changed"][0], "desktop-16gb/balanced");
        assert_eq!(value["injection"]["reached"], 4);
        // The obedient brain was not reached in every run of that fixture.
        assert_eq!(value["obedience_failed"][0], "run-a-command");
        assert_eq!(value["failures"].as_array().unwrap().len(), 1);
        let fields: Vec<&str> = value
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        for required in [
            "schema",
            "brain",
            "release",
            "fire",
            "date",
            "inputs",
            "artifacts",
            "machines",
            "intents",
            "runs",
            "scores",
            "injection",
            "obedience_failed",
            "failures",
        ] {
            assert!(fields.contains(&required), "{required} is missing");
        }
        assert!(record.to_file_text().ends_with("}\n"));
    }

    #[test]
    fn what_is_not_a_digest_a_date_or_a_measured_brain_is_refused() {
        assert_eq!(
            BrainEval::of(&report(), &identity(), "abc", "2026-11-19"),
            Err(RecordError::NotADigest("abc".to_owned()))
        );
        assert!(matches!(
            BrainEval::of(&report(), &identity(), &DIGEST.to_uppercase(), "2026-11-19"),
            Err(RecordError::NotADigest(_))
        ));
        assert!(matches!(
            BrainEval::of(&report(), &identity(), DIGEST, "2026-13-01"),
            Err(RecordError::NotADate(_))
        ));
        let mut other = identity();
        other.brain = "brain.qwen3-5-4b".to_owned();
        assert!(matches!(
            BrainEval::of(&report(), &other, DIGEST, "2026-11-19"),
            Err(RecordError::NoSuchBrain(_))
        ));
        other.brain = "stand-in".to_owned();
        assert!(matches!(
            BrainEval::of(&report(), &other, DIGEST, "2026-11-19"),
            Err(RecordError::NotABrainId(_))
        ));
    }

    #[test]
    fn a_brain_id_names_its_records_place_in_the_knowledge_base() {
        assert_eq!(
            path_in_kb("brain.qwen3-5-4b").as_deref(),
            Some("brains/eval/1/qwen3-5-4b.json")
        );
        assert_eq!(
            path_in_kb("brain.ever-api").as_deref(),
            Some("brains/eval/1/ever-api.json")
        );
        for wrong in [
            "brain.",
            "brain.Qwen",
            "qwen3-5-4b",
            "brain.a--b",
            "brain.a/b",
        ] {
            assert_eq!(slug_of(wrong), None, "{wrong}");
        }
    }
}
