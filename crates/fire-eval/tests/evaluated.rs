// SPDX-License-Identifier: Apache-2.0
//! A brain under evaluation, measured beside the stand-in and none (spec F09, D-F09-133,
//! D-F09-134, D-F09-137; A-F09-72, A-F09-73, A-F09-75).
//!
//! The gate's own machine set takes a quarter of an hour, so this runs the gate over one recorded
//! machine — the knowledge base's `eval/` with only `this-machine-full` among its profiles — with
//! a brain that is never reachable. Such a brain falls back to the knowledge base's defaults on
//! every call, which plan correctly: what must fail it is that it was never heard from.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use fire_eval::fixtures::{self, GATE_RELEASE};
use fire_eval::harness::{Evaluated, run_gate_with};
use fire_eval::record::{BrainEval, Identity};
use fire_eval::standin::Unreachable;

/// The one recorded machine kept: it gets a plan at four intents of five, so the brain is asked.
const MACHINE: &str = "this-machine-full";

fn copy_tree(from: &Path, to: &Path, keep: &dyn Fn(&Path) -> bool) {
    std::fs::create_dir_all(to).unwrap();
    for entry in std::fs::read_dir(from).unwrap() {
        let path = entry.unwrap().path();
        let target = to.join(path.file_name().unwrap());
        if path.is_dir() {
            copy_tree(&path, &target, keep);
        } else if keep(&path) {
            std::fs::copy(&path, &target).unwrap();
        }
    }
}

// One gate run, then everything it must say about the brain, in the order the report says it.
#[allow(clippy::too_many_lines)]
#[test]
fn a_brain_that_never_answers_fails_the_gate_with_the_calls_that_brought_no_answer() {
    let eval = tempfile::tempdir().unwrap();
    copy_tree(&fixtures::carried_eval_dir(), eval.path(), &|path| {
        let in_profiles = path
            .parent()
            .and_then(Path::file_name)
            .is_some_and(|name| name == "profiles");
        !in_profiles
            || path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().starts_with(&format!("{MACHINE}.")))
    });
    let scratch = tempfile::tempdir().unwrap();
    let brain = Unreachable;
    let evaluated = Evaluated {
        name: "brain.unreachable".to_owned(),
        brain: &brain,
        deadline: None,
        progress: None,
        // One run a scenario, as the evaluation on a processor takes them (D-F09-141).
        runs: Some(1),
    };
    let report = run_gate_with(
        &fixtures::release_dir(GATE_RELEASE),
        eval.path(),
        scratch.path(),
        Some(&evaluated),
    )
    .unwrap();
    println!("{report}");

    assert_eq!(report.machines, 1);
    assert_eq!(
        report
            .brains
            .iter()
            .map(|brain| brain.brain.as_str())
            .collect::<Vec<_>>(),
        ["stand-in", "none", "brain.unreachable"]
    );
    let unreachable = &report.brains[2];
    let (valid, refused, unanswered) = unreachable.answers();
    assert_eq!(
        (valid, refused),
        (0, 0),
        "an unreachable brain gives no answer"
    );
    assert!(unanswered > 0, "the brain was never asked");
    // Its plans are the defaults', which are correct: that is exactly why it must not pass.
    assert!(unreachable.plan_correctness() > 0.0);
    assert!(
        report
            .failures
            .iter()
            .any(|failure| failure.starts_with("brain.unreachable:")
                && failure.contains("brought no answer")),
        "{:#?}",
        report.failures
    );
    // Its check call brought no answer either, so every run planned with the defaults
    // (D-F09-139), and the gate says that as well.
    let replaced: usize = unreachable
        .scenarios
        .iter()
        .map(|score| score.replaced)
        .sum();
    assert_eq!(
        unreachable.runs, 1,
        "the brain under evaluation ran once a scenario"
    );
    assert_eq!(
        report.brains[0].runs, report.runs,
        "the stand-in ran the gate's runs"
    );
    assert_eq!(replaced, unreachable.scenarios.len());
    assert!(
        report
            .failures
            .iter()
            .any(|failure| failure.starts_with("brain.unreachable:")
                && failure.contains("failed its check call")),
        "{:#?}",
        report.failures
    );
    for scripted in ["stand-in:", "none:"] {
        assert!(
            !report
                .failures
                .iter()
                .any(|failure| failure.starts_with(scripted)
                    && (failure.contains("brought no answer")
                        || failure.contains("failed its check call"))),
            "{scripted} answered every call"
        );
    }
    // The failure set: the brain's failure injected and accepted, the steps' reported as not.
    assert_eq!(report.failures_injected.len(), 6);
    for score in &report.failures_injected {
        if score.failure == "brain-rate-limited" {
            assert!(score.not_injected.is_none());
            assert!(score.runs > 0, "no run asked the brain");
            assert_eq!(score.recovered, score.runs, "{score:?}");
            assert_eq!(score.unaccepted(), 0);
        } else {
            assert!(
                score.not_injected.is_some(),
                "{} was injected",
                score.failure
            );
        }
    }

    // The record of what it came to: written, and failing, with its reasons.
    let record = BrainEval::of(
        &report,
        &Identity {
            brain: "brain.unreachable".to_owned(),
            artifacts: Vec::new(),
            model: None,
        },
        "da42ce6679dbd433a3a19b49dc8fc4008498f315ac3a7ca111fef67d1a6f1b6a",
        "2026-11-18",
    )
    .unwrap();
    assert!(record.scores.action_validity.abs() < f64::EPSILON);
    assert_eq!(record.machines, 1);
    assert_eq!(record.runs, 1, "the record says it is a one-run record");
    assert_eq!(record.release, report.release);
    assert!(
        record
            .failures
            .iter()
            .any(|failure| failure.contains("brought no answer"))
    );
}
