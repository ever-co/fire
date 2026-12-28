// SPDX-License-Identifier: Apache-2.0
//! The other side of the writing routes: the command that owns the run (spec F12, D-F12-57 …
//! D-F12-66).
//!
//! This crate still writes nothing (D-F12-20, D-F12-38). A writing route is a function from its
//! checked body to one [`Command`], handed to a [`Host`] that the command running the server
//! gives it — `fire serve`'s, which carries each command over the function the matching command
//! line calls. A request can only ever ask for something [`Command`] has a member for, and every
//! member holds typed values only: a run id, an intent, a slug, a class, consent flags, a digest,
//! a key's name.
//!
//! A server given no `Host` — or given [`NoHost`] — has no writing route: each is a path that is
//! not there, and the server is M4's, byte for byte (D-F12-73).

use fire_brain::{BrainKind, BrainSelection};
use fire_types::endpoint::ResidencyView;
use fire_types::kb::{ConsentFlag, Sha256Hex, Slot};
use fire_types::{
    Channel, Intent, KeyId, KeyShown, NewKey, OperationId, RunId, SafetyClass, Timestamp,
    UndoReport, UpdateStatus,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::{ApiError, ErrorBody};
use crate::writers::{
    BrainId, DeviceRef, KeyName, LicenceClassWord, ModelAsked, ModelName, OptionText, QuestionName,
    WorkloadSlug,
};

/// What a writing route asks of the [`Host`]: one member per route of D-F12-63.
///
/// Each member is the call the matching command makes (D-F12-58), with the values that command
/// takes and no more.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    /// `POST /fire/v1/kb/sync`: `fire kb sync`, with the server's own `--kb-source` and
    /// `--kb-keys` when it was given them (D-F12-59).
    KbSync,
    /// `POST /fire/v1/kb/candidates`: the model candidates of the release in use, fetched and
    /// checked, and no release synced (spec F12, D-F12-145).
    KbCandidates,
    /// `POST /fire/v1/machine/profile`: `fire probe --save`, at full depth with the quick
    /// measurements.
    SaveProfile,
    /// `POST /fire/v1/brain/selection`: `fire brain set`.
    SelectBrain {
        /// The kind.
        kind: BrainKind,
        /// The knowledge base's id of the brain, where it has one.
        id: Option<BrainId>,
    },
    /// `POST /fire/v1/auth/device`: the device grant of `fire auth login`.
    SignIn,
    /// `POST /fire/v1/auth/sign-out`: `fire auth logout`.
    SignOut,
    /// `POST /fire/v1/runs`: `fire plan` for the saved profile, then held at `REVIEW`.
    CreateRun {
        /// What the run is asked for: the command line's flags (D-F12-63).
        request: RunPlan,
        /// The caller's key (D-F12-61).
        idempotency_key: String,
        /// The SHA-256 of the canonical JSON of the request, kept beside the key.
        request_sha256: Sha256Hex,
    },
    /// `POST /fire/v1/runs/{run_id}/picks`: `fire plan --model` for one slot of a run.
    Pick {
        /// The run.
        run_id: RunId,
        /// The slot.
        slot: Slot,
        /// The model, by the knowledge base's id.
        model: ModelName,
    },
    /// `POST /fire/v1/runs/{run_id}/answers`: the answer to the question card an attended run
    /// waits on (`AR-F09-24`; spec F09, D-F09-113).
    Answer {
        /// The run.
        run_id: RunId,
        /// The card, as the run's journal names it: a prepared question's id, `free` or `pick`.
        question: QuestionName,
        /// The option chosen, one the card offers.
        option: OptionText,
    },
    /// `POST /fire/v1/runs/{run_id}/approval`: the approval `fire setup` asks for.
    Approve {
        /// The run.
        run_id: RunId,
        /// The digest of the action list the page was shown.
        actions_sha256: Sha256Hex,
        /// The consents given, each once, sorted.
        consent: Vec<ConsentFlag>,
        /// Whether a restart the run needs is asked for now.
        reboot: Reboot,
    },
    /// `POST /fire/v1/runs/{run_id}/cancel`.
    Cancel {
        /// The run.
        run_id: RunId,
    },
    /// `POST /fire/v1/runs/{run_id}/resume`: `fire setup --resume`.
    Resume {
        /// The run.
        run_id: RunId,
    },
    /// `POST /fire/v1/runs/{run_id}/restart`: the helper asked to restart the machine.
    Restart {
        /// The run.
        run_id: RunId,
    },
    /// `POST /fire/v1/runs/{run_id}/undo`: `fire undo <run> [--models]`.
    Undo {
        /// The run.
        run_id: RunId,
        /// Whether model files are removed too.
        models: bool,
    },
    /// `POST /fire/v1/keys`: `fire keys create <name>`.
    CreateKey {
        /// The key's name.
        name: KeyName,
        /// The caller's key (D-F12-61).
        idempotency_key: String,
        /// Which token holder asked: the controller's keys are revoked when it detaches (spec
        /// F19, D-F19-26). `None`: a session.
        by: Option<fire_types::ActedBy>,
    },
    /// `POST /fire/v1/keys/{key_id}/revoke`: `fire keys revoke <key_id>`.
    RevokeKey {
        /// The key.
        key_id: KeyId,
    },
    /// `POST /fire/v1/services/{service_id}/start` (spec F14, `AR-F12-F14-4`): the instance's
    /// model loaded, as `LoadModel` loads it.
    StartService {
        /// The instance.
        service_id: fire_types::ServiceId,
    },
    /// `POST /fire/v1/services/{service_id}/stop`: the instance's model unloaded, held so until it
    /// is started or the server starts again.
    StopService {
        /// The instance.
        service_id: fire_types::ServiceId,
    },
    /// `POST /fire/v1/services/{service_id}/restart`: unloaded, then loaded again.
    RestartService {
        /// The instance.
        service_id: fire_types::ServiceId,
    },
    /// `POST /fire/v1/settings` (spec F14, `AR-F12-F14-8`): the settings named, changed in
    /// `config.json` by their owners' rules.
    ChangeSettings(crate::documents::SettingsChange),
    /// `POST /fire/v1/models/{model}/load`: `fire models load <model>` (D-F12-102).
    LoadModel {
        /// The model, by the knowledge base's id.
        model: ModelName,
    },
    /// `POST /fire/v1/models/{model}/unload`: `fire models unload <model>` (D-F12-102).
    UnloadModel {
        /// The model, by the knowledge base's id.
        model: ModelName,
    },
    /// `POST /fire/v1/update/check`: `fire update --check` (spec F17, D-F17-46).
    UpdateCheck,
    /// `POST /fire/v1/update/apply`: `fire update`, the release the person was shown.
    UpdateApply {
        /// The sequence of the release asked for.
        sequence: u64,
        /// `--allow-layout`.
        allow_layout: bool,
        /// `--downgrade`.
        downgrade: bool,
    },
    /// `POST /fire/v1/update/channel`: `fire update --channel <c>`, without the check.
    UpdateChannel {
        /// The channel to follow.
        channel: Channel,
    },
    /// `POST /fire/v1/update/commit`: the watchdog's, once the release on probation serves.
    UpdateCommit {
        /// The sequence on probation.
        sequence: u64,
    },
    /// `POST /fire/v1/sharing`: `fire share on|off` (spec F18, D-F18-16).
    SetSharing {
        /// On or off.
        results: bool,
    },
    /// `POST /fire/v1/sharing/send`: `fire share send` (spec F18, D-F18-16).
    SendShares,
    /// `POST /fire/v1/attachment`: `fire attach` (spec F19, D-F19-7).
    Attach {
        /// The request, checked.
        request: Box<fire_types::AttachmentRequest>,
        /// The caller's key: a retry is refused and never shows a token again.
        idempotency_key: String,
        /// Which token asked.
        by: fire_types::ActedBy,
    },
    /// `POST /fire/v1/attachment/change`: `fire attach --change`.
    ChangeAttachment {
        /// The change, checked.
        change: Box<fire_types::AttachmentChange>,
        /// Which token asked.
        by: fire_types::ActedBy,
    },
    /// `POST /fire/v1/attachment/controller-token`: `fire attach --rotate-token`.
    RotateControllerToken {
        /// The caller's key.
        idempotency_key: String,
        /// Which token asked.
        by: fire_types::ActedBy,
    },
    /// `POST /fire/v1/attachment/detach`: `fire detach`.
    Detach {
        /// Which token asked.
        by: fire_types::ActedBy,
    },
}

