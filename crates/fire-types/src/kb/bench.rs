// SPDX-License-Identifier: Apache-2.0
//! The benchmark profile and the result row (knowledge-base schema 1: `bench-profile.schema.json`
//! and `result-row.schema.json`; spec F06, D-F06-28, D-F06-29, D-F06-33).
//!
//! Both follow the signed schemas field for field, and are closed where the schema's object is
//! closed: a field this build does not know is refused, not dropped. A figure that was not
//! measured is absent — never nought.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::article::SourceRef;
use super::predicate::Predicate;
use super::priors::{Backend, MemoryPool};
use super::time::KbDate;
use super::vocab::{OsFamily, Slot};
use crate::measure::SampleScope;
use crate::profile::GpuVendor;

/// The `schema` of every result row.
pub const RESULT_SCHEMA: &str = "ever-fire/result@1";

/// The pattern of a row's id.
pub const ROW_ID_PATTERN: &str = "^[0-9A-Za-z_-]{6,40}$";

/// The pattern of a prior's id in the prior table, as a row's `coefficients.priors` names one
/// (`result-row.schema.json#/$defs/prior_id`).
pub const PRIOR_ID_PATTERN: &str = r"^prior\.[a-z0-9]+([.-][a-z0-9]+)*$";

/// What a test of a benchmark measures.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum TestKind {
    /// Prompt processing, in tokens per second.
    Pp,
    /// Generation, in tokens per second.
    Tg,
    /// The time to the first token of an answer, in milliseconds.
    Ttft,
    /// From starting the engine to its being ready, in milliseconds.
    Load,
    /// Speech recognition, as a real-time factor.
    AsrRtf,
    /// Speech synthesis, as a real-time factor.
    TtsRtf,
    /// Speech synthesis, the time to the first audio in milliseconds.
    TtsTtfaMs,
    /// An image, in seconds.
    ImgS,
    /// A video, in seconds.
    VidS,
    /// Embeddings, in tokens per second.
    EmbTps,
    /// Generation with several streams at once, in tokens per second over all of them (the
    /// knowledge base's R-F06-8; spec F06, D-F06-112).
    TgStreams,
}

impl TestKind {
    /// Every kind.
    pub const ALL: [Self; 11] = [
        Self::Pp,
        Self::Tg,
        Self::Ttft,
        Self::Load,
        Self::AsrRtf,
        Self::TtsRtf,
        Self::TtsTtfaMs,
        Self::ImgS,
        Self::VidS,
        Self::EmbTps,
        Self::TgStreams,
    ];

