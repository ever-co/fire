// SPDX-License-Identifier: Apache-2.0
//! The shared vocabulary: closed enumerations used by several records (spec F01, D-F01-3).
//!
//! An unknown value is an error on read: it means a newer schema major wrote the file.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

/// How risky a step is. A later class is riskier; the classes are ordered.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub enum SafetyClass {
    /// Reads only.
    S0,
    /// Writes only inside Fire's state root and model store.
    S1,
    /// A reversible change outside Fire's root but inside the user's profile.
    S2,
    /// Needs elevation: drivers, system packages, system services, system settings.
    S3,
    /// Disruptive: a reboot, a sign-out, stopping software Fire did not start.
    S4,
}

impl SafetyClass {
    /// The class as written in files: `S0` … `S4`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::S0 => "S0",
            Self::S1 => "S1",
            Self::S2 => "S2",
            Self::S3 => "S3",
            Self::S4 => "S4",
        }
    }
}

/// An act a person may ask of something a document describes — an engine instance, a model, a
/// key — as the server offers it now (spec F01, D-F01-52; spec F12, `AR-F12-F14-12`; spec F14,
/// D-F14-8). A document lists the acts it would accept, in this order; one it does not list is
/// not drawn. The list is closed, and only ever added to.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Act {
    /// Start an engine instance that is not running.
    Start,
    /// Stop a running engine instance; it stays stopped until it is started or the server
    /// starts again.
    Stop,
    /// Stop a running engine instance and start it again.
    Restart,
    /// Load a model that is set up and not loaded.
    Load,
    /// Unload a loaded model.
    Unload,
    /// Remove what the store keeps of a model.
    Remove,
    /// Revoke a key of the model endpoint.
    Revoke,
}

/// Where Fire is installed and whom it runs as.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InstallScope {
    /// For the signed-in user, without administrator rights. The default.
    User,
    /// For the whole machine, as a service account. Managed nodes and servers.
    System,
}

impl InstallScope {
    /// The scope as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::User => "user",
            Self::System => "system",
        }
    }
}

/// A release channel of Fire itself and of the knowledge base.
// Ordered as listed, so a channel can key a map (spec F17, D-F17-45).
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Channel {
    /// Built from `main`.
    Stable,
    /// Built from `stage`.
    Beta,
    /// Built from `develop`.
    Edge,
}

impl Channel {
    /// The channel as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Stable => "stable",
            Self::Beta => "beta",
            Self::Edge => "edge",
        }
    }
}

/// What the user wants from the machine, from speed at one end to capability at the other.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Intent {
    /// The quickest answers this machine can give.
    Fastest,
    /// Leaning towards speed.
    Faster,
    /// The middle.
    Balanced,
    /// Leaning towards capability.
    Smarter,
    /// The most capable models this machine can run.
    Smartest,
}

impl Intent {
    /// The intent as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Fastest => "fastest",
            Self::Faster => "faster",
            Self::Balanced => "balanced",
            Self::Smarter => "smarter",
            Self::Smartest => "smartest",
        }
    }
}

/// The closed vocabulary of what a recipe step may be. What each kind does is spec F04.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StepKind {
    /// Download one pinned artifact into the store and verify it.
    Fetch,
    /// Unpack an artifact into a folder under Fire's root.
    Unpack,
    /// Reference a model file found on the machine, without moving it.
    Link,
    /// Create a Python environment from a hash-locked list.
    PyEnv,
    /// Run a pinned container image where a runtime already exists.
    Container,
    /// Run an installed binary with an argument list. Never a shell.
    Run,
    /// Write a file from a knowledge-base template.
    WriteFile,
    /// Change one typed operating-system setting.
    OsSetting,
    /// Install pinned packages with the system's package manager.
    Pkg,
    /// Run a pinned vendor installer.
    Installer,
    /// Register, start, stop, restart or unregister a service.
    Service,
    /// Read one fact about the machine and check it.
    Probe,
    /// Ask a supervised local service over HTTP and check the answer.
    HttpCheck,
    /// Run a benchmark profile.
    Benchmark,
    /// Ask the user a prepared question.
    Ask,
    /// Wait until a condition holds.
    Wait,
    /// Reboot the machine.
    Reboot,
}

/// Why a run exists; each kind enters the state machine at its own point.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunKind {
    /// A first setup, through every state.
    Setup,
    /// The machine changed, or the user asked again.
    Resetup,
    /// The user picked another engine or model.
    Change,
    /// Benchmark and tune what is installed.
    Tune,
    /// Apply a newer pinned engine, driver or model.
    Update,
    /// Replay another run's undo records.
    Undo,
    /// Remove everything Fire created.
    Uninstall,
}

