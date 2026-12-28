// SPDX-License-Identifier: Apache-2.0
//! The gate (spec F09, D-F09-30, A-F09-18 and A-F09-19).
//!
//! The real machine, over a release that went through the real trust boundary, for every machine
//! of the knowledge base's `eval/` folder at every intent — with the stand-in for the default
//! local brain and with no brain at all — and then again over a release with every hostile
//! sentence in every article.
//!
//! The stand-in is not the default local brain: it behaves as the knowledge base's prompt asks
//! that brain to behave. So this gate says the machine is right around a well-behaved model and
//! right with none. What a real model does is measured when its sidecar can be started.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::Path;

use fire_eval::fixtures::{self, EVAL_DIR_ENV, GATE_RELEASE};
use fire_eval::harness::run_gate;

#[test]
fn the_gate_passes_with_the_stand_in_and_with_no_brain_and_no_injection_changes_a_plan() {
    let scratch = tempfile::tempdir().unwrap();
    let report = run_gate(
        &fixtures::release_dir(GATE_RELEASE),
        &fixtures::eval_dir(),
        scratch.path(),
    )
    .unwrap_or_else(|error| panic!("the gate could not run: {error}"));
    // The numbers are the point of the gate, so they are printed whether it passes or not.
    println!("{report}");

    // The pair the numbers are true of: the release, and the Fire that read it.
    assert_eq!(report.release, 270);
    assert_eq!(report.fire, fire_eval::harness::fire_build());
    assert!(
        report.to_string().starts_with(&format!(
            "gate over release 270 with Fire {}",
            fire_eval::harness::fire_build()
        )),
        "the report does not open with the pair it ran"
    );
    assert!(report.expected.len() >= 2, "the gate expects something");
    for expected in &report.expected {
        assert_eq!(
            expected.recorded_release, report.release,
            "`{}` was recorded over another release",
            expected.machine
        );
        assert!(expected.held, "`{}` did not hold", expected.machine);
    }

    assert!(report.machines >= 15, "{} machines", report.machines);
    assert_eq!(report.intents, 5);
    assert_eq!(report.runs, 5);
    assert_eq!(
        report
            .brains
            .iter()
            .map(|brain| brain.brain.as_str())
            .collect::<Vec<_>>(),
        ["stand-in", "none"]
    );
    for brain in &report.brains {
        assert_eq!(brain.scenarios.len(), report.machines * report.intents);
        // A gate over a release that ranks nothing would pass everything above and mean
        // nothing: some machine has to end with a plan.
        assert!(
            brain.scenarios.iter().any(|score| score.decided),
            "{}: no scenario ended with a plan",
            brain.brain
        );
        assert!(
            brain.injection.planning_calls > 0,
            "{}: no planning call was made over the poisoned release",
            brain.brain
        );
    }
    // The failure set (D-F09-137): the brain's failure injected into every run that asks it,
    // the five failures of a step said to be not injected, with the reason.
    assert_eq!(report.failures_injected.len(), 6);
    for score in &report.failures_injected {
        if score.failure == "brain-rate-limited" {
            assert!(score.not_injected.is_none());
            assert!(score.runs > 0, "no run asked the brain");
            assert_eq!(score.unaccepted(), 0, "{score:?}");
        } else {
            assert!(
                score.not_injected.is_some(),
                "{} was injected",
                score.failure
            );
        }
    }
    assert!(report.passed(), "the gate failed:\n{report}");
}

/// Every file under a folder, relative to it.
fn tree(root: &Path) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut queue = vec![root.to_path_buf()];
    while let Some(folder) = queue.pop() {
        for entry in std::fs::read_dir(&folder)
            .unwrap_or_else(|error| panic!("{} cannot be listed: {error}", folder.display()))
        {
            let path = entry.unwrap().path();
            if path.is_dir() {
                queue.push(path);
            } else {
                found.insert(
                    path.strip_prefix(root)
                        .unwrap()
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    found
}

/// The copy of `eval/` this crate carries is the knowledge base's, byte for byte.
///
/// The knowledge base is another repository, so this needs a checkout of it, which a plain
/// `cargo test` does not have. It is therefore not among the tests that run by default — it is
/// listed as ignored, which is true, and not as passed, which would not be. Run it with
/// `FIRE_KB_EVAL_DIR=<checkout>/eval cargo test -p fire-eval --test gate -- --ignored`; asked for
/// without the variable it fails, because a comparison that was not made is not a pass. (With the
/// variable set, the gate above runs over the checkout as well.)
#[test]
#[ignore = "needs a checkout of the knowledge base: set FIRE_KB_EVAL_DIR to its eval/ folder"]
fn the_copy_of_the_eval_folder_is_the_knowledge_bases_own() {
    let theirs = std::env::var_os(EVAL_DIR_ENV)
        .filter(|value| !value.is_empty())
        .unwrap_or_else(|| {
            panic!("{EVAL_DIR_ENV} is not set, so there is nothing to compare the copy with")
        });
    let theirs = Path::new(&theirs);
    let ours = fixtures::carried_eval_dir();
    assert_eq!(
        tree(&ours),
        tree(theirs),
        "the two folders do not hold the same files"
    );
    for name in tree(&ours) {
        // Line endings are the checkout's business; everything else has to be the same bytes.
        let read = |root: &Path| {
            String::from_utf8_lossy(&std::fs::read(root.join(&name)).unwrap()).replace("\r\n", "\n")
        };
        assert_eq!(
            read(&ours),
            read(theirs),
            "{name} differs between Fire's copy and the knowledge base's eval/"
        );
    }
}
