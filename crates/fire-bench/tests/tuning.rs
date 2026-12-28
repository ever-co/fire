// SPDX-License-Identifier: Apache-2.0
//! The tuning loop, with a clock the test moves and trials the test states (spec F06,
//! D-F06-32, D-F06-38, D-F06-107). Nothing here waits for time to pass: the clock moves when a
//! trial says it took so long.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::cell::Cell;
use std::time::Duration;

use fire_bench::{Budget, Clock, KnobValues, Plan, Trial, Trials, base_of, tune};
use fire_types::measure::LoadSample;
use fire_types::tuning::{Configuration, TrialOutcome, Tuning, TuningStatus};
use fire_types::{KbRef, RunId};
use serde_json::json;

/// A clock that moves only when the test moves it.
#[derive(Default)]
struct TestClock(Cell<Duration>);

impl Clock for TestClock {
    fn elapsed(&self) -> Duration {
        self.0.get()
    }
}

fn load(other: f64) -> LoadSample {
    serde_json::from_value(json!({
        "at": "2026-11-15T10:00:00.000Z", "window_ms": 20000, "logical_processors": 4,
        "cpu_busy_percent": other + 25.0, "cpu_other_percent": other
    }))
    .unwrap()
}

/// What the test says each configuration does, by the value of the knob it varies.
struct Scripted<'c> {
    clock: &'c TestClock,
    /// For each configuration tried, in order: how long it takes, and what it gives.
    script: Vec<(Duration, Trial)>,
    tried: Vec<Configuration>,
    settled: Option<Configuration>,
    /// The configurations that do not fit in the plan's memory: never tried.
    too_big: Vec<Configuration>,
    /// The configurations the walk asked about before trying them.
    weighed: Vec<Configuration>,
}

impl Trials for Scripted<'_> {
    fn fits(&mut self, configuration: &Configuration) -> bool {
        self.weighed.push(configuration.clone());
        !self.too_big.contains(configuration)
    }

    fn trial(&mut self, configuration: &Configuration, budget: &Budget<'_>) -> Trial {
        self.tried.push(configuration.clone());
        let (took, gives) = self.script.remove(0);
        self.clock.0.set(self.clock.0.get() + took);
        // A trial that runs past the box stops at it, keeping what it had measured.
        if budget.over() && !matches!(gives, Trial::Cut { .. }) {
            return Trial::Cut {
                value: None,
                load: None,
            };
        }
        gives
    }

    fn settle(&mut self, configuration: &Configuration) {
        self.settled = Some(configuration.clone());
    }
}

fn measured(value: f64, other: f64, held: bool) -> Trial {
    Trial::Measured {
        value: Some(value),
        load: load(other),
        require_held: Some(held),
        record_id: Some(format!("rec_{value}")),
    }
}

fn knob(name: &str, values: &[serde_json::Value]) -> KnobValues {
    KnobValues {
        name: name.to_owned(),
        values: values.to_vec(),
    }
}

/// Two knobs: `threads` at 4 with 2 and 3 to try, then `batch` at 512 with 256.
fn two_knobs() -> Vec<KnobValues> {
    vec![
        knob("threads", &[json!(4), json!(2), json!(3)]),
        knob("batch", &[json!(512), json!(256)]),
    ]
}

fn configuration(threads: i64, batch: i64) -> Configuration {
    [
        ("batch".to_owned(), json!(batch)),
        ("threads".to_owned(), json!(threads)),
    ]
    .into()
}

fn plan(budget: Option<u64>, stop: Option<f64>) -> Plan {
    let knobs = two_knobs();
    Plan {
        run_id: RunId::generate(),
        engine: KbRef::from("engine.one"),
        base: base_of(&knobs),
        knobs,
        budget_seconds: budget,
        stop_gain_below_percent: stop,
        base_value: Some(6.0),
        metric: fire_types::kb::bench::TestKind::Tg,
    }
}

fn run(plan: &Plan, script: Vec<(Duration, Trial)>) -> (Tuning, Vec<Tuning>, Scripted<'static>) {
    run_with(plan, script, Vec::new())
}

fn run_with(
    plan: &Plan,
    script: Vec<(Duration, Trial)>,
    too_big: Vec<Configuration>,
) -> (Tuning, Vec<Tuning>, Scripted<'static>) {
    let clock: &'static TestClock = Box::leak(Box::default());
    let mut trials = Scripted {
        clock,
        script,
        tried: Vec::new(),
        settled: None,
        too_big,
        weighed: Vec::new(),
    };
    let mut saved = Vec::new();
    let last = tune(plan, &mut trials, clock, &mut |document: &Tuning| {
        saved.push(document.clone());
    });
    (last, saved, trials)
}

