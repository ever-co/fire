// SPDX-License-Identifier: Apache-2.0
//! Typed actions: what a recipe step becomes before it is carried out, what a person is shown
//! of it, and how it ended (spec F04, §3.1 and §3.3).
//!
//! "Absent" is never zero, never an empty string and never `false`. Where a value may be
//! missing, its type says so, and its field says what a reader does then.
//!
//! **An [`Action`] is made in one place.** A step becomes an action only through
//! `fire_recipe::resolve`, and the executor takes nothing else (D-F04-16). This crate cannot
//! name the crate that may call it, so the type keeps that promise in three ways: its fields
//! are private; it has **no** `Deserialize`, so an action is never read back from a file, a
//! journal line or a brain's answer as authority; and its one constructor,
//! [`Action::resolved_by_fire_recipe`], is named for its only caller and held to it by
//! `tests/discipline.rs`, which reads every source of the workspace.

use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;

use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Number;

use crate::kb::{ArtifactPin, ConsentFlag, FactPath, Predicate, Restriction, Sha256Hex};
use crate::profile::ContainerRuntime;
use crate::recipe::{
    Alternative, BenchExpect, ContainerDevice, ExitCodes, FileFormat, HttpRequest, OsSetting,
    Package, ParamSource, PkgManager, ProbeFacet, RegistryHive, RunExpect, ServiceOp, SettingValue,
    Written,
};
use crate::service::{ResolvedValue, ServiceSpec, StartError};
use crate::{
    Approval, CatalogFolderFile, KbRef, Object, SafetyClass, ServiceId, StepKind, StepRef,
    StepResult, UndoKind,
};

// ── parameters ───────────────────────────────────────────────────────────────

/// One resolved parameter. There is no "no value" member: a parameter Fire could not give a
/// value is an [`Unresolved`], and the action list is then not built.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum ParamValue {
    /// One of the values of an `enum` parameter.
    Enum(String),
    /// A whole number inside the parameter's range.
    Int(i64),
    /// Yes or no.
    Bool(bool),
    /// A path relative to the state root, with forward slashes, with every reference filled
    /// in.
    FirePath(String),
    /// The id of a pin of the release.
    Artifact(KbRef),
    /// The stored file of a model, named by its pin's id. The path on this machine is F05's
    /// to give, and only once the file is verified; it is never written into a plan.
    ModelFile(KbRef),
    /// The folder of a model's build, named by the id of the build's main pin (spec F04,
    /// D-F04-175). The store lays the folder out from the build's stored files and says where
    /// it is, and only once every file of it is verified; no path is ever written into a plan.
    ModelFolder(KbRef),
    /// A model's id as the plan names it (`model.<slug>`): the name an engine serves the
    /// model under, so that no answer carries a path.
    ModelId(KbRef),
    /// The port F10 chooses when the service starts. It has no number before that, and none is
    /// ever written into a plan, a preview or a digest.
    Port,
    /// The service **instance** registered for the slot.
    Service(ServiceId),
}

/// Where a parameter's value really came from.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Origin {
    /// The recipe's `default`.
    Default,
    /// The fact at this path, read from the profile, the plan or what is installed.
    Fact(FactPath),
    /// The store: the verified file of an artifact.
    Store,
    /// The supervisor: an instance it registered, or a port it will choose.
    Supervisor,
    /// The brain's answer.
    Brain,
    /// The user's constraint or answer.
    User,
    /// One of Fire's own meanings: a `ref` kind that reads no fact and has no default.
    Builtin,
    /// A declared `retry` changed it: the alternative the recipe's `on_failure` names for a
    /// failed step, chosen and journalled (spec F04, D-F04-29).
    Retry,
}

impl fmt::Display for Origin {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Default => f.write_str("default"),
            Self::Fact(path) => write!(f, "fact:{path}"),
            Self::Store => f.write_str("store"),
            Self::Supervisor => f.write_str("supervisor"),
            Self::Brain => f.write_str("brain"),
            Self::User => f.write_str("user"),
            Self::Builtin => f.write_str("builtin"),
            Self::Retry => f.write_str("retry"),
        }
    }
}

/// A string that is not an [`Origin`].
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error("not an origin of a parameter's value: {0}")]
pub struct OriginError(String);

impl FromStr for Origin {
    type Err = OriginError;

    fn from_str(text: &str) -> Result<Self, OriginError> {
        match text {
            "default" => Ok(Self::Default),
            "store" => Ok(Self::Store),
            "supervisor" => Ok(Self::Supervisor),
            "brain" => Ok(Self::Brain),
            "user" => Ok(Self::User),
            "builtin" => Ok(Self::Builtin),
            other => other
                .strip_prefix("fact:")
                .and_then(|path| path.parse().ok())
                .map(Self::Fact)
                .ok_or_else(|| OriginError(text.to_owned())),
        }
    }
}

impl Serialize for Origin {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Origin {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        Cow::<'de, str>::deserialize(deserializer)?
            .parse()
            .map_err(serde::de::Error::custom)
    }
}

impl JsonSchema for Origin {
    fn schema_name() -> Cow<'static, str> {
        Cow::Borrowed("Origin")
    }

    fn json_schema(_: &mut SchemaGenerator) -> Schema {
        json_schema!({
            "description": "Where a parameter's value came from: one of the words, or `fact:<path>`.",
            "type": "string",
            "pattern": "^(default|store|supervisor|brain|user|builtin|fact:.+)$"
        })
    }
}

/// One parameter, its value, the recipe's `from`, and where the value really came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Binding {
    /// The parameter's name in its recipe.
    pub name: String,
    /// Its value.
    pub value: ParamValue,
    /// Where the recipe says the value comes from.
    pub from: ParamSource,
    /// Where it did come from.
    pub origin: Origin,
}

/// Why a parameter has no value.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnresolvedWhy {
    /// The parameter reads a fact and its recipe names none.
    FactNotStated,
    /// The fact it names is not reported for this machine or this plan.
    FactNotReported,
    /// The store does not hold the verified file.
    NotInStore,
    /// No instance is registered for the slot.
    NotRegistered,
    /// Nobody answered, and the recipe states no default.
    NoDefault,
}

/// A parameter Fire could not give a value. It is the absence, said out loud: nothing is ever
/// resolved to nought, to an empty string or to "whatever the program defaults to".
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Unresolved {
    /// The parameter's name in its recipe.
    pub name: String,
    /// Why it has no value.
    pub why: UnresolvedWhy,
    /// The fact it asked for. Absent: the parameter reads no fact, or names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fact: Option<FactPath>,
}

// ── why an action is refused or fails ────────────────────────────────────────

/// Why an action was refused or failed. The list is closed; each code has one sentence and one
/// exit code (spec F04, §3.3 and D-F04-40).
///
/// The codes of F10's [`StartError`] are members under the same names. Two of those names are
/// used on both sides, and here **one name has one exit code**: `MANIFEST_MISMATCH` is an
/// integrity failure and `CANCELLED` is a cancel, whether the executor or the supervisor found
/// it (spec F04, D-F04-42).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
#[allow(missing_docs)] // Each member's sentence is `sentence()`, which a test holds complete.
pub enum ActionCode {
    RecipeInvalid,
    VariantNone,
    VariantAmbiguous,
    StepKindNotBuilt,
    SafetyClassUnderstated,
    ParamUnresolved,
    ParamOutOfRange,
    PathRefused,
    ArgMixedTemplate,
    PlanFactNotApplied,
    DeviceNotSelectable,
    ConsentMissing,
    ClassNotAllowed,
    ActionsChanged,
    Offline,
    HttpStatus,
    Timeout,
    Gated,
    ConnectionNotSecured,
    SizeMismatch,
    DigestMismatch,
    HostNotAllowed,
    RedirectNotAllowed,
    UnpackRefused,
    ManifestMismatch,
    FormatNotStated,
    DiskFull,
    WriteFailed,
    DestExists,
    ExitUnexpected,
    AssertFailed,
    CheckFailed,
    WaitTimeout,
    RunTimeout,
    BenchmarkBelow,
    LifecycleNotBuilt,
    HardeningRefused,
    EnvReserved,
    PortNotTaken,
    MemoryNotAvailable,
    SpawnRefused,
    PortUnavailable,
    ExitedBeforeReady,
    ReadyTimeout,
    ProofFailed,
    NotLoopback,
    DeviceNotFound,
    ExternalNotRunning,
    ExternalNotFires,
    ExternalNotItsOwner,
    Cancelled,
    UndoOutOfOrder,
    UndoFailed,
    UndoIrreversible,
    ElevationDeclined,
    ElevationUnavailable,
    ReleaseNotVerified,
    BeforeChanged,
    ConfinementUnavailable,
    FoundFileChanged,
}

