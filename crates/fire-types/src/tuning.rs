// SPDX-License-Identifier: Apache-2.0
//! `runs/<run_id>/tuning.json`: what a tuning tried, what it measured and what it kept (spec
//! F06, D-F06-32, D-F06-38).
//!
//! The document is replaced whole after every configuration, so a run that ends in the middle
//! of a tuning has the configurations it finished, and says so. It is the one document the
//! tuning chart is drawn from.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::measure::LoadSample;
use crate::{KbRef, RunId, Timestamp};

/// One configuration of the knobs a tuning varies: each knob's id, and the value it is given.
pub type Configuration = BTreeMap<String, Value>;

/// What a tuning did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Tuning {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The run.
    pub run_id: RunId,
    /// The engine that was tuned.
    pub engine: KbRef,
    /// What each configuration is judged by, by the result row's name of the test (`tg`:
    /// generation, in tokens per second). Higher is better.
    pub metric: String,
    /// The metric's unit.
    pub unit: String,
    /// The time the tuning was given, in seconds. Absent: none was stated — not by the
    /// tuning article and not by the policy — and then nothing is tuned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub budget_seconds: Option<u64>,
    /// The configuration the engine was started with before the tuning: the plan's.
    pub base: Configuration,
    /// What the base measured before the tuning, in `unit`: the figure a configuration must
    /// beat to be kept. Absent: it was not measured, or its measurement did not count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_value: Option<f64>,
    /// Where the tuning stands, or how it ended.
    pub status: TuningStatus,
    /// Every configuration tried, in the order it was tried.
    #[serde(default)]
    pub rows: Vec<TuningRow>,
    /// The configuration kept, by its position in `rows`. Absent: none was kept, and the
    /// engine stays as the plan started it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<u32>,
    /// Why that one was kept, or why none was.
    pub why: String,
    /// When the document was last replaced.
    pub updated: Timestamp,
}

/// Where a tuning stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TuningStatus {
    /// Configurations are being tried.
    Running,
    /// Every configuration was tried.
    Done,
    /// The time box ended: what was finished stands.
    BudgetEnded,
    /// The last configuration that was measured gained less than the stop rule asks, so the
    /// rest were not tried.
    StoppedNoGain,
    /// No time was stated for a tuning: nothing was tuned.
    NoBudget,
    /// There was nothing to vary: the release states no knob that can be tried.
    NothingToTune,
    /// The run was cancelled.
    Cancelled,
}

/// One configuration that was tried.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TuningRow {
    /// Its position, from nought, in the order tried.
    pub position: u32,
    /// The value of every knob.
    pub knobs: Configuration,
    /// The measured value, in `unit`. Absent: the configuration did not load, did not verify,
    /// was cut by the time box before anything was measured, or the engine counted nothing —
    /// never nought.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// What the machine was doing while it was measured. Absent: nothing was measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load: Option<LoadSample>,
    /// Whether the benchmark profile's requirement of the machine held. Absent: nothing was
    /// measured, or it could not be judged. A value measured when it did not hold is kept here
    /// and can never be the one kept.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub require_held: Option<bool>,
    /// What became of it.
    pub outcome: TrialOutcome,
    /// Why it failed or was cut, as the code the caller gave. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    /// The benchmark record it was measured in. Absent: none was made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub record_id: Option<String>,
    /// How long the trial took, in milliseconds on the tuning's clock.
    pub elapsed_ms: u64,
}

/// What became of a configuration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TrialOutcome {
    /// It was measured and is the one kept.
    Kept,
    /// It was measured and another was better, or its measurement does not count.
    Rejected,
    /// It did not load or did not verify: it has no value.
    Failed,
    /// The time box ended while it was being tried.
    Cut,
}

/// Whether a knob's values leave the answer as it is (spec F06, D-F06-105): the tuning
/// article's `answer`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Answer {
    /// The knowledge base compared the tokens at temperature 0 with every value and without,
    /// and they were the same.
    Same,
    /// The answer may change with a value: it is tried only with a check.
    MayChange,
}