#[test]
fn a_knob_at_a_time_each_value_on_top_of_the_best_so_far() {
    // The base is every knob's first value.
    assert_eq!(base_of(&two_knobs()), configuration(4, 512));
    // A walk with nothing better than the plan tries each value off the base: one knob at a
    // time, never their product.
    let plan = plan(Some(300), None);
    assert_eq!(plan.most(), 3);
    let (_, _, trials) = run(
        &plan,
        vec![
            (Duration::from_secs(10), measured(5.0, 2.0, true)),
            (Duration::from_secs(10), measured(5.5, 2.0, true)),
            (Duration::from_secs(10), measured(4.0, 2.0, true)),
        ],
    );
    assert_eq!(
        trials.tried,
        [
            configuration(2, 512),
            configuration(3, 512),
            configuration(4, 256)
        ]
    );
    // D-F06-107: once a value is better, the next knob is tried on top of it. Two threads beat
    // the plan's 6.0, three do not; the batch is then tried with two threads.
    let (last, _, trials) = run(
        &plan,
        vec![
            (Duration::from_secs(10), measured(7.0, 2.0, true)),
            (Duration::from_secs(10), measured(6.5, 2.0, true)),
            (Duration::from_secs(10), measured(8.0, 2.0, true)),
        ],
    );
    assert_eq!(
        trials.tried,
        [
            configuration(2, 512),
            configuration(3, 512),
            configuration(2, 256)
        ]
    );
    // The one kept carries both changes that helped.
    assert_eq!(last.kept, Some(2));
    assert_eq!(trials.settled.unwrap(), configuration(2, 256));
    assert_eq!(last.status, TuningStatus::Done);
}

#[test]
fn one_knob_walks_as_the_loop_always_did() {
    // A release's one knob (`threads` today): the trials, the rows and the status are those of
    // D-F06-38 — each value off the base, the stop rule ending the tuning.
    let knobs = vec![knob("threads", &[json!(4), json!(3), json!(2), json!(8)])];
    let one = Plan {
        base: base_of(&knobs),
        knobs,
        ..plan(Some(300), Some(3.0))
    };
    let (last, _, trials) = run(
        &one,
        vec![
            (Duration::from_secs(10), measured(7.0, 2.0, true)),
            (Duration::from_secs(10), measured(7.1, 2.0, true)),
            (Duration::from_secs(10), measured(9.0, 2.0, true)),
        ],
    );
    let threads: Vec<i64> = trials
        .tried
        .iter()
        .map(|tried| tried["threads"].as_i64().unwrap())
        .collect();
    assert_eq!(threads, [3, 2]);
    assert_eq!(last.status, TuningStatus::StoppedNoGain);
    assert_eq!(last.kept, Some(1));
    assert_eq!(
        last.rows.iter().map(|row| row.position).collect::<Vec<_>>(),
        [0, 1]
    );
}

#[test]
fn the_best_measured_on_a_quiet_machine_is_kept_and_a_failure_has_no_value() {
    let plan = plan(Some(300), None);
    let (last, saved, trials) = run(
        &plan,
        vec![
            (Duration::from_secs(40), measured(6.5, 3.0, true)),
            (
                Duration::from_secs(40),
                Trial::Failed("EXITED_BEFORE_READY".to_owned()),
            ),
            // The fastest, measured while the machine was busy: kept as a row, never kept.
            (Duration::from_secs(40), measured(9.0, 60.0, false)),
        ],
    );
    assert_eq!(last.status, TuningStatus::Done);
    assert_eq!(last.rows.len(), 3);
    assert_eq!(last.kept, Some(0));
    assert_eq!(last.rows[0].outcome, TrialOutcome::Kept);
    assert_eq!(last.rows[1].outcome, TrialOutcome::Failed);
    assert_eq!(
        last.rows[1].value, None,
        "a configuration that did not load has no value"
    );
    assert_eq!(last.rows[1].code.as_deref(), Some("EXITED_BEFORE_READY"));
    assert_eq!(
        (last.rows[2].outcome, last.rows[2].value),
        (TrialOutcome::Rejected, Some(9.0))
    );
    assert_eq!(last.rows[2].require_held, Some(false));
    assert_eq!(last.rows[0].elapsed_ms, 40_000);
    // The document was replaced after every configuration, and once at the end.
    assert_eq!(saved.len(), 4);
    assert_eq!(saved[0].rows.len(), 1);
    assert_eq!(saved[0].status, TuningStatus::Running);
    // The engine is left as the one kept says.
    assert_eq!(trials.settled.unwrap(), last.rows[0].knobs);
    // The written document: a failed row states no value at all.
    let written = serde_json::to_value(&last).unwrap();
    assert!(written["rows"][1].get("value").is_none());
}