    /// The kind as a result row writes it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pp => "pp",
            Self::Tg => "tg",
            Self::Ttft => "ttft",
            Self::Load => "load",
            Self::AsrRtf => "asr_rtf",
            Self::TtsRtf => "tts_rtf",
            Self::TtsTtfaMs => "tts_ttfa_ms",
            Self::ImgS => "img_s",
            Self::VidS => "vid_s",
            Self::EmbTps => "emb_tps",
            Self::TgStreams => "tg_streams",
        }
    }

    /// The unit of a figure of this kind, in words, for a sentence a person reads.
    pub const fn unit(self) -> &'static str {
        match self {
            Self::Tg | Self::Pp | Self::EmbTps => "tokens per second",
            Self::TgStreams => "tokens per second over every stream",
            Self::AsrRtf | Self::TtsRtf => "seconds of work per second of audio",
            Self::Ttft | Self::Load | Self::TtsTtfaMs => "milliseconds",
            Self::ImgS => "seconds per image",
            Self::VidS => "seconds per clip",
        }
    }

    /// Whether this build measures this kind for a model of `slot` (spec F06, D-F06-64,
    /// D-F06-83): the column of the slot's tests. `load` is every slot's. Several streams at
    /// once are no slot's yet: this build has no client for them (D-F06-112).
    pub const fn measured_for(self, slot: Slot) -> bool {
        match self {
            Self::Load => true,
            Self::TgStreams => false,
            Self::Tg | Self::Pp | Self::Ttft => matches!(slot, Slot::Text),
            Self::EmbTps => matches!(slot, Slot::Embeddings | Slot::Rerank),
            Self::AsrRtf => matches!(slot, Slot::Stt),
            Self::TtsRtf | Self::TtsTtfaMs => matches!(slot, Slot::Tts),
            Self::ImgS => matches!(slot, Slot::Image),
            Self::VidS => matches!(slot, Slot::Video),
        }
    }

    /// The figure a slot is estimated, calibrated and tuned by: the first test of its column
    /// (spec F06, D-F06-64, D-F06-73). `None`: the slot has none (`realtime`).
    pub const fn of_slot(slot: Slot) -> Option<Self> {
        match slot {
            Slot::Text => Some(Self::Tg),
            Slot::Embeddings | Slot::Rerank => Some(Self::EmbTps),
            Slot::Stt => Some(Self::AsrRtf),
            Slot::Tts => Some(Self::TtsRtf),
            Slot::Image => Some(Self::ImgS),
            Slot::Video => Some(Self::VidS),
            Slot::Realtime => None,
        }
    }

    /// Whether a larger figure of this kind is the better one (spec F06, §16.1): a rate of
    /// tokens is, a time or a share of real time is not.
    pub const fn higher_is_better(self) -> bool {
        match self {
            Self::Tg | Self::Pp | Self::EmbTps | Self::TgStreams => true,
            Self::Ttft
            | Self::Load
            | Self::AsrRtf
            | Self::TtsRtf
            | Self::TtsTtfaMs
            | Self::ImgS
            | Self::VidS => false,
        }
    }
}

// ── the benchmark profile ────────────────────────────────────────────────────

/// One benchmark profile of a release (`bench/profiles/<id>.yaml`; an item of
/// `index/bench.json`, where its prompts are already bundle paths).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BenchProfile {
    /// The profile's id.
    pub id: String,
    /// The slot it measures.
    pub slot: Slot,
    /// What the tests are fed. Absent: the profile names no input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inputs: Option<BenchInputs>,
    /// The tests, in the order they are run. At least one.
    pub tests: Vec<BenchTest>,
    /// How often each test is measured.
    pub repetitions: u32,
    /// How often each test is run first without being measured. `0` is stated: no such run.
    pub warmup: u32,
    /// What the machine has to be doing for a row to count, over the profile's own facts and
    /// the `load.*` facts of the measurement. Absent: the profile requires nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub require: Option<Predicate>,
    /// Members of the route's request each test sends as they are (`response_format: wav`,
    /// `n: 1`); a model's own (`serving.request`) are added after them (the knowledge base's
    /// K07, D-K07-28; spec F06 §16). Empty: none.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub request: std::collections::BTreeMap<String, serde_json::Value>,
    /// Where the profile's figures come from.
    pub sources: Vec<SourceRef>,
    /// When the profile was last reviewed.
    pub reviewed: KbDate,
}

/// What a profile's tests are fed.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BenchInputs {
    /// Text files of the release. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompts: Vec<String>,
    /// Pinned clips, by their pin's id. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub clips: Vec<String>,
}

/// One test of a profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BenchTest {
    /// What is measured.
    pub test: TestKind,
    /// The size of the test, in tokens. Absent: the test has no such size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// How many tokens the context already holds. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u64>,
    /// The length of the prompt, in tokens. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    /// With `tg_streams` only, and required there: how many streams generate at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streams: Option<u32>,
}

// ── the result row ───────────────────────────────────────────────────────────

/// Who measured a row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RowSource {
    /// This project.
    Ours,
    /// A user, who chose to share it.
    UserShared,
    /// A published table.
    Public,
}