/// What a run started from the page is asked for: `fire plan`'s flags (D-F12-58, D-F12-63).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunPlan {
    /// `--intent`.
    pub intent: Intent,
    /// `--workload`.
    pub workload: Option<WorkloadSlug>,
    /// `--model`: a model's id or a hub repository (spec F09, D-F09-142).
    pub model: Option<ModelAsked>,
    /// `--untested` (spec F09, D-F09-142).
    pub untested: bool,
    /// `--licence-use` (spec F05, D-F05-43): checked against the release by the host.
    pub licence_use: Vec<LicenceClassWord>,
    /// `--model <slot>=<name>` for the slots other than text (spec F09, D-F09-146).
    pub models: Vec<(fire_types::kb::Slot, ModelAsked)>,
    /// `--max-class`: S2, S3 or S4.
    pub max_class: Option<SafetyClass>,
    /// `--device` (D-F12-80).
    pub device: Option<DeviceRef>,
    /// `--slots` (spec F09, D-F09-94; F15's `AR-F15-M6-3`): each once, in order. Absent:
    /// `text`.
    pub slots: Option<Vec<fire_types::kb::Slot>>,
}

/// When a restart a run needs is asked for (D-F12-69).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Reboot {
    /// The run writes the wait and the resume hook and stops; the person restarts.
    #[default]
    Later,
    /// The helper is asked to restart the machine once the run has written the wait.
    Now,
    /// The controller the machine is attached to restarts it in its own window: the run writes
    /// the wait with no hook in a profile, and the server carries it on at its next start (spec
    /// F19, D-F19-16).
    Delegate,
}

