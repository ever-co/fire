// SPDX-License-Identifier: Apache-2.0
//! Typed exit codes (spec F15, D-F15-4). A script branches on the number without reading text.

use fire_kb::KbError;
use fire_state::StateError;
use fire_types::ActionCode;

/// What a `fire` process exits with. Numbers are never reused.
///
/// Reserved for later slices: 11–19 run outcomes, 30–39 brain and sign-in, 40–49 server and API
/// reachability. 20–29 is integrity; F03 names the first three.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExitCode {
    /// Success.
    Ok = 0,
    /// An unexpected failure.
    Failed = 1,
    /// The command line or the environment is wrong.
    Usage = 2,
    /// The command needs a state root and there is none.
    StateNotInitialised = 3,
    /// Another process holds the single-writer lock.
    StateLocked = 4,
    /// The state root was written by a newer Fire, or a file in it is corrupt.
    StateUnsupported = 5,
    /// The state root cannot be read or written with the caller's rights.
    PermissionDenied = 6,
    /// The command is not available on this system or scope yet.
    UnsupportedPlatform = 7,
    /// A plan was made and leaves a slot undecided: nothing met what was asked for on this
    /// machine. The output says why and what would (spec F09, D-F09-33).
    PlanIncomplete = 10,
    /// A model was picked with `--model` and did not pass the checks. The plan that is printed is
    /// the one from before the pick, complete or not, and is not a plan for that model (spec
    /// F09, D-F09-39).
    PickRefused = 11,
    /// The run waits for the machine to restart, or for a new sign-in; it goes on after it
    /// (spec F15, D-F15-27; spec F04, D-F04-84).
    RebootNeeded = 12,
    /// The run was stopped by the user; what it had finished is still there (D-F15-13).
    Cancelled = 13,
    /// An action failed while a run was being carried out; `error.reason` is the action's
    /// code.
    StepFailed = 14,
    /// An undo was refused or stopped; `error.reason` says why.
    UndoIncomplete = 15,
    /// The run stopped before its first effect: the plan is not approved, a consent it needs
    /// was not given, or the list is not the one that was approved; `error.reason` is the
    /// action's code.
    ApprovalNeeded = 16,
    /// An action needs an administrator and was not given one: the system's prompt was
    /// declined, or none could be shown. Nothing of that action happened, and the run can be
    /// carried on (spec F15, D-F15-27).
    ElevationNeeded = 17,
    /// An update of Fire was applied, failed its health check, and the release before it serves
    /// again (spec F17, D-F17-41 and D-F17-48).
    UpdateRolledBack = 18,
    /// No knowledge base has been synced yet (spec F03).
    KbNotSynced = 20,
    /// A knowledge-base release was refused; `error.reason` says which check failed.
    KbIntegrity = 21,
    /// The knowledge base could not be fetched.
    KbUnavailable = 22,
    /// What arrived, or what is on disk, is not what the release pins.
    ArtifactIntegrity = 23,
    /// An artifact could not be fetched; the run can be carried on.
    DownloadUnavailable = 24,
    /// A release of Fire was refused; `error.reason` says which check failed (spec F17,
    /// D-F17-37 and D-F17-48).
    ReleaseIntegrity = 25,
    /// No release of Fire could be had: offline, no release on the channel or for this target.
    ReleaseUnavailable = 26,
    /// The stats ingest could not be reached or refused for now, or no ingest is open for this
    /// build; the rows stay queued (spec F18, D-F18-22). `error.reason` says which.
    SharingUnavailable = 27,
    /// The brain could not be reached, or none is configured (spec F07, D-F07-10).
    BrainUnavailable = 30,
    /// The brain's answer failed Fire's validation. Nothing changed.
    BrainInvalidOutput = 31,
    /// The brain's budget is spent for now.
    BrainRateLimited = 32,
    /// The brain refused the credentials, or there are none.
    BrainAuth = 33,
    /// The brain did not answer within the deadline.
    BrainTimeout = 34,
    // 35 is reserved for "this machine does not meet the brain's minimum", which the run state
    // machine returns once the probe fills the facts a minimum is judged against (F02, F09).
    // 36 was a second `kb_unavailable`; the knowledge-base client already defines it as 22, and one
    // name must mean one code, so it stays reserved.
    /// Signing in did not work, for a reason that is not about credentials.
    AuthFailed = 37,
    /// A command needed the server of this state root and none answered as one: nothing
    /// answered, or what answered could not prove it holds this root's admin token (spec F15,
    /// D-F15-44). 41 to 45 are the classes the server refuses a request with (spec F12,
    /// D-F12-19); they get a member here when a command is that client.
    ServerUnreachable = 40,
    /// A controller token that is not the attachment's, or one that has ended (spec F19,
    /// D-F19-10): the first command to return the server's `unauthorised` class (D-F15-4).
    Unauthorised = 41,
    /// The server has nothing of that name: a model that is not set up (spec F12, D-F12-102;
    /// spec F15, D-F15-51).
    NotFound = 44,
    /// What was asked cannot be done now and may be asked again: no room for a model, or a
    /// load still under way (spec F11, §11.3; spec F15, D-F15-51).
    Overloaded = 45,
    /// `fire serve` could not listen; `error.reason` says why (spec F12, D-F12-19).
    ListenFailed = 46,
    /// The local API refused a request that cannot be carried out with things as they are now
    /// (spec F12, D-F12-70): the error document of its answer carries this number.
    Conflict = 47,
    /// The per-user service could not be registered, started or stopped; `error.reason` says
    /// why (spec F17, D-F17-35 and D-F17-48).
    ServiceFailed = 48,
    /// The engine's process did not become ready.
    EngineStartFailed = 50,
    /// No engine is serving what was asked for.
    EngineUnavailable = 51,
    /// The engine was stopped after restarting too often.
    EngineDegraded = 52,
}

