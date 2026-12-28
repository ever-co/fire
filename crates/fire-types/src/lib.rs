// SPDX-License-Identifier: Apache-2.0
//! Ever Fire's shared types: ids, vocabulary, the records written under the state root, and the
//! release manifest — with their JSON Schemas (spec F01).
//!
//! The modules of M3 follow the same rule as the rest: `recipe` and `action` (spec F04),
//! `service` and `measure` (spec F10), `endpoint` (spec F11). Each type is named once, here,
//! with a doc comment that says its meaning, its unit, and what its absence means. **Unknown is
//! never zero, never empty and never `false`.** Where the knowledge base's signed schema says
//! something, the schema wins over the Rust type.
//!
//! This crate holds no behaviour. It reads no file and no environment variable, and it reads the
//! clock only to stamp a new id or a new [`Timestamp`]. Everything here grows additively: a field
//! may be added, never removed or renamed, without raising [`SCHEMA_VERSION`].

#![forbid(unsafe_code)]

pub mod action;
pub mod attachment;
pub mod bench;
pub mod calibration;
pub mod candidate;
pub mod candidate_id;
pub mod catalog;
pub mod config;
pub mod confine;
pub mod endpoint;
pub mod estimate;
pub mod facts;
pub mod helper;
pub mod ids;
pub mod install;
pub mod inventory;
pub mod journal;
pub mod kb;
pub mod measure;
pub mod ownership;
pub mod plan;
pub mod profile;
pub mod recipe;
pub mod release;
pub mod run;
pub mod run_event;
pub mod schema;
pub mod service;
pub mod store;
pub mod telemetry;
pub mod time;
pub mod tuning;
pub mod undo;
pub mod update;
pub mod vocab;