impl ActionCode {
    /// Every code.
    pub const ALL: [Self; 60] = [
        Self::RecipeInvalid,
        Self::VariantNone,
        Self::VariantAmbiguous,
        Self::StepKindNotBuilt,
        Self::SafetyClassUnderstated,
        Self::ParamUnresolved,
        Self::ParamOutOfRange,
        Self::PathRefused,
        Self::ArgMixedTemplate,
        Self::PlanFactNotApplied,
        Self::DeviceNotSelectable,
        Self::ConsentMissing,
        Self::ClassNotAllowed,
        Self::ActionsChanged,
        Self::Offline,
        Self::HttpStatus,
        Self::Timeout,
        Self::Gated,
        Self::ConnectionNotSecured,
        Self::SizeMismatch,
        Self::DigestMismatch,
        Self::HostNotAllowed,
        Self::RedirectNotAllowed,
        Self::UnpackRefused,
        Self::ManifestMismatch,
        Self::FormatNotStated,
        Self::DiskFull,
        Self::WriteFailed,
        Self::DestExists,
        Self::ExitUnexpected,
        Self::AssertFailed,
        Self::CheckFailed,
        Self::WaitTimeout,
        Self::RunTimeout,
        Self::BenchmarkBelow,
        Self::LifecycleNotBuilt,
        Self::HardeningRefused,
        Self::EnvReserved,
        Self::PortNotTaken,
        Self::MemoryNotAvailable,
        Self::SpawnRefused,
        Self::PortUnavailable,
        Self::ExitedBeforeReady,
        Self::ReadyTimeout,
        Self::ProofFailed,
        Self::NotLoopback,
        Self::DeviceNotFound,
        Self::ExternalNotRunning,
        Self::ExternalNotFires,
        Self::ExternalNotItsOwner,
        Self::Cancelled,
        Self::UndoOutOfOrder,
        Self::UndoFailed,
        Self::UndoIrreversible,
        Self::ElevationDeclined,
        Self::ElevationUnavailable,
        Self::ReleaseNotVerified,
        Self::BeforeChanged,
        Self::ConfinementUnavailable,
        Self::FoundFileChanged,
    ];