/// One row of results: one model on one engine on one machine, under stated conditions.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ResultRow {
    /// Always [`RESULT_SCHEMA`].
    pub schema: String,
    /// The row's id.
    pub row_id: String,
    /// The day the row was made.
    pub submitted: KbDate,
    /// Who measured it.
    pub source: RowSource,
    /// Where a published row was read. Absent or null: it was not read anywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub source_url: Option<String>,
    /// The licence the row is given under.
    pub licence: String,
    /// The machine.
    pub hardware: RowHardware,
    /// The engine, as it was started.
    pub engine: RowEngine,
    /// The model.
    pub model: RowModel,
    /// Where the model's memory was. Absent: the row does not state it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<RowPlacement>,
    /// What was measured. At least one.
    pub measurements: Vec<RowMeasurement>,
    /// What the engine's process held once the model was loaded and proven. Absent: it was
    /// not sampled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<RowProcess>,
    /// What the plan showed for the figures the row measures. Absent: the plan showed none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_at_time: Option<RowEstimate>,
    /// What the row implies for the estimator's prior table, and which of its rows (spec F18,
    /// D-F18-45; F06, D-F06-91). Absent: nothing could be stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coefficients: Option<RowCoefficients>,
    /// What the machine was doing.
    pub conditions: RowConditions,
    /// The benchmark profile the row was measured with.
    pub profile: String,
}

/// What one row implies for the estimator's prior table: the estimator's arithmetic run
/// backwards on the machine that measured it (spec F18, D-F18-45; the knowledge base's
/// D-K09-1). A coefficient that cannot be stated is absent — never nought.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowCoefficients {
    /// The version of the estimator whose arithmetic made the figures.
    pub estimator_version: u32,
    /// The memory pool the model's weights were read from.
    pub pool: MemoryPool,
    /// Gigabytes read per second during generation. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub achieved_gbps: Option<f64>,
    /// The same as a fraction of the fact the applying fraction row names in `of`. Absent: not
    /// stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bandwidth_fraction: Option<f64>,
    /// Prompt tokens per second at no depth, scaled to the applying row's reference size.
    /// Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pp_reference_tps: Option<f64>,
    /// For each coefficient stated that a row of the prior table applied to, that row's id.
    #[serde(default, skip_serializing_if = "RowCoefficientPriors::is_empty")]
    pub priors: RowCoefficientPriors,
}

/// The rows of the prior table a row's coefficients are of, by coefficient.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowCoefficientPriors {
    /// The row `achieved_gbps` is of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub achieved_gbps: Option<String>,
    /// The row `bandwidth_fraction` is of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bandwidth_fraction: Option<String>,
    /// The row `pp_reference_tps` is of.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pp_reference_tps: Option<String>,
}

impl RowCoefficientPriors {
    /// Whether it names no row.
    pub const fn is_empty(&self) -> bool {
        self.achieved_gbps.is_none()
            && self.bandwidth_fraction.is_none()
            && self.pp_reference_tps.is_none()
    }
}

/// The machine of a row.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowHardware {
    /// The machine's hardware fingerprint: lower-case hexadecimal.
    pub fingerprint: String,
    /// The hardware class, as the knowledge base's rules name it.
    pub class: String,
    /// The operating system.
    pub os: RowOs,
    /// The processor.
    pub cpu: RowCpu,
    /// Main memory.
    pub memory: RowMemory,
    /// The graphics processors. Empty: the machine has none.
    pub gpus: Vec<RowGpu>,
    /// Whether graphics and main memory are one pool. Absent or null: not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unified_memory: Option<bool>,
    /// The volume the model was read from. Absent: the row does not state it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<RowStorage>,
}

/// The operating system of a row's machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowOs {
    /// The family.
    pub family: OsFamily,
    /// The version.
    pub version: String,
}

/// The processor of a row's machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowCpu {
    /// The model's name.
    pub model: String,
    /// Performance cores.
    pub cores_performance: u32,
    /// Efficiency cores. `0` is a count: it has none.
    pub cores_efficiency: u32,
    /// The instruction-set extensions, by the machine profile's names. Empty: not stated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub isa: Vec<String>,
}

