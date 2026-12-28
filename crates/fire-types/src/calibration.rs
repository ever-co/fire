// SPDX-License-Identifier: Apache-2.0
//! `machine/calibration.json`: what was measured on this machine, in the form the estimator
//! reads (spec F06, D-F06-30, D-F06-31, D-F06-37).
//!
//! A run replaces the document whole in `BENCH`, right after the record it rests on, with
//! `restore_file` as the inverse (spec F06, D-F06-40).
//! It holds two kinds of figure, each with the records it rests on:
//!
//! - **speed**: for one engine, one backend and the devices that held the weights, the ratio
//!   of the generation speed measured to the one the prior gave;
//! - **buffers**: for one engine and one backend, what the engine was seen to hold beyond the
//!   weights, the cache, the state and the buffer terms the knowledge base publishes — the
//!   figure that replaces the part of its buffers that is a proposal.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::kb::Backend;
use crate::kb::bench::TestKind;
use crate::{KbRef, Timestamp};

/// The calibration of one machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Calibration {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The machine it is of: its profile's `profile_hash`. A calibration is read only for the
    /// machine it is of.
    pub fingerprint: String,
    /// When it was last changed.
    pub updated: Timestamp,
    /// Speeds, one entry per engine, backend and set of devices.
    #[serde(default)]
    pub speeds: Vec<SpeedCalibration>,
    /// Buffers, one entry per engine and backend.
    #[serde(default)]
    pub buffers: Vec<BufferCalibration>,
    /// Working sets, one entry per engine, backend and model (spec F06, D-F06-72). Empty: none
    /// was observed, and the document is written as it was before there could be.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub working_sets: Vec<WorkingSetCalibration>,
}

impl Calibration {
    /// An empty calibration of the machine `fingerprint`.
    pub fn new(fingerprint: &str) -> Self {
        Self {
            schema_version: crate::SCHEMA_VERSION,
            fingerprint: fingerprint.to_owned(),
            updated: Timestamp::now(),
            speeds: Vec::new(),
            buffers: Vec::new(),
            working_sets: Vec::new(),
        }
    }

    /// Whether this is the calibration of the machine `fingerprint`.
    pub fn is_for(&self, fingerprint: &str) -> bool {
        !fingerprint.is_empty() && self.fingerprint == fingerprint
    }

    /// The generation-speed entry of an engine, a backend and the devices that hold its weights:
    /// [`Calibration::speed_of`] for `tg`.
    pub fn speed(
        &self,
        engine: &KbRef,
        backend: Option<Backend>,
        devices: &[String],
    ) -> Option<&SpeedCalibration> {
        self.speed_of(TestKind::Tg, engine, backend, devices)
    }

    /// The entry of one test kind's figure for an engine, a backend and the devices that hold
    /// its weights (spec F06, D-F06-72). An entry that states no metric is of `tg`.
    pub fn speed_of(
        &self,
        metric: TestKind,
        engine: &KbRef,
        backend: Option<Backend>,
        devices: &[String],
    ) -> Option<&SpeedCalibration> {
        self.speeds.iter().find(|entry| {
            entry.metric.unwrap_or(TestKind::Tg) == metric
                && &entry.engine == engine
                && entry.backend == backend
                && entry.devices == devices
        })
    }

    /// The working-set entry of an engine, a backend and a model (spec F06, D-F06-72).
    pub fn working_set(
        &self,
        engine: &KbRef,
        backend: Option<Backend>,
        model: &KbRef,
    ) -> Option<&WorkingSetCalibration> {
        self.working_sets.iter().find(|entry| {
            &entry.engine == engine && entry.backend == backend && &entry.model == model
        })
    }

    /// The buffers entry of an engine and a backend.
    pub fn buffers(&self, engine: &KbRef, backend: Option<Backend>) -> Option<&BufferCalibration> {
        self.buffers
            .iter()
            .find(|entry| &entry.engine == engine && entry.backend == backend)
    }
}

