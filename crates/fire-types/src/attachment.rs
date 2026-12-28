// SPDX-License-Identifier: Apache-2.0
//! A machine attached to a controller: the attachment, its log, the controller's policy and the
//! policy in force (spec F19, D-F19-2 … D-F19-9, §6).
//!
//! "Attached" means one document exists in the state root, `attachment.json` ([`Attachment`]). It
//! names a controller, holds its labels and its policy, and the SHA-256 of its token — never the
//! token. The person's own settings in `config.json` are never written by an attachment: the
//! policy in force is one pure function, [`effective_policy`], of the two (D-F19-4).
//!
//! The checks here need no file and no clock: the limits of a label, a name and an extra address
//! (D-F19-3, D-F19-22). A request body is closed — a field it does not name is refused — and a
//! stored document keeps the fields a newer Fire wrote, as `config.json` does (D-F01-6).

use std::collections::BTreeMap;
use std::fmt;
use std::net::IpAddr;

use schemars::JsonSchema;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

use crate::kb::Sha256Hex;
use crate::kb::model::Restriction;
use crate::telemetry::DecidedBy;
use crate::{Config, MachineId, RebootPolicy, RiskySteps, Sharing, Timestamp, UpdateMode};

pub use crate::ids::AttachmentId;

/// What every controller token starts with (D-F19-5): the shape of the other Fire tokens.
pub const CONTROLLER_TOKEN_PREFIX: &str = "fire_ctl_";

/// The most labels an attachment holds (D-F19-3).
pub const MAX_LABELS: usize = 32;
/// The longest label key, in characters.
pub const MAX_LABEL_KEY: usize = 63;
/// The longest label value, in characters.
pub const MAX_LABEL_VALUE: usize = 256;
/// The most bytes of every key and value together, in UTF-8.
pub const MAX_LABEL_BYTES: usize = 4096;
/// The longest controller name, in characters.
pub const MAX_CONTROLLER_NAME: usize = 64;
/// The most host names the extra listener answers to besides its address (D-F19-22).
pub const MAX_HOSTNAMES: usize = 8;
/// The lowest port the extra listener may take.
pub const MIN_EXTRA_PORT: u16 = 1024;

/// The labels: a controller's own words, opaque to Fire (D-F19-3).
pub type Labels = BTreeMap<String, String>;

// ── the parts ────────────────────────────────────────────────────────────────

/// The controller as the attachment names it. Shown to the person, never interpreted.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Controller {
    /// 1 to 64 printable characters.
    pub name: String,
}

/// The controller's policy (D-F19-4). Each part absent means "the person's setting applies".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ControllerPolicy {
    /// Steps of class S3 and S4: asked for, or approved by the policy (D-F19-11).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub risky_steps: Option<RiskySteps>,
    /// Restarts: asked for, made by Fire, or left to the controller (D-F19-16, D-F19-17).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reboot: Option<RebootPolicy>,
    /// Who applies a release of Fire (D-F19-18).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updates: Option<UpdatesPolicy>,
    /// The licences the controller accepts on the operator's behalf (D-F19-13).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licences: Option<LicencePolicy>,
    /// Whether anonymous results are shared while attached (D-F19-25).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_results: Option<bool>,
}

impl ControllerPolicy {
    /// Whether no part is stated: every part is the person's.
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

/// Who applies a release while attached.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UpdatesPolicy {
    /// The person's own `updates.mode` applies.
    #[serde(rename = "self")]
    Person,
    /// Only the controller applies a release (D-F19-18).
    Managed,
}

/// Licences in the policy (D-F19-13).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LicencePolicy {
    /// Plain licences are accepted on the operator's behalf: the consent `licence` is the
    /// policy's to give.
    pub accept: bool,
    /// The restrictions a model's licence may carry and still be planned, and for which the
    /// consent `restricted_licence` is the policy's to give. Never `none`.
    #[serde(default)]
    pub restrictions: Vec<Restriction>,
}

impl LicencePolicy {
    /// No licence is accepted by a policy: what applies without an attachment.
    pub const fn none() -> Self {
        Self {
            accept: false,
            restrictions: Vec::new(),
        }
    }

    /// Whether every restriction in `carried` is one this policy lists.
    pub fn allows(&self, carried: &[Restriction]) -> bool {
        carried
            .iter()
            .all(|r| *r == Restriction::None || self.restrictions.contains(r))
    }
}

/// The extra address the data plane is served on while attached (D-F19-22).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ListenExtra {
    /// An IP address literal of a private network, or a loopback address other than
    /// `127.0.0.1`.
    pub address: IpAddr,
    /// The port, 1024 to 65535. Absent: the main listener's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Lower-case DNS names the listener also answers to in `Host`, at most eight.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hostnames: Vec<String>,
}

/// Which token made a change: the admin token's holder or the controller.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActedBy {
    /// The admin token: the person, or whoever holds the root's token.
    Admin,
    /// The controller token.
    Controller,
}

impl ActedBy {
    /// The word as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Admin => "admin",
            Self::Controller => "controller",
        }
    }
}

// ── the stored documents ─────────────────────────────────────────────────────

/// `attachment.json`: this machine attached to a controller (D-F19-2). Owner-only, written
/// atomically; at most one. Absent: not attached.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Attachment {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// New at every attach.
    pub attachment_id: AttachmentId,
    /// The root's own machine id.
    pub machine_id: MachineId,
    /// The controller, by the name it gave.
    pub controller: Controller,
    /// The controller's own words (D-F19-3).
    #[serde(default)]
    pub labels: Labels,
    /// The controller's policy; each part absent is the person's setting.
    #[serde(default)]
    pub policy: ControllerPolicy,
    /// Whether the controller token may read the metrics and the telemetry feed (D-F19-24).
    #[serde(default = "enabled")]
    pub telemetry_to_controller: bool,
    /// The extra address of the data plane, while attached (D-F19-22).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_extra: Option<ListenExtra>,
    /// The SHA-256 of the controller token. Never the token.
    pub controller_token_sha256: Sha256Hex,
    /// When the machine was attached.
    pub attached_at: Timestamp,
    /// When the attachment last changed.
    pub changed_at: Timestamp,
    /// Which token made the last change.
    pub changed_by: ActedBy,
    /// `1` at attach, one more at each change and each rotation.
    pub revision: u64,
    /// Fields written by a newer Fire; kept when the file is rewritten.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

