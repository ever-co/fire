// SPDX-License-Identifier: Apache-2.0
//! What Fire measures of a process and of the machine around it (spec F10, D-F10-23 … D-F10-25).
//!
//! `fire-engines` reports these and does not interpret them; `fire-bench` does every
//! subtraction and applies every threshold, and the thresholds are the knowledge base's.
//!
//! **A figure the operating system did not give is absent. It is never nought.** A counter the
//! system does not offer, one it refused, and a window too short to mean anything all leave
//! their field out of the document; a reader that finds `0` may trust that the system said
//! nought.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{ServiceId, Timestamp};

/// What a [`ProcessSample`] covers. Stated because the systems differ in which they can report.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SampleScope {
    /// The engine's own process.
    Process,
    /// The engine's process and everything it started.
    Tree,
    /// A container's processes, which are the runtime's and not Fire's children: no counter is
    /// read, and every figure of the sample is absent (spec F10, D-F10-81).
    Container,
    /// The server of an install Fire did not make, whose process Fire neither started nor
    /// knows: no counter is read, and every figure of the sample is absent (spec F10,
    /// D-F10-130).
    External,
}

/// Per field of a [`ProcessSample`], the name of the system counter it was read from.
///
/// The systems do not count alike — one counts private memory that was written to disk,
/// another only what is resident — so two samples are comparable only where their sources
/// agree. A field of the sample that is present has its source here; a field that is absent
/// has none.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct ProcessSources {
    /// The counter `resident_bytes` was read from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resident_bytes: Option<String>,
    /// The counter `resident_peak_bytes` was read from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resident_peak_bytes: Option<String>,
    /// The counter `private_bytes` was read from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_bytes: Option<String>,
    /// The counter `cpu_ms` was read from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_ms: Option<String>,
}

/// What a process holds at one moment, with the counter each figure came from.
///
/// A model's weights are usually mapped from their file, so they are in `resident_bytes` and
/// not in `private_bytes`; `private_bytes` is therefore close to what an engine holds beyond
/// its weights.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ProcessSample {
    /// When the sample was taken.
    pub at: Timestamp,
    /// What it covers.
    pub scope: SampleScope,
    /// Memory of the process that is in physical memory now, pages backed by a file included,
    /// in bytes. Absent: the system does not offer the counter, or refused it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resident_bytes: Option<u64>,
    /// The highest value of `resident_bytes` the system recorded since the process started, in
    /// bytes. Absent: the system does not offer the counter, or refused it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resident_peak_bytes: Option<u64>,
    /// Memory only this process holds — not backed by a file and not shared — in bytes.
    /// Absent: the system does not offer the counter, or refused it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub private_bytes: Option<u64>,
    /// Processor time the process has used since it started, all threads together, in
    /// milliseconds. Absent: the system does not offer the counter, or refused it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_ms: Option<u64>,
    /// Where each figure that is present came from.
    #[serde(default)]
    pub source: ProcessSources,
}

impl ProcessSample {
    /// The fields whose figure and source do not go together: a figure with no source, or a
    /// source with no figure. Empty for a sample that is well made.
    pub fn unsourced(&self) -> Vec<&'static str> {
        [
            (
                "resident_bytes",
                self.resident_bytes.is_some(),
                self.source.resident_bytes.is_some(),
            ),
            (
                "resident_peak_bytes",
                self.resident_peak_bytes.is_some(),
                self.source.resident_peak_bytes.is_some(),
            ),
            (
                "private_bytes",
                self.private_bytes.is_some(),
                self.source.private_bytes.is_some(),
            ),
            (
                "cpu_ms",
                self.cpu_ms.is_some(),
                self.source.cpu_ms.is_some(),
            ),
        ]
        .into_iter()
        .filter(|(_, figure, source)| figure != source)
        .map(|(name, ..)| name)
        .collect()
    }
}

