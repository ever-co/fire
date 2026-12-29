// SPDX-License-Identifier: Apache-2.0
//! The record of a benchmark (spec F06, D-F06-29, D-F06-34): what was measured, beside the
//! load it was measured under, and the signed row when one can be stated.

use std::collections::BTreeMap;

use fire_kb::facts::{FactValue, MapFacts};
use fire_kb::predicate::{Context, Truth, evaluate};
use fire_state::{RecordFile, RelPath, StateDir, StateError, StateLock, layout};
use fire_types::bench::{
    BenchRecord, Held, NoRow, NoRowCode, RecordKb, RequestSample, Requirement, TestRecord,
};
use fire_types::kb::bench::{
    BenchProfile, BenchTest, PromptSizing, RESULT_SCHEMA, ResultRow, RowConditions, RowEngine,
    RowEstimate, RowHardware, RowMeasurement, RowModel, RowPlacement, RowProcess, RowSource,
    TestKind,
};
use fire_types::measure::{LoadReport, LoadSample};
use fire_types::{MachineId, RunId, SCHEMA_VERSION, ServiceId, Timestamp};

/// What the caller states of what was measured: the instance, and the machine, the engine
/// and the model a row would be of. The benchmark measures; who was measured is the
/// caller's knowledge.
#[derive(Debug, Clone, PartialEq)]
pub struct Subject {
    /// The local installation. This id stays outside the anonymous result row.
    pub machine_id: MachineId,
    /// The run the benchmark is part of. `None`: it is not part of one.
    pub run_id: Option<RunId>,
    /// The instance that was measured.
    pub service_id: ServiceId,
    /// The machine, in the row's shape, as [`crate::hardware`] gives it from the machine
    /// profile — or why it cannot be stated, and then no row is.
    pub hardware: Result<RowHardware, NoRow>,
    /// The engine, as it was started.
    pub engine: RowEngine,
    /// The model.
    pub model: RowModel,
    /// Where the model's memory was. `None`: not stated.
    pub placement: Option<RowPlacement>,
    /// Whether the machine was on mains power: the probe's `power.ac_online`. `None`: the
    /// probe could not say — which is never written as `false`.
    pub on_ac: Option<bool>,
    /// Whether the processor was being slowed for heat. `None`: not known.
    pub thermal_throttle: Option<bool>,
    /// What the plan showed for the figures the benchmark measures. `None`: it showed none.
    pub estimate: Option<RowEstimate>,
    /// The licence a row of this machine is given under.
    pub licence: String,
    /// How many other engines were loaded while it was measured (the knowledge base's
    /// D-K07-30; spec F06). `None`: not known — never nought for that reason.
    pub engines_beside: Option<u32>,
    /// The knowledge-base release the benchmark is made under, and its trust (spec F18,
    /// `AR-F06-41`). `None`: not stated, and then the record's row is never shared.
    pub kb: Option<RecordKb>,
    /// Every tuning knob that was not at its base value while this was measured (spec F06,
    /// D-F06-111): a tuning's trial states them, and the row carries them as
    /// `conditions.knobs`. Absent or empty: the engine ran as the plan started it.
    pub knobs: Option<fire_types::tuning::Configuration>,
    /// How the engine was started to draft tokens (spec F06, D-F06-114), as the instance it was
    /// started from states it. `None`: not stated.
    pub drafting: Option<fire_types::service::Drafting>,
}

/// Builds the record of one benchmark: `tests` as [`crate::benchmark`] gave them, `load`
/// over the benchmark's own window, and `report` of the instance's start when it was
/// measured. The signed row is stated when it can be; when it cannot, the record says why.
pub fn record(
    profile: &BenchProfile,
    tests: Vec<TestRecord>,
    load: LoadSample,
    report: Option<&LoadReport>,
    subject: &Subject,
) -> BenchRecord {
    let require = requirement(profile, &load, subject);
    let (row, no_row) = match row(profile, &tests, &load, report, subject, &require) {
        Ok(row) => (Some(row), None),
        Err(no_row) => (None, Some(no_row)),
    };
    BenchRecord {
        schema_version: SCHEMA_VERSION,
        // A fresh identifier of the same alphabet as a run's.
        record_id: RunId::generate().to_string().replacen("run_", "rec_", 1),
        machine_id: Some(subject.machine_id),
        at: Timestamp::now(),
        run_id: subject.run_id,
        service_id: subject.service_id,
        profile: profile.id.clone(),
        require,
        load,
        tests,
        drafting: subject.drafting.clone(),
        row,
        no_row,
        kb: subject.kb,
    }
}

