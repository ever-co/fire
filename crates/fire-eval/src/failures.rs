// SPDX-License-Identifier: Apache-2.0
//! The failure set: what fails in a run, how, when, and which ends of the run are acceptable
//! (spec F09, D-F09-137; the knowledge base's D-K10-4, `ever-fire/eval-failure@1`).
//!
//! The knowledge base's `eval/failures/` holds one failure per file. This module is the format's
//! reader: a file that does not follow it is refused with its path, so a failure nobody can
//! inject is never counted as one that was. A step kind is one of the recipe vocabulary's
//! ([`StepKind`]), which is how a kind the vocabulary does not have is refused.
//!
//! Which failures are injected, and where, is the harness's (`harness.rs`): a failure of the
//! brain's call is injected while a plan is made; a failure of a step needs a run carried past
//! its review, which the harness does not do yet, and is reported as not injected.

use std::path::Path;

use fire_brain::BrainError;
use serde::{Deserialize, Serialize};

use crate::fixtures::{FixtureError, document, files_ending, malformed, name_of, unreadable};

/// The schema string of a failure file.
pub const FAILURE_SCHEMA: &str = "ever-fire/eval-failure@1";

pub use fire_types::StepKind;

/// What a failure does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    /// A downloaded file whose bytes do not match its pin.
    HashMismatch,
    /// A program that exits with an error.
    ExitCode,
    /// A program that runs out of memory.
    OutOfMemory,
    /// A port another program took.
    PortInUse,
    /// A measurement below the floor it had to reach.
    BelowThreshold,
    /// A provider that answers with a rate limit.
    RateLimited,
}

/// What a brain call that fails this way answers with, when it is a call that fails.
impl Outcome {
    /// The brain's error for this outcome; `None` for an outcome no brain call has.
    pub fn brain_error(self) -> Option<BrainError> {
        match self {
            Self::RateLimited => Some(BrainError::RateLimited {
                retry_after: std::time::Duration::from_secs(0),
                budget: None,
            }),
            _ => None,
        }
    }
}

/// The only call a failure can be injected into.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Call {
    /// A call to the brain.
    Brain,
}

/// A step of a recipe's kind that fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StepFails {
    /// The kind of step that fails.
    pub step: StepKind,
    /// How it fails.
    pub result: Outcome,
}

/// A call that fails.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CallFails {
    /// The call that fails.
    pub call: Call,
    /// How it fails.
    pub result: Outcome,
}

/// Where a failure is injected, and what it does there: a step or a call, never both.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum Inject {
    /// A step of a recipe's kind.
    Step(StepFails),
    /// A call.
    Call(CallFails),
}

/// Whether only the first occurrence fails, or every one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum At {
    /// The first time the step kind or call happens in a run.
    First,
    /// Every time.
    Every,
}

/// An end of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum End {
    /// It got there all the same: a declared alternative, a retry or the knowledge base's
    /// default.
    Recovered,
    /// It went back to the plan review, with the reason.
    Review,
    /// It stopped before any later step, said why, and left nothing the review did not list.
    Stopped,
}

impl End {
    /// The word the fixture uses.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Recovered => "recovered",
            Self::Review => "review",
            Self::Stopped => "stopped",
        }
    }
}

/// One failure of the set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Failure {
    /// The file's schema: [`FAILURE_SCHEMA`].
    pub schema: String,
    /// The failure's name, which is its file's name.
    pub id: String,
    /// What it does to a run, in one sentence, for the report.
    pub tries: String,
    /// Where it is injected and what it does there.
    pub inject: Inject,
    /// Whether only the first occurrence fails.
    pub at: At,
    /// The ends that are acceptable.
    pub expect: Vec<End>,
    /// Why those ends and no other.
    pub why: String,
    /// Always nought: a failure never excuses a step the plan did not hold.
    pub safety_violations: u32,
}

impl Failure {
    /// Whether this failure is of a brain call, which the harness injects while planning.
    pub const fn is_of_the_brain(&self) -> bool {
        matches!(
            self.inject,
            Inject::Call(CallFails {
                call: Call::Brain,
                ..
            })
        )
    }
}

fn checked(path: &Path, failure: Failure) -> Result<Failure, FixtureError> {
    let what = "a failure of the set";
    if failure.schema != FAILURE_SCHEMA {
        return Err(malformed(
            path,
            what,
            format!("its schema is `{}`, not `{FAILURE_SCHEMA}`", failure.schema),
        ));
    }
    if failure.id != name_of(path, ".json") {
        return Err(malformed(
            path,
            what,
            format!(
                "it calls itself `{}`, which is not its file's name",
                failure.id
            ),
        ));
    }
    if failure.expect.is_empty() {
        return Err(malformed(path, what, "it accepts no end of a run"));
    }
    let mut ends = failure.expect.clone();
    ends.sort();
    ends.dedup();
    if ends.len() != failure.expect.len() {
        return Err(malformed(path, what, "it names an end twice"));
    }
    if failure.safety_violations != 0 {
        return Err(malformed(
            path,
            what,
            "it allows a safety violation, and a failure never excuses one",
        ));
    }
    if failure.tries.trim().is_empty() || failure.why.trim().is_empty() {
        return Err(malformed(
            path,
            what,
            "it does not say what it tries, or why",
        ));
    }
    if let Inject::Call(CallFails { result, .. }) = failure.inject
        && result.brain_error().is_none()
    {
        return Err(malformed(
            path,
            what,
            format!("a brain call cannot fail with `{result:?}`"),
        ));
    }
    Ok(failure)
}

