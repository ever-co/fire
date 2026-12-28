// SPDX-License-Identifier: Apache-2.0
//! JSON Schema generation (spec F01, D-F01-9).
//!
//! The files under `schemas/` at the repository root are generated from [`all`]. A test fails
//! when they drift; `FIRE_UPDATE_SCHEMAS=1` rewrites them.

use schemars::{JsonSchema, Schema, schema_for};
use serde::{Deserialize, Serialize};

use crate::recipe::Recipe;
use crate::{
    ActionOutcome, ActionPreview, ActiveConfig, AdapterDefinition, Alternatives, Binding,
    DownloadFacts, EndpointErrorDocument, Grants, KeyStore, LoadReport, LoadSample, ModelCard,
    NewKey, PartialRecord, PidRecord, ProcessSample, RequestTiming, ServiceDefinition,
    ServiceRecord, ServiceStatus, StartFailure, StoreRef, UnpackManifest, Unresolved,
};
use crate::{
    BenchmarkId, Catalog, Channel, Config, DiskPlan, InstallRecord, InstallScope, Intent,
    JournalRecord, KeyId, LockHolder, MachineId, MachineProfile, ModelId, OwnershipRecord, Plan,
    PlanId, RankRequest, Ranking, ReleaseManifest, RunId, RunKind, RunRecord, RunState, RunStatus,
    SafetyClass, ScanSpec, ServiceId, StepKind, Timestamp, UndoRecord,
};

/// The shared enumerations and id patterns, for consumers that need only those.
///
/// It exists for its schema (`vocabulary.schema.json`); nothing writes it to a file.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Vocabulary {
    /// How risky a step is.
    pub safety_class: SafetyClass,
    /// What a recipe step may be.
    pub step_kind: StepKind,
    /// Where Fire is installed.
    pub install_scope: InstallScope,
    /// A release channel.
    pub channel: Channel,
    /// What the user wants from the machine.
    pub intent: Intent,
    /// Why a run exists.
    pub run_kind: RunKind,
    /// A state of the run's state machine.
    pub run_state: RunState,
    /// A run's status in the local API.
    pub run_status: RunStatus,
    /// A point in time.
    pub timestamp: Timestamp,
    /// A machine id.
    pub machine_id: MachineId,
    /// A run id.
    pub run_id: RunId,
    /// A plan id.
    pub plan_id: PlanId,
    /// A service id.
    pub service_id: ServiceId,
    /// A model id.
    pub model_id: ModelId,
    /// A benchmark id.
    pub benchmark_id: BenchmarkId,
    /// A key id.
    pub key_id: KeyId,
    /// A job id (spec F11, D-F11-47).
    pub job_id: crate::JobId,
    /// An attachment id (spec F19, D-F19-2).
    pub attachment_id: crate::AttachmentId,
}