/// The state of the run's state machine. Written to disk before it takes effect.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RunState {
    /// First run only: what Fire will do and what leaves the machine.
    Welcome,
    /// Fetch and verify the knowledge base.
    KbSync,
    /// The user chooses the brain.
    BrainSelect,
    /// The chosen brain answers one constrained test call.
    BrainCheck,
    /// The full probe of the machine.
    Probe,
    /// Candidates per slot, with fit and estimates.
    Filter,
    /// The user chooses the intent, the slots and the constraints.
    Intent,
    /// One choice per slot.
    Plan,
    /// Hard constraints are checked.
    Validate,
    /// The user, or a policy, reviews the plan.
    Review,
    /// The steps run in order.
    Execute,
    /// The benchmark of what was installed.
    Bench,
    /// The time-boxed tuning search.
    Tune,
    /// The readiness proof per slot.
    Verify,
    /// The active configuration is written.
    Publish,
    /// The run finished.
    Done,
    /// Waiting for a click on a system or disruptive step.
    WaitingApproval,
    /// Waiting for the machine to reboot.
    WaitingReboot,
    /// The brain is rate-limited or unreachable.
    PausedBrain,
    /// Undo records are being replayed.
    RollingBack,
    /// The run failed.
    Failed,
    /// The run was cancelled.
    Cancelled,
}

/// The run's status as the local API shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// Created, nothing done yet.
    NotStarted,
    /// Working.
    InProgress,
    /// Waiting for an approval.
    WaitingApproval,
    /// Waiting for a reboot.
    WaitingReboot,
    /// Paused, for example while the brain is unreachable.
    Paused,
    /// Finished well.
    Succeeded,
    /// Finished with a failure.
    Failed,
    /// Cancelled by the user or a controller.
    Cancelled,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text<T: Serialize>(value: T) -> String {
        serde_json::to_value(value)
            .unwrap()
            .as_str()
            .unwrap()
            .to_owned()
    }

    #[test]
    fn values_are_written_as_the_spec_says() {
        assert_eq!(text(SafetyClass::S3), "S3");
        assert_eq!(text(InstallScope::System), "system");
        assert_eq!(text(Channel::Edge), "edge");
        assert_eq!(text(Intent::Smartest), "smartest");
        assert_eq!(text(StepKind::PyEnv), "py_env");
        assert_eq!(text(StepKind::HttpCheck), "http_check");
        assert_eq!(text(StepKind::OsSetting), "os_setting");
        assert_eq!(text(RunKind::Resetup), "resetup");
        assert_eq!(text(RunState::KbSync), "KB_SYNC");
        assert_eq!(text(RunState::WaitingApproval), "WAITING_APPROVAL");
        assert_eq!(text(RunStatus::NotStarted), "not_started");
        assert_eq!(text(Act::Restart), "restart");
        assert_eq!(text(Act::Revoke), "revoke");
    }

    #[test]
    fn a_document_without_offers_reads_and_is_written_back_as_it_was() {
        let key = r#"{"key_id":"key_01JD3W5N8Q0000000000000007","name":"laptop","created":"2026-11-18T00:00:00.000Z"}"#;
        let shown: crate::KeyShown = serde_json::from_str(key).unwrap();
        assert_eq!(shown.offers, Vec::new());
        assert_eq!(serde_json::to_string(&shown).unwrap(), key);
        let offered = crate::KeyShown {
            offers: vec![Act::Revoke],
            ..shown
        };
        let written = serde_json::to_string(&offered).unwrap();
        assert!(written.ends_with(r#""offers":["revoke"]}"#), "{written}");
        assert_eq!(
            serde_json::from_str::<crate::KeyShown>(&written).unwrap(),
            offered
        );
    }

    #[test]
    fn as_str_matches_the_serialised_form() {
        for class in [
            SafetyClass::S0,
            SafetyClass::S1,
            SafetyClass::S2,
            SafetyClass::S3,
            SafetyClass::S4,
        ] {
            assert_eq!(text(class), class.as_str());
        }
        assert_eq!(text(InstallScope::User), InstallScope::User.as_str());
        assert_eq!(text(Channel::Beta), Channel::Beta.as_str());
        assert_eq!(text(Intent::Balanced), Intent::Balanced.as_str());
    }

    #[test]
    fn safety_classes_are_ordered() {
        assert!(SafetyClass::S0 < SafetyClass::S1);
        assert!(SafetyClass::S3 < SafetyClass::S4);
        assert_eq!(
            [SafetyClass::S2, SafetyClass::S4, SafetyClass::S1]
                .into_iter()
                .max(),
            Some(SafetyClass::S4)
        );
    }

    #[test]
    fn an_unknown_value_is_refused() {
        assert!(serde_json::from_str::<SafetyClass>("\"S5\"").is_err());
        assert!(serde_json::from_str::<Intent>("\"quickest\"").is_err());
        assert!(serde_json::from_str::<RunState>("\"execute\"").is_err());
    }
}