/// What generation speed was measured, against what the prior gave, for one engine on one set
/// of devices.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpeedCalibration {
    /// The engine.
    pub engine: KbRef,
    /// The backend. Absent: the candidate stated none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<Backend>,
    /// The devices that held the weights, in the plan's order.
    pub devices: Vec<String>,
    /// The test kind the ratio is of (spec F06, D-F06-72). Absent: `tg`, as every entry
    /// written before there could be another. The ratio is always of a speed in the better
    /// direction: measured over estimated where more is better, estimated over measured where
    /// less is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<TestKind>,
    /// What an estimate on these devices is multiplied by: the middle value of the
    /// observations' ratios of measured to prior.
    pub ratio: f64,
    /// Every observation the ratio rests on, oldest first. At least one.
    pub observations: Vec<SpeedObservation>,
}

/// One benchmark's generation speed against the prior's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SpeedObservation {
    /// The record of `bench/results.jsonl` it was measured in.
    pub record_id: String,
    /// Measured, in tokens per second: the engine's count over the time Fire measured.
    pub measured_tps: f64,
    /// What the prior gave for the same model at the time, before any calibration, in tokens
    /// per second: the middle of its range.
    pub prior_tps: f64,
}

/// What an engine was seen to hold beyond what a plan states of it, for one engine and backend.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BufferCalibration {
    /// The engine.
    pub engine: KbRef,
    /// The backend. Absent: the candidate stated none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<Backend>,
    /// What replaces the proposal terms of the engine's buffers, in bytes: the largest of the
    /// observations, because what was needed once is needed.
    pub bytes: u64,
    /// Every observation, oldest first. At least one.
    pub observations: Vec<BufferObservation>,
}

/// What a model was seen to hold beyond its weights, its engine's buffers and the working-set
/// terms the knowledge base publishes, for one engine, backend and model (spec F06,
/// D-F06-72): the figure that replaces the proposal terms of the model's working set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WorkingSetCalibration {
    /// The engine.
    pub engine: KbRef,
    /// The backend. Absent: the candidate stated none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<Backend>,
    /// The model.
    pub model: KbRef,
    /// What replaces the proposal terms, in bytes: the largest of the observations.
    pub bytes: u64,
    /// Every observation, oldest first. At least one.
    pub observations: Vec<BufferObservation>,
}

/// One load's observed buffers, or working set.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BufferObservation {
    /// The record of `bench/results.jsonl` the load was measured with.
    pub record_id: String,
    /// The engine's private memory less everything its plan states other than the proposal
    /// terms, in bytes.
    pub bytes: u64,
    /// The system counter the private memory was read from.
    pub source: String,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    /// `machine/calibration.json` as M3 to M5 wrote it, in the order they wrote it.
    const OF_M5: &str = concat!(
        r#"{"schema_version":1,"fingerprint":"a1b2","updated":"2026-11-14T10:00:00.000Z","#,
        r#""speeds":[{"engine":"engine.example","backend":"cpu","devices":["ram"],"#,
        r#""ratio":0.9,"observations":[{"record_id":"bch_1","measured_tps":9.0,"#,
        r#""prior_tps":10.0}]}],"buffers":[]}"#
    );

    #[test]
    fn an_older_plan_and_calibration_read_as_before() {
        let calibration: Calibration = serde_json::from_str(OF_M5).unwrap();
        // An entry without a metric is of generation, as every entry before M6.
        assert_eq!(calibration.speeds[0].metric, None);
        assert_eq!(calibration.working_sets, Vec::new());
        assert_eq!(serde_json::to_string(&calibration).unwrap(), OF_M5);

        let mut m6 = calibration;
        m6.speeds[0].metric = Some(TestKind::AsrRtf);
        m6.working_sets.push(WorkingSetCalibration {
            engine: KbRef::from("engine.example"),
            backend: None,
            model: KbRef::from("model.example-asr"),
            bytes: 300 << 20,
            observations: vec![BufferObservation {
                record_id: "bch_2".to_owned(),
                bytes: 300 << 20,
                source: "private".to_owned(),
            }],
        });
        let written = serde_json::to_value(&m6).unwrap();
        assert_eq!(written["speeds"][0]["metric"], json!("asr_rtf"));
        assert_eq!(serde_json::from_value::<Calibration>(written).unwrap(), m6);
    }
}