/// What the machine was doing over a stated window.
///
/// There is no field that says "busy": whether twenty per cent is busy is a threshold, and
/// thresholds are knowledge-base data. These are the `load.*` facts a benchmark profile's
/// `require` reads.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LoadSample {
    /// When the window ended.
    pub at: Timestamp,
    /// The length of time the sample covers, in milliseconds.
    pub window_ms: u64,
    /// How many logical processors the percentages are of.
    pub logical_processors: u32,
    /// The share of all logical processors' time that was not idle, by every program on the
    /// machine, the engine included: per cent, 0 to 100. Absent: the counter could not be
    /// read, or the window was too short to mean anything.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_busy_percent: Option<f64>,
    /// The same, less the share the named instance's own processes used in that window: per
    /// cent, 0 to 100, never below nought. Absent: no instance was named, its processor time
    /// could not be read, or `cpu_busy_percent` is absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cpu_other_percent: Option<f64>,
    /// System memory installed, in bytes: the probe's own reading. Absent: the system did not
    /// give it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_total_bytes: Option<u64>,
    /// What the system says a new program could take without pushing others out, in bytes: the
    /// probe's own reading. Absent: the system did not give it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_available_bytes: Option<u64>,
}

/// One start of an instance, measured.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LoadReport {
    /// The instance that was started.
    pub service_id: ServiceId,
    /// When the process was created.
    pub spawned: Timestamp,
    /// When the last `ready` probe held.
    pub ready_at: Timestamp,
    /// From the creation of the process to the moment the last `ready` probe held, in
    /// milliseconds on the monotonic clock. The proof is not in it.
    pub load_ms: u64,
    /// How long the proof took, in milliseconds. Absent: the definition has no proof, so none
    /// was made. Absent is never "it took no time".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof_ms: Option<u64>,
    /// The window just before the process was created, when the engine used nothing: its
    /// `cpu_busy_percent` is all other programs.
    pub before: LoadSample,
    /// The window that brackets the load, naming the instance.
    pub during: LoadSample,
    /// The process, sampled straight after the proof, or after `ready` when there is none.
    pub process: ProcessSample,
    /// The machine's available memory just before the process was created, in bytes. Absent:
    /// the system did not give it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_before_bytes: Option<u64>,
    /// The machine's available memory straight after the proof, in bytes. Absent: the system
    /// did not give it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_after_bytes: Option<u64>,
    /// The free memory of each card the claim names, read just before the process was created
    /// (spec F10, D-F10-76), in the claim's order. Empty: the claim names no card.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cards_before: Vec<DeviceFree>,
    /// The instances that were running while this one loaded (spec F10, D-F10-77): their idle
    /// work is in `before.cpu_busy_percent` as other programs'. Empty: it loaded alone.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub beside: Vec<ServiceId>,
}