#[test]
fn the_box_ends_in_the_middle_of_a_trial_and_what_was_finished_stands() {
    // As on a slow machine: the first setting takes most of the box, the second runs past it.
    let plan = plan(Some(300), None);
    let (last, saved, trials) = run(
        &plan,
        vec![
            (Duration::from_secs(250), measured(6.8, 2.0, true)),
            (Duration::from_secs(120), measured(7.4, 2.0, true)),
            (Duration::from_secs(10), measured(9.9, 2.0, true)),
        ],
    );
    assert_eq!(last.status, TuningStatus::BudgetEnded);
    // The third was never tried; the second is a row, cut, with nothing measured.
    assert_eq!(trials.tried.len(), 2);
    assert_eq!(last.rows.len(), 2);
    assert_eq!(last.rows[1].outcome, TrialOutcome::Cut);
    assert_eq!(last.rows[1].value, None);
    assert_eq!(last.rows[1].code.as_deref(), Some("BUDGET_ENDED"));
    // What was finished stands: the first beat the plan's own 6.0, and is kept.
    assert_eq!(last.kept, Some(0));
    assert_eq!(saved.last().unwrap(), &last);
    assert!(
        saved
            .iter()
            .all(|document| document.budget_seconds == Some(300))
    );
}

#[test]
fn nothing_better_than_the_plan_keeps_the_plan() {
    let plan = plan(Some(300), None);
    let (last, _, trials) = run(
        &plan,
        vec![
            (Duration::from_secs(10), measured(5.0, 2.0, true)),
            (Duration::from_secs(10), measured(5.5, 2.0, true)),
            (Duration::from_secs(10), measured(4.0, 2.0, true)),
        ],
    );
    assert_eq!(last.kept, None);
    assert!(
        last.rows
            .iter()
            .all(|row| row.outcome == TrialOutcome::Rejected)
    );
    assert_eq!(trials.settled.unwrap(), plan.base);
    assert!(last.why.contains("plan"), "{}", last.why);
}

#[test]
fn a_gain_below_the_stop_rule_ends_its_knob_and_the_walk_goes_on() {
    let plan = plan(Some(300), Some(3.0));
    let (last, _, trials) = run(
        &plan,
        vec![
            (Duration::from_secs(10), measured(7.0, 2.0, true)),
            (Duration::from_secs(10), measured(7.1, 2.0, true)),
            (Duration::from_secs(10), measured(9.0, 2.0, true)),
        ],
    );
    assert_eq!(last.status, TuningStatus::StoppedNoGain);
    // Changed by D-F06-107: three threads gained too little, which ends the threads; the batch
    // is still tried — on top of three threads, the best so far — where D-F06-38 ended the
    // whole tuning after two trials.
    assert_eq!(
        trials.tried,
        [
            configuration(2, 512),
            configuration(3, 512),
            configuration(3, 256)
        ]
    );
    assert_eq!(last.kept, Some(2));
}

#[test]
fn a_configuration_that_does_not_fit_is_never_tried_and_is_no_row() {
    // D-F06-108: two threads with the larger batch would hold more than the plan has to spare.
    let plan = plan(Some(300), None);
    let (last, saved, trials) = run_with(
        &plan,
        vec![
            (Duration::from_secs(10), measured(7.0, 2.0, true)),
            (Duration::from_secs(10), measured(6.5, 2.0, true)),
        ],
        vec![configuration(2, 256)],
    );
    assert_eq!(
        trials.weighed,
        [
            configuration(2, 512),
            configuration(3, 512),
            configuration(2, 256)
        ]
    );
    assert_eq!(trials.tried, [configuration(2, 512), configuration(3, 512)]);
    assert_eq!(last.rows.len(), 2);
    assert_eq!(last.status, TuningStatus::Done);
    assert_eq!(last.kept, Some(0));
    // One document per configuration tried, and the last.
    assert_eq!(saved.len(), 3);
    // Nothing fits: nothing is tried, and the engine, never started again, is not touched.
    let (none, _, trials) = run_with(
        &plan,
        Vec::new(),
        vec![
            configuration(2, 512),
            configuration(3, 512),
            configuration(4, 256),
        ],
    );
    assert!(none.rows.is_empty() && trials.tried.is_empty());
    assert_eq!(none.status, TuningStatus::Done);
    assert_eq!(trials.settled, None, "the engine was not touched");
}

