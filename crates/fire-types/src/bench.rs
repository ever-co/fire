// SPDX-License-Identifier: Apache-2.0
//! What a benchmark recorded on this machine: one line of `bench/results.jsonl` (spec F06,
//! D-F06-34).
//!
//! The file is Fire's memory of what it measured; the signed row is what could be shared. A
//! record holds the signed row exactly as the knowledge base's schema defines it when one
//! can be stated, and beside it what that row has no place for: whether the profile's
//! requirement of the machine held, what was asked against what the engine counted, the
//! load sample whole, and the reason when no row can be stated.
//!
//! Nothing here holds a word of a prompt or of an answer: a record is counts and times.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::kb::bench::{ResultRow, TestKind};
use crate::kb::vocab::TrustLevel;
use crate::measure::LoadSample;
use crate::{Channel, MachineId, RunId, ServiceId, Timestamp};

/// One benchmark of one instance, as it was measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BenchRecord {
    /// Schema major of this record.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The record's own id: `rec_` and a fresh identifier. A calibration names the records it
    /// rests on by it.
    pub record_id: String,
    /// The installation that measured this benchmark, even outside a run. Absent only in
    /// older records, which belong to the local machine (F20, PAIR-2). Never shared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<MachineId>,
    /// When the benchmark ended.
    pub at: Timestamp,
    /// The run it was measured in. Absent: it was not measured inside a run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    /// The instance that was measured.
    pub service_id: ServiceId,
    /// The benchmark profile of the release, by its id.
    pub profile: String,
    /// Whether what the profile requires of the machine held while this was measured.
    pub require: Requirement,
    /// What the machine was doing over the benchmark's own window, whole.
    pub load: LoadSample,
    /// Every test of the profile, in the profile's order: what was asked, and what the
    /// client measured, the engine counted and the server timed for each repetition.
    pub tests: Vec<TestRecord>,
    /// How the engine was started to draft tokens while this was measured (spec F06,
    /// D-F06-114). Absent: the knowledge base does not say, or the record was written before it
    /// could be; it is never read as "nothing was drafted".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drafting: Option<crate::service::Drafting>,
    /// The row of the knowledge base's signed shape. Absent: none can be stated, and
    /// `no_row` says why.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub row: Option<ResultRow>,
    /// Why no row is stated. Absent when one is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub no_row: Option<NoRow>,
    /// The knowledge-base release the benchmark was made under, and how it was trusted (spec
    /// F18, D-F18-11, `AR-F06-41`): what decides whether its row may be shared. Absent: a
    /// record written before M7, which is never shared.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kb: Option<RecordKb>,
}

impl BenchRecord {
    /// Older records belong to the machine of their state root, without rewriting the line.
    #[must_use]
    pub fn is_local_to(&self, machine: MachineId) -> bool {
        self.machine_id.is_none_or(|id| id == machine)
    }
}

/// The knowledge-base release a record was made under.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RecordKb {
    /// The release's channel.
    pub channel: Channel,
    /// The release number.
    pub release: u64,
    /// How the release's signatures were trusted when it was accepted.
    pub trust: TrustLevel,
}

/// Whether a profile's requirement of the machine held.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Requirement {
    /// The answer.
    pub held: Held,
    /// The facts the requirement reads that were not there. Empty unless `held` is
    /// `unknown`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unknown: Vec<String>,
}

/// The answer to a profile's requirement.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Held {
    /// It held: the figures count.
    Held,
    /// It did not: the figures were taken under conditions the profile does not accept.
    /// They are kept, and they replace no prior and win no tuning.
    NotMet,
    /// A fact it reads was not there, so it could not be judged. Unknown is not "held".
    Unknown,
    /// The profile requires nothing of the machine.
    NotRequired,
}

/// Why a record states no row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoRow {
    /// The reason.
    pub code: NoRowCode,
    /// The fact that was not known, with `CONDITION_UNKNOWN`, `HARDWARE_UNKNOWN` and
    /// `HARDWARE_NOT_STATED`. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fact: Option<String>,
}

/// The reasons no row can be stated.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum NoRowCode {
    /// The row requires a condition the machine could not give, and unknown is never
    /// written as `false`.
    ConditionUnknown,
    /// The caller did not state the machine the row would be of, or not its hardware
    /// class.
    HardwareNotStated,
    /// A fact of the machine the row requires was not known; `fact` names it.
    HardwareUnknown,
    /// No test of the profile gave a figure.
    NothingMeasured,
}

/// One test of a profile, as it was run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TestRecord {
    /// The test.
    pub test: TestKind,
    /// The length the profile asks for, in tokens: of the prompt for a test of the prompt,
    /// of the answer for a test of generation. Absent: the profile states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub asked_tokens: Option<u64>,
    /// Whether how much of the prompt file was sent was chosen with the release's own
    /// estimator of tokens. `true`: the length sent is an estimate, and what the engine
    /// counted is in the samples. `false`: nothing was estimated.
    pub sent_is_estimate: bool,
    /// One entry per measured repetition, in order. Empty: the test sends no request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub samples: Vec<RequestSample>,
    /// The length of the recording the test sent, in milliseconds, as the release's pin of it
    /// states (spec F06, D-F06-85). Absent: the test sends no recording, or the pin states no
    /// length.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clip_ms: Option<u64>,
    /// Why the test has no figure. Absent when it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub absent: Option<Absent>,
}