/// What the `Host` accepted, and what the route answers with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Accepted {
    /// A command on a run: the answer is the run's record as it is stored now. `started`: work
    /// goes on, `202`; otherwise the run is as the request wanted it already, `200`.
    Run {
        /// The run.
        run_id: RunId,
        /// Whether work was started by this request.
        started: bool,
    },
    /// A long operation: `202` while it runs, `200` when it had ended already.
    Operation(Operation),
    /// The brain as `fire brain set` stores it: `200`.
    Brain(BrainSelection),
    /// Signed out: `200`.
    SignedOut(SignedOut),
    /// A key, shown this once: `201`.
    Key(NewKey),
    /// A key as `fire keys list` shows it: `200`.
    KeyRow(KeyShown),
    /// The residency manager's view once a load or an unload has been asked: `202`
    /// (D-F12-102).
    Residency(Box<ResidencyView>),
    /// The settings were written: the answer is the settings document as it reads now, `200`.
    Settings,
    /// The update document: `200` (spec F17, D-F17-46).
    Update(Box<UpdateStatus>),
    /// The sharing switch as it is now: `200` (spec F18, D-F18-16).
    Sharing(Box<fire_types::telemetry::SharingStatus>),
    /// Attached: the view and the controller token, `201` (spec F19, D-F19-7).
    Attached(Box<fire_types::Attached>),
    /// The attachment's view after a change or a detach: `200`.
    Attachment(Box<fire_types::AttachmentView>),
    /// The new controller token: `201`.
    ControllerToken(fire_types::ControllerToken),
}

/// Why the `Host` refused a command: the error document the command would print, at the HTTP
/// status of D-F12-70.
pub type Refusal = ApiError;

/// The command that owns the run, as the server reaches it.
///
/// `command` answers within two seconds and never waits for the work: a long operation is
/// accepted and followed on the stream (D-F12-62).
pub trait Host: Send + Sync {
    /// Accepts or refuses one command.
    fn command(&self, command: Command) -> Result<Accepted, Refusal>;

    /// The operation in hand, or the last that ended. `None`: there has been none.
    fn operation(&self) -> Option<Operation>;

    /// What the page may do now (D-F12-65).
    fn setup(&self) -> SetupState;

    /// The runs that still have effects, newest first, and which of them may be undone now
    /// (`GET /fire/v1/undo`). The `Host`'s, because the order an undo keeps is the run
    /// machine's (D-F12-74).
    fn undoable(&self) -> Result<UndoList, Refusal>;