/// Adds `record` to `bench/results.jsonl` of the state root, whose lock the caller holds. A
/// record is never taken back: an undo does not name this file (spec F01, D-F01-31).
pub fn append(dir: &StateDir, lock: &StateLock, record: &BenchRecord) -> Result<(), StateError> {
    let file = RecordFile::new(dir, RelPath::new(layout::files::BENCH_RESULTS)?);
    if record.machine_id.is_some() {
        return file.append(lock, record);
    }
    // Appending a previously read legacy record also creates a new line. Leave its source intact.
    let install =
        fire_state::inspect(dir.root())?
            .install
            .ok_or_else(|| StateError::NotInitialised {
                root: dir.root().to_path_buf(),
            })?;
    let mut local = record.clone();
    local.machine_id = Some(install.machine_id);
    file.append(lock, &local)
}

/// Whether what the profile requires of the machine held: judged by the profile's own
/// predicate over the facts of this measurement, never by a figure of this crate.
fn requirement(profile: &BenchProfile, load: &LoadSample, subject: &Subject) -> Requirement {
    let Some(predicate) = &profile.require else {
        return Requirement {
            held: Held::NotRequired,
            unknown: Vec::new(),
        };
    };
    let mut facts = MapFacts::new()
        .with("load.window_ms", FactValue::Number(figure(load.window_ms)))
        .with(
            "load.logical_processors",
            FactValue::Number(f64::from(load.logical_processors)),
        );
    let numbers = [
        ("load.cpu_busy_percent", load.cpu_busy_percent),
        ("load.cpu_other_percent", load.cpu_other_percent),
        (
            "load.memory_total_bytes",
            load.memory_total_bytes.map(figure),
        ),
        (
            "load.memory_available_bytes",
            load.memory_available_bytes.map(figure),
        ),
    ];
    for (name, value) in numbers {
        if let Some(value) = value {
            facts = facts.with(name, FactValue::Number(value));
        }
    }
    if let Some(on_ac) = subject.on_ac {
        facts = facts.with("power.ac_online", FactValue::Bool(on_ac));
    }
    let outcome = evaluate(predicate, &facts, &Context::default());
    Requirement {
        held: match outcome.truth {
            Truth::True => Held::Held,
            Truth::False => Held::NotMet,
            Truth::Unknown => Held::Unknown,
        },
        unknown: outcome.unknown,
    }
}

/// The signed row, or why none can be stated.
fn row(
    profile: &BenchProfile,
    tests: &[TestRecord],
    load: &LoadSample,
    report: Option<&LoadReport>,
    subject: &Subject,
    require: &Requirement,
) -> Result<ResultRow, NoRow> {
    let no = |code, fact: Option<&str>| NoRow {
        code,
        fact: fact.map(str::to_owned),
    };
    let hardware = subject.hardware.clone()?;
    let measurements: Vec<RowMeasurement> = profile
        .tests
        .iter()
        .zip(tests)
        .filter_map(|(asked, measured)| measurement(*asked, measured, report))
        .collect();
    if measurements.is_empty() {
        return Err(no(NoRowCode::NothingMeasured, None));
    }
    let now = Timestamp::now();
    let day: String = now.to_string().chars().take(10).collect();
    let submitted = day
        .parse()
        .map_err(|_| no(NoRowCode::NothingMeasured, None))?;
    Ok(ResultRow {
        schema: RESULT_SCHEMA.to_owned(),
        // A row's id is its own; a fresh identifier of the same alphabet serves.
        row_id: RunId::generate().to_string().replacen("run_", "row_", 1),
        submitted,
        source: RowSource::Ours,
        source_url: None,
        licence: subject.licence.clone(),
        hardware,
        engine: subject.engine.clone(),
        model: subject.model.clone(),
        placement: subject.placement,
        measurements,
        process: report.and_then(process),
        estimate_at_time: subject.estimate,
        // What the row implies for the prior table is the estimator's arithmetic, which the
        // caller runs over the plan it has (spec F06, D-F06-91).
        coefficients: None,
        conditions: RowConditions {
            // Stated as the machine gave them: one it could not give is `null`.
            on_ac: subject.on_ac,
            thermal_throttle: subject.thermal_throttle,
            other_gpu_load_percent: None,
            cpu_other_percent: load.cpu_other_percent,
            memory_available_gib: load
                .memory_available_bytes
                .map(|bytes| figure(bytes) / BYTES_PER_GIB),
            cpu_busy_percent: load.cpu_busy_percent,
            logical_processors: Some(load.logical_processors),
            load_window_ms: Some(load.window_ms).filter(|window| *window > 0),
            require_held: match require.held {
                Held::Held => Some(true),
                Held::NotMet => Some(false),
                Held::Unknown | Held::NotRequired => None,
            },
            // How many other engines were loaded: the caller's to state, and absent is never
            // nought (spec F06).
            engines_beside: subject.engines_beside,
            // A row measured with a knob changed says which (spec F06, D-F06-111).
            knobs: subject.knobs.clone().filter(|knobs| !knobs.is_empty()),
        },
        profile: profile.id.clone(),
    })
}