const fn enabled() -> bool {
    true
}

/// What one line of `attachments.jsonl` records (D-F19-9).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AttachmentOp {
    /// Attached.
    Attach,
    /// Labels, the policy, the controller's name, the telemetry switch or the extra address
    /// changed.
    Change,
    /// The controller token was rotated.
    Rotate,
    /// Detached.
    Detach,
}

/// One line of `attachments.jsonl`: the attachment as it stood after one act. Never a token or
/// its digest. Kept after a detach, as the audit trail of who managed this machine and how.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AttachmentLogLine {
    /// When.
    pub at: Timestamp,
    /// What was done.
    pub op: AttachmentOp,
    /// By which token.
    pub by: ActedBy,
    /// The attachment.
    pub attachment_id: AttachmentId,
    /// Its revision after the act.
    pub revision: u64,
    /// The controller.
    pub controller: Controller,
    /// The labels after the act.
    #[serde(default)]
    pub labels: Labels,
    /// The policy after the act.
    #[serde(default)]
    pub policy: ControllerPolicy,
    /// The telemetry switch after the act.
    pub telemetry_to_controller: bool,
    /// The extra address after the act.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_extra: Option<ListenExtra>,
    /// Fields written by a newer Fire.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl AttachmentLogLine {
    /// The line for `op` by `by`, with the attachment as it stands.
    pub fn of(attachment: &Attachment, op: AttachmentOp, by: ActedBy, at: Timestamp) -> Self {
        Self {
            at,
            op,
            by,
            attachment_id: attachment.attachment_id,
            revision: attachment.revision,
            controller: attachment.controller.clone(),
            labels: attachment.labels.clone(),
            policy: attachment.policy.clone(),
            telemetry_to_controller: attachment.telemetry_to_controller,
            listen_extra: attachment.listen_extra.clone(),
            extra: BTreeMap::new(),
        }
    }
}

// ── the request bodies ───────────────────────────────────────────────────────

/// The body of `POST /fire/v1/attachment` and the document of `fire attach --request` and
/// `fire install --attach-request` (D-F19-7, D-F19-20). Closed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachmentRequest {
    /// The controller.
    pub controller: Controller,
    /// Its labels.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub labels: Labels,
    /// Its policy.
    #[serde(default, skip_serializing_if = "ControllerPolicy::is_empty")]
    pub policy: ControllerPolicy,
    /// Whether the controller may read the metrics and the telemetry. Absent: yes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry_to_controller: Option<bool>,
    /// The extra address of the data plane.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_extra: Option<ListenExtra>,
}

/// The body of `POST /fire/v1/attachment/change` (D-F19-7): any of the fields, at least one.
/// Closed.
// Absent, `null` and a value are three different answers here (D-F19-7).
#[allow(clippy::option_option)]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachmentChange {
    /// A new name for the controller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller: Option<Controller>,
    /// The labels: replaces the whole map.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Labels>,
    /// The parts given replace those parts; a part given as `null` goes back to the person's
    /// setting.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub policy: Option<PolicyChange>,
    /// The telemetry switch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry_to_controller: Option<bool>,
    /// The extra address; `null` closes it.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub listen_extra: Option<Option<ListenExtra>>,
}

impl AttachmentChange {
    /// Whether no field is given.
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

/// The parts of the policy a change names: absent leaves a part, `null` removes it.
// Absent, `null` and a value are three different answers here (D-F19-7).
#[allow(clippy::option_option)]
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PolicyChange {
    /// Risky steps.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub risky_steps: Option<Option<RiskySteps>>,
    /// Restarts.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub reboot: Option<Option<RebootPolicy>>,
    /// Updates.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub updates: Option<Option<UpdatesPolicy>>,
    /// Licences.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub licences: Option<Option<LicencePolicy>>,
    /// Sharing.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "present"
    )]
    pub share_results: Option<Option<bool>>,
}

impl PolicyChange {
    /// `policy` with the parts this change names replaced or removed.
    #[must_use]
    pub fn applied_to(&self, policy: &ControllerPolicy) -> ControllerPolicy {
        #[allow(clippy::option_option, clippy::ref_option)]
        fn part<T: Clone>(change: Option<&Option<T>>, now: Option<&T>) -> Option<T> {
            match change {
                Some(given) => given.clone(),
                None => now.cloned(),
            }
        }
        ControllerPolicy {
            risky_steps: part(self.risky_steps.as_ref(), policy.risky_steps.as_ref()),
            reboot: part(self.reboot.as_ref(), policy.reboot.as_ref()),
            updates: part(self.updates.as_ref(), policy.updates.as_ref()),
            licences: part(self.licences.as_ref(), policy.licences.as_ref()),
            share_results: part(self.share_results.as_ref(), policy.share_results.as_ref()),
        }
    }
}

/// A field that is present — as a value or as `null` — is `Some`; serde's `default` makes an
/// absent one `None`.
#[allow(clippy::option_option)]
fn present<'de, D, T>(deserializer: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(deserializer).map(Some)
}

// ── the answers ──────────────────────────────────────────────────────────────

/// Where a part of the policy in force comes from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PolicySource {
    /// The person's settings, `config.json`.
    Settings,
    /// The attachment's policy.
    Attachment,
}

/// One part of the policy in force, with where it came from.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Effective<T> {
    /// The value in force.
    pub value: T,
    /// Where it came from.
    pub source: PolicySource,
}

impl<T> Effective<T> {
    const fn settings(value: T) -> Self {
        Self {
            value,
            source: PolicySource::Settings,
        }
    }

    const fn attachment(value: T) -> Self {
        Self {
            value,
            source: PolicySource::Attachment,
        }
    }