/// One card's free memory at one moment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeviceFree {
    /// The card's stable id.
    pub device: String,
    /// What it had free, in bytes. Absent: the probe could not read it — the driver gave no
    /// figure, or the reading timed out — and the start went on with the view unknown.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_bytes: Option<u64>,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn nothing_read() -> ProcessSample {
        ProcessSample {
            at: Timestamp::now(),
            scope: SampleScope::Process,
            resident_bytes: None,
            resident_peak_bytes: None,
            private_bytes: None,
            cpu_ms: None,
            source: ProcessSources::default(),
        }
    }

    #[test]
    fn an_absent_counter_is_absent_in_json_and_not_zero() {
        let sample = nothing_read();
        let written = serde_json::to_value(&sample).unwrap();
        let fields = written.as_object().unwrap();
        for counter in [
            "resident_bytes",
            "resident_peak_bytes",
            "private_bytes",
            "cpu_ms",
        ] {
            assert!(!fields.contains_key(counter), "{counter} was written");
        }
        assert_eq!(written["source"], json!({}));
        assert_eq!(
            serde_json::from_value::<ProcessSample>(written).unwrap(),
            sample
        );

        // The same for the machine: a window too short gives no percentage, and no nought.
        let load = LoadSample {
            at: Timestamp::now(),
            window_ms: 120,
            logical_processors: 4,
            cpu_busy_percent: None,
            cpu_other_percent: None,
            memory_total_bytes: None,
            memory_available_bytes: None,
        };
        let written = serde_json::to_value(&load).unwrap();
        assert_eq!(written.as_object().unwrap().len(), 3);
        // A nought the system did say is written, and reads back as a nought.
        let idle: LoadSample = serde_json::from_value(json!({
            "at": "2026-11-14T10:00:00.000Z", "window_ms": 1000, "logical_processors": 4,
            "cpu_busy_percent": 0.0
        }))
        .unwrap();
        assert_eq!(idle.cpu_busy_percent, Some(0.0));
        assert_eq!(idle.cpu_other_percent, None);
    }

    #[test]
    fn a_sample_names_the_source_of_every_field_it_holds() {
        let mut sample = nothing_read();
        assert_eq!(sample.unsourced(), Vec::<&str>::new());

        sample.resident_bytes = Some(5_000);
        sample.cpu_ms = Some(12);
        assert_eq!(sample.unsourced(), ["resident_bytes", "cpu_ms"]);

        sample.source.resident_bytes = Some("a counter of the system".to_owned());
        sample.source.cpu_ms = Some("another counter of the system".to_owned());
        assert_eq!(sample.unsourced(), Vec::<&str>::new());

        // A source for a figure that is not there is the same fault from the other side.
        sample.source.private_bytes = Some("a third counter".to_owned());
        assert_eq!(sample.unsourced(), ["private_bytes"]);
    }

    #[test]
    fn a_report_without_a_proof_states_no_proof_time() {
        let sample = |window_ms| LoadSample {
            at: Timestamp::now(),
            window_ms,
            logical_processors: 4,
            cpu_busy_percent: Some(12.5),
            cpu_other_percent: None,
            memory_total_bytes: Some(16 << 30),
            memory_available_bytes: Some(9 << 30),
        };
        let report = LoadReport {
            service_id: ServiceId::generate(),
            spawned: Timestamp::now(),
            ready_at: Timestamp::now(),
            load_ms: 41_000,
            proof_ms: None,
            before: sample(1_000),
            during: sample(41_000),
            process: nothing_read(),
            available_before_bytes: Some(9 << 30),
            available_after_bytes: None,
            beside: Vec::new(),
            cards_before: Vec::new(),
        };
        let written = serde_json::to_value(&report).unwrap();
        let fields = written.as_object().unwrap();
        assert!(!fields.contains_key("proof_ms"));
        assert!(!fields.contains_key("available_after_bytes"));
        assert_eq!(written["before"]["cpu_busy_percent"], json!(12.5));
        assert_eq!(
            serde_json::from_value::<LoadReport>(written).unwrap(),
            report
        );
    }

    #[test]
    fn a_report_of_m3_reads_as_before_and_a_load_beside_others_names_them() {
        let report: LoadReport = serde_json::from_value(serde_json::json!({
            "service_id": "svc_01JD3W5N8Q0000000000000009",
            "spawned": "2026-11-17T10:00:00.000Z", "ready_at": "2026-11-17T10:00:41.000Z",
            "load_ms": 41_000,
            "before": { "at": "2026-11-17T10:00:00.000Z", "window_ms": 1000,
                        "logical_processors": 4 },
            "during": { "at": "2026-11-17T10:00:41.000Z", "window_ms": 41000,
                        "logical_processors": 4 },
            "process": { "at": "2026-11-17T10:00:41.000Z", "scope": "process" }
        }))
        .unwrap();
        // Alone, and no card in its claim: both lists are empty and neither is written.
        assert!(report.beside.is_empty() && report.cards_before.is_empty());
        let written = serde_json::to_value(&report).unwrap();
        assert!(!written.as_object().unwrap().contains_key("beside"));
        assert!(!written.as_object().unwrap().contains_key("cards_before"));

        let mut beside = report;
        beside.beside = vec!["svc_01JD3W5N8Q000000000000000A".parse().unwrap()];
        beside.cards_before = vec![
            DeviceFree {
                device: "gpu:pci:0000:01:00.0".to_owned(),
                free_bytes: Some(6 << 30),
            },
            DeviceFree {
                device: "gpu:pci:0000:02:00.0".to_owned(),
                free_bytes: None,
            },
        ];
        let written = serde_json::to_value(&beside).unwrap();
        assert_eq!(
            written["beside"],
            serde_json::json!(["svc_01JD3W5N8Q000000000000000A"])
        );
        // A card the probe could not read is written without a figure, never with nought.
        assert_eq!(
            written["cards_before"][1],
            serde_json::json!({ "device": "gpu:pci:0000:02:00.0" })
        );
        assert_eq!(
            serde_json::from_value::<LoadReport>(written).unwrap(),
            beside
        );
        assert_eq!(
            serde_json::to_value(SampleScope::Container).unwrap(),
            serde_json::json!("container")
        );
    }
}