/// The bytes in a gibibyte, the unit the row states memory in.
const BYTES_PER_GIB: f64 = 1_073_741_824.0;

/// A count as a figure. Counts of milliseconds, tokens and bytes are far below the point
/// where a float stops telling whole numbers apart.
#[allow(clippy::cast_precision_loss)]
const fn figure(count: u64) -> f64 {
    count as f64
}

/// One measurement of the row, from one test's samples: what the profile asked, the figure,
/// and beside them the engine's own counts and Fire's share. `None`: the test gave no
/// figure.
fn measurement(
    asked: BenchTest,
    measured: &TestRecord,
    report: Option<&LoadReport>,
) -> Option<RowMeasurement> {
    let counted = |of: fn(&RequestSample) -> Option<u64>| measured.samples.iter().find_map(of);
    let waits: Vec<f64> = measured
        .samples
        .iter()
        .filter_map(|sample| sample.server.map(|server| figure(server.queued_ms)))
        .collect();
    let blank = RowMeasurement {
        test: measured.test,
        tokens: asked.tokens,
        depth: asked.depth,
        prompt_tokens: asked.prompt_tokens,
        tps: None,
        std: None,
        ms: None,
        value: None,
        engine_prompt_tokens: counted(|sample| sample.prompt_tokens),
        engine_completion_tokens: counted(|sample| sample.completion_tokens),
        // The length that was sent was chosen with the release's estimator, or not chosen
        // at all: it is never the engine's count, which is only known afterwards.
        prompt_sizing: measured.sent_is_estimate.then_some(PromptSizing::Estimate),
        in_flight: measured
            .samples
            .iter()
            .filter_map(|sample| sample.server.map(|server| server.in_flight))
            .max(),
        queued_ms: middle(&waits),
        streams: asked.streams,
    };
    match measured.test {
        // The time an instance took to load is its start's, measured by the supervisor.
        TestKind::Load => report.map(|report| RowMeasurement {
            ms: Some(figure(report.load_ms)),
            ..blank
        }),
        _ if measured.absent.is_some() => None,
        kind => {
            let values = values(kind, measured);
            let mid = Some(middle(&values)?);
            let std = spread(&values);
            Some(match kind {
                // A rate of tokens.
                TestKind::Tg | TestKind::Pp | TestKind::EmbTps | TestKind::TgStreams => {
                    RowMeasurement {
                        tps: mid,
                        std,
                        ..blank
                    }
                }
                // A time in milliseconds.
                TestKind::Ttft | TestKind::TtsTtfaMs => RowMeasurement {
                    ms: mid,
                    std,
                    ..blank
                },
                // A figure in the test's own unit: a share of real time, seconds of an image
                // or a clip (spec F06, D-F06-85).
                _ => RowMeasurement {
                    value: mid,
                    std,
                    ..blank
                },
            })
        }
    }
}

/// The figure of each repetition of a test that has one, in the test's unit (spec F06,
/// D-F06-35, D-F06-85): a rate is the engine's count over the time Fire measured, a share of
/// real time the time over the audio's length, an image or a clip its time in seconds.
pub(crate) fn values(kind: TestKind, measured: &TestRecord) -> Vec<f64> {
    let samples = &measured.samples;
    let seconds = |us: u64| figure(us) / 1_000_000.0;
    match kind {
        TestKind::Tg => speeds(samples, |sample| {
            Some((sample.completion_tokens?, sample.stream_ms?))
        }),
        TestKind::Pp => speeds(samples, |sample| {
            Some((sample.prompt_tokens?, sample.first_byte_ms?))
        }),
        TestKind::Ttft | TestKind::TtsTtfaMs => samples
            .iter()
            .filter_map(|sample| sample.first_byte_ms)
            .map(figure)
            .collect(),
        TestKind::EmbTps => samples
            .iter()
            .filter_map(|sample| Some((sample.prompt_tokens?, sample.answer_us?)))
            .filter(|(_, us)| *us > 0)
            .map(|(tokens, us)| figure(tokens) / seconds(us))
            .collect(),
        TestKind::AsrRtf => {
            let Some(clip) = measured.clip_ms.filter(|ms| *ms > 0) else {
                return Vec::new();
            };
            samples
                .iter()
                .filter_map(|sample| sample.answer_us)
                .map(|us| seconds(us) / (figure(clip) / 1000.0))
                .collect()
        }
        TestKind::TtsRtf => samples
            .iter()
            .filter_map(|sample| Some((sample.answer_us?, sample.audio_us?)))
            .filter(|(_, audio)| *audio > 0)
            .map(|(us, audio)| figure(us) / figure(audio))
            .collect(),
        TestKind::ImgS | TestKind::VidS => samples
            .iter()
            .filter_map(|sample| sample.answer_us)
            .map(seconds)
            .collect(),
        // No client of this build measures several streams at once (spec F06, D-F06-112).
        TestKind::Load | TestKind::TgStreams => Vec::new(),
    }
}