    /// The run this `Host`'s thread carries now — planned on, picked for, or carried from
    /// `EXECUTE` on — or `None` (D-F12-90). `Status.state` follows that run's state.
    fn carried(&self) -> Option<RunId> {
        None
    }

    /// Whether this is a `Host` at all. Only [`NoHost`] says no: a server given it is M4's.
    fn writes(&self) -> bool {
        true
    }

    /// Whether the process that serves can be asked through the local API to end in order
    /// (`POST /fire/v1/shutdown`, `AR-F12-F16-1`): `fire serve`'s can; a `Host` that cannot is not
    /// offered the route, which then answers `not_found`.
    fn ends(&self) -> bool {
        false
    }

    /// Asks the process that serves to end in order (D-F12-50), as an interrupt does: the run in
    /// hand is cancelled and waited for, the streams end, every engine is stopped. Called once
    /// the `202` has been sent; it returns at once and the process ends by itself.
    fn end(&self) {}

    /// The update document, `GET /fire/v1/update` (spec F17, D-F17-46).
    fn update_status(&self) -> Result<UpdateStatus, Refusal> {
        Err(ApiError::not_found())
    }

    /// Whether Fire itself is being updated: `Status.state` is then `updating`.
    fn updating(&self) -> bool {
        false
    }
}

/// What `POST /fire/v1/shutdown` answers, with `202`, before the server begins to end
/// (`AR-F12-F16-1`): which server is ending.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Ending {
    /// The server that ends: `Status.server_id`.
    pub server_id: fire_types::ServerId,
}

/// The `Host` of a server that has none: no writing route is mounted, and the server answers as
/// M4's did (D-F12-57, D-F12-73).
#[derive(Debug, Clone, Copy, Default)]
pub struct NoHost;

impl Host for NoHost {
    fn command(&self, _command: Command) -> Result<Accepted, Refusal> {
        Err(ApiError::not_found())
    }

    fn operation(&self) -> Option<Operation> {
        None
    }

    fn setup(&self) -> SetupState {
        SetupState::default()
    }

    fn undoable(&self) -> Result<UndoList, Refusal> {
        Err(ApiError::not_found())
    }

    fn writes(&self) -> bool {
        false
    }
}

/// A long operation the `Host` accepted (D-F12-62). It lives in the `Host`'s memory: its effects
/// are files, and a server that restarts has none in hand.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Operation {
    /// Its id, made by the `Host`.
    pub op_id: OperationId,
    /// What it is.
    pub kind: OperationKind,
    /// Where it stands.
    pub state: OperationState,
    /// The run, for an undo.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    /// When it started.
    pub started: Timestamp,
    /// When it ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<Timestamp>,
    /// While a sign-in waits: what the person types, and where.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub progress: Option<SignInProgress>,
    /// When it failed: the error document the command prints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorBody>,
    /// When it ended well and has one: for an undo, what `fire undo --json` prints.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result: Option<UndoReport>,
}

impl Operation {
    /// Whether it is still being carried out.
    pub fn running(&self) -> bool {
        self.state == OperationState::Running
    }
}

/// What a long operation is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OperationKind {
    /// `fire kb sync`.
    KbSync,
    /// The release's model candidates fetched.
    KbCandidates,
    /// `fire probe --save`.
    ProfileSave,
    /// The device grant of `fire auth login`.
    SignIn,
    /// `fire undo`.
    Undo,
    /// `fire update --check` (spec F17, D-F17-46).
    UpdateCheck,
    /// `fire update`: a release applied.
    Update,
    /// `fire share send` (spec F18, D-F18-16).
    Share,
}

/// Where a long operation stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OperationState {
    /// Being carried out.
    Running,
    /// Ended well.
    Succeeded,
    /// Ended with `error`.
    Failed,
}

/// What a sign-in asks the person to do while it waits (F08's device grant). Never a token.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SignInProgress {
    /// What the person types.
    pub user_code: String,
    /// Where they type it.
    pub verification_uri: String,
    /// For how many more seconds the code is good.
    pub expires_in_s: u64,
}

/// What `POST /fire/v1/auth/sign-out` answers: what `fire auth logout --json` prints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SignedOut {
    /// Whether this machine is signed out now.
    pub signed_out: bool,
    /// Why the session could not be revoked at the issuer, when it could not; this machine is
    /// signed out all the same.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revocation_failed: Option<String>,
}

