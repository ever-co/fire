// SPDX-License-Identifier: Apache-2.0
//! The tuning loop (spec F06, D-F06-32, D-F06-38, D-F06-107): configurations tried one after
//! another, inside a time box the caller states, each through trials the caller runs.
//!
//! This module decides the order — a knob at a time, each value on top of the best
//! configuration so far — keeps the clock, writes down every configuration and keeps the best
//! one measured on a machine that met the benchmark's requirement. It starts nothing itself: a
//! trial — a restart with the configuration, its proof, a benchmark — is the caller's, through
//! [`Trials`], with the supervisor and the endpoint the run already holds, and so is whether a
//! configuration fits in the plan's memory ([`Trials::fits`]).

use std::time::Duration;

use fire_types::kb::bench::TestKind;
use fire_types::tuning::{Configuration, TrialOutcome, Tuning, TuningRow, TuningStatus};
use fire_types::{KbRef, RunId, SCHEMA_VERSION, Timestamp};
use serde_json::Value;

/// A clock the tuning reads: how long since the tuning began. The run's is the monotonic
/// clock; a test's moves when the test says.
pub trait Clock {
    /// Time since the tuning began.
    fn elapsed(&self) -> Duration;
}

/// The monotonic clock, from the moment it is made.
#[derive(Debug, Clone, Copy)]
pub struct Monotonic(std::time::Instant);

impl Monotonic {
    /// A clock that starts now.
    pub fn start() -> Self {
        Self(std::time::Instant::now())
    }
}

impl Clock for Monotonic {
    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }
}

/// The time box, as a trial sees it.
pub struct Budget<'a> {
    clock: &'a dyn Clock,
    seconds: u64,
}

impl<'a> Budget<'a> {
    /// The box of `seconds` on `clock`. A caller that runs a trial outside [`tune`] — the
    /// plan's own configuration, measured first — gives it a box of its own.
    pub const fn of(clock: &'a dyn Clock, seconds: u64) -> Self {
        Self { clock, seconds }
    }

    /// Whether the time box has ended. A trial asks between its steps and stops when it has.
    pub fn over(&self) -> bool {
        self.clock.elapsed() >= Duration::from_secs(self.seconds)
    }

    /// What is left of it.
    pub fn left(&self) -> Duration {
        Duration::from_secs(self.seconds).saturating_sub(self.clock.elapsed())
    }
}

/// What one trial gave.
#[derive(Debug, Clone, PartialEq)]
pub enum Trial {
    /// It loaded, verified and was measured. `value` is absent when the engine counted
    /// nothing to measure by.
    Measured {
        /// The metric, in its unit.
        value: Option<f64>,
        /// What the machine was doing.
        load: fire_types::measure::LoadSample,
        /// Whether the benchmark profile's requirement held. `None`: it could not be judged.
        require_held: Option<bool>,
        /// The benchmark record it was measured in.
        record_id: Option<String>,
    },
    /// It did not load, or did not verify: the caller's code says which and why.
    Failed(String),
    /// The time box ended while it was being tried. What was measured before it ended, if
    /// anything, is kept.
    Cut {
        /// A figure measured before the box ended. `None`: none was.
        value: Option<f64>,
        /// The load over what was measured.
        load: Option<fire_types::measure::LoadSample>,
    },
}