impl ExitCode {
    /// Every member, by number: what the help text lists (spec F20, the M8 help pass). A test
    /// proves no member is left out.
    pub(crate) const ALL: [Self; 41] = [
        Self::Ok,
        Self::Failed,
        Self::Usage,
        Self::StateNotInitialised,
        Self::StateLocked,
        Self::StateUnsupported,
        Self::PermissionDenied,
        Self::UnsupportedPlatform,
        Self::PlanIncomplete,
        Self::PickRefused,
        Self::RebootNeeded,
        Self::Cancelled,
        Self::StepFailed,
        Self::UndoIncomplete,
        Self::ApprovalNeeded,
        Self::ElevationNeeded,
        Self::UpdateRolledBack,
        Self::KbNotSynced,
        Self::KbIntegrity,
        Self::KbUnavailable,
        Self::ArtifactIntegrity,
        Self::DownloadUnavailable,
        Self::ReleaseIntegrity,
        Self::ReleaseUnavailable,
        Self::SharingUnavailable,
        Self::BrainUnavailable,
        Self::BrainInvalidOutput,
        Self::BrainRateLimited,
        Self::BrainAuth,
        Self::BrainTimeout,
        Self::AuthFailed,
        Self::ServerUnreachable,
        Self::Unauthorised,
        Self::NotFound,
        Self::Overloaded,
        Self::ListenFailed,
        Self::Conflict,
        Self::ServiceFailed,
        Self::EngineStartFailed,
        Self::EngineUnavailable,
        Self::EngineDegraded,
    ];