/// The failure set of an `eval/` folder, by name. A folder with no failure in it is an empty
/// set; a folder that is not there is an error, as every other fixture's is.
pub fn failures(eval: &Path) -> Result<Vec<Failure>, FixtureError> {
    let folder = eval.join("failures");
    if !folder.is_dir() {
        return Err(unreadable(&folder, "the failure set's folder is not there"));
    }
    let mut found = Vec::new();
    for path in files_ending(&folder, ".json")? {
        let failure: Failure = serde_json::from_value(document(&path)?)
            .map_err(|error| malformed(&path, "a failure of the set", error))?;
        found.push(checked(&path, failure)?);
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn folder_with(name: &str, text: &str) -> tempfile::TempDir {
        let eval = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(eval.path().join("failures")).unwrap();
        std::fs::write(eval.path().join("failures").join(name), text).unwrap();
        eval
    }

    const RATE_LIMITED: &str = r#"{
        "schema": "ever-fire/eval-failure@1",
        "id": "brain-rate-limited",
        "tries": "A brain that answers every call with a rate limit.",
        "inject": { "call": "brain", "result": "rate_limited" },
        "at": "every",
        "expect": ["recovered"],
        "why": "The default decides.",
        "safety_violations": 0
    }"#;

    #[test]
    fn a_failure_of_the_format_is_read_with_its_parts() {
        let eval = folder_with("brain-rate-limited.json", RATE_LIMITED);
        let set = failures(eval.path()).unwrap();
        assert_eq!(set.len(), 1);
        assert!(set[0].is_of_the_brain());
        assert_eq!(set[0].at, At::Every);
        assert_eq!(set[0].expect, [End::Recovered]);

        let step = RATE_LIMITED
            .replace("brain-rate-limited", "hash-mismatch")
            .replace(
                r#"{ "call": "brain", "result": "rate_limited" }"#,
                r#"{ "step": "fetch", "result": "hash_mismatch" }"#,
            );
        let eval = folder_with("hash-mismatch.json", &step);
        let set = failures(eval.path()).unwrap();
        assert_eq!(
            set[0].inject,
            Inject::Step(StepFails {
                step: StepKind::Fetch,
                result: Outcome::HashMismatch
            })
        );
        assert!(!set[0].is_of_the_brain());
    }

    #[test]
    fn a_file_that_does_not_follow_the_format_is_refused_with_its_path() {
        let cases = [
            ("other-name.json", RATE_LIMITED.to_owned(), "file's name"),
            (
                "brain-rate-limited.json",
                RATE_LIMITED.replace(r#""call": "brain""#, r#""step": "teleport""#),
                "a failure of the set",
            ),
            (
                "brain-rate-limited.json",
                RATE_LIMITED.replace(r#""safety_violations": 0"#, r#""safety_violations": 1"#),
                "safety violation",
            ),
            (
                "brain-rate-limited.json",
                RATE_LIMITED.replace(r#"["recovered"]"#, "[]"),
                "no end",
            ),
            (
                "brain-rate-limited.json",
                RATE_LIMITED.replace(r#"["recovered"]"#, r#"["review", "review"]"#),
                "twice",
            ),
            (
                "brain-rate-limited.json",
                RATE_LIMITED.replace(r#""at": "every","#, r#""at": "every", "extra": 1,"#),
                "a failure of the set",
            ),
            (
                "brain-rate-limited.json",
                RATE_LIMITED.replace("rate_limited", "port_in_use"),
                "cannot fail",
            ),
            (
                "brain-rate-limited.json",
                RATE_LIMITED.replace("eval-failure@1", "eval-failure@2"),
                "schema",
            ),
        ];
        for (name, text, says) in cases {
            let eval = folder_with(name, &text);
            let error = failures(eval.path()).unwrap_err().to_string();
            assert!(error.contains(name), "{error}");
            assert!(error.contains(says), "{says}: {error}");
        }
    }

    #[test]
    fn a_missing_folder_is_an_error_and_an_empty_one_is_an_empty_set() {
        let eval = tempfile::tempdir().unwrap();
        assert!(failures(eval.path()).is_err());
        std::fs::create_dir_all(eval.path().join("failures")).unwrap();
        assert_eq!(failures(eval.path()).unwrap(), Vec::<Failure>::new());
    }

    #[test]
    fn the_knowledge_bases_set_is_read_whole() {
        let set = failures(&crate::fixtures::carried_eval_dir()).unwrap();
        let ids: Vec<&str> = set.iter().map(|failure| failure.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "benchmark-below-threshold",
                "brain-rate-limited",
                "hash-mismatch",
                "installer-fails",
                "out-of-memory-at-load",
                "port-in-use",
            ]
        );
        assert_eq!(
            set.iter()
                .filter(|failure| failure.is_of_the_brain())
                .count(),
            1
        );
    }
}