    /// The code as it is written in every document: the `reason` a command that carried a
    /// run names beside its exit code (spec F15, D-F15-13).
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::RecipeInvalid => "RECIPE_INVALID",
            Self::VariantNone => "VARIANT_NONE",
            Self::VariantAmbiguous => "VARIANT_AMBIGUOUS",
            Self::StepKindNotBuilt => "STEP_KIND_NOT_BUILT",
            Self::SafetyClassUnderstated => "SAFETY_CLASS_UNDERSTATED",
            Self::ParamUnresolved => "PARAM_UNRESOLVED",
            Self::ParamOutOfRange => "PARAM_OUT_OF_RANGE",
            Self::PathRefused => "PATH_REFUSED",
            Self::ArgMixedTemplate => "ARG_MIXED_TEMPLATE",
            Self::PlanFactNotApplied => "PLAN_FACT_NOT_APPLIED",
            Self::DeviceNotSelectable => "DEVICE_NOT_SELECTABLE",
            Self::ConsentMissing => "CONSENT_MISSING",
            Self::ClassNotAllowed => "CLASS_NOT_ALLOWED",
            Self::ActionsChanged => "ACTIONS_CHANGED",
            Self::Offline => "OFFLINE",
            Self::HttpStatus => "HTTP_STATUS",
            Self::Timeout => "TIMEOUT",
            Self::Gated => "GATED",
            Self::ConnectionNotSecured => "CONNECTION_NOT_SECURED",
            Self::SizeMismatch => "SIZE_MISMATCH",
            Self::DigestMismatch => "DIGEST_MISMATCH",
            Self::HostNotAllowed => "HOST_NOT_ALLOWED",
            Self::RedirectNotAllowed => "REDIRECT_NOT_ALLOWED",
            Self::UnpackRefused => "UNPACK_REFUSED",
            Self::ManifestMismatch => "MANIFEST_MISMATCH",
            Self::FormatNotStated => "FORMAT_NOT_STATED",
            Self::DiskFull => "DISK_FULL",
            Self::WriteFailed => "WRITE_FAILED",
            Self::DestExists => "DEST_EXISTS",
            Self::ExitUnexpected => "EXIT_UNEXPECTED",
            Self::AssertFailed => "ASSERT_FAILED",
            Self::CheckFailed => "CHECK_FAILED",
            Self::WaitTimeout => "WAIT_TIMEOUT",
            Self::RunTimeout => "RUN_TIMEOUT",
            Self::BenchmarkBelow => "BENCHMARK_BELOW",
            Self::LifecycleNotBuilt => "LIFECYCLE_NOT_BUILT",
            Self::HardeningRefused => "HARDENING_REFUSED",
            Self::EnvReserved => "ENV_RESERVED",
            Self::PortNotTaken => "PORT_NOT_TAKEN",
            Self::MemoryNotAvailable => "MEMORY_NOT_AVAILABLE",
            Self::SpawnRefused => "SPAWN_REFUSED",
            Self::PortUnavailable => "PORT_UNAVAILABLE",
            Self::ExitedBeforeReady => "EXITED_BEFORE_READY",
            Self::ReadyTimeout => "READY_TIMEOUT",
            Self::ProofFailed => "PROOF_FAILED",
            Self::NotLoopback => "NOT_LOOPBACK",
            Self::DeviceNotFound => "DEVICE_NOT_FOUND",
            Self::ExternalNotRunning => "EXTERNAL_NOT_RUNNING",
            Self::ExternalNotFires => "EXTERNAL_NOT_FIRES",
            Self::ExternalNotItsOwner => "EXTERNAL_NOT_ITS_OWNER",
            Self::Cancelled => "CANCELLED",
            Self::UndoOutOfOrder => "UNDO_OUT_OF_ORDER",
            Self::UndoFailed => "UNDO_FAILED",
            Self::UndoIrreversible => "UNDO_IRREVERSIBLE",
            Self::ElevationDeclined => "ELEVATION_DECLINED",
            Self::ElevationUnavailable => "ELEVATION_UNAVAILABLE",
            Self::ReleaseNotVerified => "RELEASE_NOT_VERIFIED",
            Self::BeforeChanged => "BEFORE_CHANGED",
            Self::ConfinementUnavailable => "CONFINEMENT_UNAVAILABLE",
            Self::FoundFileChanged => "FOUND_FILE_CHANGED",
        }
    }

    /// The code's one sentence, for a person.
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::RecipeInvalid => "The recipe does not pass Fire's own check.",
            Self::VariantNone => "No variant of the recipe applies to this machine.",
            Self::VariantAmbiguous => {
                "Two variants of the recipe apply at the same priority, so none is selected."
            }
            Self::StepKindNotBuilt => {
                "The recipe holds a step this version of Fire does not carry out."
            }
            Self::SafetyClassUnderstated => {
                "The release states a lower safety class for the recipe than Fire computes."
            }
            Self::ParamUnresolved => "A parameter of the recipe has no value on this machine.",
            Self::ParamOutOfRange => "A parameter's value is outside the range its recipe allows.",
            Self::PathRefused => "A path or a value the recipe would use is not one Fire accepts.",
            Self::ArgMixedTemplate => "An argument of the recipe mixes text and a reference.",
            Self::PlanFactNotApplied => {
                "The recipe would start the engine without a value the plan was computed for."
            }
            Self::DeviceNotSelectable => {
                "The engine would use every card of this machine, and the plan is for one it cannot name."
            }
            Self::ConsentMissing => "The action needs a consent that was not given.",
            Self::ClassNotAllowed => "The action is of a safety class above what was approved.",
            Self::ActionsChanged => "The actions are no longer the ones that were approved.",
            Self::Offline => "The download could not be started because there is no connection.",
            Self::HttpStatus => "The host refused the download.",
            Self::Timeout => "The download stopped arriving.",
            Self::Gated => "The host gives the file only to an account that was granted access.",
            Self::ConnectionNotSecured => {
                "The connection to the download's host could not be secured."
            }
            Self::SizeMismatch => "What arrived is not the size the release pins.",
            Self::DigestMismatch => "What arrived is not the content the release pins.",
            Self::HostNotAllowed => "The download's host is not one the release allows.",
            Self::RedirectNotAllowed => {
                "The download was sent on to a host the release does not allow."
            }
            Self::UnpackRefused => "The archive holds an entry Fire does not unpack.",
            Self::ManifestMismatch => "The program on disk is not the one that was unpacked.",
            Self::FormatNotStated => "The release does not state what kind of archive the file is.",
            Self::DiskFull => "The volume ran out of space.",
            Self::WriteFailed => "A file could not be written.",
            Self::DestExists => "The destination exists and is not something Fire put there.",
            Self::ExitUnexpected => {
                "The program ended with another exit code than the recipe expects."
            }
            Self::AssertFailed => "The program's output is not what the recipe expects.",
            Self::CheckFailed => "A check of the recipe did not hold.",
            Self::WaitTimeout => "What the recipe waits for did not happen in time.",
            Self::RunTimeout => "The program ran longer than it may.",
            Self::BenchmarkBelow => "The benchmark measured less than the recipe expects.",
            Self::LifecycleNotBuilt => StartError::LifecycleNotBuilt.sentence(),
            Self::HardeningRefused => StartError::HardeningRefused.sentence(),
            Self::EnvReserved => StartError::EnvReserved.sentence(),
            Self::PortNotTaken => StartError::PortNotTaken.sentence(),
            Self::MemoryNotAvailable => StartError::MemoryNotAvailable.sentence(),
            Self::SpawnRefused => StartError::SpawnRefused.sentence(),
            Self::PortUnavailable => StartError::PortUnavailable.sentence(),
            Self::ExitedBeforeReady => StartError::ExitedBeforeReady.sentence(),
            Self::ReadyTimeout => StartError::ReadyTimeout.sentence(),
            Self::ProofFailed => StartError::ProofFailed.sentence(),
            Self::NotLoopback => StartError::NotLoopback.sentence(),
            Self::DeviceNotFound => StartError::DeviceNotFound.sentence(),
            Self::ExternalNotRunning => StartError::ExternalNotRunning.sentence(),
            Self::ExternalNotFires => StartError::ExternalNotFires.sentence(),
            Self::ExternalNotItsOwner => StartError::ExternalNotItsOwner.sentence(),
            Self::Cancelled => "The run was stopped by the user.",
            Self::UndoOutOfOrder => "A later run still has effects, so this one is not undone yet.",
            Self::UndoFailed => "An effect could not be undone.",
            Self::UndoIrreversible => "An effect cannot be undone and was left as it is.",
            Self::ElevationDeclined => {
                "The system asked for an administrator, and the request was declined."
            }
            Self::ElevationUnavailable => {
                "The action needs an administrator, and the system cannot ask for one here."
            }
            Self::ReleaseNotVerified => {
                "The helper could not verify the knowledge base the action comes from."
            }
            Self::BeforeChanged => {
                "What the action would change is no longer what Fire recorded before it."
            }
            Self::ConfinementUnavailable => {
                "The step's folder cannot confine its program, so the program was not started."
            }
            Self::FoundFileChanged => {
                "The file found on this machine is no longer the build the plan adopts, so nothing was stored or downloaded; plan again."
            }
        }
    }

    /// The exit code of the command when this code ends an action **while a run is being
    /// carried out**: after the first `step` line of the call (spec F15, D-F15-13).
    ///
    /// [`ActionCode::exit_code`] is the code's own exit, and for a recipe that cannot be
    /// offered that is the exit of a plan that is incomplete. A plan is not incomplete once it
    /// is being carried out: there every code is a step that failed, 14, with the code as the
    /// reason — except those whose own exit says more: integrity, a download that could not be
    /// had, a cancel, the engine's, an undo's, and an administrator who was not given
    /// (spec F15, D-F15-27).
    pub const fn exit_code_executing(self) -> u8 {
        match self.exit_code() {
            own @ (13 | 15 | 17 | 23 | 24 | 50) => own,
            _ => 14,
        }
    }

    /// The exit code a command ends with when a run stops on this code: the number of the
    /// table in spec F04, D-F04-40, as amended (`approval_needed` is 16; 11 was taken by
    /// `pick_refused` before this milestone). The names and the numbers are claimed in spec
    /// F15's table; this is the one mapping from a code to its number.
    pub const fn exit_code(self) -> u8 {
        match self {
            Self::RecipeInvalid
            | Self::VariantNone
            | Self::VariantAmbiguous
            | Self::StepKindNotBuilt
            | Self::SafetyClassUnderstated
            | Self::ParamUnresolved
            | Self::ParamOutOfRange
            | Self::PathRefused
            | Self::ArgMixedTemplate
            | Self::PlanFactNotApplied
            | Self::DeviceNotSelectable => 10,
            Self::ConsentMissing | Self::ClassNotAllowed | Self::ActionsChanged => 16,
            Self::Offline
            | Self::HttpStatus
            | Self::Timeout
            | Self::Gated
            | Self::ConnectionNotSecured => 24,
            Self::SizeMismatch
            | Self::DigestMismatch
            | Self::HostNotAllowed
            | Self::RedirectNotAllowed
            | Self::UnpackRefused
            | Self::ManifestMismatch
            | Self::FormatNotStated
            | Self::ReleaseNotVerified
            | Self::FoundFileChanged => 23,
            Self::DiskFull
            | Self::WriteFailed
            | Self::DestExists
            | Self::ExitUnexpected
            | Self::AssertFailed
            | Self::CheckFailed
            | Self::WaitTimeout
            | Self::RunTimeout
            | Self::BenchmarkBelow
            | Self::BeforeChanged
            | Self::ConfinementUnavailable => 14,
            Self::LifecycleNotBuilt
            | Self::HardeningRefused
            | Self::EnvReserved
            | Self::PortNotTaken
            | Self::MemoryNotAvailable
            | Self::SpawnRefused
            | Self::PortUnavailable
            | Self::ExitedBeforeReady
            | Self::ReadyTimeout
            | Self::ProofFailed
            | Self::NotLoopback
            | Self::DeviceNotFound
            | Self::ExternalNotRunning
            | Self::ExternalNotFires
            | Self::ExternalNotItsOwner => 50,
            Self::Cancelled => 13,
            Self::UndoOutOfOrder | Self::UndoFailed | Self::UndoIrreversible => 15,
            Self::ElevationDeclined | Self::ElevationUnavailable => 17,
        }
    }
}

impl From<StartError> for ActionCode {
    /// A start's code, as the action that asked for the start reports it: the member of the
    /// same name.
    fn from(error: StartError) -> Self {
        match error {
            StartError::LifecycleNotBuilt => Self::LifecycleNotBuilt,
            StartError::HardeningRefused => Self::HardeningRefused,
            StartError::EnvReserved => Self::EnvReserved,
            StartError::PortNotTaken => Self::PortNotTaken,
            StartError::ManifestMismatch => Self::ManifestMismatch,
            StartError::MemoryNotAvailable => Self::MemoryNotAvailable,
            StartError::SpawnRefused => Self::SpawnRefused,
            StartError::PortUnavailable => Self::PortUnavailable,
            StartError::ExitedBeforeReady => Self::ExitedBeforeReady,
            StartError::ReadyTimeout => Self::ReadyTimeout,
            StartError::ProofFailed => Self::ProofFailed,
            StartError::NotLoopback => Self::NotLoopback,
            StartError::DeviceNotFound => Self::DeviceNotFound,
            StartError::ExternalNotRunning => Self::ExternalNotRunning,
            StartError::ExternalNotFires => Self::ExternalNotFires,
            StartError::ExternalNotItsOwner => Self::ExternalNotItsOwner,
            StartError::Cancelled => Self::Cancelled,
        }
    }
}