/// One term of a plan's memory a knob changes, and its factor for each value (spec F06,
/// D-F06-105, D-F06-108): an entry of the tuning article's `memory`. What counts is the ratio
/// of two values' factors.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TermScale {
    /// The term: `weights`, `kv`, `state`, `buffers.<id>` or `working_set.<id>`.
    pub term: String,
    /// Each value of the knob, as the knob's values write it (a number by its decimal text),
    /// and its factor, above nought.
    pub by_value: BTreeMap<String, f64>,
}

impl TermScale {
    /// The factor of `value`. `None`: the article states none for it, or one that is not a
    /// number above nought.
    pub fn factor(&self, value: &Value) -> Option<f64> {
        let key = match value {
            Value::String(text) => text.clone(),
            other => other.to_string(),
        };
        self.by_value
            .get(&key)
            .copied()
            .filter(|factor| factor.is_finite() && *factor > 0.0)
    }
}

/// `machine/tuned.json`: what the tunings of one machine kept, one entry per key (spec F06,
/// D-F06-110). A tuning whose key has an entry tries that entry's changes only.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Tuned {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The machine it is of: its profile's `profile_hash`, which covers every device and its
    /// driver. It is read only for the machine it is of.
    pub fingerprint: String,
    /// When it was last changed.
    pub updated: Timestamp,
    /// One entry per key.
    #[serde(default)]
    pub entries: Vec<TunedEntry>,
}

impl Tuned {
    /// An empty document of the machine `fingerprint`.
    pub fn new(fingerprint: &str) -> Self {
        Self {
            schema_version: crate::SCHEMA_VERSION,
            fingerprint: fingerprint.to_owned(),
            updated: Timestamp::now(),
            entries: Vec::new(),
        }
    }

    /// Whether it is of the machine `fingerprint`.
    pub fn is_for(&self, fingerprint: &str) -> bool {
        self.fingerprint == fingerprint
    }

    /// The entry of `key`, if one was remembered.
    pub fn entry(&self, key: &TuningKey) -> Option<&TunedEntry> {
        self.entries.iter().find(|entry| &entry.key == key)
    }

    /// The document with `entry` in place of the one of its key, for the machine
    /// `fingerprint`: another machine's entries are not kept.
    #[must_use]
    pub fn with(previous: Option<&Self>, fingerprint: &str, entry: TunedEntry) -> Self {
        let mut tuned = previous
            .filter(|previous| previous.is_for(fingerprint))
            .cloned()
            .unwrap_or_else(|| Self::new(fingerprint));
        tuned.entries.retain(|held| held.key != entry.key);
        tuned.entries.push(entry);
        tuned.updated = Timestamp::now();
        tuned
    }
}

/// What a tuning's result holds for (spec F06, D-F06-110). The machine — its devices and
/// their drivers — is the document's fingerprint.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TuningKey {
    /// The engine.
    pub engine: KbRef,
    /// The engine's build: its article's `pin.build`. Absent: the article states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_build: Option<String>,
    /// The backend of the candidate. Absent: it states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backend: Option<String>,
    /// The model file, by its pin's id.
    pub model: KbRef,
    /// The model file's digest. Absent: the release states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_sha256: Option<String>,
    /// The slot.
    pub slot: String,
    /// What the instance was registered with: its context, sequences and placement.
    pub serve: crate::ServeFacts,
    /// The benchmark profile that measured it.
    pub profile: String,
    /// A SHA-256 over the knob space: the article, the recipe, the stop rule and every knob
    /// tried with its values, its answer, its memory and its check.
    pub space: String,
}

/// One remembered tuning.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TunedEntry {
    /// What it holds for.
    pub key: TuningKey,
    /// The run whose walk it was.
    pub run_id: RunId,
    /// The metric, by the result row's name of the test.
    pub metric: String,
    /// Its unit.
    pub unit: String,
    /// What the plan's own configuration measured in that run. Absent: it did not count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base_value: Option<f64>,
    /// The configuration kept. Absent: the plan's own stayed the best.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<Configuration>,
    /// What the configuration kept measured. Absent with `kept`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// When it was remembered.
    pub updated: Timestamp,
}