/// The main memory of a row's machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowMemory {
    /// Installed, in gibibytes.
    pub total_gib: f64,
    /// What the modules are, in the knowledge base's words.
    #[serde(rename = "type")]
    pub kind: RowMemoryType,
    /// The configured speed, in megatransfers per second. Absent or null: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub configured_mts: Option<u64>,
    /// The probe's measured bandwidth, in gigabytes per second. Absent or null: not measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_bandwidth_gbps: Option<f64>,
}

/// What memory modules are, as the knowledge base names them (`machine-profile.schema.json`,
/// `memory_type`). Fire's own list is longer; a kind this one has no word for is `unknown`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RowMemoryType {
    /// DDR4.
    Ddr4,
    /// DDR5.
    Ddr5,
    /// LPDDR4X.
    Lpddr4x,
    /// LPDDR5.
    Lpddr5,
    /// LPDDR5X.
    Lpddr5x,
    /// GDDR6.
    Gddr6,
    /// High-bandwidth memory, of any generation.
    Hbm,
    /// One pool with the graphics processor's.
    Unified,
    /// Not known, or a kind this list has no word for.
    Unknown,
}

/// A volume's bus, as the knowledge base names it (`machine-profile.schema.json`,
/// `storage_bus`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RowStorageBus {
    /// An NVM Express drive.
    Nvme,
    /// SATA.
    Sata,
    /// USB.
    Usb,
    /// A network share.
    Network,
    /// eMMC.
    Emmc,
    /// Not known, or a bus this list has no word for.
    Unknown,
}

/// One graphics processor of a row's machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowGpu {
    /// The vendor.
    pub vendor: GpuVendor,
    /// The model's name.
    pub model: String,
    /// Its own memory, in gibibytes.
    pub vram_gib: f64,
    /// The driver's version.
    pub driver: String,
    /// The link it is on, as `<generation> x<lanes>`. Absent or null: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pcie: Option<String>,
}

/// The volume a row's model was read from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowStorage {
    /// The bus, in the knowledge base's words.
    pub bus: RowStorageBus,
    /// The probe's measured sequential read, in megabytes per second. Absent or null: not
    /// measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seq_read_mbps: Option<f64>,
}

/// The engine of a row, as it was started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowEngine {
    /// The engine's id.
    pub id: String,
    /// The build that was run.
    pub build: String,
    /// The backend.
    pub backend: Backend,
    /// The context one sequence was served with, in tokens. Absent: the row does not state
    /// it; it is never nought.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// How many sequences were served at once. Absent: the row does not state it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequences: Option<u32>,
    /// The options it was started with, by name. Absent: none is stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flags: Option<std::collections::BTreeMap<String, serde_json::Value>>,
}

/// The model of a row: the file that was measured, in one of two forms (the knowledge base's
/// `KR-FCAND-3`; spec F18, D-F18-54). A curated model's row names it by `id` and `artifact`; a
/// row of a tier candidate, which is no model of the knowledge base and has no id anybody else
/// knows, names it by `hub` instead. Never both, and `sha256` in either.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowModel {
    /// The model's id. Absent exactly when `hub` is stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The file, by its pin's id. Absent exactly when `hub` is stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artifact: Option<String>,
    /// The file's SHA-256.
    pub sha256: String,
    /// A tier candidate's file on the model hub. Its `sha256` is the row's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hub: Option<RowHub>,
}

impl RowModel {
    /// A curated model's file.
    pub fn curated(id: impl Into<String>, artifact: impl Into<String>, sha256: String) -> Self {
        Self {
            id: Some(id.into()),
            artifact: Some(artifact.into()),
            sha256,
            hub: None,
        }
    }

