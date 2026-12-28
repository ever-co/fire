// SPDX-License-Identifier: Apache-2.0
//! A calibration of this machine from what a benchmark recorded (spec F06, D-F06-30, D-F06-31,
//! D-F06-37).

use fire_types::bench::{BenchRecord, Held};
use fire_types::calibration::{
    BufferCalibration, BufferObservation, Calibration, SpeedCalibration, SpeedObservation,
    WorkingSetCalibration,
};
use fire_types::kb::bench::TestKind;
use fire_types::kb::{BufferBasis, MemoryPool};
use fire_types::measure::LoadReport;
use fire_types::{EvidenceLevel, RankedCandidate, Timestamp};

use crate::record::{middle, values};

/// Why one half of a calibration was not taken from a record.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Skipped {
    /// The profile's requirement of the machine did not hold, or could not be judged: what
    /// was measured on a busy machine replaces nothing.
    RequirementNotHeld,
    /// The record has no generation figure: no count from the engine, or no time.
    NoGenerationFigure,
    /// The plan's speed was calibrated already, and the calibration it was calibrated with is
    /// not the one given: the prior's own figure cannot be recovered.
    PriorNotKnown,
    /// The plan does not place everything in main memory, where the engine's private memory
    /// is what it holds.
    NotInMainMemory,
    /// The start's sample has no private memory with the counter it was read from.
    NoPrivateMemory,
    /// The engine held less than its plan states without the proposal terms: nothing can be
    /// called its buffers.
    BelowPlan,
    /// The calibration is of another machine.
    OtherMachine,
    /// The plan holds a working set: what the engine held beyond what is known is observed as
    /// that, and not split into buffers as well (spec F06, D-F06-89).
    HoldsWorkingSet,
    /// The plan holds no working set, so there is none to observe.
    NoWorkingSet,
}

impl Skipped {
    /// The code a journal says it with.
    pub const fn code(self) -> &'static str {
        match self {
            Self::RequirementNotHeld => "REQUIREMENT_NOT_HELD",
            Self::NoGenerationFigure => "NO_GENERATION_FIGURE",
            Self::PriorNotKnown => "PRIOR_NOT_KNOWN",
            Self::NotInMainMemory => "NOT_IN_MAIN_MEMORY",
            Self::NoPrivateMemory => "NO_PRIVATE_MEMORY",
            Self::BelowPlan => "BELOW_PLAN",
            Self::OtherMachine => "OTHER_MACHINE",
            Self::HoldsWorkingSet => "HOLDS_WORKING_SET",
            Self::NoWorkingSet => "NO_WORKING_SET",
        }
    }
}

/// The generation figure of a record, in tokens per second: the engine's completion count over
/// the time Fire measured, the middle of the repetitions — the figure a calibration observes and
/// a tuning compares (D-F06-37, D-F06-38). `None`: the record has none.
pub fn generation(record: &BenchRecord) -> Option<f64> {
    figure(record, TestKind::Tg)
}

/// The figure of `metric` in a record, in the metric's unit: the middle of the repetitions of
/// its test (spec F06, D-F06-85, D-F06-88, D-F06-90). `None`: the record has no such figure.
pub fn figure(record: &BenchRecord, metric: TestKind) -> Option<f64> {
    let test = record
        .tests
        .iter()
        .find(|test| test.test == metric && test.absent.is_none())?;
    middle(&values(metric, test)).filter(|value| value.is_finite())
}

/// What a record changed of a calibration.
#[derive(Debug, Clone, PartialEq)]
pub struct Calibrated {
    /// The calibration, whole: the one given with this record's observations added.
    pub calibration: Calibration,
    /// Whether the record gave a speed observation, and why not.
    pub speed: Result<(), Skipped>,
    /// Whether the record gave a buffers observation, and why not.
    pub buffers: Result<(), Skipped>,
    /// Whether the record gave a working-set observation, and why not (spec F06, D-F06-89).
    pub working_set: Result<(), Skipped>,
}