// ── downloads, grants, alternatives ──────────────────────────────────────────

/// Something about a download that is **not known**, said with its code. A fact that is not
/// stated raises no consent flag and is never decided either way in silence.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum DownloadNote {
    /// The pin does not say whether a licence has to be accepted.
    AcceptanceNotStated,
    /// The pin does not say whether the host gates the file.
    GatedNotStated,
    /// The pin does not say whether its licence restricts use.
    RestrictionNotStated,
    /// The release states no size from which a download counts as large.
    LargeDownloadSizeNotStated,
    /// The profile does not say whether the connection is metered.
    MeteredNotKnown,
}

/// What one pin means for a download: the answer of the one function that reads a pin for
/// consent, `fire_recipe::download_facts`. The preview and the review's download rows are both
/// built from it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DownloadFacts {
    /// The artifact, by its pin's id.
    pub artifact: KbRef,
    /// The pin's size, in bytes.
    pub bytes: u64,
    /// The consent flags this download raises. Empty: it raises none — which, beside a note,
    /// means "none that could be judged".
    #[serde(default)]
    pub flags: Vec<ConsentFlag>,
    /// Whether a licence has to be accepted first. Absent: the pin does not state it. It is
    /// unknown, is never written as `false`, and `notes` holds `ACCEPTANCE_NOT_STATED`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_acceptance: Option<bool>,
    /// Whether the host gives the file only to a signed-in account that was granted access.
    /// Absent: the pin does not state it; `notes` holds `GATED_NOT_STATED`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gated: Option<bool>,
    /// Whether the licence restricts what the result may be used for. Absent: the pin does not
    /// state it; it is never read as `none`, and `notes` holds `RESTRICTION_NOT_STATED`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restricted: Option<Restriction>,
    /// What is not known about this download, each with its code.
    #[serde(default)]
    pub notes: Vec<DownloadNote>,
    /// The file found on this machine that the plan adopts in place of the download (spec F05,
    /// D-F05-45, D-F05-46). Absent: the pin is downloaded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub found: Option<FoundSource>,
}

/// A file found on this machine, as a plan adopts it into the store in place of a download
/// (spec F05, D-F05-46). Its path is not here: no action holds a path outside the state root.
/// The executor finds the file again by what the store remembers, and reads it whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FoundSource {
    /// The store the scan found it in, by the knowledge base's slug.
    pub store: KbRef,
    /// Whether it may be linked into the store rather than copied (D-F05-45): `user` scope and
    /// a store that names its files by their digest. A link refused by the volume is a copy.
    pub link: bool,
}

/// What the user, or a policy, agreed to for one plan. The executor checks every action
/// against it before the action's first record is written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Grants {
    /// Who approved the plan, and when. Absent: the plan is not approved, and nothing runs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub approval: Option<Approval>,
    /// The consent flags that were given. Empty grants nothing; there is no "all".
    #[serde(default)]
    pub consent: Vec<ConsentFlag>,
    /// The highest safety class an action may have.
    pub max_class: SafetyClass,
}

/// What follows a failed step when nobody decides otherwise.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DefaultAlternative {
    /// The eligible alternative with this `alt` id: the first the recipe declares.
    Declared(String),
    /// The run stops as failed: the recipe declares nothing for the step, or nothing it
    /// declares is eligible on this machine.
    Abort,
}

/// What a recipe declares for a failed step, narrowed to what holds on this machine.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Alternatives {
    /// The id of the step that failed.
    pub step: String,
    /// The declared alternatives whose condition is true, in the recipe's order. A condition
    /// over a fact that is not known is not true. Empty: the one thing that can follow is
    /// stopping.
    #[serde(default)]
    pub eligible: Vec<Alternative>,
    /// What follows when nobody decides otherwise.
    pub default: DefaultAlternative,
}

/// One file an `unpack` wrote.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UnpackedFile {
    /// The file's path relative to the unpacked folder, with forward slashes.
    pub path: String,
    /// Its size, in bytes.
    pub bytes: u64,
    /// Its SHA-256.
    pub sha256: Sha256Hex,
    /// Whether the archive marks it as a program that may be run. `false` is stated: only a
    /// file marked `true` may be the program of a `run` step or of a service.
    pub executable: bool,
}

/// One symbolic link an `unpack` made (spec F04, D-F04-98, D-F04-185): its own path, and the
/// plain name of the file beside it that it names, exactly as the link holds it. A program
/// check accepts the link only as that text, ending at a file the same manifest lists.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UnpackedLink {
    /// The link's path relative to the unpacked folder, with forward slashes.
    pub path: String,
    /// What the link holds: one plain name, of an entry in the same folder as the link.
    pub target: String,
}

/// `.fire-manifest.json` inside an unpacked folder: every file the unpack wrote. The folder
/// and this account of it appear together and are removed together.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UnpackManifest {
    /// The archive that was unpacked, by its pin's id.
    pub artifact: KbRef,
    /// The archive's SHA-256: what proves the folder holds this artifact and not another.
    pub artifact_sha256: Sha256Hex,
    /// The SHA-256 of each further archive unpacked into the same folder, in the order they
    /// were (spec F04, D-F04-106). Empty: the folder holds one archive, and the manifest is
    /// written as it was before there could be more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub also_sha256: Vec<Sha256Hex>,
    /// The folder of the unpack, relative to it, that each further archive's one folder was
    /// unpacked into (spec F04, D-F04-120). Absent: every archive was unpacked as it is, and the
    /// manifest is written as it was before there could be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub also_into: Option<String>,
    /// The SHA-256 of each archive laid over what the others unpacked, in the order they were
    /// (spec F04, D-F04-170). Empty: none was, and the manifest is written as it was before
    /// one could be.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub over_sha256: Vec<Sha256Hex>,
    /// Whether the first archive's one top folder was dropped (spec F04, D-F04-171). `false` is
    /// not written, so a manifest of an archive unpacked as it is keeps its bytes.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub drop_top_folder: bool,
    /// Every file, sorted by path.
    pub files: Vec<UnpackedFile>,
    /// Every symbolic link, sorted by path (spec F04, D-F04-185): on Linux and macOS, where
    /// a link of the archive is made as one. Empty: the folder holds none — on Windows a link
    /// of the archive is made as a hard link, which is a file and is listed among `files` —
    /// and the manifest is written as it was before links were listed apart.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<UnpackedLink>,
}

impl UnpackManifest {
    /// The account of one archive unpacked as it is: none beside it, none laid over it, its top
    /// folder kept.
    pub const fn of_one(
        artifact: KbRef,
        artifact_sha256: Sha256Hex,
        files: Vec<UnpackedFile>,
    ) -> Self {
        Self {
            artifact,
            artifact_sha256,
            also_sha256: Vec::new(),
            also_into: None,
            over_sha256: Vec::new(),
            drop_top_folder: false,
            files,
            links: Vec::new(),
        }
    }
}

/// `.fire-env.json` inside a Python environment Fire built (spec F04, D-F04-86, D-F04-163): what
/// it was built from. A second `py_env` of the same lock, tool and Python finds it in place.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EnvRecord {
    /// The environment's name, as the step states it.
    pub env: String,
    /// The lock's pin.
    pub lock: KbRef,
    /// The lock's SHA-256.
    pub lock_sha256: Sha256Hex,
    /// The tool's pin.
    pub tool: KbRef,
    /// The SHA-256 of the tool's program, as its unpacked folder's manifest states it.
    pub tool_sha256: Sha256Hex,
    /// The Python version the step asked for.
    pub python: String,
    /// The interpreter's archive the environment was built on, by its pin's id (spec F04,
    /// D-F04-174). Absent: the tool made the interpreter, and the record is written as it was
    /// before one could be pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpreter: Option<KbRef>,
    /// That archive's SHA-256. Present exactly when `interpreter` is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interpreter_sha256: Option<Sha256Hex>,
}

