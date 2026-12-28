// SPDX-License-Identifier: Apache-2.0
//! Telemetry and stats sharing (spec F18, §3.1).
//!
//! Two different things, kept apart here as in the spec. **Local telemetry** — [`Sample`],
//! [`Minute`], [`TelemetryEvent`], the usage and series documents — never leaves the machine.
//! **Stats sharing** — [`ShareEnvelope`], [`ShareRow`], [`ShareAnswer`], [`Receipt`] — is the one
//! exception (AGENTS.md rule 6): anonymous hardware and benchmark results, shown before they are
//! sent, kept as a receipt after.
//!
//! A figure the system did not give is absent, never nought. Nothing here holds the text of a
//! request or an answer, a header, an address, a path, a key, a host name, a user name or an id
//! of the machine.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::kb::bench::{
    RowCoefficients, RowConditions, RowEngine, RowEstimate, RowHardware, RowMeasurement, RowModel,
    RowPlacement, RowProcess,
};
use crate::{Channel, DeviceId, Object, ServiceId, ServiceState, Timestamp};

/// The `schema` of every envelope posted to the ingest (D-F18-13).
pub const SHARE_SCHEMA: &str = "ever-fire/share@1";

/// The most rows one envelope carries (D-F18-13, D-F18-17).
pub const SHARE_ROWS_MAX: usize = 50;

/// The upper bounds of the buckets times are counted in, in milliseconds (D-F18-3); one more
/// bucket holds everything above the last. Fire's display units, not knowledge about machines.
pub const TIME_BUCKETS_MS: [u64; 10] = [25, 50, 100, 250, 500, 1_000, 2_500, 5_000, 10_000, 30_000];

/// The upper bounds of the buckets generation speed is counted in, in tokens per second
/// (D-F18-3); one more bucket holds everything above the last.
pub const SPEED_BUCKETS_TPS: [u64; 8] = [1, 2, 5, 10, 20, 50, 100, 200];

// ── local telemetry ───────────────────────────────────────────────────────────

/// One tick of the sampler (D-F18-2): one line of `telemetry/samples/<yyyy-mm-dd>.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Sample {
    /// When the tick was taken.
    pub at: Timestamp,
    /// The sampler's period when it was taken, in milliseconds.
    pub interval_ms: u64,
    /// The processor. Absent: nothing of it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<CpuReading>,
    /// Main memory. Absent: nothing of it was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<MemoryReading>,
    /// Each graphics processor that gave a figure, by F02's stable id. Empty: none did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<DeviceReading>,
    /// Each running instance, with its process's figures. Empty: none runs.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub services: Vec<ServiceReading>,
    /// The volume the model store is on (D-F18-23). Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<StorageReading>,
    /// `true`: the device figures were replayed from recorded readings, not read from a card
    /// (`fire serve --telemetry-replay`, D-F18-23). Absent: they were read.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub replayed: bool,
}

/// The processor's figures.
#[derive(Debug, Clone, Copy, PartialEq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CpuReading {
    /// The share of all logical processors' time that was not idle, 0 to 100. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub busy_percent: Option<f64>,
}

/// Main memory's figures.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryReading {
    /// Installed, in bytes. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub total_bytes: Option<u64>,
    /// What the system calls available, in bytes. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_bytes: Option<u64>,
}

/// One graphics processor's figures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceReading {
    /// F02's id of the device.
    pub id: DeviceId,
    /// `true`: the id is not stable across starts (`DEVICE_ID_NOT_STABLE`, D-F02-8), so no
    /// series is keyed on it. Absent: it is stable.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub id_not_stable: bool,
    /// How busy it was, 0 to 100. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub utilization_percent: Option<f64>,
    /// Its own memory in use, in bytes. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_used_bytes: Option<u64>,
    /// Its own memory, in bytes. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_total_bytes: Option<u64>,
    /// Its temperature, in degrees Celsius. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature_celsius: Option<f64>,
    /// What it drew, in watts. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub power_watts: Option<f64>,
}