/// The trials of one tuning, as the caller runs them.
pub trait Trials {
    /// Starts the engine with `configuration`, proves it and measures it, asking `budget`
    /// between its steps and stopping when it is over.
    fn trial(&mut self, configuration: &Configuration, budget: &Budget<'_>) -> Trial;

    /// Puts the engine back as `configuration` says: the one kept, or the plan's own when
    /// none was. Called once, when the tuning ends.
    fn settle(&mut self, configuration: &Configuration);

    /// Whether `configuration` may be started at all (spec F06, D-F06-108): the caller weighs
    /// what it holds against what the plan has to spare, and says why when it does not fit.
    /// One that does not is never tried and is no row. The default lets every one be tried.
    fn fits(&mut self, configuration: &Configuration) -> bool {
        let _ = configuration;
        true
    }
}

/// One knob a tuning walks: its name, and its values with the base's first (spec F06,
/// D-F06-107).
#[derive(Debug, Clone, PartialEq)]
pub struct KnobValues {
    /// The knob, which is the parameter's name.
    pub name: String,
    /// Its values: the base's first, then every other value to try, in the order to try them.
    pub values: Vec<Value>,
}

/// What a tuning is given.
#[derive(Debug, Clone, PartialEq)]
pub struct Plan {
    /// The run.
    pub run_id: RunId,
    /// The engine.
    pub engine: KbRef,
    /// What each configuration is judged by: the slot's own figure (spec F06, D-F06-73,
    /// D-F06-90), `tg` for text. [`TestKind::higher_is_better`] says which way is better.
    pub metric: TestKind,
    /// The configuration the plan started the engine with.
    pub base: Configuration,
    /// The knobs to walk, in order (see [`base_of`]). A value that is the base's is not tried.
    pub knobs: Vec<KnobValues>,
    /// The time box, in seconds: the tuning article's where it states one, the policy's
    /// otherwise. `None`: neither states one, and nothing is tuned.
    pub budget_seconds: Option<u64>,
    /// The stop rule: when a measured configuration improves on the best so far by less than
    /// this many per cent, the other values of its knob are not tried, and the walk goes on to
    /// the next knob. `None`: no such rule; every configuration is tried while there is time.
    pub stop_gain_below_percent: Option<f64>,
    /// What the plan's own configuration measured, when its benchmark counted. A
    /// configuration is kept only when it beats this. `None`: it was not measured, and the
    /// best configuration measured is kept.
    pub base_value: Option<f64>,
}

/// The configuration of the knobs' bases: each knob at its first value.
pub fn base_of(knobs: &[KnobValues]) -> Configuration {
    knobs
        .iter()
        .filter_map(|knob| Some((knob.name.clone(), knob.values.first()?.clone())))
        .collect()
}

impl Plan {
    /// How many configurations the walk tries at most: each knob's values that are not the
    /// base's, summed — never their product.
    pub fn most(&self) -> usize {
        self.knobs
            .iter()
            .map(|knob| {
                knob.values
                    .iter()
                    .filter(|value| self.base.get(&knob.name) != Some(*value))
                    .count()
            })
            .sum()
    }
}

/// Runs the tuning `plan` through `trials` on `clock`, and hands the document to `save` after
/// every configuration — the caller replaces `runs/<run_id>/tuning.json` with it — and once
/// more at the end. Gives the last document.
pub fn tune(
    plan: &Plan,
    trials: &mut dyn Trials,
    clock: &dyn Clock,
    save: &mut dyn FnMut(&Tuning),
) -> Tuning {
    let mut document = begun(plan);
    let Some(seconds) = plan.budget_seconds else {
        return finish(document, TuningStatus::NoBudget, trials, plan, save);
    };
    if plan.most() == 0 {
        return finish(document, TuningStatus::NothingToTune, trials, plan, save);
    }
    let budget = Budget { clock, seconds };
    let mut status = TuningStatus::Done;
    let mut best: Option<f64> = plan.base_value.filter(|value| value.is_finite());
    // The best configuration so far: every knob's next value is tried on top of it.
    let mut current = plan.base.clone();
    let mut stopped = false;
    let mut position: u32 = 0;
    'walk: for knob in &plan.knobs {
        for value in knob
            .values
            .iter()
            .filter(|value| plan.base.get(&knob.name) != Some(*value))
        {
            if budget.over() {
                status = TuningStatus::BudgetEnded;
                break 'walk;
            }
            let mut configuration = current.clone();
            configuration.insert(knob.name.clone(), value.clone());
            if !trials.fits(&configuration) {
                continue;
            }
            let began = clock.elapsed();
            let trial = trials.trial(&configuration, &budget);
            let elapsed_ms = u64::try_from(clock.elapsed().saturating_sub(began).as_millis())
                .unwrap_or(u64::MAX);
            let row = row(position, &configuration, trial, elapsed_ms);
            position += 1;
            let cut = row.outcome == TrialOutcome::Cut;
            let counted = counts(&row);
            document.rows.push(row);
            document.updated = Timestamp::now();
            save(&document);
            if cut {
                status = TuningStatus::BudgetEnded;
                break 'walk;
            }
            if let Some(value) = counted {
                // The gain is always of the better direction: a rate that rose, a time that fell.
                let gain = best.map(|best| gain(plan.metric, best, value));
                if gain.is_none_or(|gain| gain > 0.0) {
                    current = configuration;
                }
                best = Some(best.map_or(value, |best| better_of(plan.metric, best, value)));
                if let (Some(gain), Some(floor)) = (gain, plan.stop_gain_below_percent)
                    && gain < floor
                {
                    // The rest of this knob would gain no more: the walk goes on to the next.
                    stopped = true;
                    continue 'walk;
                }
            }
        }
    }
    if stopped && status == TuningStatus::Done {
        status = TuningStatus::StoppedNoGain;
    }
    finish(document, status, trials, plan, save)
}

/// The document of `plan` before anything was tried.
fn begun(plan: &Plan) -> Tuning {
    Tuning {
        schema_version: SCHEMA_VERSION,
        run_id: plan.run_id,
        engine: plan.engine.clone(),
        metric: plan.metric.as_str().to_owned(),
        unit: unit_of(plan.metric).to_owned(),
        budget_seconds: plan.budget_seconds,
        base: plan.base.clone(),
        base_value: plan.base_value.filter(|value| value.is_finite()),
        status: TuningStatus::Running,
        rows: Vec::new(),
        kept: None,
        why: String::new(),
        updated: Timestamp::now(),
    }
}