    /// Whether the attachment holds this part: a setting the person cannot change while
    /// attached (D-F19-19).
    pub fn managed(&self) -> bool {
        self.source == PolicySource::Attachment
    }
}

/// The policy in force (D-F19-4): what the server, the command line, the dashboard and a
/// controller read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EffectivePolicy {
    /// Steps of class S3 and S4.
    pub risky_steps: Effective<RiskySteps>,
    /// Restarts.
    pub reboot: Effective<RebootPolicy>,
    /// Who applies a release of Fire.
    pub updates: Effective<UpdateMode>,
    /// The licences a policy accepts.
    pub licences: Effective<LicencePolicy>,
    /// Whether anonymous results are shared.
    pub share_results: Effective<bool>,
}

/// The policy in force: the attachment's part where it states one, the person's settings
/// otherwise (D-F19-4). `updates: self` in the attachment is the person's mode, from the
/// settings. Pure: detaching needs no restore step, because the settings were never written.
pub fn effective_policy(config: &Config, attachment: Option<&Attachment>) -> EffectivePolicy {
    let policy = attachment.map(|a| &a.policy);
    let risky_steps = match policy.and_then(|p| p.risky_steps) {
        Some(value) => Effective::attachment(value),
        None => Effective::settings(config.policy.risky_steps),
    };
    let reboot = match policy.and_then(|p| p.reboot) {
        Some(value) => Effective::attachment(value),
        None => Effective::settings(config.policy.reboot),
    };
    let updates = match policy.and_then(|p| p.updates) {
        Some(UpdatesPolicy::Managed) => Effective::attachment(UpdateMode::Managed),
        Some(UpdatesPolicy::Person) | None => Effective::settings(config.updates.mode),
    };
    let licences = match policy.and_then(|p| p.licences.clone()) {
        Some(value) => Effective::attachment(value),
        None => Effective::settings(LicencePolicy::none()),
    };
    let share_results = match policy.and_then(|p| p.share_results) {
        Some(value) => Effective::attachment(value),
        None => Effective::settings(config.sharing.results),
    };
    EffectivePolicy {
        risky_steps,
        reboot,
        updates,
        licences,
        share_results,
    }
}

/// The sharing switch in force (D-F19-25, D-F19-48): what F18's sender, its status and its
/// preview read instead of `config.json` alone. Pure, like [`effective_policy`]: the person's
/// switch is never written by an attachment.
///
/// While attached, the attachment decided it: `shown_at` is its `attached_at`, `decided_by` is
/// the controller, and the switch is the attachment's when it states one and the person's
/// otherwise. Without an attachment the person's own `shown_at` and `decided_by` apply again.
/// Either way `on_since` is moved to the last moment an act of an attachment (`log`, oldest
/// first) turned the switch in force from off to on, so that nothing recorded while an
/// attachment held sharing off is sent later — not after a change, and not after a detach that
/// gives back a person's switch that was on all along.
pub fn effective_sharing(
    config: &Config,
    attachment: Option<&Attachment>,
    log: &[AttachmentLogLine],
) -> Sharing {
    let person = &config.sharing;
    let mut was_on = person.results;
    let mut turned_on: Option<Timestamp> = None;
    for line in log {
        let on = match line.op {
            AttachmentOp::Detach => person.results,
            AttachmentOp::Attach | AttachmentOp::Change | AttachmentOp::Rotate => {
                line.policy.share_results.unwrap_or(person.results)
            }
        };
        if on && !was_on {
            turned_on = Some(line.at);
        }
        was_on = on;
    }
    let later = |own: Option<Timestamp>| match (own, turned_on) {
        (Some(own), Some(turned)) => Some(own.max(turned)),
        (own, turned) => own.or(turned),
    };
    match attachment {
        Some(attachment) => {
            let stated = attachment.policy.share_results;
            Sharing {
                results: stated.unwrap_or(person.results),
                shown_at: Some(attachment.attached_at),
                // The person's `on_since` counts only while the person's switch is the one in
                // force.
                on_since: later(stated.map_or(person.on_since, |_| None)),
                decided_by: Some(DecidedBy::Controller),
                endpoint: person.endpoint.clone(),
            }
        }
        None => Sharing {
            on_since: later(person.on_since),
            ..person.clone()
        },
    }
}

/// Where the extra listener stands (D-F19-8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ListenState {
    /// It accepts connections.
    Listening,
    /// It could not open: `reason` says why. Tried again at the next start of the server.
    Failed,
    /// It is not open: no server runs, or it was closed.
    Closed,
}

/// Why the extra listener could not open (D-F19-22, D-F19-31).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum ListenReason {
    /// The machine does not hold the address.
    #[serde(rename = "ADDRESS_NOT_HELD")]
    AddressNotHeld,
    /// Something else listens on the address and port.
    #[serde(rename = "ADDRESS_IN_USE")]
    AddressInUse,
    /// The certificate could not be made from the machine key.
    #[serde(rename = "TLS_FAILED")]
    TlsFailed,
}

/// Where the extra listener stands, as the server that runs it knows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListenerStatus {
    /// Where it stands.
    pub state: ListenState,
    /// Why it failed, when it did.
    pub reason: Option<ListenReason>,
    /// The base64 SHA-256 of its certificate's public-key information.
    pub tls_spki_sha256: Option<String>,
}

/// The extra address as the view shows it: the attachment's, with where the listener stands.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ListenExtraView {
    /// The address.
    pub address: IpAddr,
    /// The port in use: the attachment's, or the main listener's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// The host names it answers to.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub hostnames: Vec<String>,
    /// Where it stands.
    pub state: ListenState,
    /// Why it failed, when it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<ListenReason>,
    /// The base64 SHA-256 of the certificate's public-key information: what a client pins
    /// (D-F19-23). Absent until the listener has a certificate.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tls_spki_sha256: Option<String>,
}