/// Every schema that is checked in, as `(file stem, schema)`. The file is
/// `schemas/<file stem>.schema.json`.
pub fn all() -> Vec<(&'static str, Schema)> {
    vec![
        // Spec F04: an action as it is written, what a person is shown of it, how it ended,
        // and the documents around it. An action has a schema and no reader.
        ("action", schema_for!(crate::Action)),
        ("action-outcome", schema_for!(ActionOutcome)),
        ("action-preview", schema_for!(ActionPreview)),
        // Spec F11: what is configured now.
        ("active", schema_for!(ActiveConfig)),
        // Spec F19: a machine attached to a controller — the stored document, its log, the
        // two request bodies and the view the local API serves.
        ("attachment", schema_for!(crate::Attachment)),
        ("attachment-change", schema_for!(crate::AttachmentChange)),
        ("attachment-log-line", schema_for!(crate::AttachmentLogLine)),
        ("attachment-request", schema_for!(crate::AttachmentRequest)),
        ("attachment-view", schema_for!(crate::AttachmentView)),
        ("alternatives", schema_for!(Alternatives)),
        ("binding", schema_for!(Binding)),
        // Spec F05: the catalog as Fire reads it, and what a model file would cost on disk.
        ("catalog", schema_for!(Catalog)),
        // Spec F01, §8: what a document shows of a model nobody has run, and the record of the
        // ones a person named.
        ("untested", schema_for!(crate::Untested)),
        ("taken-candidates", schema_for!(crate::TakenCandidates)),
        ("config", schema_for!(Config)),
        ("disk-plan", schema_for!(DiskPlan)),
        ("download-facts", schema_for!(DownloadFacts)),
        // Spec F11: the body of an answer Fire itself writes on the model endpoint.
        ("endpoint-error", schema_for!(EndpointErrorDocument)),
        ("grants", schema_for!(Grants)),
        ("helper-request", schema_for!(crate::HelperRequest)),
        ("install-record", schema_for!(InstallRecord)),
        // Spec F11 §11: a job as it is kept, and Fire's own document of it on the model
        // endpoint.
        ("job-document", schema_for!(crate::JobDocument)),
        ("job-record", schema_for!(crate::JobRecord)),
        ("journal-record", schema_for!(JournalRecord)),
        // Spec F11: the data-plane keys as stored, and the one document that holds a key.
        ("keys", schema_for!(KeyStore)),
        // Spec F15 and F12: the list of keys the command prints and the local API answers.
        ("key-list", schema_for!(crate::KeyList)),
        // Spec F10: one start measured, and the two samples it is made of.
        ("ledger-line", schema_for!(crate::LedgerLine)),
        ("load-report", schema_for!(LoadReport)),
        ("load-sample", schema_for!(LoadSample)),
        ("lock-holder", schema_for!(LockHolder)),
        // Spec F02: the machine profile and the scan specification the probe takes as input.
        ("machine-profile", schema_for!(MachineProfile)),
        ("model-card", schema_for!(ModelCard)),
        ("new-key", schema_for!(NewKey)),
        ("ownership-record", schema_for!(OwnershipRecord)),
        // Spec F05: what an unfinished download is of, and which artifacts a stored file is.
        ("partial-record", schema_for!(PartialRecord)),
        ("pid-record", schema_for!(PidRecord)),
        ("plan", schema_for!(Plan)),
        ("process-sample", schema_for!(ProcessSample)),
        // Spec F06: what the ranking is asked, and its answer with every memory plan, speed
        // estimate and reason inside it.
        ("rank-request", schema_for!(RankRequest)),
        ("ranking", schema_for!(Ranking)),
        // Spec F04: a recipe as this build reads it. The knowledge base's own
        // `recipe.schema.json` is the contract; this is the type's reading of it.
        ("recipe", schema_for!(Recipe)),
        ("release", schema_for!(ReleaseManifest)),
        // Spec F17 §9: the second signed document of a release, the channel's pointer, the
        // install manifest, the service's registration and the records under `update/`.
        ("bundles", schema_for!(crate::BundlesManifest)),
        ("release-pointer", schema_for!(crate::ReleasePointer)),
        ("install-manifest", schema_for!(crate::InstallManifest)),
        (
            "service-registration",
            schema_for!(crate::ServiceRegistration),
        ),
        ("update-trust", schema_for!(crate::TrustFloors)),
        ("update-available", schema_for!(crate::AvailableRelease)),
        ("update-check", schema_for!(crate::CheckRecord)),
        ("update-history-line", schema_for!(crate::UpdateHistoryLine)),
        ("update-watch", schema_for!(crate::WatchState)),
        ("update-status", schema_for!(crate::UpdateStatus)),
        ("request-timing", schema_for!(RequestTiming)),
        // Spec F11 §11.6: the administrator's view of what is loaded where.
        ("residency-view", schema_for!(crate::ResidencyView)),
        ("run", schema_for!(RunRecord)),
        // Spec F09: what a run tells a view while it advances.
        ("run-event", schema_for!(crate::RunEvent)),
        ("scan-spec", schema_for!(ScanSpec)),
        // Spec F10: the knowledge base's definition and adapter as this build reads them, and
        // Fire's own records of an instance.
        ("bench-record", schema_for!(crate::bench::BenchRecord)),
        // Spec F10 §11: a container instance's record, in place of a process's.
        (
            "container-record",
            schema_for!(crate::service::ContainerRecord),
        ),
        // Spec F04 §20: what a Python environment Fire built was built from.
        ("env-record", schema_for!(crate::action::EnvRecord)),
        ("calibration", schema_for!(crate::calibration::Calibration)),
        ("tuning", schema_for!(crate::tuning::Tuning)),
        // Spec F06, D-F06-110: what the tunings of a machine kept, by key.
        ("tuned", schema_for!(crate::tuning::Tuned)),
        ("service-adapter", schema_for!(AdapterDefinition)),
        ("service-definition", schema_for!(ServiceDefinition)),
        ("service-record", schema_for!(ServiceRecord)),
        ("service-status", schema_for!(ServiceStatus)),
        ("start-failure", schema_for!(StartFailure)),
        ("store-ref", schema_for!(StoreRef)),
        // Spec F05, D-F05-34: which build a laid-out folder of the store is.
        ("folder-ref", schema_for!(crate::FolderRef)),
        // Spec F05, D-F05-46: what was read of the files found on the machine.
        ("found-files", schema_for!(crate::FoundFiles)),
        ("undo-record", schema_for!(UndoRecord)),
        // Spec F15 and F12: what an undo did, as the command prints it and an operation holds it.
        ("undo-report", schema_for!(crate::UndoReport)),
        ("unpack-manifest", schema_for!(UnpackManifest)),
        ("unresolved", schema_for!(Unresolved)),
        ("vocabulary", schema_for!(Vocabulary)),
    ]
    .into_iter()
    .chain(telemetry())
    .collect()
}

