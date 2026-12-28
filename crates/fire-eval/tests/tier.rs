// SPDX-License-Identifier: Apache-2.0
//! The tier of model candidates never reaches a default plan (spec F09, D-F09-142, A-F09-77 in
//! part).
//!
//! The release is the gate's published one with a tier of four real candidates in place of its
//! own (`fixtures/tier`), synced through Fire's trust boundary; the tier is fetched and checked
//! as `fire kb sync --candidates` does, and every candidate is taken, as naming each with
//! `--model` would. Then each machine of the knowledge base's evaluation set is planned for, at
//! every intent, with no brain: the plan is the one made over the same release with nothing
//! taken, to the byte, and no gate run counts a model nobody has run.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use fire_brain::NoBrain;
use fire_eval::fixtures;
use fire_eval::harness::Bench;
use fire_kb::test_support::write_with_tier;
use fire_kb::{DirSource, Kb};
use fire_state::StateLock;
use fire_types::kb::Slot;

/// What the knowledge base's evaluation set plans for with `release` in `root`: each machine at
/// each intent, with no brain, by its fingerprint and by how many gate violations a model nobody
/// has run caused.
fn plans(release: &Path, root: &Path) -> (Vec<String>, usize) {
    let bench = Bench::open(release, root).unwrap();
    let release = bench.release().unwrap();
    let eval = fixtures::eval_dir();
    let machines = fixtures::machines(&eval).unwrap();
    let intents = fixtures::gate(&eval).unwrap().intents;
    let mut fingerprints = Vec::new();
    let mut untested = 0;
    for machine in &machines {
        for &intent in &intents {
            let result = bench
                .run(release, machine, intent, &[Slot::Text], &NoBrain::new())
                .unwrap();
            untested += result.untested.len();
            fingerprints.push(format!(
                "{} {intent:?} {}",
                machine.name, result.fingerprint
            ));
        }
    }
    (fingerprints, untested)
}

#[test]
fn every_candidate_taken_changes_no_default_plan_of_the_evaluation_set() {
    let made = tempfile::tempdir().unwrap();
    let release = made.path().join("release");
    write_with_tier(
        &fixtures::release_dir(fixtures::GATE_RELEASE),
        &fixtures::tier_dir(),
        &release,
    )
    .unwrap();
    let without = tempfile::tempdir().unwrap();

    // The same release in another root: the tier fetched, checked, and every line taken.
    let with = tempfile::tempdir().unwrap();
    fixtures::sync_release(&release, with.path()).unwrap();
    let lock = StateLock::acquire(with.path(), "eval", fire_kb::FIRE_VERSION).unwrap();
    let kb = Kb::open(with.path()).unwrap();
    let fetched = kb
        .fetch_candidates(&lock, &DirSource::open(&release).unwrap())
        .unwrap();
    let tier = kb.candidates().unwrap();
    let mut taken = 0;
    tier.each(|line| {
        fire_kb::candidates::take(kb.store(), &lock, line.clone(), &tier).unwrap();
        taken += 1;
        true
    })
    .unwrap();
    drop(lock);
    assert_eq!(taken, 4, "{fetched:?}");
    assert_eq!(
        Kb::open(with.path())
            .unwrap()
            .release()
            .unwrap()
            .taken()
            .len(),
        4
    );

    // The two roots planned side by side: each run is the machine's alone.
    let ((before, none), (after, untested)) = std::thread::scope(|scope| {
        let plain = scope.spawn(|| plans(&release, without.path()));
        let taken = scope.spawn(|| plans(&release, with.path()));
        (plain.join().unwrap(), taken.join().unwrap())
    });
    assert_eq!(none, 0);
    assert_eq!(untested, 0, "a default plan held a model nobody has run");
    assert_eq!(after, before, "taking a candidate changed a default plan");
}