/// Adds what `record` measured of the instance planned as `ranked` to `previous` — a new
/// calibration of the machine `fingerprint` when there is none — and gives it whole.
///
/// `ranked` is the candidate the instance was started from, as the plan ranked it, and
/// `report` its start. Nothing is written: the caller replaces `machine/calibration.json` with
/// the result as an effect of its own.
pub fn calibrate(
    previous: Option<&Calibration>,
    fingerprint: &str,
    record: &BenchRecord,
    ranked: &RankedCandidate,
    report: Option<&LoadReport>,
) -> Calibrated {
    let mut calibration = match previous {
        Some(previous) if previous.is_for(fingerprint) => previous.clone(),
        Some(previous) => {
            return Calibrated {
                calibration: previous.clone(),
                speed: Err(Skipped::OtherMachine),
                buffers: Err(Skipped::OtherMachine),
                working_set: Err(Skipped::OtherMachine),
            };
        }
        None => Calibration::new(fingerprint),
    };
    if !matches!(record.require.held, Held::Held | Held::NotRequired) {
        return Calibrated {
            calibration,
            speed: Err(Skipped::RequirementNotHeld),
            buffers: Err(Skipped::RequirementNotHeld),
            working_set: Err(Skipped::RequirementNotHeld),
        };
    }
    let speed = observe_speed(&mut calibration, previous, record, ranked);
    // A plan that holds a working set observes it, and not its buffers: one remainder is not
    // split into two (D-F06-89).
    let (buffers, working_set) = if ranked.memory.working_set.is_empty() {
        (
            observe_buffers(&mut calibration, record, ranked, report),
            Err(Skipped::NoWorkingSet),
        )
    } else {
        (
            Err(Skipped::HoldsWorkingSet),
            observe_working_set(&mut calibration, record, ranked, report),
        )
    };
    if speed.is_ok() || buffers.is_ok() || working_set.is_ok() {
        calibration.updated = Timestamp::now();
    }
    Calibrated {
        calibration,
        speed,
        buffers,
        working_set,
    }
}

/// What the plan estimated for the figure a calibration observes: the metric, the middle of the
/// estimate, the level it rests on and the devices that held the weights. For `text`,
/// generation; for another slot, its own figure (D-F06-88).
fn estimated(ranked: &RankedCandidate) -> Option<(TestKind, f64, EvidenceLevel, Vec<String>)> {
    if let Some(speed) = &ranked.speed {
        let devices = speed.basis.iter().map(|basis| basis.device.clone());
        return Some((
            TestKind::Tg,
            speed.tg_tps.mid,
            speed.level,
            devices.collect(),
        ));
    }
    let estimate = ranked.estimate.as_ref()?;
    let devices = estimate.basis.iter().map(|basis| basis.device.clone());
    Some((
        estimate.metric,
        estimate.figure.mid,
        estimate.level,
        devices.collect(),
    ))
}

fn observe_speed(
    calibration: &mut Calibration,
    previous: Option<&Calibration>,
    record: &BenchRecord,
    ranked: &RankedCandidate,
) -> Result<(), Skipped> {
    // Text is calibrated by its generation, another slot by its own figure (D-F06-72,
    // D-F06-88).
    let (metric, mid, level, devices) = estimated(ranked).ok_or(Skipped::NoGenerationFigure)?;
    let measured = figure(record, metric).ok_or(Skipped::NoGenerationFigure)?;
    let better = metric.higher_is_better();

    let engine = &ranked.candidate.engine;
    let backend = ranked.candidate.backend;
    // The prior's own figure: the plan's, or — where the plan was calibrated already — the
    // plan's undone by the ratio it was calibrated with, in the direction it was applied.
    let prior = if level == EvidenceLevel::Prior {
        mid
    } else {
        let applied = previous
            .and_then(|previous| previous.speed_of(metric, engine, backend, &devices))
            .ok_or(Skipped::PriorNotKnown)?;
        if better {
            mid / applied.ratio
        } else {
            mid * applied.ratio
        }
    };
    if !(prior.is_finite() && prior > 0.0 && measured.is_finite() && measured > 0.0) {
        return Err(Skipped::PriorNotKnown);
    }

    let observation = SpeedObservation {
        record_id: record.record_id.clone(),
        measured_tps: measured,
        prior_tps: prior,
    };
    let at = calibration.speeds.iter().position(|entry| {
        entry.metric.unwrap_or(TestKind::Tg) == metric
            && &entry.engine == engine
            && entry.backend == backend
            && entry.devices == devices
    });
    let at = at.unwrap_or_else(|| {
        calibration.speeds.push(SpeedCalibration {
            engine: engine.clone(),
            backend,
            devices,
            // Generation is written as every entry before M6 was: absent reads as `tg`
            // (D-F06-72).
            metric: (metric != TestKind::Tg).then_some(metric),
            ratio: 1.0,
            observations: Vec::new(),
        });
        calibration.speeds.len() - 1
    });
    let entry = &mut calibration.speeds[at];
    entry.observations.push(observation);
    // Always a speed in the better direction: measured over prior where more is better, prior
    // over measured where less is.
    let ratios: Vec<f64> = entry
        .observations
        .iter()
        .map(|seen| {
            if better {
                seen.measured_tps / seen.prior_tps
            } else {
                seen.prior_tps / seen.measured_tps
            }
        })
        .collect();
    entry.ratio = middle(&ratios).unwrap_or(1.0);
    Ok(())
}