#[test]
fn a_tuning_that_tries_nothing_says_why_and_touches_nothing() {
    let plan = plan(Some(300), None);
    let document = fire_bench::unchanged(&plan, "Reused from an earlier run.");
    assert_eq!(document.status, TuningStatus::Done);
    assert!(document.rows.is_empty() && document.kept.is_none());
    assert_eq!(document.base, plan.base);
    assert_eq!(document.why, "Reused from an earlier run.");
}

#[test]
fn without_a_stated_box_nothing_is_tuned_and_the_document_says_so() {
    let plan = plan(None, None);
    let (last, saved, trials) = run(&plan, Vec::new());
    assert_eq!(last.status, TuningStatus::NoBudget);
    assert_eq!(last.budget_seconds, None);
    assert!(last.rows.is_empty() && trials.tried.is_empty());
    assert_eq!(trials.settled, None, "the engine was not touched");
    assert_eq!(saved.len(), 1);
    let written = serde_json::to_value(&last).unwrap();
    assert_eq!(written["status"], "NO_BUDGET");
    assert!(written.get("budget_seconds").is_none());
}

#[test]
fn an_image_engine_keeps_the_fastest_image_and_stops_on_a_gain_in_that_direction() {
    use fire_types::kb::bench::TestKind;
    // Seconds an image: less is better. The base drew one in 60 seconds.
    let image = Plan {
        metric: TestKind::ImgS,
        base_value: Some(60.0),
        ..plan(Some(3600), None)
    };
    let (last, _, trials) = run(
        &image,
        vec![
            (Duration::from_secs(70), measured(55.0, 3.0, true)),
            // The fastest, on a busy machine: a row, never the one kept.
            (Duration::from_secs(70), measured(30.0, 60.0, false)),
            (Duration::from_secs(70), measured(50.0, 3.0, true)),
        ],
    );
    assert_eq!(
        (last.metric.as_str(), last.unit.as_str()),
        ("img_s", "s/image")
    );
    assert_eq!(last.kept, Some(2), "{last:?}");
    assert_eq!(trials.settled.as_ref(), Some(&last.rows[2].knobs));
    assert!(last.why.contains("50.00 s/image"), "{}", last.why);

    // Nothing faster than the base: none is kept, and the engine stays as the plan started it.
    let (slower, _, trials) = run(
        &image,
        vec![
            (Duration::from_secs(70), measured(61.0, 3.0, true)),
            (Duration::from_secs(70), measured(65.0, 3.0, true)),
            (Duration::from_secs(70), measured(70.0, 3.0, true)),
        ],
    );
    assert_eq!(slower.kept, None);
    assert_eq!(trials.settled.as_ref(), Some(&image.base));

    // The stop rule reads the gain in the better direction: from 60 to 59 seconds is a gain of
    // under two per cent, so the rest are not tried.
    let stopping = Plan {
        stop_gain_below_percent: Some(2.0),
        ..image
    };
    let (stopped, _, trials) = run(
        &stopping,
        vec![
            (Duration::from_secs(70), measured(59.0, 3.0, true)),
            (Duration::from_secs(70), measured(20.0, 3.0, true)),
            (Duration::from_secs(70), measured(20.0, 3.0, true)),
        ],
    );
    assert_eq!(stopped.status, TuningStatus::StoppedNoGain);
    // Changed by D-F06-107: the stop ends the threads, and the batch is tried on top of the
    // 59 seconds; it drew one in 20, and is kept.
    assert_eq!(trials.tried.len(), 2);
    assert_eq!(trials.tried[1], configuration(2, 256));
    assert_eq!(stopped.kept, Some(1));
    // And a large gain in that direction goes on: 60 to 30 seconds is fifty per cent.
    let (went_on, _, trials) = run(
        &stopping,
        vec![
            (Duration::from_secs(70), measured(30.0, 3.0, true)),
            (Duration::from_secs(70), measured(29.9, 3.0, true)),
            (Duration::from_secs(70), measured(40.0, 3.0, true)),
        ],
    );
    assert_eq!(went_on.status, TuningStatus::StoppedNoGain);
    // Changed by D-F06-107: after the threads stop, the batch is tried with three threads.
    assert_eq!(trials.tried.len(), 3);
    assert_eq!(trials.tried[2], configuration(3, 256));
    assert_eq!(went_on.kept, Some(1));
}