/// The public view of the attachment (D-F19-8): `GET /fire/v1/attachment`, `Status.attachment`
/// and the `attachment` event. Never the token or its digest. Without an attachment only
/// `attached: false` and the policy in force.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttachmentView {
    /// Whether the machine is attached.
    pub attached: bool,
    /// The policy in force, each part with its source.
    pub policy: EffectivePolicy,
    /// The attachment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<AttachmentId>,
    /// The machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_id: Option<MachineId>,
    /// The controller.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller: Option<Controller>,
    /// The controller's labels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<Labels>,
    /// The controller's own policy, as it states it (the parts it leaves out are absent).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller_policy: Option<ControllerPolicy>,
    /// Whether the controller may read the metrics and the telemetry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub telemetry_to_controller: Option<bool>,
    /// The extra address and where its listener stands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listen_extra: Option<ListenExtraView>,
    /// When it was attached.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attached_at: Option<Timestamp>,
    /// When it last changed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_at: Option<Timestamp>,
    /// Which token made the last change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub changed_by: Option<ActedBy>,
    /// Its revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<u64>,
}

impl AttachmentView {
    /// The view of `attachment` under `config`, with the extra listener's state as the server
    /// knows it (`None`: no server says; the listener is `closed`).
    pub fn of(
        config: &Config,
        attachment: Option<&Attachment>,
        listener: Option<&ListenerStatus>,
    ) -> Self {
        let policy = effective_policy(config, attachment);
        let Some(a) = attachment else {
            return Self {
                attached: false,
                policy,
                attachment_id: None,
                machine_id: None,
                controller: None,
                labels: None,
                controller_policy: None,
                telemetry_to_controller: None,
                listen_extra: None,
                attached_at: None,
                changed_at: None,
                changed_by: None,
                revision: None,
            };
        };
        let listen_extra = a.listen_extra.as_ref().map(|extra| {
            let status = listener.cloned().unwrap_or(ListenerStatus {
                state: ListenState::Closed,
                reason: None,
                tls_spki_sha256: None,
            });
            ListenExtraView {
                address: extra.address,
                port: extra.port,
                hostnames: extra.hostnames.clone(),
                state: status.state,
                reason: status.reason,
                tls_spki_sha256: status.tls_spki_sha256,
            }
        });
        Self {
            attached: true,
            policy,
            attachment_id: Some(a.attachment_id),
            machine_id: Some(a.machine_id),
            controller: Some(a.controller.clone()),
            labels: Some(a.labels.clone()),
            controller_policy: Some(a.policy.clone()),
            telemetry_to_controller: Some(a.telemetry_to_controller),
            listen_extra,
            attached_at: Some(a.attached_at),
            changed_at: Some(a.changed_at),
            changed_by: Some(a.changed_by),
            revision: Some(a.revision),
        }
    }
}

/// The answer of an attach (D-F19-7): the view, and the controller token unless it went to a
/// file. The only document besides [`ControllerToken`] that holds the token.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Attached {
    /// The attachment as it stands.
    pub attachment: AttachmentView,
    /// The controller token, shown this once. Absent when it was written to a file.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub controller_token: Option<String>,
}

/// The answer of a rotation (D-F19-7): the new controller token, shown this once.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ControllerToken {
    /// The new token; the old one ended with this answer.
    pub controller_token: String,
}

impl fmt::Debug for Attached {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Attached")
            .field("attachment", &self.attachment)
            .field(
                "controller_token",
                &self.controller_token.as_ref().map(|_| "[redacted]"),
            )
            .finish()
    }
}

impl fmt::Debug for ControllerToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ControllerToken([redacted])")
    }
}

// ── the checks ───────────────────────────────────────────────────────────────

/// Why an attachment request or change is refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AttachmentProblem {
    /// The controller's name is empty, too long or holds a control character.
    #[error("the controller's name must be 1 to {MAX_CONTROLLER_NAME} printable characters")]
    ControllerName,
    /// More labels than allowed.
    #[error("an attachment holds at most {MAX_LABELS} labels")]
    TooManyLabels,
    /// A label key outside its rule.
    #[error(
        "the label key `{0}` must be 1 to {MAX_LABEL_KEY} characters of a-z 0-9 . _ / -, \
         beginning and ending with a letter or a digit"
    )]
    LabelKey(String),
    /// A label value outside its rule.
    #[error("the value of the label `{0}` must be at most {MAX_LABEL_VALUE} printable characters")]
    LabelValue(String),
    /// The labels together are too large.
    #[error("the labels together must be at most {MAX_LABEL_BYTES} bytes")]
    LabelsTooLarge,
    /// A licence restriction the policy cannot list.
    #[error("`none` is not a restriction a policy lists: accept plain licences with `accept`")]
    Restriction,
    /// A change that names nothing.
    #[error(
        "a change names at least one of controller, labels, policy, telemetry_to_controller, listen_extra"
    )]
    EmptyChange,
    /// A field the body's closed type does not have.
    #[error("the field `{0}` is not part of the request")]
    UnknownField(String),
    /// A field whose value does not read as its type.
    #[error("the request does not read: {0}")]
    Body(String),
    /// The extra address, its port or a host name is refused (D-F19-22).
    #[error("{0}")]
    ExtraAddress(String),
}

impl AttachmentProblem {
    /// The reason the local API refuses it with: `EXTRA_ADDRESS_REFUSED` for the extra address,
    /// `BODY_INVALID` for the rest.
    pub const fn reason(&self) -> &'static str {
        match self {
            Self::ExtraAddress(_) => "EXTRA_ADDRESS_REFUSED",
            _ => "BODY_INVALID",
        }
    }
}

/// Checks a controller's name (D-F19-2).
pub fn check_controller(controller: &Controller) -> Result<(), AttachmentProblem> {
    let count = controller.name.chars().count();
    if count == 0 || count > MAX_CONTROLLER_NAME || controller.name.chars().any(char::is_control) {
        return Err(AttachmentProblem::ControllerName);
    }
    Ok(())
}