/// One running instance's figures.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceReading {
    /// The instance.
    pub id: ServiceId,
    /// The id the model it serves is served under. Absent: not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// Its state.
    pub state: ServiceState,
    /// Its process's resident memory, in bytes. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resident_bytes: Option<u64>,
    /// Its process's share of one logical processor's time, per cent. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_percent: Option<f64>,
}

/// The model store's volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StorageReading {
    /// Its free space, in bytes. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models_free_bytes: Option<u64>,
}

/// Counts in fixed buckets (D-F18-3): one count per bound of [`TIME_BUCKETS_MS`] or
/// [`SPEED_BUCKETS_TPS`], at or below that bound and above the one before, and one last count
/// for everything above the last bound.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct Buckets(pub Vec<u64>);

/// Requests by the class of their answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StatusCounts {
    /// Answered with a status of 200 to 299 that the engine did not write as an error.
    #[serde(rename = "2xx")]
    pub ok: u64,
    /// Refused as the client's fault: 400 to 499.
    #[serde(rename = "4xx")]
    pub client: u64,
    /// Failed at Fire: 500 to 599.
    #[serde(rename = "5xx")]
    pub server: u64,
    /// Answers the engine wrote with an error.
    pub upstream: u64,
}

/// One model's requests in one minute (D-F18-3).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelMinute {
    /// The id the model is served under.
    pub model: String,
    /// Requests, by the class of their answer.
    pub requests: StatusCounts,
    /// The prompt tokens the engine stated, summed. Absent: no answer stated a count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    /// The completion tokens the engine stated, summed. Absent: no answer stated a count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
    /// The most requests the instance was serving at once when one arrived. Absent: not read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_flight_max: Option<u32>,
    /// From sending to the engine to its first byte, in [`TIME_BUCKETS_MS`].
    pub first_byte_ms: Buckets,
    /// The time requests waited before they reached the engine, in [`TIME_BUCKETS_MS`].
    pub queued_ms: Buckets,
    /// Generation speed, in [`SPEED_BUCKETS_TPS`]: only answers that generate text and state
    /// their count.
    pub generation_tps: Buckets,
}

/// One minute (D-F18-3): the samples of the minute summarised, and the requests per model.
/// One line of `telemetry/minutes/<yyyy-mm-dd>.jsonl`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Minute {
    /// The minute's first instant.
    pub at: Timestamp,
    /// How many samples it summarises. `0`: none was taken in it.
    pub samples: u32,
    /// The processor: the mean of the samples that gave it. Absent: none did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu: Option<CpuReading>,
    /// Main memory: the mean available, the last total. Absent: no sample gave it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory: Option<MemoryReading>,
    /// Each device's means, by its stable id. Empty: no sample gave one.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<DeviceReading>,
    /// The model store's volume: the last reading. Absent: none was read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub storage: Option<StorageReading>,
    /// Requests per model, in the order the models were first seen in the minute. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub usage: Vec<ModelMinute>,
}

/// What a [`TelemetryEvent`] is about (D-F18-5).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TelemetryEventKind {
    /// A minute was written; `data` is the minute.
    Minute,
    /// A run ended.
    Run,
    /// A benchmark wrote its record.
    Benchmark,
    /// An instance changed state.
    Service,
    /// An update ended.
    Update,
    /// A knowledge-base release was accepted.
    Kb,
    /// An exchange with the ingest ended.
    Sharing,
    /// The attachment to a controller changed (spec F19, D-F19-24): attach, change, rotation,
    /// detach. `data` says the act, who made it, the attachment's id and revision — never a
    /// label, the controller's name or anything of its token.
    Attachment,
    /// Only in the cursor feed: events were pruned between the reader's cursor and the oldest
    /// one kept. Never written to a file.
    Gap,
}

/// One line of `telemetry/events/<yyyy-mm-dd>.jsonl`, and of the cursor feed (D-F18-5).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TelemetryEvent {
    /// Rises by one per event across day files, from 1. `null` only on a `gap` line.
    #[schemars(required, extend("type" = ["integer", "null"]))]
    pub seq: Option<u64>,
    /// When it happened. Absent only on a `gap` line.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at: Option<Timestamp>,
    /// What it is about.
    pub kind: TelemetryEventKind,
    /// Its figures: a small object per kind (D-F18-5).
    pub data: Object,
}