// ── the action ───────────────────────────────────────────────────────────────

/// Where a `write_file` action writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum WriteTarget {
    /// A path relative to the state root, with forward slashes (class S1).
    StateRoot(String),
    /// A configuration path the subject's article declares (class S2).
    Config {
        /// The id the article declares the path under.
        id: String,
        /// The path as the article spells it, beginning with `~/`.
        path: String,
    },
}

/// The one test an `http_check` makes of a member of a JSON answer, with every reference
/// filled in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JsonTest {
    /// The member is there and not empty.
    NonEmpty,
    /// The member equals this.
    Eq(Written),
    /// The member is at least this.
    Gte(Number),
    /// The member is at most this.
    Lte(Number),
    /// The member, or one of the expectation's `or_paths`, is text that contains one of these
    /// words, both compared after lower-casing (spec F04, D-F04-118).
    ContainsAny(Vec<String>),
}

/// What an answer must be, with every reference filled in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct ResolvedHttpExpect {
    /// The status the answer must have.
    pub status: u16,
    /// The member of its JSON body that is tested, as a dotted path. Absent: the body is not
    /// looked at.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// The test made of that member. Present exactly when `path` is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub test: Option<JsonTest>,
    /// Further members a `contains_any` test reads, after `path` (spec F04, D-F04-118). Empty:
    /// none, and the expectation is written as it was before there could be.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub or_paths: Vec<String>,
    /// What an answer that is not JSON must be: its media type and its least length (spec F04,
    /// D-F04-152). Never beside `path`. Absent: the body is not looked at so, and the
    /// expectation is written as it was before there could be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body: Option<crate::recipe::BodyExpect>,
}

/// One step with every field concrete, by kind. The list is closed: these are the kinds this
/// build carries out, and the one built-in action.
///
/// Every path is relative to the state root, with forward slashes. No member holds an
/// address, text a brain wrote, a program's output or the content of a file.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ActionBody {
    /// One verified artifact in the store.
    Fetch {
        /// The pin, as the release states it.
        pin: Box<ArtifactPin>,
    },
    /// The built-in `store/model`: the model file the plan names for a slot, in the store.
    StoreModel {
        /// The slot the model is for.
        slot: String,
        /// The pin, as the release states it.
        pin: Box<ArtifactPin>,
        /// A file found on this machine that is the pin's, adopted in place of the download
        /// (spec F05, D-F05-46). Absent: the pin is downloaded.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        found: Option<FoundSource>,
    },
    /// The built-in `store/model_folder`: the folder of the build the plan names for a slot,
    /// laid out in the store from the build's stored files (spec F04, D-F04-175; spec F05,
    /// D-F05-34). Every file of it was fetched by a `store/model` action earlier in the list;
    /// this one fetches nothing.
    StoreModelFolder {
        /// The slot the model is for.
        slot: String,
        /// The model, as the plan names it. It is written into the folder's reference, and is
        /// no name on the disk.
        model: KbRef,
        /// The build, by the id of its main pin.
        artifact: KbRef,
        /// Every file of the folder: its path there, its pin, and the size and the digest the
        /// pin states. The folder's name in the store is worked out from this list and from
        /// nothing else.
        files: Vec<CatalogFolderFile>,
    },
    /// One folder, with its manifest inside it.
    Unpack {
        /// The archive's pin: its `format` says how it is read, and it is never guessed.
        pin: Box<ArtifactPin>,
        /// Further archives unpacked into the same folder after `pin`, in this order, as one
        /// unpack (spec F04, D-F04-106). Empty: there are none, and the action is written as it
        /// was before there could be.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        also: Vec<ArtifactPin>,
        /// The folder, relative to `dest` and with forward slashes, that each further archive's
        /// one folder is unpacked into (spec F04, D-F04-120). Absent: every archive is unpacked
        /// as it is, and the action is written as it was before there could be.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        also_into: Option<String>,
        /// Archives unpacked into the same folder after `pin` and `also`, in this order, as the
        /// same one unpack: a file of one that has exactly the name of a file already written
        /// takes its place (spec F04, D-F04-170). Empty: there are none, and the action is
        /// written as it was before there could be.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        over: Vec<ArtifactPin>,
        /// Whether `pin`'s one top folder is dropped (spec F04, D-F04-171). `false` is not
        /// written, so an action that unpacks its archive as it is keeps its bytes.
        #[serde(default, skip_serializing_if = "std::ops::Not::not")]
        drop_top_folder: bool,
        /// The folder it becomes.
        dest: String,
    },
    /// A program from an unpacked archive, started as an array.
    Run {
        /// The program.
        bin: String,
        /// The argument array: one element per element. An element is text, a path under the
        /// state root or the stored file of an artifact; it is never a value only a service's
        /// start has (spec F04, D-F04-45).
        args: Vec<ResolvedValue>,
        /// The step's own environment values, by name. Each is what an argument may be.
        env: BTreeMap<String, ResolvedValue>,
        /// How long it may run, in seconds. Absent: the recipe states none, and the executor
        /// applies its own bound; never "no bound".
        #[serde(skip_serializing_if = "Option::is_none")]
        timeout_s: Option<u32>,
        /// What it must do to count as having worked. Absent: nothing is compared.
        #[serde(skip_serializing_if = "Option::is_none")]
        expect: Option<RunExpect>,
        /// The folder, relative to the state root and under `models/`, that the step's working
        /// folder becomes when the program ends as `expect` says, with a manifest of what it
        /// holds (spec F04, D-F04-176). Absent: the working folder goes with the step, and the
        /// action is written as it was before a step could keep it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        keep_as: Option<String>,
    },
    /// One file, from a template of the release.
    WriteFile {
        /// The template: a file of the verified release, by its path there.
        template: String,
        /// What the file is.
        format: FileFormat,
        /// The value of every placeholder, by name.
        values: BTreeMap<String, ParamValue>,
        /// Where it is written.
        dest: WriteTarget,
    },
    /// Register, start, stop, restart or unregister a service.
    Service {
        /// The operation.
        op: ServiceOp,
        /// The definition the recipe names. The instance is the one this run registered for
        /// the slot; for `register` there is none yet.
        definition: KbRef,
        /// The slot the instance serves.
        slot: String,
        /// For `register`: what the instance is registered as. Absent for every other
        /// operation.
        #[serde(skip_serializing_if = "Option::is_none")]
        spec: Option<Box<ServiceSpec>>,
    },
    /// A condition over the facts as they are now.
    Probe {
        /// The part of the profile that is read again.
        facet: ProbeFacet,
        /// The condition that must hold.
        expect: Predicate,
    },
    /// One request to the instance this run registered, on the loopback address.
    HttpCheck {
        /// The definition whose instance is asked.
        definition: KbRef,
        /// The slot the instance serves.
        slot: String,
        /// The request. Its body is a file of the release.
        request: HttpRequest,
        /// What the answer must be.
        expect: ResolvedHttpExpect,
    },
    /// A benchmark profile of the release, run through Fire's own endpoint.
    Benchmark {
        /// The definition whose instance is measured.
        definition: KbRef,
        /// The slot the instance serves.
        slot: String,
        /// The benchmark profile.
        profile: KbRef,
        /// One comparison of one metric. Absent: nothing is compared.
        #[serde(skip_serializing_if = "Option::is_none")]
        expect: Option<BenchExpect>,
    },
    /// Wait until a condition holds.
    Wait {
        /// The condition.
        until: Predicate,
        /// How long to wait, in seconds.
        timeout_s: u32,
    },
    /// Packages through the system's package manager, each at its version (spec F04,
    /// D-F04-81).
    Pkg {
        /// The package manager.
        manager: PkgManager,
        /// The packages.
        packages: Vec<Package>,
    },
    /// A pinned installer, run by the helper from its own checked copy (spec F04, D-F04-82).
    Installer {
        /// The installer's pin: its `format` says how it is started, never its name.
        pin: Box<ArtifactPin>,
        /// Its arguments, as text: an installer is never handed a path into a person's
        /// state root.
        args: Vec<String>,
        /// What its exit codes mean.
        exit_codes: ExitCodes,
    },
    /// One operating-system setting (spec F04, D-F04-83).
    OsSetting {
        /// The kind of setting.
        setting: OsSetting,
        /// Which one, in the syntax of its kind.
        key: String,
        /// The value it is given. Absent: the kind takes none.
        #[serde(skip_serializing_if = "Option::is_none")]
        value: Option<SettingValue>,
        /// For a registry value: its hive. Absent for every other kind.
        #[serde(skip_serializing_if = "Option::is_none")]
        hive: Option<RegistryHive>,
    },
    /// The machine has to restart before the run goes on (spec F04, D-F04-84).
    Reboot {
        /// Why, `reason.<slug>`.
        reason: KbRef,
        /// What the run waits for (spec F04, D-F04-140). Absent: a new boot, and the action is
        /// written as it was before a recipe could say.
        #[serde(skip_serializing_if = "Option::is_none")]
        until: Option<crate::recipe::RebootUntil>,
    },
    /// A link under Fire's roots to the stored file of a model (spec F04, D-F04-130): a
    /// symbolic link on Linux and macOS, a hard link on Windows.
    Link {
        /// The model file, by its pin's id: the store says where it is. Never a path found on
        /// the machine.
        model: KbRef,
        /// Where the link is made, relative to the state root, with forward slashes.
        into: String,
    },
    /// The built-in `os/firewall`: a rule of the system's firewall that blocks every outgoing
    /// connection of an engine's program, by its path (spec F10, D-F10-68, D-F10-69). Windows
    /// only, class S3, through the helper. Carried out as a setting of the machine.
    Firewall {
        /// The engine's program, relative to the state root, with forward slashes: the one an
        /// instance registered earlier in the list runs.
        program: String,
    },
    /// The `fetch` of a container image: pulled by digest into the store of the runtime the
    /// profile reports, and the digest it then holds compared with the pin's (spec F04,
    /// D-F04-87, D-F04-131).
    PullImage {
        /// The runtime, by its kind. Never a path: the probe's table says where its program is.
        runtime: ContainerRuntime,
        /// The image's pin: its `image` and its digest.
        pin: Box<ArtifactPin>,
    },
    /// A pinned image run once in a container of the runtime the profile reports (spec F04,
    /// D-F04-87, D-F04-131). Its name is the executor's, from the run and the action's number,
    /// so the action — and its digest — is the same before the run and on every resume.
    Container {
        /// The runtime, by its kind.
        runtime: ContainerRuntime,
        /// The image's pin.
        image: Box<ArtifactPin>,
        /// The argument array after the image: one element per element. Never a value only a
        /// service's start has.
        args: Vec<ResolvedValue>,
        /// The environment values it is started with, by name.
        env: BTreeMap<String, ResolvedValue>,
        /// The ports it publishes on the loopback address. Empty: it has no network at all.
        ports: Vec<PublishedPort>,
        /// The folders of Fire's it is given.
        volumes: Vec<ContainerMount>,
        /// The device nodes it is given.
        devices: Vec<ContainerDevice>,
        /// Whether it sees every NVIDIA card through the vendor's container toolkit.
        gpus: bool,
        /// Whether the container is removed once it ended. `false`: it is kept, and an undo
        /// removes it.
        remove: bool,
        /// What it must do to count as having worked. Absent: nothing is compared. It runs for
        /// at most the executor's own bound of a `run` step: a recipe states none for it.
        #[serde(skip_serializing_if = "Option::is_none")]
        expect: Option<RunExpect>,
    },
    /// A Python environment, built by a tool from a hash-locked list (spec F04, D-F04-86,
    /// D-F04-162): the tool's program is the one its unpacked folder's manifest marks, started
    /// with the argument array its runtime article declares, in a folder of the step's, and the
    /// folder it built is moved to `dest` with its record and its manifest.
    PyEnv {
        /// The environment's name, as the step states it.
        env: String,
        /// The Python version the step asks for.
        python: String,
        /// The lock's pin: a file the release ships in its bundle.
        lock: Box<ArtifactPin>,
        /// The tool's pin.
        tool: Box<ArtifactPin>,
        /// The folder an earlier `unpack` made of the tool's archive, relative to the state
        /// root, with forward slashes. Which file is its program is its manifest's to say.
        tool_folder: String,
        /// The argument array the tool's runtime article declares, each placeholder a typed
        /// element: nothing here says where the lock or the folder will be.
        args: Vec<PyEnvArg>,
        /// The tool's program, relative to its folder, as its runtime article names it (spec
        /// F04, D-F04-173). Absent: the folder's one program, and the action is written as it
        /// was before an article could name one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        program: Option<String>,
        /// The pinned archive of a self-contained interpreter the environment is built on
        /// (D-F04-174): unpacked as the environment's folder before the tool is started. Absent:
        /// the tool makes the interpreter itself.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        interpreter: Option<Box<ArtifactPin>>,
        /// With `interpreter`: the interpreter's program inside the environment's folder, with
        /// forward slashes — the folder's one program once it is built.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        interpreter_bin: Option<String>,
        /// The folder it becomes, under `envs/`.
        dest: String,
    },
}