/// Checks labels against D-F19-3: at most 32; keys of `a-z 0-9 . _ / -` beginning and ending
/// with a letter or digit, 1 to 63 characters; values of at most 256 characters with no control
/// character; every key and value together at most 4 KiB.
pub fn check_labels(labels: &Labels) -> Result<(), AttachmentProblem> {
    if labels.len() > MAX_LABELS {
        return Err(AttachmentProblem::TooManyLabels);
    }
    let mut bytes = 0_usize;
    for (key, value) in labels {
        let edge =
            |c: Option<char>| c.is_some_and(|c| c.is_ascii_lowercase() || c.is_ascii_digit());
        let key_ok = (1..=MAX_LABEL_KEY).contains(&key.len())
            && key.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, '.' | '_' | '/' | '-')
            })
            && edge(key.chars().next())
            && edge(key.chars().next_back());
        if !key_ok {
            return Err(AttachmentProblem::LabelKey(key.clone()));
        }
        if value.chars().count() > MAX_LABEL_VALUE || value.chars().any(char::is_control) {
            return Err(AttachmentProblem::LabelValue(key.clone()));
        }
        bytes += key.len() + value.len();
    }
    if bytes > MAX_LABEL_BYTES {
        return Err(AttachmentProblem::LabelsTooLarge);
    }
    Ok(())
}

/// Checks the policy's parts: a restriction list never names `none`.
pub fn check_policy(policy: &ControllerPolicy) -> Result<(), AttachmentProblem> {
    if policy
        .licences
        .as_ref()
        .is_some_and(|l| l.restrictions.contains(&Restriction::None))
    {
        return Err(AttachmentProblem::Restriction);
    }
    Ok(())
}

/// Whether D-F19-22 accepts `address` for the extra listener: a private IPv4 address, the shared
/// range, an IPv6 unique local address, or a loopback address other than `127.0.0.1`.
pub fn extra_address_allowed(address: IpAddr) -> bool {
    match address {
        IpAddr::V4(v4) => {
            let [a, b, _, _] = v4.octets();
            if v4.is_unspecified() || v4 == std::net::Ipv4Addr::LOCALHOST {
                return false;
            }
            v4.is_loopback()
                || a == 10
                || (a == 172 && (16..=31).contains(&b))
                || (a == 192 && b == 168)
                || (a == 100 && (64..=127).contains(&b))
        }
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return extra_address_allowed(IpAddr::V4(v4));
            }
            !v6.is_unspecified() && (v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00)
        }
    }
}

/// Whether `name` is a lower-case DNS name: labels of `a-z 0-9 -`, 1 to 63 characters each, not
/// beginning or ending with `-`, 253 characters at most.
fn is_dns_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 253
        && name.split('.').all(|label| {
            (1..=63).contains(&label.len())
                && label
                    .chars()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

/// Checks the extra address of D-F19-22: the address, the port and the host names.
pub fn check_listen_extra(extra: &ListenExtra) -> Result<(), AttachmentProblem> {
    if !extra_address_allowed(extra.address) {
        return Err(AttachmentProblem::ExtraAddress(format!(
            "{} is not an address the extra listener may take: a private network's \
             (10/8, 172.16/12, 192.168/16, 100.64/10, fc00::/7) or a loopback address other \
             than 127.0.0.1",
            extra.address
        )));
    }
    if extra.port.is_some_and(|port| port < MIN_EXTRA_PORT) {
        return Err(AttachmentProblem::ExtraAddress(format!(
            "the extra listener's port must be {MIN_EXTRA_PORT} to 65535"
        )));
    }
    if extra.hostnames.len() > MAX_HOSTNAMES {
        return Err(AttachmentProblem::ExtraAddress(format!(
            "the extra listener answers to at most {MAX_HOSTNAMES} host names"
        )));
    }
    if let Some(name) = extra.hostnames.iter().find(|name| !is_dns_name(name)) {
        return Err(AttachmentProblem::ExtraAddress(format!(
            "`{name}` is not a lower-case DNS name"
        )));
    }
    Ok(())
}

impl AttachmentRequest {
    /// Every check of D-F19-2, D-F19-3 and D-F19-22.
    pub fn check(&self) -> Result<(), AttachmentProblem> {
        check_controller(&self.controller)?;
        check_labels(&self.labels)?;
        check_policy(&self.policy)?;
        self.listen_extra
            .as_ref()
            .map_or(Ok(()), check_listen_extra)
    }

    /// Reads a request body or document: closed at every level, then checked.
    pub fn read(value: Value) -> Result<Self, AttachmentProblem> {
        closed(&value, REQUEST_FIELDS)?;
        let request: Self =
            serde_json::from_value(value).map_err(|e| AttachmentProblem::Body(e.to_string()))?;
        request.check()?;
        Ok(request)
    }
}

impl AttachmentChange {
    /// Every check of the fields it names; a change naming nothing is refused.
    pub fn check(&self) -> Result<(), AttachmentProblem> {
        if self.is_empty() {
            return Err(AttachmentProblem::EmptyChange);
        }
        if let Some(controller) = &self.controller {
            check_controller(controller)?;
        }
        if let Some(labels) = &self.labels {
            check_labels(labels)?;
        }
        if let Some(Some(licences)) = self.policy.as_ref().and_then(|p| p.licences.as_ref())
            && licences.restrictions.contains(&Restriction::None)
        {
            return Err(AttachmentProblem::Restriction);
        }
        if let Some(Some(extra)) = &self.listen_extra {
            check_listen_extra(extra)?;
        }
        Ok(())
    }

    /// Reads a change body: closed at every level, then checked.
    pub fn read(value: Value) -> Result<Self, AttachmentProblem> {
        closed(&value, CHANGE_FIELDS)?;
        let change: Self =
            serde_json::from_value(value).map_err(|e| AttachmentProblem::Body(e.to_string()))?;
        change.check()?;
        Ok(change)
    }
}

/// The fields of each closed object of a request body: the object's path, and its fields.
type Fields = &'static [(&'static str, &'static [&'static str])];