    /// A few words for the help text's list of exit codes.
    pub(crate) const fn summary(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
            Self::Usage => "usage",
            Self::StateNotInitialised => "state not initialised",
            Self::StateLocked => "state locked",
            Self::StateUnsupported => "state unsupported",
            Self::PermissionDenied => "permission denied",
            Self::UnsupportedPlatform => "unsupported platform",
            Self::PlanIncomplete => "plan incomplete",
            Self::PickRefused => "pick refused",
            Self::RebootNeeded => "restart needed",
            Self::Cancelled => "cancelled",
            Self::StepFailed => "step failed",
            Self::UndoIncomplete => "undo incomplete",
            Self::ApprovalNeeded => "approval needed",
            Self::ElevationNeeded => "administrator needed",
            Self::UpdateRolledBack => "update rolled back",
            Self::KbNotSynced => "knowledge base not synced",
            Self::KbIntegrity => "knowledge base refused",
            Self::KbUnavailable => "knowledge base unavailable",
            Self::ArtifactIntegrity => "artifact integrity",
            Self::DownloadUnavailable => "download unavailable",
            Self::ReleaseIntegrity => "release refused",
            Self::ReleaseUnavailable => "release unavailable",
            Self::SharingUnavailable => "sharing unavailable",
            Self::BrainUnavailable => "brain unavailable",
            Self::BrainInvalidOutput => "brain answer refused",
            Self::BrainRateLimited => "brain rate-limited",
            Self::BrainAuth => "brain credentials",
            Self::BrainTimeout => "brain timeout",
            Self::AuthFailed => "sign-in failed",
            Self::ServerUnreachable => "server unreachable",
            Self::Unauthorised => "unauthorised",
            Self::NotFound => "not found",
            Self::Overloaded => "busy, ask again",
            Self::ListenFailed => "could not listen",
            Self::Conflict => "conflict",
            Self::ServiceFailed => "service failed",
            Self::EngineStartFailed => "engine start failed",
            Self::EngineUnavailable => "engine unavailable",
            Self::EngineDegraded => "engine degraded",
        }
    }

    /// The help text's list: every code with its few words, then how a setup's codes are
    /// chosen.
    pub(crate) fn help() -> String {
        let codes: Vec<String> = Self::ALL
            .iter()
            .map(|code| format!("{} {}", code.number(), code.summary()))
            .collect();
        format!(
            "Exit codes: {}. A setup that stops before its first effect exits 16 when it is \
             about the approval, and with the reason's own code otherwise; once it is being \
             carried out a failed action exits 14, or 13, 17, 23, 24 or 50 when one of those \
             says more.",
            codes.join(", ")
        )
    }

    /// The number the process exits with.
    pub(crate) const fn number(self) -> u8 {
        self as u8
    }

    /// The member a run's exit number names: the numbers `ActionCode::exit_code` and
    /// `ActionCode::exit_code_executing` give, and the engine's (spec F04, D-F04-40; spec F15,
    /// D-F15-13). A number that has no member is an unexpected failure.
    pub(crate) const fn of_run(number: u8) -> Self {
        match number {
            0 => Self::Ok,
            10 => Self::PlanIncomplete,
            13 => Self::Cancelled,
            14 => Self::StepFailed,
            15 => Self::UndoIncomplete,
            12 => Self::RebootNeeded,
            16 => Self::ApprovalNeeded,
            17 => Self::ElevationNeeded,
            18 => Self::UpdateRolledBack,
            23 => Self::ArtifactIntegrity,
            24 => Self::DownloadUnavailable,
            50 => Self::EngineStartFailed,
            51 => Self::EngineUnavailable,
            52 => Self::EngineDegraded,
            _ => Self::Failed,
        }
    }

    /// The member a number names, of any class: what a server's error document states as its
    /// `exit_code` (spec F15, D-F15-45). A number that has no member is an unexpected failure.
    pub(crate) const fn of_number(number: u8) -> Self {
        match number {
            2 => Self::Usage,
            3 => Self::StateNotInitialised,
            4 => Self::StateLocked,
            5 => Self::StateUnsupported,
            6 => Self::PermissionDenied,
            7 => Self::UnsupportedPlatform,
            11 => Self::PickRefused,
            20 => Self::KbNotSynced,
            21 => Self::KbIntegrity,
            22 => Self::KbUnavailable,
            25 => Self::ReleaseIntegrity,
            26 => Self::ReleaseUnavailable,
            27 => Self::SharingUnavailable,
            30 => Self::BrainUnavailable,
            31 => Self::BrainInvalidOutput,
            32 => Self::BrainRateLimited,
            33 => Self::BrainAuth,
            34 => Self::BrainTimeout,
            37 => Self::AuthFailed,
            40 => Self::ServerUnreachable,
            41 => Self::Unauthorised,
            44 => Self::NotFound,
            45 => Self::Overloaded,
            46 => Self::ListenFailed,
            47 => Self::Conflict,
            48 => Self::ServiceFailed,
            other => Self::of_run(other),
        }
    }

    /// The name used as `error.code` in JSON output.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::Failed => "failed",
            Self::Usage => "usage",
            Self::StateNotInitialised => "state_not_initialised",
            Self::StateLocked => "state_locked",
            Self::StateUnsupported => "state_unsupported",
            Self::PermissionDenied => "permission_denied",
            Self::UnsupportedPlatform => "unsupported_platform",
            Self::PlanIncomplete => "plan_incomplete",
            Self::PickRefused => "pick_refused",
            Self::RebootNeeded => "reboot_needed",
            Self::Cancelled => "cancelled",
            Self::StepFailed => "step_failed",
            Self::UndoIncomplete => "undo_incomplete",
            Self::ApprovalNeeded => "approval_needed",
            Self::ElevationNeeded => "elevation_needed",
            Self::UpdateRolledBack => "update_rolled_back",
            Self::KbNotSynced => "kb_not_synced",
            Self::KbIntegrity => "kb_integrity",
            Self::KbUnavailable => "kb_unavailable",
            Self::ArtifactIntegrity => "artifact_integrity",
            Self::DownloadUnavailable => "download_unavailable",
            Self::ReleaseIntegrity => "release_integrity",
            Self::ReleaseUnavailable => "release_unavailable",
            Self::SharingUnavailable => "sharing_unavailable",
            Self::BrainUnavailable => "brain_unavailable",
            Self::BrainInvalidOutput => "brain_invalid_output",
            Self::BrainRateLimited => "brain_rate_limited",
            Self::BrainAuth => "brain_auth",
            Self::BrainTimeout => "brain_timeout",
            Self::AuthFailed => "auth_failed",
            Self::ServerUnreachable => "server_unreachable",
            Self::Unauthorised => "unauthorised",
            Self::NotFound => "not_found",
            Self::Overloaded => "overloaded",
            Self::ListenFailed => "listen_failed",
            Self::Conflict => "conflict",
            Self::ServiceFailed => "service_failed",
            Self::EngineStartFailed => "engine_start_failed",
            Self::EngineUnavailable => "engine_unavailable",
            Self::EngineDegraded => "engine_degraded",
        }
    }
}