pub use action::{
    Action, ActionBody, ActionCode, ActionOutcome, ActionParts, ActionPreview, Alternatives,
    Binding, DefaultAlternative, DownloadFacts, DownloadNote, FoundSource, Grants, LaunchPreview,
    Origin, ParamValue, UnpackManifest, UnpackedFile, UnpackedLink, Unresolved, UnresolvedWhy,
};
pub use attachment::{
    ActedBy, Attached, Attachment, AttachmentChange, AttachmentLogLine, AttachmentOp,
    AttachmentRequest, AttachmentView, ControllerPolicy, ControllerToken, EffectivePolicy,
    effective_policy, effective_sharing,
};
pub use candidate::{
    TakenCandidate, TakenCandidates, Untested, UntestedLicence, is_untested_model, is_untested_pin,
    untested_model_id, untested_pin_id,
};
pub use candidate_id::CandidateId;
pub use catalog::{
    Catalog, CatalogArtifact, CatalogEntry, CatalogFolderFile, CatalogPart, CatalogProblem,
    CatalogProblemCode, DiskPlan, DiskProblem, DiskProblemCode, VolumeFit,
};
pub use config::{
    Config, EndpointSettings, Policy, RebootPolicy, RiskySteps, Sharing, TelemetrySettings,
    UpdateMode, Updates,
};
pub use endpoint::{
    ActiveConfig, ActiveResidency, ActiveSlot, AnswerSource, BodyKind, DeviceBudget, DeviceLedger,
    EndpointErrorBody, EndpointErrorDocument, ErrorType, InstanceResidency, JobDocument, JobError,
    JobFailure, JobObject, JobOutput, JobRecord, JobState, KeyList, KeyRecord, KeyShown, KeyStore,
    ModelCard, ModelCardFire, ModelState, NewKey, RefusalReason, RequestTiming, ResidencyMode,
    ResidencyNote, ResidencyView, Route, RouteMethod, RoutePath, UnloadCause, Unloaded,
};
pub use estimate::UntestedAsk;
pub use estimate::{
    BufferEvidence, Candidate, DeviceFill, DeviceMemory, FilteredCandidate, LicenceConstraints,
    MemoryPlan, PlacementKind, PriorSource, QualityReading, RAM_DEVICE, RankRequest,
    RankedCandidate, Ranking, Reason, ReasonCode, ScaleOf, ScaleRatio, ServeFacts, SlotBasis,
    SlotEstimate, SpeedBasis, SpeedEstimate, SpeedRange, TokenOverhead, Utility, UtilityTerm,
    WorkingSetEvidence,
};
pub use facts::{
    Confidence, DeviceId, FactSource, Provenance, Source, UnknownFact, UnknownReason, Warning,
    WarningCode,
};
pub use helper::{ElevationPrompt, HelperOp, HelperRequest, LedgerEvent, LedgerLine};
pub use ids::{
    AttachmentId, BenchmarkId, IdError, JobId, KbRef, KeyId, MachineId, ModelId, OperationId,
    PlanId, RunId, ServerId, ServiceId,
};
pub use install::{
    EngineAccountRecord, InstallRecord, LockHolder, MachineKey, MachineKeyAlgorithm,
};
pub use inventory::{
    EngineInventory, EngineManagedBy, EngineScanSpec, ModelFile, ModelFormat, ModelSplit,
    ModelStore, ScanSpec, ScanSpecSource, SkippedScanItem, StoreLayout, StoreScanSpec,
};
pub use journal::{
    ELEVATION_REQUESTED, JournalKind, JournalRecord, StepPhase, StepRef, StepResult, Transition,
};
pub use measure::{LoadReport, LoadSample, ProcessSample, ProcessSources, SampleScope};
pub use ownership::{OwnedKind, OwnershipChange, OwnershipRecord};
pub use plan::{
    Alternate, Approval, ApprovalPolicy, ApprovedBy, BuiltinAction, ChosenBy, Estimate,
    EvidenceLevel, GrantOffer, Placement, Plan, PlanDownload, PlanSlot, PlanStep, PlanTotals,
    Residency, UndoKind,
};
pub use profile::{
    Accelerator, AcceleratorKind, Arch, BackendStatus, BlockedBackend, CloudProvider,
    CodeIntegrity, ComputeMode, ContainerFacts, ContainerRuntime, CpuCache, CpuCores, CpuFacts,
    CpuIsa, CpuVendor, DerivedSummary, DerivedWith, DriverModel, DriverPackaging, DriverProvider,
    FormFactor, FoundFacts, GpuBackends, GpuCompute, GpuDriver, GpuFacts, GpuKind, GpuLink,
    GpuLinkKind, GpuMemoryHeap, GpuPci, GpuProcess, GpuVendor, HypervisorVendor, IgnoredAdapter,
    IgnoredReason, LibcFamily, MachineProfile, Measurement, MeasurementKind, MeasurementUnit,
    Measurements, MemoryFacts, MemoryKind, MemoryPressure, MemoryStall, NetworkFacts, NowNominal,
    OsFacts, OsFamily, PROFILE_SCHEMA, PcieLink, PowerFacts, PowerPlan, ProbeDepth, RuntimeStatus,
    SharedRuntime, SharedRuntimes, SmartAppControl, StorageBus, StorageMedia, StorageRole,
    StorageVolume, ThermalState, UsableModelMemory, UserModeIntegrity, WslFacts,
};
pub use recipe::{Recipe, RecipeParam, RecipeStep, RecipeVariant};
pub use release::{
    ArtifactKind, BundleArtifact, BundleFormat, BundleKind, BundlesManifest, MinimumOs,
    ReleaseArtifact, ReleaseManifest, ReleasePointer, ReleaseSignature,
};
pub use run::{RunPolicy, RunRecord};
pub use run_event::{RestartBy, ResumeHook, RunEvent, RunEventKind};
pub use service::{
    AdapterDefinition, ExitReport, ExternalInstall, MemoryClaim, PidRecord, ServiceDefinition,
    ServiceRecord, ServiceSpec, ServiceState, ServiceStatus, StartError, StartFailure,
};
pub use store::{
    ArtifactSource, FolderRef, FolderRefFile, FoundFiles, FoundRecord, PartialRecord, StoreRef,
};
pub use time::Timestamp;
pub use undo::{
    BeforeState, PathKind, RunUndone, UndoAction, UndoKept, UndoLeft, UndoRecord, UndoReport,
    UndoStopped,
};
pub use update::{
    AvailableRelease, CheckRecord, HelperSummary, InstallManifest, InstallMethod, InstallSummary,
    InstalledFile, InstalledHelper, InstalledService, ReleaseTrust, RunningRelease, ServiceKind,
    ServiceRegistration, TrustFloors, UpdateApplies, UpdateFailure, UpdateHistoryLine, UpdateOffer,
    UpdateOutcome, UpdatePhase, UpdateProgress, UpdateStatus, WatchState,
};
pub use vocab::{
    Act, Channel, InstallScope, Intent, RunKind, RunState, RunStatus, SafetyClass, StepKind,
};

/// The schema major of every document this crate defines.
///
/// A reader accepts its own major and the older ones it knows; a newer one is an error, never a
/// guess (spec F01, D-F01-7).
pub const SCHEMA_VERSION: u32 = 1;

/// The value serde uses when a document omits `schema_version`.
pub(crate) const fn schema_version() -> u32 {
    SCHEMA_VERSION
}

/// An open JSON object: the shape belongs to another spec, which tightens it later.
pub type Object = serde_json::Map<String, serde_json::Value>;