/// One element of the argument array a tool that builds a Python environment is started with
/// (spec F04, D-F04-143, D-F04-162): a literal, or one of the values the executor fills in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PyEnvArg {
    /// Text, as the article writes it.
    Text(String),
    /// `{python}`: the version the step asks for.
    Python,
    /// `{dest}`: the folder the tool builds, inside the step's own folder.
    Dest,
    /// `{lock}`: the lock's file.
    Lock,
    /// `{cache}`: the tool's cache, inside the step's own folder (D-F04-166).
    Cache,
    /// `{interpreter}`: the interpreter of a step that states one, inside the folder the tool
    /// builds (D-F04-174).
    Interpreter,
}

impl PyEnvArg {
    /// One element of a runtime article's `py_env.args`, as the knowledge base writes it: one of
    /// the five placeholders, or a literal with no brace in it. `None`: neither.
    pub fn of(written: &str) -> Option<Self> {
        Some(match written {
            "{python}" => Self::Python,
            "{dest}" => Self::Dest,
            "{lock}" => Self::Lock,
            "{cache}" => Self::Cache,
            "{interpreter}" => Self::Interpreter,
            text if text.contains(['{', '}']) => return None,
            text => Self::Text(text.to_owned()),
        })
    }
}

/// One port a container publishes, on the loopback address only (spec F04, D-F04-87).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PublishedPort {
    /// The port on the host's loopback address.
    pub host: u16,
    /// The port inside the container.
    pub container: u16,
}

/// One folder of Fire's a container is given (spec F04, D-F04-87).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContainerMount {
    /// The folder, relative to the state root, with forward slashes.
    pub source: String,
    /// Where it appears inside the container: an absolute path there.
    pub target: String,
    /// Whether the container may only read it.
    pub read_only: bool,
}

impl ActionBody {
    /// The kind of step this is carried out as. The built-in `store/model` is a `fetch`;
    /// `store/model_folder` is a `link`, which is what it makes of each stored file;
    /// `os/firewall` is a setting of the machine.
    pub const fn kind(&self) -> StepKind {
        match self {
            Self::Fetch { .. } | Self::StoreModel { .. } | Self::PullImage { .. } => {
                StepKind::Fetch
            }
            Self::Unpack { .. } => StepKind::Unpack,
            Self::Run { .. } => StepKind::Run,
            Self::WriteFile { .. } => StepKind::WriteFile,
            Self::Service { .. } => StepKind::Service,
            Self::Probe { .. } => StepKind::Probe,
            Self::HttpCheck { .. } => StepKind::HttpCheck,
            Self::Benchmark { .. } => StepKind::Benchmark,
            Self::Wait { .. } => StepKind::Wait,
            Self::Pkg { .. } => StepKind::Pkg,
            Self::Installer { .. } => StepKind::Installer,
            Self::OsSetting { .. } | Self::Firewall { .. } => StepKind::OsSetting,
            Self::Reboot { .. } => StepKind::Reboot,
            Self::Link { .. } | Self::StoreModelFolder { .. } => StepKind::Link,
            Self::Container { .. } => StepKind::Container,
            Self::PyEnv { .. } => StepKind::PyEnv,
        }
    }
}