    /// A tier candidate's file, named by where it is on the hub.
    pub fn of_hub(hub: RowHub) -> Self {
        Self {
            id: None,
            artifact: None,
            sha256: hub.sha256.clone(),
            hub: Some(hub),
        }
    }

    /// Whether it is in one of the two forms the schema allows: `id` and `artifact` and no
    /// `hub`, or `hub` with neither, its digest the row's own.
    pub fn is_one_form(&self) -> bool {
        match &self.hub {
            None => self.id.is_some() && self.artifact.is_some(),
            Some(hub) => self.id.is_none() && self.artifact.is_none() && hub.sha256 == self.sha256,
        }
    }

    /// How a person reads it: the model's id, or the hub repository and its file.
    pub fn name(&self) -> String {
        match (&self.hub, &self.id) {
            (Some(hub), _) => format!("{}/{}", hub.repo, hub.file),
            (None, Some(id)) => id.clone(),
            (None, None) => String::new(),
        }
    }
}

/// Where a tier candidate's file is on the model hub: the four things a pin is written from (the
/// knowledge base's D-K13-12), as the taken line states them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowHub {
    /// The repository, `owner/name`.
    pub repo: String,
    /// The commit its files were read at.
    pub revision: String,
    /// The file's path in the repository.
    pub file: String,
    /// The SHA-256 the hub's large-file record publishes.
    pub sha256: String,
}

/// Where a row's model was held.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowPlacement {
    /// On graphics processors, in bytes. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpu_bytes: Option<u64>,
    /// In main memory, in bytes. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_bytes: Option<u64>,
    /// The context cache, in bytes. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kv_bytes: Option<u64>,
}

/// One measurement of a row. Which of the figures a test has is the test's: a speed has
/// `tps`, a time has `ms`, and one that could not be worked out is absent — never nought.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowMeasurement {
    /// What was measured.
    pub test: TestKind,
    /// The size of the test, in tokens, **as the profile asked it**. Absent: the test has
    /// no such size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokens: Option<u64>,
    /// How many tokens the context already held. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub depth: Option<u64>,
    /// The length of the prompt, in tokens, as the profile asked it. Absent: it asked none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    /// Tokens per second: the middle value of the repetitions. Absent: the engine reported
    /// no count to divide.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tps: Option<f64>,
    /// The spread of the repetitions: their standard deviation, in the figure's own unit.
    /// Absent: there was one repetition, or no figure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub std: Option<f64>,
    /// Milliseconds: the middle value of the repetitions. Absent: the test is not a time.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ms: Option<f64>,
    /// A figure in the test's own unit, for the tests that are neither. Absent: not such a
    /// test.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<f64>,
    /// The tokens of the prompt, **as the engine itself counted them**. Absent: the engine
    /// reported no count. It stands beside what the profile asked and corrects nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_prompt_tokens: Option<u64>,
    /// The tokens generated, as the engine itself counted them. Absent: it reported none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_completion_tokens: Option<u64>,
    /// How the length of the prompt that was sent was chosen. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_sizing: Option<PromptSizing>,
    /// How many requests the instance was serving when the measured ones arrived. `0` is a
    /// count. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_flight: Option<u32>,
    /// How long the measured requests waited before they reached the engine, in
    /// milliseconds. `0` is a measurement. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_ms: Option<f64>,
    /// With `tg_streams` only, and required there: how many streams were generating at once;
    /// `tps` is then all of them together, not one stream's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub streams: Option<u32>,
}

/// How the length of a prompt that was sent was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PromptSizing {
    /// With the release's own estimator of tokens: the length is an estimate.
    Estimate,
    /// From the engine's own count.
    Engine,
}

/// What the engine's process held, in a row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowProcess {
    /// What the figures cover.
    pub scope: SampleScope,
    /// Resident memory, in bytes. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resident_bytes: Option<u64>,
    /// The peak of it, in bytes. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resident_peak_bytes: Option<u64>,
    /// Private memory, in bytes. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_bytes: Option<u64>,
    /// The system counter each figure that is present was read from, by the figure's name.
    pub source: std::collections::BTreeMap<String, String>,
}