fn observe_buffers(
    calibration: &mut Calibration,
    record: &BenchRecord,
    ranked: &RankedCandidate,
    report: Option<&LoadReport>,
) -> Result<(), Skipped> {
    // Only main memory: there the engine's private memory is what it holds. On a card it is
    // not, and nothing is replaced.
    let mut holding = ranked
        .memory
        .devices
        .iter()
        .filter(|device| device.planned_bytes > 0);
    let device = holding.next().ok_or(Skipped::NotInMainMemory)?;
    if holding.next().is_some() || device.pool != MemoryPool::Ram {
        return Err(Skipped::NotInMainMemory);
    }
    let process = &report.ok_or(Skipped::NoPrivateMemory)?.process;
    let (Some(private), Some(source)) = (process.private_bytes, &process.source.private_bytes)
    else {
        return Err(Skipped::NoPrivateMemory);
    };
    let stated: u64 = ranked
        .memory
        .buffers
        .iter()
        .filter(|term| term.basis != BufferBasis::Proposal)
        .map(|term| term.bytes)
        .sum();
    let known = device.weights_bytes + device.kv_bytes + device.state_bytes + stated;
    let bytes = private.checked_sub(known).ok_or(Skipped::BelowPlan)?;

    let engine = &ranked.candidate.engine;
    let backend = ranked.candidate.backend;
    let observation = BufferObservation {
        record_id: record.record_id.clone(),
        bytes,
        source: source.clone(),
    };
    match calibration
        .buffers
        .iter_mut()
        .find(|entry| &entry.engine == engine && entry.backend == backend)
    {
        Some(entry) => {
            entry.observations.push(observation);
            entry.bytes = entry.bytes.max(bytes);
        }
        None => calibration.buffers.push(BufferCalibration {
            engine: engine.clone(),
            backend,
            bytes,
            observations: vec![observation],
        }),
    }
    Ok(())
}

/// The observed working set (D-F06-89): private memory after the start, less the weights, the
/// engine's buffers as the plan counted them and the published working-set terms, where the plan
/// placed everything in main memory and the counter states private memory.
fn observe_working_set(
    calibration: &mut Calibration,
    record: &BenchRecord,
    ranked: &RankedCandidate,
    report: Option<&LoadReport>,
) -> Result<(), Skipped> {
    let mut holding = ranked
        .memory
        .devices
        .iter()
        .filter(|device| device.planned_bytes > 0);
    let device = holding.next().ok_or(Skipped::NotInMainMemory)?;
    if holding.next().is_some() || device.pool != MemoryPool::Ram {
        return Err(Skipped::NotInMainMemory);
    }
    let process = &report.ok_or(Skipped::NoPrivateMemory)?.process;
    let (Some(private), Some(source)) = (process.private_bytes, &process.source.private_bytes)
    else {
        return Err(Skipped::NoPrivateMemory);
    };
    // The terms the release states as known. An observation of an earlier load, which the plan
    // carries as its own term, is what is observed again, so it is not taken off.
    let published: u64 = ranked
        .memory
        .working_set
        .iter()
        .filter(|term| term.basis != BufferBasis::Proposal && term.term != OBSERVED)
        .map(|term| term.bytes)
        .sum();
    let known = device
        .weights_bytes
        .saturating_add(device.kv_bytes)
        .saturating_add(device.state_bytes)
        .saturating_add(device.buffers_bytes.unwrap_or(0))
        .saturating_add(published);
    let bytes = private.checked_sub(known).ok_or(Skipped::BelowPlan)?;

    let engine = &ranked.candidate.engine;
    let backend = ranked.candidate.backend;
    let model = &ranked.candidate.model;
    let observation = BufferObservation {
        record_id: record.record_id.clone(),
        bytes,
        source: source.clone(),
    };
    match calibration
        .working_sets
        .iter_mut()
        .find(|entry| &entry.engine == engine && entry.backend == backend && &entry.model == model)
    {
        Some(entry) => {
            entry.observations.push(observation);
            entry.bytes = entry.bytes.max(bytes);
        }
        None => calibration.working_sets.push(WorkingSetCalibration {
            engine: engine.clone(),
            backend,
            model: model.clone(),
            bytes,
            observations: vec![observation],
        }),
    }
    Ok(())
}

/// The name the estimator gives the term of an observed working set (spec F06, D-F06-72).
const OBSERVED: &str = "observed";