/// A failed command: its exit code, a message for a person, and details for a script.
#[derive(Debug)]
pub(crate) struct CliError {
    pub(crate) code: ExitCode,
    pub(crate) message: String,
    /// The process that holds the lock, for [`ExitCode::StateLocked`].
    pub(crate) holder_pid: Option<u32>,
    /// The knowledge base's own reason code, for [`ExitCode::KbIntegrity`] (spec F03, §3.6).
    pub(crate) reason: Option<&'static str>,
}

impl CliError {
    pub(crate) fn usage(message: impl Into<String>) -> Self {
        Self {
            code: ExitCode::Usage,
            message: message.into(),
            holder_pid: None,
            reason: None,
        }
    }

    /// A run that stopped on an action's code **before its first effect** (D-F15-13): 16 for
    /// an approval, a consent or a list that is not the approved one, and the code's own exit
    /// for anything else.
    pub(crate) fn before_effect(code: ActionCode, message: impl Into<String>) -> Self {
        Self {
            code: ExitCode::of_run(code.exit_code()),
            message: message.into(),
            holder_pid: None,
            reason: Some(code.as_str()),
        }
    }

    /// A run that stopped on an action's code **while it was carried out** (D-F15-13): 14,
    /// unless the code's own exit says more.
    pub(crate) fn while_carried(code: ActionCode, message: impl Into<String>) -> Self {
        Self {
            code: ExitCode::of_run(code.exit_code_executing()),
            message: message.into(),
            holder_pid: None,
            reason: Some(code.as_str()),
        }
    }