const POLICY_FIELDS: &[&str] = &[
    "risky_steps",
    "reboot",
    "updates",
    "licences",
    "share_results",
];

const REQUEST_FIELDS: Fields = &[
    (
        "",
        &[
            "controller",
            "labels",
            "policy",
            "telemetry_to_controller",
            "listen_extra",
        ],
    ),
    ("controller", &["name"]),
    ("policy", POLICY_FIELDS),
    ("policy.licences", &["accept", "restrictions"]),
    ("listen_extra", &["address", "port", "hostnames"]),
];

const CHANGE_FIELDS: Fields = REQUEST_FIELDS;

/// Refuses a field that a closed object of the body does not have. The nested parts are kept
/// open where they are stored (a newer Fire may add one), so a request body is closed here.
fn closed(value: &Value, fields: Fields) -> Result<(), AttachmentProblem> {
    for (path, allowed) in fields {
        let mut at = Some(value);
        for step in path.split('.').filter(|step| !step.is_empty()) {
            at = at.and_then(|v| v.get(step));
        }
        if let Some(Value::Object(object)) = at
            && let Some(unknown) = object.keys().find(|key| !allowed.contains(&key.as_str()))
        {
            let name = if path.is_empty() {
                unknown.clone()
            } else {
                format!("{path}.{unknown}")
            };
            return Err(AttachmentProblem::UnknownField(name));
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn attachment(policy: ControllerPolicy) -> Attachment {
        let now = Timestamp::now();
        Attachment {
            schema_version: 1,
            attachment_id: AttachmentId::generate(),
            machine_id: MachineId::generate(),
            controller: Controller {
                name: "a controller".to_owned(),
            },
            labels: Labels::new(),
            policy,
            telemetry_to_controller: true,
            listen_extra: None,
            controller_token_sha256: "ab".repeat(32).parse().unwrap(),
            attached_at: now,
            changed_at: now,
            changed_by: ActedBy::Admin,
            revision: 1,
            extra: BTreeMap::new(),
        }
    }

    /// A-F19-1: every part is the attachment's when it states one and the settings' otherwise,
    /// each with its source; without an attachment it is the settings', unchanged.
    #[test]
    fn the_policy_in_force_takes_each_stated_part_and_the_settings_for_the_rest() {
        let mut config = Config::default();
        config.policy.risky_steps = RiskySteps::Ask;
        config.policy.reboot = RebootPolicy::Ask;
        config.updates.mode = UpdateMode::AutoPatch;
        config.sharing.results = true;

        let alone = effective_policy(&config, None);
        assert_eq!(alone.risky_steps, Effective::settings(RiskySteps::Ask));
        assert_eq!(alone.reboot, Effective::settings(RebootPolicy::Ask));
        assert_eq!(alone.updates, Effective::settings(UpdateMode::AutoPatch));
        assert_eq!(alone.licences, Effective::settings(LicencePolicy::none()));
        assert_eq!(alone.share_results, Effective::settings(true));

        // An attachment that states nothing changes nothing.
        let empty = attachment(ControllerPolicy::default());
        assert_eq!(effective_policy(&config, Some(&empty)), alone);

        let full = attachment(ControllerPolicy {
            risky_steps: Some(RiskySteps::Auto),
            reboot: Some(RebootPolicy::Delegate),
            updates: Some(UpdatesPolicy::Managed),
            licences: Some(LicencePolicy {
                accept: true,
                restrictions: vec![Restriction::NonCommercial],
            }),
            share_results: Some(false),
        });
        let held = effective_policy(&config, Some(&full));
        assert_eq!(held.risky_steps, Effective::attachment(RiskySteps::Auto));
        assert_eq!(held.reboot, Effective::attachment(RebootPolicy::Delegate));
        assert_eq!(held.updates, Effective::attachment(UpdateMode::Managed));
        assert!(held.licences.managed() && held.licences.value.accept);
        assert_eq!(held.share_results, Effective::attachment(false));

        // `updates: self` is the person's mode, from the settings.
        let own = attachment(ControllerPolicy {
            updates: Some(UpdatesPolicy::Person),
            ..ControllerPolicy::default()
        });
        assert_eq!(
            effective_policy(&config, Some(&own)).updates,
            Effective::settings(UpdateMode::AutoPatch)
        );

        // Detaching is the absence of the document: the person's settings were never written.
        assert_eq!(effective_policy(&config, None), alone);
        let as_json = serde_json::to_value(&held).unwrap();
        assert_eq!(
            as_json["updates"],
            json!({ "value": "managed", "source": "attachment" })
        );
        assert_eq!(
            as_json["reboot"],
            json!({ "value": "delegate", "source": "attachment" })
        );
    }

    fn at(text: &str) -> Timestamp {
        text.parse().unwrap()
    }

    fn line(op: AttachmentOp, when: &str, share_results: Option<bool>) -> AttachmentLogLine {
        AttachmentLogLine {
            at: at(when),
            op,
            by: ActedBy::Controller,
            attachment_id: AttachmentId::generate(),
            revision: 1,
            controller: Controller {
                name: "a controller".to_owned(),
            },
            labels: Labels::new(),
            policy: ControllerPolicy {
                share_results,
                ..ControllerPolicy::default()
            },
            telemetry_to_controller: true,
            listen_extra: None,
            extra: BTreeMap::new(),
        }
    }

    /// D-F19-25, D-F19-48: while attached the attachment decided the switch, from its
    /// `attached_at`; without one the person's own switch applies again — never with a backlog
    /// an attachment held off.
    #[test]
    fn the_sharing_in_force_is_decided_by_the_attachment_and_never_reaches_back() {
        let mut config = Config::default();
        config.sharing.results = true;
        config.sharing.shown_at = Some(at("2026-11-01T00:00:00.000Z"));
        config.sharing.decided_by = Some(DecidedBy::Setup);

        // Not attached, never attached: the person's switch, untouched.
        assert_eq!(effective_sharing(&config, None, &[]), config.sharing);

        // Attached, stating nothing: the person's switch, decided by the controller at attach.
        let mut held = attachment(ControllerPolicy::default());
        held.attached_at = at("2026-11-10T00:00:00.000Z");
        let attach = line(AttachmentOp::Attach, "2026-11-10T00:00:00.000Z", None);
        let open = effective_sharing(&config, Some(&held), std::slice::from_ref(&attach));
        assert!(open.results);
        assert_eq!(open.shown_at, Some(held.attached_at));
        assert_eq!(open.decided_by, Some(DecidedBy::Controller));
        assert_eq!(open.on_since, None);

        // The person never saw the switch: attaching decides it.
        let mut unseen = Config::default();
        unseen.sharing.shown_at = None;
        let decided = effective_sharing(&unseen, Some(&held), std::slice::from_ref(&attach));
        assert!(decided.results && decided.shown_at.is_some());
        assert_eq!(
            effective_sharing(&unseen, None, std::slice::from_ref(&attach)).shown_at,
            None
        );

        // Off by the attachment, then on again: only what was recorded from then on.
        held.policy.share_results = Some(false);
        let off = line(
            AttachmentOp::Attach,
            "2026-11-10T00:00:00.000Z",
            Some(false),
        );
        let closed = effective_sharing(&config, Some(&held), std::slice::from_ref(&off));
        assert!(!closed.results);
        held.policy.share_results = Some(true);
        let on = line(AttachmentOp::Change, "2026-11-12T00:00:00.000Z", Some(true));
        let reopened = effective_sharing(&config, Some(&held), &[off.clone(), on.clone()]);
        assert!(reopened.results);
        assert_eq!(reopened.on_since, Some(on.at));

        // Detached after an off period: the person's switch is back, from the detach on.
        let detach = line(
            AttachmentOp::Detach,
            "2026-11-14T00:00:00.000Z",
            Some(false),
        );
        let back = effective_sharing(&config, None, &[off, detach.clone()]);
        assert!(back.results);
        assert_eq!(back.shown_at, config.sharing.shown_at);
        assert_eq!(back.decided_by, Some(DecidedBy::Setup));
        assert_eq!(back.on_since, Some(detach.at));
        // A later `fire share on` of the person's counts from its own moment.
        config.sharing.on_since = Some(at("2026-11-15T00:00:00.000Z"));
        assert_eq!(
            effective_sharing(&config, None, &[on, detach]).on_since,
            config.sharing.on_since
        );
    }

    #[test]
    fn the_stored_document_keeps_what_it_does_not_know_and_the_request_refuses_it() {
        let mut value = serde_json::to_value(attachment(ControllerPolicy::default())).unwrap();
        value["added_later"] = json!({ "by": "a newer Fire" });
        value["policy"]["a_new_part"] = json!(true);
        let read: Attachment = serde_json::from_value(value.clone()).unwrap();
        assert!(read.extra.contains_key("added_later"));
        assert_eq!(
            serde_json::to_value(&read).unwrap()["added_later"],
            value["added_later"]
        );
        assert!(
            serde_json::to_value(&read)
                .unwrap()
                .get("controller_token")
                .is_none(),
            "the document holds the digest only"
        );

        let request = json!({ "controller": { "name": "c" }, "policy": { "risky_steps": "auto" } });
        assert!(AttachmentRequest::read(request.clone()).is_ok());
        for (path, broken) in [
            (
                "extra",
                json!({ "controller": { "name": "c" }, "extra": 1 }),
            ),
            (
                "controller.id",
                json!({ "controller": { "name": "c", "id": "x" } }),
            ),
            (
                "policy.mirror",
                json!({ "controller": { "name": "c" }, "policy": { "mirror": "x" } }),
            ),
            (
                "policy.licences.all",
                json!({ "controller": { "name": "c" }, "policy": { "licences": { "accept": true, "all": true } } }),
            ),
            (
                "listen_extra.public",
                json!({ "controller": { "name": "c" }, "listen_extra": { "address": "10.0.0.2", "public": true } }),
            ),
        ] {
            assert_eq!(
                AttachmentRequest::read(broken),
                Err(AttachmentProblem::UnknownField(path.to_owned())),
                "{path}"
            );
        }
    }

    /// A-F19-5, the half that needs no file: each limit of D-F19-3 is accepted, one past it is
    /// refused.
    #[test]
    fn labels_at_each_limit_pass_and_one_past_is_refused() {
        let key63 = format!("a{}z", "b".repeat(61));
        let at_limit: Labels = [(key63.clone(), "v".repeat(256))].into_iter().collect();
        assert_eq!(check_labels(&at_limit), Ok(()));
        let long_key: Labels = [(format!("{key63}c"), String::new())].into_iter().collect();
        assert!(matches!(
            check_labels(&long_key),
            Err(AttachmentProblem::LabelKey(_))
        ));
        let long_value: Labels = [("k".to_owned(), "v".repeat(257))].into_iter().collect();
        assert!(matches!(
            check_labels(&long_value),
            Err(AttachmentProblem::LabelValue(_))
        ));
        let control: Labels = [("k".to_owned(), "a\nb".to_owned())].into_iter().collect();
        assert!(matches!(
            check_labels(&control),
            Err(AttachmentProblem::LabelValue(_))
        ));
        for key in ["", "-a", "a-", "A", "a b", "a:b", ".a"] {
            let labels: Labels = [(key.to_owned(), String::new())].into_iter().collect();
            assert!(check_labels(&labels).is_err(), "{key:?}");
        }
        for key in ["a", "0", "site/rack-2", "pool_a.b"] {
            let labels: Labels = [(key.to_owned(), "x".to_owned())].into_iter().collect();
            assert_eq!(check_labels(&labels), Ok(()), "{key:?}");
        }
        let thirty_two: Labels = (0..32)
            .map(|i| (format!("k{i}"), "v".repeat(100)))
            .collect();
        assert_eq!(check_labels(&thirty_two), Ok(()));
        let thirty_three: Labels = (0..33).map(|i| (format!("k{i}"), String::new())).collect();
        assert_eq!(
            check_labels(&thirty_three),
            Err(AttachmentProblem::TooManyLabels)
        );
        // 4096 bytes together pass; one more does not.
        let mut exact: Labels = (0..16)
            .map(|i| (format!("k{i:02}"), "v".repeat(253)))
            .collect();
        assert_eq!(
            exact.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>(),
            4096
        );
        assert_eq!(check_labels(&exact), Ok(()));
        exact.insert("z".to_owned(), String::new());
        assert_eq!(check_labels(&exact), Err(AttachmentProblem::LabelsTooLarge));
    }

    #[test]
    fn a_controller_name_is_one_to_sixty_four_printable_characters() {
        let name = |name: &str| Controller {
            name: name.to_owned(),
        };
        assert_eq!(check_controller(&name("x")), Ok(()));
        assert_eq!(check_controller(&name(&"é".repeat(64))), Ok(()));
        for wrong in [String::new(), "x".repeat(65), "a\tb".to_owned()] {
            assert_eq!(
                check_controller(&name(&wrong)),
                Err(AttachmentProblem::ControllerName)
            );
        }
    }

    /// A-F19-17, the address half: every range of D-F19-22 passes; a public, a link-local and an
    /// unspecified address and `127.0.0.1` are refused.
    #[test]
    fn the_extra_address_is_private_or_another_loopback() {
        for ok in [
            "10.1.2.3",
            "172.16.0.1",
            "172.31.255.254",
            "192.168.1.10",
            "100.64.0.1",
            "100.127.255.1",
            "127.0.0.2",
            "fd12:3456::1",
            "fc00::1",
            "::1",
        ] {
            assert!(extra_address_allowed(ok.parse().unwrap()), "{ok}");
        }
        for refused in [
            "127.0.0.1",
            "0.0.0.0",
            "::",
            "8.8.8.8",
            "172.32.0.1",
            "100.128.0.1",
            "169.254.1.1",
            "fe80::1",
            "2001:db8::1",
            "::ffff:8.8.8.8",
        ] {
            assert!(
                !extra_address_allowed(refused.parse().unwrap()),
                "{refused}"
            );
        }
        let extra = |port: Option<u16>, hostnames: &[&str]| ListenExtra {
            address: "10.0.0.5".parse().unwrap(),
            port,
            hostnames: hostnames.iter().map(|h| (*h).to_owned()).collect(),
        };
        assert_eq!(
            check_listen_extra(&extra(Some(1024), &["node-a.example"])),
            Ok(())
        );
        assert!(check_listen_extra(&extra(Some(1023), &[])).is_err());
        assert!(check_listen_extra(&extra(None, &["Upper.example"])).is_err());
        assert!(check_listen_extra(&extra(None, &["a"; 9])).is_err());
        let problem = check_listen_extra(&ListenExtra {
            address: "8.8.8.8".parse().unwrap(),
            port: None,
            hostnames: Vec::new(),
        })
        .unwrap_err();
        assert_eq!(problem.reason(), "EXTRA_ADDRESS_REFUSED");
        assert_eq!(AttachmentProblem::ControllerName.reason(), "BODY_INVALID");
    }

    /// A-F19-6, the pure half: a part given replaces, `null` removes, absent leaves it.
    #[test]
    fn a_policy_change_replaces_removes_or_leaves_each_part() {
        let now = ControllerPolicy {
            risky_steps: Some(RiskySteps::Auto),
            reboot: Some(RebootPolicy::Delegate),
            ..ControllerPolicy::default()
        };
        let change: AttachmentChange = AttachmentChange::read(json!({
            "policy": { "risky_steps": null, "share_results": false }
        }))
        .unwrap();
        let after = change.policy.unwrap().applied_to(&now);
        assert_eq!(after.risky_steps, None);
        assert_eq!(after.reboot, Some(RebootPolicy::Delegate));
        assert_eq!(after.share_results, Some(false));

        let close = AttachmentChange::read(json!({ "listen_extra": null })).unwrap();
        assert_eq!(close.listen_extra, Some(None));
        assert_eq!(
            AttachmentChange::read(json!({})),
            Err(AttachmentProblem::EmptyChange)
        );
        assert_eq!(
            AttachmentChange::read(
                json!({ "policy": { "licences": { "accept": false, "restrictions": ["none"] } } })
            ),
            Err(AttachmentProblem::Restriction)
        );
    }

    #[test]
    fn a_token_is_in_no_debug_output() {
        let token = format!("{CONTROLLER_TOKEN_PREFIX}{}", "0".repeat(64));
        let rotated = ControllerToken {
            controller_token: token.clone(),
        };
        assert!(!format!("{rotated:?}").contains(&token));
        let attached = Attached {
            attachment: AttachmentView::of(&Config::default(), None, None),
            controller_token: Some(token.clone()),
        };
        assert!(!format!("{attached:?}").contains(&token));
    }

    #[test]
    fn the_view_holds_no_digest_and_says_attached_false_without_one() {
        let alone =
            serde_json::to_value(AttachmentView::of(&Config::default(), None, None)).unwrap();
        assert_eq!(alone["attached"], false);
        assert!(alone.get("controller").is_none());
        let a = attachment(ControllerPolicy::default());
        let view =
            serde_json::to_value(AttachmentView::of(&Config::default(), Some(&a), None)).unwrap();
        assert_eq!(view["attached"], true);
        assert_eq!(view["revision"], 1);
        assert!(
            !view
                .to_string()
                .contains(a.controller_token_sha256.as_str())
        );
    }

    #[test]
    fn a_licence_policy_allows_only_what_it_lists() {
        let listed = LicencePolicy {
            accept: true,
            restrictions: vec![Restriction::NonCommercial],
        };
        assert!(listed.allows(&[]));
        assert!(listed.allows(&[Restriction::None]));
        assert!(listed.allows(&[Restriction::NonCommercial]));
        assert!(!listed.allows(&[Restriction::NonCommercial, Restriction::Territorial]));
        assert!(!LicencePolicy::none().allows(&[Restriction::RevenueCapped]));
    }
}