/// A quantile pair read from buckets: the bucket's upper bound where the count is reached.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Quantiles {
    /// The median.
    pub p50: f64,
    /// The 95th percentile. Absent: not stated for this figure.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub p95: Option<f64>,
    /// Always `buckets`: read from D-F18-3's buckets, so each is a bucket's bound.
    pub from: QuantileSource,
}

/// Where a quantile was read from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QuantileSource {
    /// From fixed buckets: the bound of the bucket the quantile falls in.
    Buckets,
}

/// One model on one UTC day (D-F18-23, `AR-F18-F14-2`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UsageDay {
    /// The UTC day, `yyyy-mm-dd`.
    pub date: String,
    /// The id the model is served under.
    pub model: String,
    /// Requests, of every class.
    pub requests: u64,
    /// Requests answered `4xx`, `5xx` or with an engine's error.
    pub errors: u64,
    /// The prompt tokens engines stated. Absent: none stated a count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    /// The completion tokens engines stated. Absent: none stated a count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
    /// The engine's time to its first byte, in milliseconds. Absent: no request reached one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ttft_ms: Option<Quantiles>,
    /// Generation speed, in tokens per second. Absent: no answer gave one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tg_tps: Option<Quantiles>,
}

/// `GET /fire/v1/usage` (D-F18-23).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UsageDocument {
    /// Each day and model, in date order, then the order of `active.json`.
    pub days: Vec<UsageDay>,
    /// How many days of minutes are kept (`telemetry.minutes_days`).
    pub kept_days: u32,
}

/// The figures a series can be of (D-F18-7, D-F18-23).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum SeriesMetric {
    /// The processor, busy per cent.
    #[serde(rename = "cpu.busy_percent")]
    CpuBusyPercent,
    /// Main memory available, in bytes.
    #[serde(rename = "memory.available_bytes")]
    MemoryAvailableBytes,
    /// Main memory installed, in bytes.
    #[serde(rename = "memory.total_bytes")]
    MemoryTotalBytes,
    /// A device, busy per cent; keyed by the device's id.
    #[serde(rename = "device.utilization_percent")]
    DeviceUtilizationPercent,
    /// A device's memory in use, in bytes; keyed by its id.
    #[serde(rename = "device.memory_used_bytes")]
    DeviceMemoryUsedBytes,
    /// A device's memory, in bytes; keyed by its id.
    #[serde(rename = "device.memory_total_bytes")]
    DeviceMemoryTotalBytes,
    /// A device's temperature, in degrees Celsius; keyed by its id.
    #[serde(rename = "device.temperature_celsius")]
    DeviceTemperatureCelsius,
    /// What a device drew, in watts; keyed by its id.
    #[serde(rename = "device.power_watts")]
    DevicePowerWatts,
    /// The model store's volume, free bytes.
    #[serde(rename = "storage.models_free_bytes")]
    StorageModelsFreeBytes,
    /// Requests per minute; keyed by the model.
    #[serde(rename = "usage.requests")]
    UsageRequests,
    /// Completion tokens per minute; keyed by the model.
    #[serde(rename = "usage.completion_tokens")]
    UsageCompletionTokens,
    /// The median time to the engine's first byte, in milliseconds; keyed by the model.
    #[serde(rename = "usage.first_byte_ms.p50")]
    UsageFirstByteMsP50,
    /// The median generation speed, in tokens per second; keyed by the model.
    #[serde(rename = "usage.generation_tps.p50")]
    UsageGenerationTpsP50,
}

impl SeriesMetric {
    /// Every metric.
    pub const ALL: [Self; 13] = [
        Self::CpuBusyPercent,
        Self::MemoryAvailableBytes,
        Self::MemoryTotalBytes,
        Self::DeviceUtilizationPercent,
        Self::DeviceMemoryUsedBytes,
        Self::DeviceMemoryTotalBytes,
        Self::DeviceTemperatureCelsius,
        Self::DevicePowerWatts,
        Self::StorageModelsFreeBytes,
        Self::UsageRequests,
        Self::UsageCompletionTokens,
        Self::UsageFirstByteMsP50,
        Self::UsageGenerationTpsP50,
    ];