/// The document of a tuning that tried nothing and left the engine as the plan started it,
/// for the reason `why`: a remembered tuning of the same key found nothing better than the
/// plan's own configuration (spec F06, D-F06-110). It ends `DONE`, with no rows; the engine
/// is not started again.
pub fn unchanged(plan: &Plan, why: &str) -> Tuning {
    Tuning {
        status: TuningStatus::Done,
        why: why.to_owned(),
        ..begun(plan)
    }
}

/// A trial as a row of the document. Its outcome is `rejected` until the end, when the one
/// kept is marked.
fn row(position: u32, configuration: &Configuration, trial: Trial, elapsed_ms: u64) -> TuningRow {
    let blank = TuningRow {
        position,
        knobs: configuration.clone(),
        value: None,
        load: None,
        require_held: None,
        outcome: TrialOutcome::Rejected,
        code: None,
        record_id: None,
        elapsed_ms,
    };
    match trial {
        Trial::Measured {
            value,
            load,
            require_held,
            record_id,
        } => TuningRow {
            value: value.filter(|value| value.is_finite()),
            load: Some(load),
            require_held,
            record_id,
            ..blank
        },
        Trial::Failed(code) => TuningRow {
            outcome: TrialOutcome::Failed,
            code: Some(code),
            ..blank
        },
        Trial::Cut { value, load } => TuningRow {
            value: value.filter(|value| value.is_finite()),
            load,
            outcome: TrialOutcome::Cut,
            code: Some("BUDGET_ENDED".to_owned()),
            ..blank
        },
    }
}

/// The value of a row that can be kept: measured, whole, on a machine that met the
/// requirement.
fn counts(row: &TuningRow) -> Option<f64> {
    (row.outcome == TrialOutcome::Rejected && row.require_held == Some(true))
        .then_some(row.value)
        .flatten()
}

/// Marks the one kept, says why, puts the engine back and saves the last document.
fn finish(
    mut document: Tuning,
    status: TuningStatus,
    trials: &mut dyn Trials,
    plan: &Plan,
    save: &mut dyn FnMut(&Tuning),
) -> Tuning {
    document.status = status;
    let higher = plan.metric.higher_is_better();
    let best = document
        .rows
        .iter()
        .filter_map(|row| Some((row.position, counts(row)?)))
        // The best; of two alike, the later one tried, as it has always been.
        .reduce(|kept, next| {
            let beats = if higher {
                next.1 >= kept.1
            } else {
                next.1 <= kept.1
            };
            if beats { next } else { kept }
        })
        .filter(|(_, value)| {
            plan.base_value
                .is_none_or(|base| if higher { *value > base } else { *value < base })
        });
    if let Some((position, value)) = best {
        document.kept = Some(position);
        if let Some(row) = document
            .rows
            .iter_mut()
            .find(|row| row.position == position)
        {
            row.outcome = TrialOutcome::Kept;
        }
        document.why = format!(
            "The best of the configurations measured on a machine that met the benchmark's \
             requirement: {value:.2} {}.",
            document.unit
        );
    } else {
        document.kept = None;
        document.why = match status {
            TuningStatus::NoBudget => "No time is stated for a tuning, by the tuning article or \
                                       by the policy, so nothing was tuned."
                .to_owned(),
            TuningStatus::NothingToTune => {
                "The release states no knob that can be tried.".to_owned()
            }
            _ => "No configuration measured better than the plan's own on a machine that met \
                  the benchmark's requirement, so the engine stays as the plan started it."
                .to_owned(),
        };
    }
    let settled = document
        .kept
        .and_then(|position| document.rows.iter().find(|row| row.position == position))
        .map_or_else(|| plan.base.clone(), |row| row.knobs.clone());
    // An engine no configuration was tried on was never started again: it is not touched.
    if !matches!(status, TuningStatus::NoBudget | TuningStatus::NothingToTune)
        && !document.rows.is_empty()
    {
        trials.settle(&settled);
    }
    document.updated = Timestamp::now();
    save(&document);
    document
}

/// The unit a tuning's document states its figures in.
const fn unit_of(metric: TestKind) -> &'static str {
    match metric {
        TestKind::Tg | TestKind::Pp | TestKind::EmbTps | TestKind::TgStreams => "tokens/s",
        TestKind::Ttft | TestKind::Load | TestKind::TtsTtfaMs => "ms",
        TestKind::AsrRtf | TestKind::TtsRtf => "s/s",
        TestKind::ImgS => "s/image",
        TestKind::VidS => "s/clip",
    }
}

/// The better of two figures of `metric`.
fn better_of(metric: TestKind, one: f64, other: f64) -> f64 {
    if metric.higher_is_better() {
        one.max(other)
    } else {
        one.min(other)
    }
}

/// How much `value` improves on `best`, in per cent of `best`, in the better direction of
/// `metric` (spec F06, D-F06-90): a rate's rise, a time's fall.
fn gain(metric: TestKind, best: f64, value: f64) -> f64 {
    if metric.higher_is_better() {
        (value - best) / best * 100.0
    } else {
        (best - value) / best * 100.0
    }
}