    /// The same failure, with what to do about it when it is a held lock: a command that
    /// changes the machine does not wait for the lock and does not go round it (D-F04-41).
    #[must_use]
    pub(crate) fn when_locked(mut self, advice: &str) -> Self {
        if self.code == ExitCode::StateLocked {
            self.message = format!("{}; {advice}", self.message);
        }
        self
    }
}

impl From<StateError> for CliError {
    fn from(error: StateError) -> Self {
        let code = match &error {
            StateError::Locked { .. } => ExitCode::StateLocked,
            StateError::NotInitialised { .. } => ExitCode::StateNotInitialised,
            StateError::NewerLayout { .. }
            | StateError::NewerSchema { .. }
            | StateError::Corrupt { .. } => ExitCode::StateUnsupported,
            StateError::Unsupported { .. } => ExitCode::UnsupportedPlatform,
            StateError::InsecurePermissions { .. } | StateError::AccessTooWide { .. } => {
                ExitCode::PermissionDenied
            }
            StateError::NoRoot { .. } => ExitCode::Usage,
            other if other.is_permission_denied() => ExitCode::PermissionDenied,
            _ => ExitCode::Failed,
        };
        let holder_pid = match &error {
            StateError::Locked { pid, .. } => *pid,
            _ => None,
        };
        // A system root wider than its owner says so by its reason (spec F01, D-F01-32,
        // D-F01-54).
        let reason = matches!(error, StateError::AccessTooWide { .. }).then_some("ACCESS_TOO_WIDE");
        Self {
            code,
            message: error.to_string(),
            holder_pid,
            reason,
        }
    }
}