/// The evidence a plan's figure rested on, in the knowledge base's words.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EstimateLevel {
    /// The priors of a hardware class.
    Prior,
    /// Rows of the same hardware class.
    Class,
    /// Rows of the same hardware.
    Exact,
    /// A calibration of this machine.
    Calibrated,
}

/// What the plan showed for the figures a row measures.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowEstimate {
    /// Generation from an empty context, in tokens per second. Absent: the plan showed none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tg_d0: Option<f64>,
    /// Prompt processing from an empty context, in tokens per second. Absent: the plan
    /// showed none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pp_d0: Option<f64>,
    /// The time to the first token, in milliseconds. Absent: the plan showed none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<f64>,
    /// The time to load, in milliseconds. Absent: the plan showed none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_ms: Option<f64>,
    /// What the figures rested on. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub level: Option<EstimateLevel>,
    /// The version of the estimator. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimator_version: Option<u32>,
}

/// What the machine was doing while a row was measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RowConditions {
    /// Whether the machine was on mains power. Always written; `null`: the machine could
    /// not say — which is never written as `false`.
    // Required and nullable: `required` alone describes a plain boolean (spec F12, D-F12-89).
    #[schemars(required, extend("type" = ["boolean", "null"]))]
    pub on_ac: Option<bool>,
    /// Whether the processor was being slowed for heat. Always written; `null`: not known.
    #[schemars(required, extend("type" = ["boolean", "null"]))]
    pub thermal_throttle: Option<bool>,
    /// The share of the graphics processors other programs used, per cent. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub other_gpu_load_percent: Option<f64>,
    /// The share of all logical processors' time that everything but the measured engine
    /// used while the row was measured, per cent. Absent: it could not be read; it is never
    /// nought for that reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_other_percent: Option<f64>,
    /// The memory the system called available when the measurement began, in gibibytes.
    /// Absent: it could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_available_gib: Option<f64>,
    /// The share of all logical processors' time that every program used, the measured
    /// engine included, per cent. Absent: it could not be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_busy_percent: Option<f64>,
    /// How many logical processors the percentages are of. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub logical_processors: Option<u32>,
    /// The length of the window the load was sampled over, in milliseconds. Absent: not
    /// stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_window_ms: Option<u64>,
    /// Whether what the profile requires of the machine held. `false` is stated: the row
    /// was taken under conditions the profile does not accept. Absent: the profile requires
    /// nothing, or it could not be judged.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub require_held: Option<bool>,
    /// How many other engines were loaded while the row was measured (the knowledge base's
    /// K07, D-K07-30; spec F06 §16). Absent: not stated, never nought.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engines_beside: Option<u32>,
    /// Every tuning knob that was not at its base value while the row was measured, by the
    /// knob's id and its value as the tuning article writes it (spec F06, D-F06-111; the
    /// knowledge base's R-K11-14). A row with a knob here measured the engine as no plan
    /// starts it, and is never read as a plain row. Absent: every knob was at its base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub knobs: Option<crate::tuning::Configuration>,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use serde_json::json;

    use super::*;

    #[test]
    fn a_compiled_profile_reads_and_is_written_as_it_was() {
        let compiled = json!({
            "id": "bench.text-default",
            "inputs": { "prompts": ["files/bench/prompts/text-default.txt"] },
            "repetitions": 3,
            "require": { "all": [
                { "eq": true, "fact": "power.ac_online" },
                { "fact": "load.cpu_other_percent", "lte": 20.0 }
            ] },
            "reviewed": "2026-11-14",
            "slot": "text",
            "sources": [{ "read": "2026-11-13", "url": "https://example.org/a-table" }],
            "tests": [
                { "test": "load" },
                { "prompt_tokens": 32, "test": "ttft" },
                { "depth": 0, "test": "pp", "tokens": 512 },
                { "depth": 0, "test": "tg", "tokens": 64 }
            ],
            "warmup": 1
        });
        let profile: BenchProfile = serde_json::from_value(compiled.clone()).unwrap();
        assert_eq!(profile.tests.len(), 4);
        assert_eq!(profile.tests[2].test, TestKind::Pp);
        assert_eq!(profile.tests[2].tokens, Some(512));
        assert_eq!(profile.tests[0].tokens, None, "absent is not nought");
        assert!(profile.require.is_some());
        assert_eq!(serde_json::to_value(&profile).unwrap(), compiled);

        // A field this build does not know is refused, not dropped.
        let mut more = compiled;
        more["budget_s"] = json!(60);
        assert!(serde_json::from_value::<BenchProfile>(more).is_err());
    }

    #[test]
    fn a_row_states_only_what_was_measured() {
        let row = json!({
            "schema": RESULT_SCHEMA,
            "row_id": "r_0123456789",
            "submitted": "2026-11-14",
            "source": "ours",
            "licence": "CC0-1.0",
            "hardware": {
                "fingerprint": "0123456789abcdef",
                "class": "cpu.small",
                "os": { "family": "linux", "version": "6.8" },
                "cpu": { "model": "A processor", "cores_performance": 4, "cores_efficiency": 0 },
                "memory": { "total_gib": 32.0, "type": "ddr4" },
                "gpus": []
            },
            "engine": { "id": "engine.one", "build": "1.0.0", "backend": "cpu", "context": 4096,
                        "sequences": 1 },
            "model": { "id": "model.one", "artifact": "artifact.one",
                       "sha256": "0".repeat(64) },
            "measurements": [
                { "test": "tg", "tokens": 64, "depth": 0, "tps": 12.5, "std": 0.4 },
                { "test": "ttft", "ms": 180.0 },
                { "test": "pp", "depth": 0 }
            ],
            "conditions": { "on_ac": true, "thermal_throttle": false, "cpu_other_percent": 3.5 },
            "profile": "bench.text-default"
        });
        let read: ResultRow = serde_json::from_value(row.clone()).unwrap();
        assert_eq!(read.measurements[0].tps, Some(12.5));
        // A speed the engine gave no count for is absent, and is written back absent.
        assert_eq!(read.measurements[2].tps, None);
        assert_eq!(read.conditions.memory_available_gib, None);
        assert_eq!(read.source, RowSource::Ours);
        assert_eq!(serde_json::to_value(&read).unwrap(), row);

        let mut more = row;
        more["conditions"]["window_ms"] = json!(500);
        assert!(serde_json::from_value::<ResultRow>(more).is_err());

        // A condition the machine could not give is written, as `null` — never as `false`.
        let mut unknown = read;
        unknown.conditions.on_ac = None;
        let written = serde_json::to_value(&unknown).unwrap();
        assert_eq!(written["conditions"]["on_ac"], serde_json::Value::Null);
        assert!(written["conditions"].get("on_ac").is_some());
        assert_eq!(
            serde_json::from_value::<ResultRow>(written).unwrap(),
            unknown
        );
    }

    #[test]
    fn the_direction_of_every_test_kind_is_stated() {
        let better_when_higher: Vec<&str> = TestKind::ALL
            .iter()
            .filter(|kind| kind.higher_is_better())
            .map(|kind| kind.as_str())
            .collect();
        // A rate of tokens is better when higher; a time or a share of real time when lower.
        assert_eq!(better_when_higher, ["pp", "tg", "emb_tps", "tg_streams"]);
        for kind in TestKind::ALL {
            assert_eq!(serde_json::to_value(kind).unwrap(), json!(kind.as_str()));
            assert_eq!(
                serde_json::from_value::<TestKind>(json!(kind.as_str())).unwrap(),
                kind
            );
        }
    }
}