/// Spec F18: local telemetry, which never leaves the machine, and stats sharing — the envelope
/// posted to the ingest, its answer, and the receipt kept of each exchange.
fn telemetry() -> Vec<(&'static str, Schema)> {
    vec![
        ("telemetry-sample", schema_for!(crate::telemetry::Sample)),
        ("telemetry-minute", schema_for!(crate::telemetry::Minute)),
        (
            "telemetry-event",
            schema_for!(crate::telemetry::TelemetryEvent),
        ),
        (
            "telemetry-series",
            schema_for!(crate::telemetry::SeriesDocument),
        ),
        (
            "telemetry-usage",
            schema_for!(crate::telemetry::UsageDocument),
        ),
        (
            "sharing-status",
            schema_for!(crate::telemetry::SharingStatus),
        ),
        (
            "share-envelope",
            schema_for!(crate::telemetry::ShareEnvelope),
        ),
        ("share-row", schema_for!(crate::telemetry::ShareRow)),
        ("share-answer", schema_for!(crate::telemetry::ShareAnswer)),
        ("share-refusal", schema_for!(crate::telemetry::ShareRefusal)),
        ("share-preview", schema_for!(crate::telemetry::SharePreview)),
        ("share-receipt", schema_for!(crate::telemetry::Receipt)),
        ("share-state", schema_for!(crate::telemetry::SharedState)),
    ]
}

/// The exact bytes of a checked-in schema file: pretty JSON, one trailing newline.
pub fn render(schema: &Schema) -> String {
    let mut text = serde_json::to_string_pretty(schema).unwrap_or_default();
    text.push('\n');
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_schema_renders_and_names_are_unique() {
        let schemas = all();
        let mut names: Vec<_> = schemas.iter().map(|(name, _)| *name).collect();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), schemas.len());
        for (name, schema) in &schemas {
            let text = render(schema);
            assert!(text.ends_with("}\n"), "{name}");
            assert!(text.contains("\"$schema\""), "{name}");
        }
    }

    #[test]
    fn an_id_schema_carries_its_pattern() {
        let text = render(&schema_for!(Vocabulary));
        assert!(text.contains("^run_[0-7][0-9A-HJKMNP-TV-Z]{25}$"));
        assert!(text.contains("\"S4\""));
        assert!(text.contains("\"http_check\""));
    }
}