    /// The metric as a query names it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::CpuBusyPercent => "cpu.busy_percent",
            Self::MemoryAvailableBytes => "memory.available_bytes",
            Self::MemoryTotalBytes => "memory.total_bytes",
            Self::DeviceUtilizationPercent => "device.utilization_percent",
            Self::DeviceMemoryUsedBytes => "device.memory_used_bytes",
            Self::DeviceMemoryTotalBytes => "device.memory_total_bytes",
            Self::DeviceTemperatureCelsius => "device.temperature_celsius",
            Self::DevicePowerWatts => "device.power_watts",
            Self::StorageModelsFreeBytes => "storage.models_free_bytes",
            Self::UsageRequests => "usage.requests",
            Self::UsageCompletionTokens => "usage.completion_tokens",
            Self::UsageFirstByteMsP50 => "usage.first_byte_ms.p50",
            Self::UsageGenerationTpsP50 => "usage.generation_tps.p50",
        }
    }

    /// Whether a series of it is keyed by a device (`true`), a model (`false` and
    /// [`Self::by_model`]), or neither.
    pub const fn by_device(self) -> bool {
        matches!(
            self,
            Self::DeviceUtilizationPercent
                | Self::DeviceMemoryUsedBytes
                | Self::DeviceMemoryTotalBytes
                | Self::DeviceTemperatureCelsius
                | Self::DevicePowerWatts
        )
    }

    /// Whether a series of it is keyed by a model.
    pub const fn by_model(self) -> bool {
        matches!(
            self,
            Self::UsageRequests
                | Self::UsageCompletionTokens
                | Self::UsageFirstByteMsP50
                | Self::UsageGenerationTpsP50
        )
    }
}

/// What a series was read from (D-F18-7).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SeriesSource {
    /// The samples: the range lies inside their window and spans at most two hours.
    Samples,
    /// The minutes.
    Minutes,
    /// The minutes' buckets: each point a quantile read from them, so a bucket's bound.
    MinuteBuckets,
}

/// `GET /fire/v1/telemetry/series` (D-F18-7).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SeriesDocument {
    /// The metric.
    pub metric: SeriesMetric,
    /// The device or the model the series is of. Absent: the metric is the machine's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The step between points, in seconds.
    pub step_s: u64,
    /// What the points were read from.
    pub source: SeriesSource,
    /// `[moment, value]`, oldest first; a moment with no figure is left out, never set to 0.
    pub points: Vec<(Timestamp, f64)>,
}

// ── stats sharing ─────────────────────────────────────────────────────────────

/// Who last decided the sharing switch (D-F18-10).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DecidedBy {
    /// A person, on setup's welcome or the dashboard.
    Setup,
    /// A person, with `fire share on|off`.
    Cli,
    /// A headless install's `--share-results on|off`.
    Flag,
    /// The controller the node is attached to (F19).
    Controller,
}

/// The knowledge-base release a set of rows was measured under (D-F18-13).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShareKb {
    /// The release's channel.
    pub channel: Channel,
    /// The release number.
    pub release: u64,
}

/// One shared row (D-F18-12): the knowledge base's result row without `row_id`, `submitted`,
/// `source`, `source_url` and `licence` — which the ingest fills — scrubbed, and closed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShareRow {
    /// Always [`crate::kb::bench::RESULT_SCHEMA`].
    pub schema: String,
    /// The machine, with the coarse fingerprint of D-F18-12 step 1 and precision removed.
    pub hardware: RowHardware,
    /// The engine, its flags only the declared ones.
    pub engine: RowEngine,
    /// The model.
    pub model: RowModel,
    /// Where the model's memory was. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub placement: Option<RowPlacement>,
    /// What was measured. At least one.
    pub measurements: Vec<RowMeasurement>,
    /// What the engine's process held. Absent: not sampled.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process: Option<RowProcess>,
    /// What the plan showed. Absent: it showed none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate_at_time: Option<RowEstimate>,
    /// What the row implies for the prior table, its priors held to the release (D-F18-45,
    /// D-F18-46). Absent: nothing could be stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coefficients: Option<RowCoefficients>,
    /// What the machine was doing.
    pub conditions: RowConditions,
    /// The benchmark profile.
    pub profile: String,
}