/// What the page may do now, as the `Host` says (D-F12-65): the page draws exactly the buttons
/// the server would accept and decides none of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SetupState {
    /// The setup run the page is about: the one being carried; else the newest setup run, the one
    /// the person acted on last (D-F12-93). Absent when the root holds none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    /// What that run waits for. Absent when it waits for nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub waiting: Option<Waiting>,
    /// The commands the `Host` would accept now, in the fixed order of [`Offer`]. `plan` is a new
    /// run, offered whenever one would be accepted.
    pub offers: Vec<Offer>,
    /// Present when the hardware changed since the run that published `active.json` was
    /// planned (D-F12-66).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rerun: Option<Rerun>,
    /// Who holds the single-writer lock: this server, or another process. Absent when nobody
    /// does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub writer: Option<Writer>,
    /// The process that holds the lock, when `writer` is `other`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub holder_pid: Option<u32>,
}

impl SetupState {
    /// The same state with its offers in the fixed order, each once.
    #[must_use]
    pub fn in_order(mut self) -> Self {
        self.offers.sort_unstable();
        self.offers.dedup();
        self
    }
}

/// What a setup run waits for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Waiting {
    /// The person's approval of the review.
    Approval,
    /// The person's answer to a question.
    Question,
    /// A restart of the machine.
    Reboot,
    /// A brain that can be reached.
    Brain,
}

/// A command the `Host` would accept now. The order of the members is the order they are listed.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Offer {
    /// A new run: `POST /fire/v1/runs`.
    Plan,
    /// A pick for one slot of the run.
    Pick,
    /// An answer to the run's question.
    Answer,
    /// The approval of the run's review.
    Approve,
    /// A cancel of the run.
    Cancel,
    /// Carrying the run on.
    Resume,
    /// A restart of the machine for the run.
    Restart,
    /// An undo of the run.
    Undo,
}

/// Why the page offers to plan again (D-F12-66).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Rerun {
    /// Why.
    pub reason: RerunReason,
    /// The hash of the hardware the published run was planned for.
    pub planned_for: String,
    /// The hash of the hardware now.
    pub now: String,
}

/// Why a plan is offered again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum RerunReason {
    /// The machine's hardware is not the one the published run was planned for.
    #[serde(rename = "PROFILE_CHANGED")]
    ProfileChanged,
}

/// Who holds the single-writer lock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Writer {
    /// This server.
    #[serde(rename = "self")]
    This,
    /// Another process: `holder_pid` says which.
    Other,
}

/// The document of `GET /fire/v1/undo`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UndoList {
    /// The runs that still have effects, newest first.
    pub runs: Vec<UndoableRun>,
}

/// One run that still has effects.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UndoableRun {
    /// The run.
    pub run_id: RunId,
    /// How many of its undo records are still to be applied.
    pub open: u64,
    /// How many it keeps on purpose (model files).
    pub kept: u64,
    /// The size of the model files it keeps, in bytes.
    pub kept_bytes: u64,
    /// Whether the order of undoes lets this run be undone now: a later run may rest on it.
    pub may_undo: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn offers_keep_the_fixed_order_whatever_order_they_are_given_in() {
        let state = SetupState {
            offers: vec![Offer::Undo, Offer::Plan, Offer::Approve, Offer::Plan],
            ..SetupState::default()
        }
        .in_order();
        assert_eq!(state.offers, [Offer::Plan, Offer::Approve, Offer::Undo]);
        let json = serde_json::to_value(&state).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "offers": ["plan", "approve", "undo"] })
        );
    }

    #[test]
    fn the_writer_is_self_or_other() {
        assert_eq!(serde_json::to_value(Writer::This).unwrap(), "self");
        assert_eq!(serde_json::to_value(Writer::Other).unwrap(), "other");
        assert_eq!(
            serde_json::to_value(RerunReason::ProfileChanged).unwrap(),
            "PROFILE_CHANGED"
        );
    }

    #[test]
    fn no_host_writes_nothing() {
        assert!(!NoHost.writes());
        assert!(NoHost.command(Command::KbSync).is_err());
        assert_eq!(NoHost.setup(), SetupState::default());
    }
}