impl From<KbError> for CliError {
    fn from(error: KbError) -> Self {
        // A state failure keeps its own code: "the root is locked" is the same answer whichever
        // command ran into it.
        if let KbError::State(state) = error {
            return Self::from(state);
        }
        let code = match &error {
            KbError::Rejected(_) => ExitCode::KbIntegrity,
            // The knowledge base a command needs is not here: a tier the release lacks, cannot
            // be read, or is not fetched is that, as nothing synced is (spec F15, D-F15-61).
            KbError::NotSynced | KbError::Tier { .. } => ExitCode::KbNotSynced,
            // No trusted key is "unavailable" too: the build cannot use this channel, and the
            // reason code is what tells that apart from a server that could not be reached.
            KbError::Unavailable { .. } | KbError::NoTrustedKeys { .. } => ExitCode::KbUnavailable,
            KbError::Usage(_) => ExitCode::Usage,
            KbError::Io { source, .. } if source.kind() == std::io::ErrorKind::PermissionDenied => {
                ExitCode::PermissionDenied
            }
            // `State` is handled above; an input/output failure has no better class.
            KbError::Io { .. } | KbError::State(_) => ExitCode::Failed,
        };
        // A transport that is not built is "unavailable", not "the bundle is broken": the user
        // has to reach for --kb-source, not for a new bundle.
        let code = if error.reason_code() == Some("TRANSPORT_UNAVAILABLE") {
            ExitCode::KbUnavailable
        } else {
            code
        };
        // The sentence is the knowledge-base client's, for this build's channel: the one place
        // that knows when "run `fire kb sync`" is advice that cannot be followed (D-F03-43). The
        // local API takes it from the same place.
        let message = error.sentence_on(crate::build_info::channel());
        Self {
            code,
            message,
            holder_pid: None,
            reason: error.reason_code(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_synced_advises_a_sync_whatever_channel_this_build_is_for() {
        // Every channel has its keys, so the advice can be followed. A build without them says
        // something else, and `fire_kb::KbError` proves that where the sentence is written.
        let error = CliError::from(fire_kb::KbError::NotSynced);
        assert_eq!(error.code, ExitCode::KbNotSynced);
        assert!(
            error.message.contains("run `fire kb sync`"),
            "{}",
            error.message
        );
    }
    use std::io;
    use std::path::{Path, PathBuf};

    fn code(error: StateError) -> ExitCode {
        CliError::from(error).code
    }

    #[test]
    fn numbers_and_names_are_the_ones_in_the_spec() {
        let table = [
            (ExitCode::Ok, 0, "ok"),
            (ExitCode::Failed, 1, "failed"),
            (ExitCode::Usage, 2, "usage"),
            (ExitCode::StateNotInitialised, 3, "state_not_initialised"),
            (ExitCode::StateLocked, 4, "state_locked"),
            (ExitCode::StateUnsupported, 5, "state_unsupported"),
            (ExitCode::PermissionDenied, 6, "permission_denied"),
            (ExitCode::UnsupportedPlatform, 7, "unsupported_platform"),
            (ExitCode::PlanIncomplete, 10, "plan_incomplete"),
            (ExitCode::PickRefused, 11, "pick_refused"),
            (ExitCode::RebootNeeded, 12, "reboot_needed"),
            (ExitCode::Cancelled, 13, "cancelled"),
            (ExitCode::StepFailed, 14, "step_failed"),
            (ExitCode::UndoIncomplete, 15, "undo_incomplete"),
            (ExitCode::ApprovalNeeded, 16, "approval_needed"),
            (ExitCode::ElevationNeeded, 17, "elevation_needed"),
            (ExitCode::ArtifactIntegrity, 23, "artifact_integrity"),
            (ExitCode::DownloadUnavailable, 24, "download_unavailable"),
            (ExitCode::EngineStartFailed, 50, "engine_start_failed"),
            (ExitCode::EngineUnavailable, 51, "engine_unavailable"),
            (ExitCode::EngineDegraded, 52, "engine_degraded"),
        ];
        for (exit, number, name) in table {
            assert_eq!(exit.number(), number);
            assert_eq!(exit.name(), name);
        }
        // The rows of M3 are reached by their numbers, and by nothing else.
        for (exit, number, _) in &table[10..] {
            assert_eq!(ExitCode::of_run(*number), *exit);
        }
        // Spec F18, D-F18-22: the ingest's, read back from a server's error document by number.
        assert_eq!(ExitCode::SharingUnavailable.number(), 27);
        assert_eq!(ExitCode::SharingUnavailable.name(), "sharing_unavailable");
        assert_eq!(ExitCode::of_number(27), ExitCode::SharingUnavailable);
    }

    #[test]
    fn the_help_lists_every_code_once_in_order() {
        // Every number a member is reached by is in `ALL`, so a member added later is listed
        // in the help too, or this fails.
        for number in 0..=u8::MAX {
            let code = ExitCode::of_number(number);
            if code != ExitCode::Failed || number == 1 {
                assert!(ExitCode::ALL.contains(&code), "{code:?} is not in ALL");
            }
        }
        let numbers: Vec<u8> = ExitCode::ALL.iter().map(|code| code.number()).collect();
        let mut sorted = numbers.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(numbers, sorted);
        let help = ExitCode::help();
        for code in ExitCode::ALL {
            assert!(
                help.contains(&format!("{} {}", code.number(), code.summary())),
                "{code:?}"
            );
        }
        assert!(help.contains("47 conflict, 48 service failed"), "{help}");
    }

    #[test]
    fn the_codes_of_f17_are_named_and_reached_by_their_numbers() {
        for (exit, number, name) in [
            (ExitCode::UpdateRolledBack, 18, "update_rolled_back"),
            (ExitCode::ReleaseIntegrity, 25, "release_integrity"),
            (ExitCode::ReleaseUnavailable, 26, "release_unavailable"),
            (ExitCode::ServiceFailed, 48, "service_failed"),
        ] {
            assert_eq!(exit.number(), number);
            assert_eq!(exit.name(), name);
            assert_eq!(ExitCode::of_number(number), exit);
        }
    }

    #[test]
    fn a_runs_code_exits_by_the_phase_it_happened_in() {
        // Before the first effect: 16 for the three that are about what was approved, and
        // the code's own exit for the rest.
        for code in ActionCode::ALL {
            let before = CliError::before_effect(code, "");
            assert_eq!(before.code.number(), code.exit_code(), "{code:?}");
            assert_eq!(before.reason, Some(code.as_str()));
            let carried = CliError::while_carried(code, "");
            assert_eq!(
                carried.code.number(),
                code.exit_code_executing(),
                "{code:?}"
            );
        }
        assert_eq!(
            CliError::before_effect(ActionCode::ConsentMissing, "").code,
            ExitCode::ApprovalNeeded
        );
        assert_eq!(
            CliError::before_effect(ActionCode::ActionsChanged, "").code,
            ExitCode::ApprovalNeeded
        );
        // A recipe that cannot be offered makes a plan incomplete; once the plan is carried
        // out the same code is a step that failed.
        assert_eq!(
            CliError::before_effect(ActionCode::VariantNone, "").code,
            ExitCode::PlanIncomplete
        );
        assert_eq!(
            CliError::while_carried(ActionCode::VariantNone, "").code,
            ExitCode::StepFailed
        );
        assert_eq!(
            CliError::while_carried(ActionCode::DigestMismatch, "").code,
            ExitCode::ArtifactIntegrity
        );
        assert_eq!(
            CliError::while_carried(ActionCode::Offline, "").code,
            ExitCode::DownloadUnavailable
        );
        assert_eq!(
            CliError::while_carried(ActionCode::ReadyTimeout, "").code,
            ExitCode::EngineStartFailed
        );
        assert_eq!(
            CliError::while_carried(ActionCode::Cancelled, "").code,
            ExitCode::Cancelled
        );
    }

    #[test]
    fn state_errors_map_to_their_codes() {
        let root = PathBuf::from("root");
        let locked = CliError::from(StateError::Locked {
            pid: Some(42),
            holder: None,
        });
        assert_eq!(locked.code, ExitCode::StateLocked);
        assert_eq!(locked.holder_pid, Some(42));
        assert!(locked.message.contains("process 42"));

        assert_eq!(
            code(StateError::NotInitialised { root: root.clone() }),
            ExitCode::StateNotInitialised
        );
        assert_eq!(
            code(StateError::NewerLayout {
                found: 2,
                supported: 1
            }),
            ExitCode::StateUnsupported
        );
        assert_eq!(
            code(StateError::Corrupt {
                path: root,
                line: None,
                reason: String::new()
            }),
            ExitCode::StateUnsupported
        );
        assert_eq!(
            code(StateError::Unsupported {
                what: "x",
                reason: "y"
            }),
            ExitCode::UnsupportedPlatform
        );
        assert_eq!(
            code(StateError::io(
                "write",
                Path::new("x"),
                io::Error::from(io::ErrorKind::PermissionDenied)
            )),
            ExitCode::PermissionDenied
        );
        assert_eq!(
            code(StateError::io(
                "write",
                Path::new("x"),
                io::Error::from(io::ErrorKind::StorageFull)
            )),
            ExitCode::Failed
        );
        assert_eq!(
            code(StateError::NoRoot {
                reason: String::new()
            }),
            ExitCode::Usage
        );
    }
}