/// What is posted to the ingest (D-F18-13): the rows of one release, at most
/// [`SHARE_ROWS_MAX`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShareEnvelope {
    /// Always [`SHARE_SCHEMA`].
    pub schema: String,
    /// The release the rows were measured under.
    pub kb: ShareKb,
    /// The rows.
    pub rows: Vec<ShareRow>,
}

/// Why the ingest refused one row: for good (D-F18-14, D-F18-22).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RowRefusal {
    /// The completed row fails the knowledge base's row schema: a bug on one side.
    RowSchema,
    /// A field is unknown, outside its pattern, or a flag the release does not declare.
    FieldRefused,
    /// The engine or its build is not in the release.
    EngineUnknown,
    /// The model's file is not a pin of the release, or its digest differs.
    ArtifactUnknown,
    /// On battery, throttled, or the profile's requirement did not hold.
    ConditionsNotHeld,
    /// The same row was received before.
    Duplicate,
}

/// Why the ingest refused a whole envelope (D-F18-22).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum EnvelopeRefusal {
    /// Not JSON, not the envelope's shape, or too many rows.
    EnvelopeInvalid,
    /// A `schema` the ingest does not read.
    SchemaUnknown,
    /// A release the ingest does not hold.
    KbReleaseUnknown,
    /// More than the ingest takes.
    BodyTooLarge,
    /// Too many rows from one sender this hour.
    RateLimited,
    /// The ingest cannot take rows now.
    Unavailable,
}

/// One row the ingest accepted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShareAccepted {
    /// Its place in the envelope, from 0.
    pub index: u32,
    /// The id the ingest gave it.
    pub row_id: String,
}

/// One row the ingest refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShareRejected {
    /// Its place in the envelope, from 0.
    pub index: u32,
    /// Why.
    pub code: RowRefusal,
}

/// The ingest's `200` answer (D-F18-13).
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShareAnswer {
    /// The rows it kept.
    pub accepted: Vec<ShareAccepted>,
    /// The rows it refused.
    pub rejected: Vec<ShareRejected>,
}

/// The ingest's refusal of a whole envelope: `{ "error": { "code" } }`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShareRefusal {
    /// The refusal.
    pub error: ShareRefusalError,
}

/// The body of a [`ShareRefusal`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShareRefusalError {
    /// Why.
    pub code: EnvelopeRefusal,
}

/// Why a record of `bench/results.jsonl` is not shared (D-F18-11, D-F18-12).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NotShared {
    /// The record states no row.
    NoRow,
    /// The profile's requirement of the machine did not hold, or could not be judged.
    RequirementNotHeld,
    /// Measured on battery.
    OnBattery,
    /// Measured while the processor was slowed for heat.
    Throttled,
    /// The record does not state the knowledge-base release it was made under (a record
    /// written before M7).
    ReleaseNotStated,
    /// The model's file is not a pin of that release with that digest.
    ModelNotPinned,
    /// The engine or its build is not in that release.
    EngineNotInRelease,
    /// The engine drafted tokens while it was measured, and the row of the knowledge base has no
    /// place to say so yet: it would be read as one measured without (D-F18-55).
    DraftingNotInRow,
    /// That release was accepted at development trust.
    DevelopmentTrust,
    /// Recorded before the switch was shown to a person, or before it was last turned on.
    BeforeConsent,
    /// The switch is off.
    SwitchOff,
    /// More than 30 days old.
    TooOld,
    /// The ingest refused it for good before.
    RejectedByIngest,
    /// The ingest accepted it before.
    AlreadyShared,
    /// A text field would not pass the row's schema: refused, never trimmed (D-F18-12 step 5).
    FieldRefused,
}