/// Tokens per second of each repetition that has both a count and a time that is not
/// nought: the engine's count over the time Fire measured.
pub(crate) fn speeds(
    samples: &[RequestSample],
    of: fn(&RequestSample) -> Option<(u64, u64)>,
) -> Vec<f64> {
    samples
        .iter()
        .filter_map(of)
        .filter(|(_, ms)| *ms > 0)
        .map(|(tokens, ms)| figure(tokens) * 1000.0 / figure(ms))
        .collect()
}

/// The middle value. `None`: there is none.
pub(crate) fn middle(values: &[f64]) -> Option<f64> {
    let mut sorted = values.to_vec();
    sorted.sort_by(f64::total_cmp);
    let half = sorted.len() / 2;
    match sorted.len() {
        0 => None,
        count if count % 2 == 1 => Some(sorted[half]),
        _ => Some(f64::midpoint(sorted[half - 1], sorted[half])),
    }
}

/// The spread of the repetitions: their standard deviation. `None`: fewer than two.
fn spread(values: &[f64]) -> Option<f64> {
    if values.len() < 2 {
        return None;
    }
    let count = figure(values.len() as u64);
    let mean = values.iter().sum::<f64>() / count;
    let squares: f64 = values.iter().map(|value| (value - mean).powi(2)).sum();
    Some((squares / (count - 1.0)).sqrt())
}

/// What the engine's process held, in the row's shape. `None`: no figure was read.
fn process(report: &LoadReport) -> Option<RowProcess> {
    let sample = &report.process;
    let mut source = BTreeMap::new();
    let figures = [
        (
            "resident_bytes",
            sample.resident_bytes,
            &sample.source.resident_bytes,
        ),
        (
            "resident_peak_bytes",
            sample.resident_peak_bytes,
            &sample.source.resident_peak_bytes,
        ),
        (
            "private_bytes",
            sample.private_bytes,
            &sample.source.private_bytes,
        ),
    ];
    for (name, figure, counter) in figures {
        if let (Some(_), Some(counter)) = (figure, counter) {
            source.insert(name.to_owned(), counter.clone());
        }
    }
    (!source.is_empty()).then(|| RowProcess {
        scope: sample.scope,
        resident_bytes: sample
            .resident_bytes
            .filter(|_| source.contains_key("resident_bytes")),
        resident_peak_bytes: sample
            .resident_peak_bytes
            .filter(|_| source.contains_key("resident_peak_bytes")),
        private_bytes: sample
            .private_bytes
            .filter(|_| source.contains_key("private_bytes")),
        source,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_middle_and_the_spread_of_repetitions() {
        assert_eq!(middle(&[]), None);
        assert_eq!(middle(&[3.0]), Some(3.0));
        assert_eq!(middle(&[9.0, 1.0, 5.0]), Some(5.0));
        assert_eq!(middle(&[4.0, 2.0]), Some(3.0));
        assert_eq!(spread(&[3.0]), None, "one repetition has no spread");
        assert_eq!(spread(&[2.0, 4.0]), Some(2.0_f64.sqrt()));
    }

    #[test]
    fn a_speed_is_the_engines_count_over_the_time_fire_measured() {
        let sample = |tokens: Option<u64>, ms: Option<u64>| RequestSample {
            status: Some(200),
            first_byte_ms: ms,
            stream_ms: ms,
            answer_us: None,
            audio_us: None,
            prompt_tokens: tokens,
            completion_tokens: tokens,
            server: None,
            cut: None,
        };
        let of = |sample: &RequestSample| Some((sample.completion_tokens?, sample.stream_ms?));
        // 30 tokens in 1500 ms; a repetition with no count, and one with no time, give none.
        let all = [
            sample(Some(30), Some(1500)),
            sample(None, Some(1500)),
            sample(Some(30), Some(0)),
            sample(Some(30), None),
        ];
        assert_eq!(speeds(&all, of), [20.0]);
    }
}