/// What an [`Action`] is made of. Anyone can fill one in; only `fire_recipe::resolve` turns
/// one into an action.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ActionParts {
    /// Position in the action list, from 1.
    pub n: u32,
    /// The step this action was resolved from.
    pub step: StepRef,
    /// The safety class Fire computed for it.
    pub safety: SafetyClass,
    /// The consent flags it needs. Empty: it needs none.
    pub consent: Vec<ConsentFlag>,
    /// How it is undone.
    pub undo: UndoKind,
    /// The recipe's note for a person, as the step states it. Absent: the step has none, or
    /// the action is a built-in. It is here because a preview is derived from the action and
    /// from nothing else (spec F04, D-F04-20).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// What it does.
    #[serde(flatten)]
    pub body: ActionBody,
}

/// One step with every field concrete: the only thing the executor carries out.
///
/// It can be written — into the review a person approves, and into the digest of that list —
/// and it cannot be read back. See the module's note for how its making is kept to one place.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
#[serde(transparent)]
pub struct Action {
    parts: ActionParts,
}

impl Action {
    /// Makes an action. **`fire_recipe::resolve` is the only caller**: an action that was not
    /// resolved from a checked recipe, a selected variant and resolved parameters is not one.
    /// `tests/discipline.rs` of this crate fails when any other source of the workspace names
    /// this function.
    #[doc(hidden)]
    pub fn resolved_by_fire_recipe(parts: ActionParts) -> Self {
        Self { parts }
    }

    /// Position in the action list, from 1.
    pub const fn n(&self) -> u32 {
        self.parts.n
    }

    /// The step this action was resolved from.
    pub const fn step(&self) -> &StepRef {
        &self.parts.step
    }

    /// The safety class Fire computed for it.
    pub const fn safety(&self) -> SafetyClass {
        self.parts.safety
    }

    /// The consent flags it needs.
    pub fn consent(&self) -> &[ConsentFlag] {
        &self.parts.consent
    }

    /// How it is undone.
    pub const fn undo(&self) -> UndoKind {
        self.parts.undo
    }

    /// The recipe's note for a person. `None`: the step has none.
    pub fn note(&self) -> Option<&str> {
        self.parts.note.as_deref()
    }

    /// What it does.
    pub const fn body(&self) -> &ActionBody {
        &self.parts.body
    }
}

/// The program an action starts, as a person is shown it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LaunchPreview {
    /// The program, relative to the state root, with forward slashes.
    pub bin: String,
    /// The argument array. A value only a start has — the port — is shown as what it is.
    #[serde(default)]
    pub args: Vec<ResolvedValue>,
    /// The names of the environment values it is started with. Names only: a value may be a
    /// secret.
    #[serde(default)]
    pub env: Vec<String>,
    /// The one card it is started on, and how that card is named to it (spec F04, D-F04-117).
    /// Absent: nothing is selected.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<crate::service::DeviceChoice>,
    /// How the program will be confined on the plan's system (spec F10, D-F10-71): what that
    /// system applies, before anything is started. A real start may find less, and says so.
    /// Absent: the plan's system is not known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confinement: Option<crate::confine::Confinement>,
}