/// Why an exchange with the ingest did not happen or did not end (D-F18-22): exit 27,
/// `sharing_unavailable`. The rows stay queued.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SendFailure {
    /// The ingest could not be reached.
    Offline,
    /// It did not answer in time.
    Timeout,
    /// It answered with a status this build does not expect.
    HttpStatus,
    /// The address is not HTTPS, and not a loopback address in a development build.
    ConnectionNotSecured,
    /// It answered `429`.
    IngestRateLimited,
    /// It answered `503`.
    IngestUnavailable,
    /// This build knows no ingest that is open yet (D-F18-21).
    IngestNotOpen,
}

/// One envelope the next send would post, as the exact bytes (D-F18-14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewEnvelope {
    /// The release its rows were measured under.
    pub kb: ShareKb,
    /// The body, as the string that would be sent.
    pub body: String,
    /// The SHA-256 of `body`'s bytes, lower-case hexadecimal.
    pub body_sha256: String,
    /// The records it carries, in row order.
    pub records: Vec<String>,
    /// Engine flags the scrub dropped, as `<record id>: <flag>`. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub dropped_flags: Vec<String>,
}

/// One record that will not be sent, and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NotSharedRecord {
    /// The record.
    pub record_id: String,
    /// When it was recorded.
    pub at: Timestamp,
    /// Why it is not sent.
    pub code: NotShared,
}

/// `GET /fire/v1/sharing/preview` and `fire share preview` (D-F18-14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SharePreview {
    /// The envelopes the next send would post, in the order it would post them.
    pub envelopes: Vec<PreviewEnvelope>,
    /// The records that will not be sent, newest first.
    pub not_shared: Vec<NotSharedRecord>,
}

/// One exchange with the ingest, kept on the machine (D-F18-14): one line of
/// `telemetry/shared/receipts.jsonl`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    /// The receipt's id: `rct_` and the first 16 hexadecimal characters of `body_sha256`.
    pub receipt_id: String,
    /// When the exchange ended.
    pub at: Timestamp,
    /// The address posted to.
    pub endpoint: String,
    /// The body, as the string that was sent.
    pub body: String,
    /// The SHA-256 of `body`'s bytes.
    pub body_sha256: String,
    /// The records it carried, in row order.
    pub records: Vec<String>,
    /// The HTTP status of the answer.
    pub status: u16,
    /// The answer to a `200`. Absent: the envelope was refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer: Option<ShareAnswer>,
    /// Why the whole envelope was refused. Absent: it was not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<EnvelopeRefusal>,
}

/// What the sender knows of one record it has exchanged for good.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ExchangedRecord {
    /// The record.
    pub record_id: String,
    /// When it was recorded: what it is pruned by, after 30 days.
    pub recorded_at: Timestamp,
    /// The id the ingest gave its row. Absent: it was refused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row_id: Option<String>,
    /// Why it was refused. Absent: it was accepted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused: Option<RowRefusal>,
}

/// `telemetry/shared/state.json`: the sender's last attempt, its back-off, and the records
/// exchanged for good — kept apart from the receipts, which a person may delete.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SharedState {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// When the sender last tried. Absent: never.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_attempt: Option<Timestamp>,
    /// Why the last attempt failed. Absent: it did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_failure: Option<SendFailure>,
    /// Failures in a row since the last exchange that ended.
    #[serde(default)]
    pub failures: u32,
    /// The earliest the server's sender tries again. Absent: as soon as a row is queued.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_attempt: Option<Timestamp>,
    /// Records exchanged for good, oldest first.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exchanged: Vec<ExchangedRecord>,
}

/// What a person may do with the switch now (`AR-F12-F14-12`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SharingOffer {
    /// Turn it on (or confirm the default, when it was never shown).
    On,
    /// Turn it off.
    Off,
    /// Send what is queued now.
    Send,
}

/// The last exchange with the ingest, in short.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LastExchange {
    /// The receipt.
    pub receipt_id: String,
    /// When it ended.
    pub at: Timestamp,
    /// The HTTP status.
    pub status: u16,
    /// Rows accepted.
    pub accepted: u32,
    /// Rows refused, the whole envelope's included.
    pub rejected: u32,
}

