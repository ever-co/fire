// SPDX-License-Identifier: Apache-2.0
//! The smoke budget inside `cargo test` (spec F20, A-F20-12): every target, a fixed seed, a few
//! thousand inputs, no panic; and every saved failing input replayed.

use std::fmt::Write as _;

use fire_fuzz::{Budget, SMOKE_INPUTS, SMOKE_SEED};

#[test]
fn every_target_survives_the_smoke_budget() {
    let mut failures = Vec::new();
    for target in fire_fuzz::targets() {
        let seeds = fire_fuzz::seeds(&target);
        assert!(!seeds.is_empty(), "{} has no seed", target.name);
        let outcome = fire_fuzz::run(&target, &seeds, Budget::Inputs(SMOKE_INPUTS), SMOKE_SEED);
        assert_eq!(outcome.inputs.min(SMOKE_INPUTS), outcome.inputs);
        if let Some((input, said)) = outcome.failure {
            // Not written into the repository by a test: the input is printed, to be saved
            // under `regressions/<target>/` by whoever fixes it (or by `cargo xtask fuzz`).
            let hex = input.iter().fold(String::new(), |mut hex, byte| {
                let _ = write!(hex, "{byte:02x}");
                hex
            });
            failures.push(format!("{}: {said}; input {hex}", target.name));
        }
    }
    assert_eq!(failures, Vec::<String>::new());
}

#[test]
fn every_saved_failing_input_is_replayed() {
    for target in fire_fuzz::targets() {
        for (path, input) in fire_fuzz::regressions(target.name) {
            assert_eq!(
                fire_fuzz::call(&target, &input),
                Ok(()),
                "{}",
                path.display()
            );
        }
    }
}

#[test]
fn the_targets_have_distinct_names_and_seeds_that_parse() {
    let targets = fire_fuzz::targets();
    let mut names: Vec<&str> = targets.iter().map(|t| t.name).collect();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), targets.len());
    // The seeds built from the schemas are JSON documents.
    let root = fire_fuzz::repository();
    for name in [
        "release",
        "helper-request",
        "attachment",
        "journal-record",
        "recipe",
    ] {
        let seed = fire_fuzz::targets::from_schema(&root, name);
        let value: serde_json::Value = serde_json::from_slice(&seed).unwrap();
        assert!(value.is_object(), "{name}: {value}");
    }
}

/// `--jobs` (D-F20-39, A-F20-22): four targets at once give, target for target and in the same
/// order, what one at a time gives.
#[test]
fn several_targets_at_once_give_what_one_at_a_time_gives() {
    let targets = fire_fuzz::targets();
    let budget = Budget::Inputs(200);
    let alone = fire_fuzz::run_all(&targets, budget, SMOKE_SEED, 1);
    let together = fire_fuzz::run_all(&targets, budget, SMOKE_SEED, 4);
    assert_eq!(alone.len(), targets.len());
    for ((target, one), four) in targets.iter().zip(&alone).zip(&together) {
        assert_eq!(one.target, target.name);
        assert_eq!(four.target, target.name);
        assert_eq!(one.inputs, four.inputs, "{}", target.name);
        assert_eq!(one.failure, four.failure, "{}", target.name);
    }
}