/// What a person is shown of one action before consent. Derived from the same [`Action`] that
/// will run, by `fire_recipe::preview`; never from a second reading of the recipe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ActionPreview {
    /// Position in the action list, from 1.
    pub n: u32,
    /// The step the action was resolved from.
    pub step: StepRef,
    /// The kind it is carried out as.
    pub kind: StepKind,
    /// Its safety class.
    pub safety: SafetyClass,
    /// The consent flags it needs. Empty: none.
    #[serde(default)]
    pub consent: Vec<ConsentFlag>,
    /// How it is undone.
    pub undo: UndoKind,
    /// What it downloads. Empty: nothing.
    #[serde(default)]
    pub downloads: Vec<DownloadFacts>,
    /// What it writes: paths relative to the state root, with forward slashes, or a declared
    /// configuration path as the article spells it. Empty: it writes no file of its own.
    #[serde(default)]
    pub writes: Vec<String>,
    /// The program it starts. Absent: the action starts no program.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub launches: Option<LaunchPreview>,
    /// The service definition it acts on. Absent: it acts on no service.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub service: Option<KbRef>,
    /// The recipe's note for a person. Absent: the step has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// How one action ended.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ActionOutcome {
    /// How it ended.
    pub result: StepResult,
    /// Why it was refused or failed. Absent: it worked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<ActionCode>,
    /// How long it took, in milliseconds.
    pub duration_ms: u64,
    /// Its named outputs, as identifiers and figures. Paths inside the state root are relative
    /// to it.
    #[serde(default, skip_serializing_if = "Object::is_empty")]
    pub outputs: Object,
    /// The undo record of its effect. Absent: it had no effect to undo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undo_ref: Option<u64>,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_code_is_written_the_same_as_text_and_in_a_document() {
        for code in ActionCode::ALL {
            assert_eq!(serde_json::to_value(code).unwrap(), json!(code.as_str()));
        }
    }

    #[test]
    fn every_action_code_has_one_sentence_and_one_exit_code() {
        let mut names = std::collections::BTreeSet::new();
        for code in ActionCode::ALL {
            let sentence = code.sentence();
            assert!(sentence.ends_with('.'), "{sentence}");
            assert_eq!(
                sentence.matches(". ").count(),
                0,
                "one sentence: {sentence}"
            );
            let written = serde_json::to_value(code).unwrap();
            let name = written.as_str().unwrap().to_owned();
            assert!(
                name.bytes().all(|b| b.is_ascii_uppercase() || b == b'_'),
                "{name}"
            );
            assert!(names.insert(name));
            // Every number is one of the table of D-F04-40, as amended, and 17 of D-F15-27.
            assert!(
                [10, 13, 14, 15, 16, 17, 23, 24, 50].contains(&code.exit_code()),
                "{code:?}"
            );
        }
        assert_eq!(names.len(), ActionCode::ALL.len());
        // 11 is another meaning's number, and is no action's.
        assert!(ActionCode::ALL.iter().all(|code| code.exit_code() != 11));
        // While a run is carried out, a code whose own exit is a plan's — incomplete, or not
        // approved — is a step that failed; the rest keep the exit that says more (D-F15-13).
        for code in ActionCode::ALL {
            let expected = match code.exit_code() {
                10 | 14 | 16 => 14,
                own => own,
            };
            assert_eq!(code.exit_code_executing(), expected, "{code:?}");
        }
        assert_eq!(ActionCode::VariantNone.exit_code(), 10);
        assert_eq!(ActionCode::VariantNone.exit_code_executing(), 14);
        assert_eq!(ActionCode::ConsentMissing.exit_code_executing(), 14);
        assert_eq!(ActionCode::ManifestMismatch.exit_code_executing(), 23);
        assert_eq!(ActionCode::Offline.exit_code_executing(), 24);
        assert_eq!(ActionCode::Cancelled.exit_code_executing(), 13);
        assert_eq!(ActionCode::SpawnRefused.exit_code_executing(), 50);
        assert_eq!(ActionCode::UndoFailed.exit_code_executing(), 15);
        assert!(serde_json::from_value::<ActionCode>(json!("SOMETHING_ELSE")).is_err());
    }

    #[test]
    fn a_start_error_is_the_action_code_of_the_same_name_with_one_exit_code_per_name() {
        for error in StartError::ALL {
            let code = ActionCode::from(error);
            assert_eq!(serde_json::to_value(code).unwrap(), json!(error.as_str()));
        }
        // The two names both sides use keep the meaning they have everywhere.
        assert_eq!(
            ActionCode::from(StartError::ManifestMismatch).exit_code(),
            23
        );
        assert_eq!(ActionCode::from(StartError::Cancelled).exit_code(), 13);
        assert_eq!(ActionCode::from(StartError::ReadyTimeout).exit_code(), 50);
    }

    /// Compiles only while `Action` has no `Deserialize`: with one, the two blanket
    /// implementations below would both apply and the call would be ambiguous.
    #[test]
    fn an_action_cannot_be_deserialised() {
        trait NotReadable<Marker> {
            fn holds() {}
        }
        impl<T: ?Sized> NotReadable<()> for T {}
        struct Readable;
        impl<T: serde::de::DeserializeOwned> NotReadable<Readable> for T {}

        <Action as NotReadable<_>>::holds();
        <ActionParts as NotReadable<_>>::holds();
        <ActionBody as NotReadable<_>>::holds();
    }

    fn pin() -> ArtifactPin {
        serde_json::from_value(json!({
            "id": "example-9b.q4", "kind": "model-file",
            "urls": ["https://example.org/example-9b.q4"],
            "bytes": 5, "sha256": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            "licence": "Apache-2.0", "supply_chain": "hashed-archive"
        }))
        .unwrap()
    }

    #[test]
    fn an_action_is_written_with_its_kind_and_reads_through_its_accessors() {
        let action = Action::resolved_by_fire_recipe(ActionParts {
            n: 3,
            step: StepRef {
                recipe: KbRef::from(crate::BuiltinAction::StoreModel.as_str()),
                variant: None,
                n: 1,
                kind: StepKind::Fetch,
                id: None,
                phase: None,
            },
            safety: SafetyClass::S1,
            consent: vec![ConsentFlag::LargeDownload],
            undo: UndoKind::Kept,
            note: None,
            body: ActionBody::StoreModel {
                slot: "text".to_owned(),
                pin: Box::new(pin()),
                found: None,
            },
        });
        assert_eq!(action.n(), 3);
        assert_eq!(action.body().kind(), StepKind::Fetch);
        assert_eq!(action.undo(), UndoKind::Kept);
        let written = serde_json::to_value(&action).unwrap();
        assert_eq!(written["kind"], json!("store_model"));
        assert_eq!(written["slot"], json!("text"));
        assert_eq!(written["pin"]["id"], json!("example-9b.q4"));
        assert_eq!(written["step"]["recipe"], json!("store/model"));
        // The pin's unknowns stay unknown on the way through: nothing is written as `false`.
        for unknown in ["requires_acceptance", "gated", "restricted"] {
            assert!(
                !written["pin"].as_object().unwrap().contains_key(unknown),
                "{unknown}"
            );
        }
    }

    #[test]
    fn a_parameter_value_says_its_kind_and_a_port_has_no_number() {
        for (value, written) in [
            (ParamValue::Int(4), json!({ "kind": "int", "value": 4 })),
            (
                ParamValue::Bool(false),
                json!({ "kind": "bool", "value": false }),
            ),
            (
                ParamValue::FirePath("engines/example/b1".to_owned()),
                json!({ "kind": "fire_path", "value": "engines/example/b1" }),
            ),
            (
                ParamValue::ModelId(KbRef::from("model.example-9b")),
                json!({ "kind": "model_id", "value": "model.example-9b" }),
            ),
            (
                ParamValue::ModelFile(KbRef::from("example-9b.q4")),
                json!({ "kind": "model_file", "value": "example-9b.q4" }),
            ),
            (
                ParamValue::ModelFolder(KbRef::from("example-9b.weights")),
                json!({ "kind": "model_folder", "value": "example-9b.weights" }),
            ),
            (ParamValue::Port, json!({ "kind": "port" })),
        ] {
            assert_eq!(serde_json::to_value(&value).unwrap(), written);
            assert_eq!(
                serde_json::from_value::<ParamValue>(written).unwrap(),
                value
            );
        }
        // A service is an instance, never a definition's slug; and there is no free text.
        assert!(
            serde_json::from_value::<ParamValue>(
                json!({ "kind": "service", "value": "example-server" })
            )
            .is_err()
        );
        assert!(
            serde_json::from_value::<ParamValue>(json!({ "kind": "string", "value": "x" }))
                .is_err()
        );
    }

    #[test]
    fn an_origin_is_a_word_or_a_fact_path() {
        let binding: Binding = serde_json::from_value(json!({
            "name": "threads", "value": { "kind": "int", "value": 4 },
            "from": "profile", "origin": "fact:cpu.cores.performance"
        }))
        .unwrap();
        assert!(
            matches!(&binding.origin, Origin::Fact(path) if path.as_str() == "cpu.cores.performance")
        );
        assert_eq!(
            serde_json::to_value(&binding).unwrap()["origin"],
            json!("fact:cpu.cores.performance")
        );
        for word in ["default", "store", "supervisor", "brain", "user", "builtin"] {
            assert_eq!(word.parse::<Origin>().unwrap().to_string(), word);
        }
        for refused in ["", "guess", "fact:", "fact:not a path", "Default"] {
            assert!(refused.parse::<Origin>().is_err(), "{refused}");
        }
    }

    #[test]
    fn an_absent_pin_field_is_never_false() {
        let facts = DownloadFacts {
            artifact: KbRef::from("example-9b.q4"),
            bytes: 5,
            flags: Vec::new(),
            requires_acceptance: None,
            gated: None,
            restricted: None,
            found: None,
            notes: vec![
                DownloadNote::AcceptanceNotStated,
                DownloadNote::GatedNotStated,
                DownloadNote::RestrictionNotStated,
            ],
        };
        let written = serde_json::to_value(&facts).unwrap();
        let fields = written.as_object().unwrap();
        for unknown in ["requires_acceptance", "gated", "restricted"] {
            assert!(!fields.contains_key(unknown), "{unknown} was written");
        }
        assert_eq!(
            written["notes"],
            json!([
                "ACCEPTANCE_NOT_STATED",
                "GATED_NOT_STATED",
                "RESTRICTION_NOT_STATED"
            ])
        );
        assert_eq!(
            serde_json::from_value::<DownloadFacts>(written).unwrap(),
            facts
        );
        // A stated "no" is a statement, and is written.
        let stated: DownloadFacts = serde_json::from_value(json!({
            "artifact": "x", "bytes": 1, "requires_acceptance": false, "gated": false,
            "restricted": "none"
        }))
        .unwrap();
        assert_eq!(stated.requires_acceptance, Some(false));
        assert_eq!(stated.restricted, Some(Restriction::None));
    }

    #[test]
    fn grants_grant_what_they_list_and_nothing_else() {
        let none: Grants = serde_json::from_value(json!({ "max_class": "S1" })).unwrap();
        assert!(none.approval.is_none());
        assert_eq!(none.consent.len(), 0);
        // There is no word for "everything".
        assert!(
            serde_json::from_value::<Grants>(json!({ "max_class": "S1", "consent": ["all"] }))
                .is_err()
        );
    }

    #[test]
    fn the_default_alternative_is_declared_or_is_stopping() {
        let nothing = Alternatives {
            step: "start".to_owned(),
            eligible: Vec::new(),
            default: DefaultAlternative::Abort,
        };
        assert_eq!(
            serde_json::to_value(&nothing).unwrap(),
            json!({ "step": "start", "eligible": [], "default": "abort" })
        );
        // An alternative a recipe happens to call `abort` is still a declared one.
        assert_eq!(
            serde_json::to_value(DefaultAlternative::Declared("abort".to_owned())).unwrap(),
            json!({ "declared": "abort" })
        );
    }

    #[test]
    fn an_outcome_that_worked_has_no_code_and_one_without_an_effect_has_no_undo() {
        let outcome: ActionOutcome =
            serde_json::from_value(json!({ "result": "ok", "duration_ms": 12 })).unwrap();
        assert_eq!((outcome.code, outcome.undo_ref), (None, None));
        assert_eq!(
            serde_json::to_value(&outcome).unwrap(),
            json!({ "result": "ok", "duration_ms": 12 })
        );
        let manifest: UnpackManifest = serde_json::from_value(json!({
            "artifact": "example.b1.win-x64",
            "artifact_sha256": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            "files": [{ "path": "bin/example.exe", "bytes": 10,
                        "sha256": "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae",
                        "executable": true }]
        }))
        .unwrap();
        assert!(manifest.files[0].executable);
        // A file that does not say whether it may be run does not read: it is never assumed.
        assert!(
            serde_json::from_value::<UnpackedFile>(json!({
                "path": "x", "bytes": 1,
                "sha256": "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae"
            }))
            .is_err()
        );
    }
}