/// Why a test has no figure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum Absent {
    /// The engine's answer stated no token count, so there is nothing to divide. Fire
    /// counts no token itself.
    NoUsage,
    /// A request did not come back as an answer of the endpoint.
    RequestFailed,
    /// The answer was not a stream of events: it came in one piece, so there is no time
    /// between its first byte and its last to divide by.
    NoStream,
    /// The answer was a stream of events, but its first byte and its last reached the client
    /// within one millisecond, the unit it is timed in: a short answer from a fast engine, or
    /// a client kept waiting until the whole of it had arrived. There is a stream, too short
    /// to measure, and no speed is made from it (D-F06-50).
    TooShort,
    /// The test is not a request: its figure comes from the start of the instance.
    NotARequest,
    /// A request was still going when the benchmark's own bound on a request's time ended
    /// it: the sample is kept, marked cut, and no figure is made from it.
    Cut,
    /// This build has no client for the test.
    TestNotBuilt,
    /// The figure is a time over a length of audio, and the length is not known: the release
    /// states no length for the clip, or the answer is not audio whose length can be read
    /// from its own header (spec F06, D-F06-71).
    NoDuration,
    /// The test needs an input the release does not give: a recording for a transcription, a
    /// prompt for a test of text. Nothing was sent (spec F06, D-F06-85, D-F06-87).
    NoInput,
}

/// One repetition of a test: what the client saw, what the engine counted, and Fire's own
/// share of the request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RequestSample {
    /// The status of the answer. Absent: the request did not come back at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<u16>,
    /// **Measured at the client:** from the request having been written to the first byte
    /// of the answer's body, in milliseconds on the monotonic clock. Absent: no body came.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first_byte_ms: Option<u64>,
    /// **Measured at the client:** from the first byte of the answer's body to its last, in
    /// milliseconds. `0` is a measurement: it came at once, or within one millisecond. Absent:
    /// no body came.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stream_ms: Option<u64>,
    /// **Measured at the client:** from the request having been written to the last byte of the
    /// answer, in microseconds — for a job, from its submit to the first reading that says it is
    /// done (spec F06, D-F06-85, D-F06-86). Absent: no whole answer came, or the sample was taken
    /// before M6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answer_us: Option<u64>,
    /// **Read from the answer:** the length of the audio it holds, in microseconds, from its own
    /// WAV header — sample frames over the rate. Absent: the answer is not audio this build
    /// reads, or holds no sample.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio_us: Option<u64>,
    /// **Counted by the engine:** the tokens of the prompt, from the answer's own `usage`
    /// as the endpoint read it. Absent: the engine stated none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    /// **Counted by the engine:** the tokens generated. Absent: the engine stated none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
    /// **Timed by the server:** Fire's share of the request. Absent: the endpoint's timing
    /// of this request was not found.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server: Option<ServerShare>,
    /// Whether the benchmark's own bound on a request's time ended it before the answer did.
    /// Absent: it did not. `true` is never followed by a figure made from the sample.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cut: Option<bool>,
}

/// Fire's own timing of one request, from the endpoint (spec F11, D-F11-23).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServerShare {
    /// How many requests the instance was serving when this one arrived. `0` is a count.
    pub in_flight: u32,
    /// How long the request waited before it was let through to the engine, in
    /// milliseconds. `0` is a measurement: it did not wait.
    pub queued_ms: u64,
    /// From sending the request to the engine to the first byte of its answer, in
    /// milliseconds. Absent: the request never reached an engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_first_byte_ms: Option<u64>,
    /// From the request's body having been read to the last byte written to the client, in
    /// milliseconds.
    pub total_ms: u64,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use serde_json::json;

    use super::*;

    #[test]
    fn a_record_with_no_row_says_why_and_is_closed() {
        let written = json!({
            "schema_version": crate::SCHEMA_VERSION,
            "record_id": "rec_01M7DVN1935KKKNQWYB8BGXVGC",
            "at": "2026-11-14T10:00:00.000Z",
            "service_id": ServiceId::generate().to_string(),
            "profile": "bench.one",
            "require": { "held": "unknown", "unknown": ["power.ac_online"] },
            "load": { "at": "2026-11-14T10:00:00.000Z", "window_ms": 900, "logical_processors": 4 },
            "tests": [
                { "test": "load", "sent_is_estimate": false, "absent": "NOT_A_REQUEST" },
                { "test": "tg", "asked_tokens": 64, "sent_is_estimate": false,
                  "samples": [{ "status": 200, "first_byte_ms": 40, "stream_ms": 0 }],
                  "absent": "NO_USAGE" }
            ],
            "no_row": { "code": "CONDITION_UNKNOWN", "fact": "power.ac_online" }
        });
        let record: BenchRecord = serde_json::from_value(written.clone()).unwrap();
        assert_eq!(record.row, None);
        assert_eq!(record.require.held, Held::Unknown);
        // A count the engine did not state is absent, and a wait of nought is a measurement.
        assert_eq!(record.tests[1].samples[0].completion_tokens, None);
        assert_eq!(record.tests[1].samples[0].stream_ms, Some(0));
        assert_eq!(serde_json::to_value(&record).unwrap(), written);

        let mut more = written;
        more["prompt"] = json!("a word");
        assert!(serde_json::from_value::<BenchRecord>(more).is_err());
    }

    #[test]
    fn a_figure_with_no_length_to_divide_by_says_so() {
        assert_eq!(
            serde_json::to_value(Absent::NoDuration).unwrap(),
            json!("NO_DURATION")
        );
        assert_eq!(
            serde_json::from_value::<Absent>(json!("NO_DURATION")).unwrap(),
            Absent::NoDuration
        );
    }
}