/// `GET /fire/v1/sharing` and `fire share status` (D-F18-16).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SharingStatus {
    /// Whether anonymous hardware and benchmark results are shared.
    pub results: bool,
    /// The attachment to a controller states the switch (spec F19, D-F19-19): it is the
    /// controller's, and a person's `on` or `off` is refused with `SETTING_MANAGED`. Absent: the
    /// person's.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub managed: bool,
    /// When the switch was shown to a person or decided by a flag or a controller. Absent:
    /// never — and then nothing is sent, whatever `results` says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shown_at: Option<Timestamp>,
    /// When it was last turned on. Absent: it was left at its default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub on_since: Option<Timestamp>,
    /// Who decided it last. Absent: nobody yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_by: Option<DecidedBy>,
    /// Where rows are sent. Absent: this build knows no ingest that is open yet (D-F18-21).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<String>,
    /// Records the next send would post.
    pub queued: u32,
    /// The last exchange. Absent: none yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_exchange: Option<LastExchange>,
    /// Why the last attempt failed. Absent: it did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_failure: Option<SendFailure>,
    /// The earliest the server's sender tries again. Absent: no attempt is due.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_attempt: Option<Timestamp>,
    /// What is shared, in one sentence.
    pub what: String,
    /// What a person may do now.
    pub offers: Vec<SharingOffer>,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use serde_json::json;

    use super::*;

    #[test]
    fn a_sample_writes_only_the_figures_it_has() {
        let sample = Sample {
            at: "2026-11-16T10:04:10.000Z".parse().unwrap(),
            interval_ms: 10_000,
            cpu: Some(CpuReading {
                busy_percent: Some(23.5),
            }),
            memory: None,
            devices: vec![DeviceReading {
                id: serde_json::from_value(json!("gpu:pci:0000:01:00.0")).unwrap(),
                id_not_stable: false,
                utilization_percent: Some(87.0),
                memory_used_bytes: None,
                memory_total_bytes: None,
                temperature_celsius: None,
                power_watts: None,
            }],
            services: Vec::new(),
            storage: None,
            replayed: false,
        };
        let written = serde_json::to_value(&sample).unwrap();
        assert_eq!(
            written,
            json!({
                "at": "2026-11-16T10:04:10.000Z", "interval_ms": 10000,
                "cpu": { "busy_percent": 23.5 },
                "devices": [{ "id": "gpu:pci:0000:01:00.0", "utilization_percent": 87.0 }]
            })
        );
        assert_eq!(serde_json::from_value::<Sample>(written).unwrap(), sample);
    }

    #[test]
    fn a_gap_line_has_a_null_seq_and_no_moment() {
        let gap = TelemetryEvent {
            seq: None,
            at: None,
            kind: TelemetryEventKind::Gap,
            data: serde_json::from_value(json!({ "from": 1, "to": 9 })).unwrap(),
        };
        assert_eq!(
            serde_json::to_value(&gap).unwrap(),
            json!({ "seq": null, "kind": "gap", "data": { "from": 1, "to": 9 } })
        );
    }

    #[test]
    fn a_share_row_is_closed_and_has_none_of_the_five_fields_the_ingest_fills() {
        let schema = serde_json::to_value(schemars::schema_for!(ShareRow)).unwrap();
        let properties = schema["properties"].as_object().unwrap();
        for field in ["row_id", "submitted", "source", "source_url", "licence"] {
            assert!(!properties.contains_key(field), "{field}");
        }
        assert_eq!(schema["additionalProperties"], json!(false));
    }

    #[test]
    fn the_status_classes_are_written_as_the_spec_names_them() {
        let counts = StatusCounts {
            ok: 3,
            client: 1,
            server: 0,
            upstream: 2,
        };
        assert_eq!(
            serde_json::to_value(counts).unwrap(),
            json!({ "2xx": 3, "4xx": 1, "5xx": 0, "upstream": 2 })
        );
    }

    #[test]
    fn every_series_metric_is_named_as_the_query_names_it() {
        for metric in SeriesMetric::ALL {
            assert_eq!(
                serde_json::to_value(metric).unwrap(),
                json!(metric.as_str())
            );
            assert!(!(metric.by_device() && metric.by_model()));
        }
    }
}
