// SPDX-License-Identifier: Apache-2.0
//! The writing routes' bodies and the checks a write passes after the route (spec F12, D-F12-56,
//! D-F12-61, D-F12-63).
//!
//! Every body is a **closed type**: no unknown field, no missing one, every value a word of its
//! vocabulary or a match of its pattern. A body that does not read as its route's type is
//! refused with the route's own fixed sentence, which names nothing that was sent (T8).
//!
//! # The checks after the route, in order (D-F12-56, D-F12-73)
//!
//! | Order | Check | Past it |
//! |---|---|---|
//! | 9w | a `Content-Length` is stated, `0` where the route takes no body | `LENGTH_REQUIRED`, `BODY_TOO_LARGE` |
//! | 10w | the body arrives inside `body_deadline` | `REQUEST_TIMEOUT` |
//! | 11w | `Content-Type` is `application/json` (at most `; charset=utf-8`), or absent with no body | `MEDIA_TYPE_NOT_ALLOWED` |
//! | 12w | a browser's request says `Sec-Fetch-Site: same-origin` | `ORIGIN_NOT_ALLOWED` |
//! | — | a route that creates something has one good `Idempotency-Key` | `IDEMPOTENCY_KEY_REQUIRED`, `…_INVALID` |
//! | 13w | the body reads as the route's closed type | `BODY_INVALID` |
//!
//! Only after the last does the `Host` receive anything.

use std::borrow::Cow;
use std::net::TcpStream;

use fire_brain::BrainKind;
use fire_types::kb::{ConsentFlag, Sha256Hex, Slot};
use fire_types::{Intent, KeyId, RunId, SafetyClass};
use schemars::{JsonSchema, Schema, SchemaGenerator, json_schema};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};

use crate::data::{NoBody, read_body};
use crate::error::{ApiError, Reason};
use crate::host::{Command, Reboot, RunPlan};
use crate::http::request::Request;

/// A string held to a pattern: read only when it matches, described with that pattern.
macro_rules! pattern_string {
    ($(#[$meta:meta])* $name:ident, $pattern:literal, $check:expr) => {
        $(#[$meta])*
        #[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
        pub struct $name(String);

        impl $name {
            /// The value as text.
            pub fn as_str(&self) -> &str {
                &self.0
            }

            /// The value, if `text` matches the pattern.
            pub fn new(text: &str) -> Option<Self> {
                let check: fn(&str) -> bool = $check;
                check(text).then(|| Self(text.to_owned()))
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(&self.0)
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_str(&self.0)
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                let text = Cow::<'de, str>::deserialize(deserializer)?;
                // The error names nothing that was sent: it is never shown in any case.
                Self::new(&text).ok_or_else(|| serde::de::Error::custom("no match"))
            }
        }

        impl JsonSchema for $name {
            fn schema_name() -> Cow<'static, str> {
                Cow::Borrowed(stringify!($name))
            }

            fn json_schema(_: &mut SchemaGenerator) -> Schema {
                json_schema!({ "type": "string", "pattern": $pattern })
            }
        }
    };
}

/// A model's id, or `owner/name` with an optional `:<label>`: each part of the characters a
/// model's id may have.
fn model_asked(text: &str) -> bool {
    let part = |text: &str, most: usize| slug(text, most, b"._-", true);
    let (head, label) = match text.split_once(':') {
        Some((head, label)) => (head, Some(label)),
        None => (text, None),
    };
    label.is_none_or(|label| part(label, 64))
        && match head.split_once('/') {
            Some((owner, name)) => part(owner, 128) && part(name, 128),
            None => part(head, 128),
        }
}

fn slug(text: &str, most: usize, extra: &[u8], upper: bool) -> bool {
    !text.is_empty()
        && text.len() <= most
        && text.bytes().all(|b| {
            b.is_ascii_lowercase()
                || b.is_ascii_digit()
                || (upper && b.is_ascii_uppercase())
                || extra.contains(&b)
        })
}

pattern_string!(
    /// A model, by the knowledge base's id: what `--model` takes.
    ModelName,
    "^[A-Za-z0-9._-]{1,128}$",
    |text| slug(text, 128, b"._-", true)
);
pattern_string!(
    /// A model as a run is asked for it (spec F09, D-F09-142; F12, D-F12-144): a model's id, or
    /// a hub repository written `owner/name`, with `:<label>` after it for one build.
    ModelAsked,
    "^[A-Za-z0-9._-]{1,128}(/[A-Za-z0-9._-]{1,128})?(:[A-Za-z0-9._-]{1,64})?$",
    model_asked
);
pattern_string!(
    /// A licence class of the release, by its word: what `--licence-use` takes (spec F05,
    /// D-F05-43).
    LicenceClassWord,
    "^[a-z0-9-]{1,48}$",
    |text| slug(text, 48, b"-", false)
);
pattern_string!(
    /// A brain, by the knowledge base's id.
    BrainId,
    "^[A-Za-z0-9._-]{1,128}$",
    |text| slug(text, 128, b"._-", true)
);
pattern_string!(
    /// A workload, by the id the release gives it: what `--workload` takes.
    WorkloadSlug,
    "^[a-z0-9-]{1,48}$",
    |text| slug(text, 48, b"-", false)
);
pattern_string!(
    /// A device of the saved profile, by Fire's stable id: what `--device` takes (D-F12-80).
    DeviceRef,
    "^[a-z0-9:.#-]{1,128}$",
    |text| slug(text, 128, b":.#-", false)
);
pattern_string!(
    /// A data-plane key's name: 1 to 64 characters, none a control character (spec F11).
    KeyName,
    "^[^\\x00-\\x1F\\x7F]{1,64}$",
    |text| {
        let count = text.chars().count();
        (1..=64).contains(&count) && !text.chars().any(char::is_control)
    }
);

pattern_string!(
    /// A question card, as a run's journal names it: a prepared question's id, `free` or `pick`.
    QuestionName,
    "^[A-Za-z0-9._:-]{1,128}$",
    |text| slug(text, 128, b"._:-", true)
);
pattern_string!(
    /// An option a question card offers: 1 to 256 characters, none a control character.
    OptionText,
    "^[^\\x00-\\x1F\\x7F]{1,256}$",
    |text| {
        let count = text.chars().count();
        (1..=256).contains(&count) && !text.chars().any(char::is_control)
    }
);

/// The kind of run a request may create. One, in M5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum RunRequestKind {
    /// Set the machine up.
    Setup,
}

/// The highest class a run may be granted at: `--max-class`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub enum MaxClass {
    /// Up to a reversible change outside Fire's root but inside the person's profile.
    S2,
    /// Up to a change that needs elevation: drivers, system packages, system services.
    S3,
    /// Up to a disruptive change: a restart, a sign-out.
    S4,
}

impl MaxClass {
    /// The class.
    pub const fn class(self) -> SafetyClass {
        match self {
            Self::S2 => SafetyClass::S2,
            Self::S3 => SafetyClass::S3,
            Self::S4 => SafetyClass::S4,
        }
    }
}

/// The body of `POST /fire/v1/brain/selection`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BrainChoice {
    /// Which of the four kinds.
    pub kind: BrainKind,
    /// The knowledge base's id of the brain, where it has one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<BrainId>,
}

/// The body of `POST /fire/v1/runs`: the command line's flags of `fire plan` and `fire setup`,
/// and no more (D-F12-63). `slots` joined with the command line's `--slots` (spec F09,
/// D-F09-94; F12, D-F12-58).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RunRequest {
    /// The kind of run: `setup`.
    pub kind: RunRequestKind,
    /// What the person wants from the machine.
    pub intent: Intent,
    /// What the model is for. Absent: the release's default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workload: Option<WorkloadSlug>,
    /// A model the person picked: a model's id, or a hub repository as `owner/name`
    /// (`owner/name:<label>` for one build), looked up as `fire plan --model` looks it up — a
    /// curated model's repository first, then the release's model candidates (spec F09,
    /// D-F09-142). A name in neither is `MODEL_NOT_IN_CATALOG`; a release whose candidates are
    /// not on this machine is `kb_not_synced` with the reason `CANDIDATES_NOT_FETCHED`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<ModelAsked>,
    /// Whether the review also lists the models nobody here has run that were named on this
    /// machine, after every curated one (spec F09, D-F09-142). It chooses none of them: only
    /// `model` does. Absent: `false`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub untested: bool,
    /// The models the person picked for the slots other than text, by the slot's word (spec
    /// F09, D-F09-146): each a model's id or a curated model's repository, of that slot. The
    /// text slot's is `model`, and is not named here too. Absent: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub models: Option<std::collections::BTreeMap<Slot, ModelAsked>>,
    /// The licence classes that are off by default this run switches on, by the release's
    /// words, as `fire plan --licence-use` takes them (spec F05, D-F05-43; F12, D-F12-144): for
    /// this run and no other, added to an operator's policy. A word that is no such class of the
    /// release, or an empty list, is `BODY_INVALID`. Absent: none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub licence_use: Option<Vec<LicenceClassWord>>,
    /// The highest class the run may be granted at. Absent: S2.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_class: Option<MaxClass>,
    /// The device the plan is pinned to (D-F12-80). Absent: the knowledge base's best one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceRef>,
    /// The slots to plan, by the knowledge base's words, in order, each once (spec F09,
    /// D-F09-94). Absent: `text`, as every run before there could be several. A word that is
    /// no slot, an empty list or a slot named twice is `BODY_INVALID`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub slots: Option<Vec<fire_types::kb::Slot>>,
}

/// The body of `POST /fire/v1/runs/{run_id}/picks`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PickRequest {
    /// The slot.
    pub slot: Slot,
    /// The model, by the knowledge base's id.
    pub model: ModelName,
}

/// The body of `POST /fire/v1/runs/{run_id}/answers`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AnswerRequest {
    /// The card the run waits on, as the run names it.
    pub question: QuestionName,
    /// The option chosen.
    pub option: OptionText,
}

/// The body of `POST /fire/v1/runs/{run_id}/approval`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ApprovalRequest {
    /// The digest of the action list the page was shown: the review's `plan.actions_sha256`.
    pub actions_sha256: Sha256Hex,
    /// The consents the person gave. An empty list is stated.
    pub consent: Vec<ConsentFlag>,
    /// Whether a restart the run needs is asked for now. Absent: `later`.
    #[serde(default)]
    pub reboot: Reboot,
}

/// The body of `POST /fire/v1/runs/{run_id}/undo`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UndoRequest {
    /// Whether the model files the run fetched are removed too: `fire undo --models`.
    pub models: bool,
}

/// The body of `POST /fire/v1/update/apply` (spec F17, D-F17-46).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateApplyRequest {
    /// The sequence of the release the person was shown; another newest one is refused.
    pub sequence: u64,
    /// Apply a release that changes the state root's layout (`fire update --allow-layout`).
    #[serde(default)]
    pub allow_layout: bool,
    /// Apply a release that is not newer (`fire update --downgrade`).
    #[serde(default)]
    pub downgrade: bool,
}

/// The body of `POST /fire/v1/update/channel`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateChannelRequest {
    /// The channel to follow.
    pub channel: fire_types::Channel,
}

/// The body of `POST /fire/v1/update/commit`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct UpdateCommitRequest {
    /// The sequence on probation.
    pub sequence: u64,
}

/// The body of `POST /fire/v1/keys`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyRequest {
    /// The key's name.
    pub name: KeyName,
}

/// The path's parameters, as the route table found them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct Params {
    pub(crate) run_id: Option<RunId>,
    pub(crate) key_id: Option<KeyId>,
    /// A model, by the knowledge base's id (D-F12-102).
    pub(crate) model: Option<ModelName>,
    /// An engine instance (spec F14, `AR-F12-F14-4`).
    pub(crate) service_id: Option<fire_types::ServiceId>,
}

/// What a writer is handed once every check has passed.
pub(crate) struct Asked<'a> {
    pub(crate) params: Params,
    pub(crate) body: &'a [u8],
    pub(crate) idempotency_key: Option<&'a str>,
    /// Which token holder asked: the admin token's or the controller's (spec F19, D-F19-40).
    /// `None`: a session.
    pub(crate) by: Option<fire_types::ActedBy>,
}

/// What a writing route answers with.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answers {
    /// The run's record, as stored.
    Run,
    /// An `Operation`.
    Operation,
    /// The brain as stored.
    Brain,
    /// The sign-out.
    SignedOut,
    /// A new key, once.
    Key,
    /// A key as listed.
    KeyRow,
    /// The residency manager's view (D-F12-102).
    Residency,
    /// The settings document (spec F14, `AR-F12-F14-8`).
    Settings,
    /// The update document (spec F17, D-F17-46).
    Update,
    /// The sharing switch (spec F18).
    Sharing,
    /// The view and the controller token, once (spec F19, D-F19-7).
    Attached,
    /// The attachment's public view (spec F19, D-F19-8).
    Attachment,
    /// The new controller token, once.
    ControllerToken,
}

/// The body a writing route takes.
pub(crate) struct BodyOf {
    /// Its closed type's schema.
    pub(crate) schema: fn(&mut SchemaGenerator) -> Schema,
    /// The one sentence of a `BODY_INVALID` refusal on this route.
    pub(crate) sentence: &'static str,
}

/// One writing route: what it takes, the one command it makes, and what it answers.
pub(crate) struct Writer {
    /// Its body; `None` for a route that takes none.
    pub(crate) body: Option<BodyOf>,
    /// Whether it needs an `Idempotency-Key` (D-F12-61).
    pub(crate) keyed: bool,
    /// The command, from what passed the checks.
    pub(crate) command: fn(&Asked<'_>) -> Result<Command, ApiError>,
    /// What it answers with.
    pub(crate) answers: Answers,
}

fn schema_of<T: JsonSchema>(generator: &mut SchemaGenerator) -> Schema {
    generator.subschema_for::<T>()
}

const fn body<T: JsonSchema>(sentence: &'static str) -> BodyOf {
    BodyOf {
        schema: schema_of::<T>,
        sentence,
    }
}

/// Reads a body as `T`, or refuses with the route's own sentence.
fn read<T: DeserializeOwned>(asked: &Asked<'_>, sentence: &'static str) -> Result<T, ApiError> {
    // One leading UTF-8 byte order mark is no part of the JSON text (D-F12-94).
    serde_json::from_slice(fire_router::without_byte_order_mark(asked.body))
        .map_err(|_| ApiError::refused(Reason::BodyInvalid).with_message(sentence))
}

/// The run the path names. The table gives one with every path that has a place for it.
fn run_id(asked: &Asked<'_>) -> Result<RunId, ApiError> {
    asked.params.run_id.ok_or_else(ApiError::failed)
}

/// The caller's key. The checks before gave one to every keyed route.
fn idempotency_key(asked: &Asked<'_>) -> Result<String, ApiError> {
    asked
        .idempotency_key
        .map(str::to_owned)
        .ok_or_else(ApiError::failed)
}

const BRAIN_BODY: &str = "the body of this path is `{\"kind\": \"local\" | \"ever\" | \"byok\" | \
                          \"none\", \"id\"?: \"<brain id>\"}` and nothing else";
const RUN_BODY: &str = "the body of this path is `{\"kind\": \"setup\", \"intent\": \"<intent>\", \
                        \"workload\"?, \"model\"?: \"<model id>\" | \"<owner>/<name>[:<label>]\", \
                        \"untested\"?: true | false, \"models\"?: {\"<slot>\": \"<model>\"} for slots \
                        other than text and in \"slots\", \"licence_use\"?: [\"<licence class>\", …], \
                        \"max_class\"?: \"S2\" | \"S3\" | \"S4\", \
                        \"device\"?, \"slots\"?: [\"<slot>\", …] each once}` and nothing else";
const PICK_BODY: &str =
    "the body of this path is `{\"slot\": \"<slot>\", \"model\": \"<model id>\"}` and nothing else";
const APPROVAL_BODY: &str = "the body of this path is `{\"actions_sha256\": \"<64 hexadecimal \
                             characters>\", \"consent\": [<consent flag>, …], \"reboot\"?: \
                             \"later\" | \"now\"}` and nothing else";
const ANSWER_BODY: &str = "the body of this path is `{\"question\": \"<the card's name>\", \
                           \"option\": \"<an option it offers>\"}` and nothing else";
const UNDO_BODY: &str = "the body of this path is `{\"models\": true | false}` and nothing else";
const KEY_BODY: &str = "the body of this path is `{\"name\": \"<1 to 64 characters, none a \
                        control character>\"}` and nothing else";

// ── the attachment (spec F19, D-F19-7) ───────────────────────────────────────

/// Who made a writing request that records it (spec F19, D-F19-40). The checks before gave one
/// to every route that takes only a token's holder.
fn holder(asked: &Asked<'_>) -> Result<fire_types::ActedBy, ApiError> {
    asked.by.ok_or_else(ApiError::unauthorised)
}

/// A body read as a JSON value, for a request type that is closed at every level.
fn value_of(asked: &Asked<'_>, sentence: &'static str) -> Result<serde_json::Value, ApiError> {
    read(asked, sentence)
}

/// An attachment request or change that does not hold: `BODY_INVALID`, or
/// `EXTRA_ADDRESS_REFUSED` for the extra address (D-F19-7).
fn attachment_refused(problem: &fire_types::attachment::AttachmentProblem) -> ApiError {
    let reason = match problem {
        fire_types::attachment::AttachmentProblem::ExtraAddress(_) => Reason::ExtraAddressRefused,
        _ => Reason::BodyInvalid,
    };
    ApiError::refused(reason).with_message(problem.to_string())
}

const ATTACH_BODY: &str = "the body of this path is an attachment request: `{\"controller\": \
                           {\"name\": \"<1 to 64 characters>\"}, \"labels\"?, \"policy\"?, \
                           \"telemetry_to_controller\"?, \"listen_extra\"?}` and nothing else";
const CHANGE_BODY: &str = "the body of this path is an attachment change: at least one of \
                           `controller`, `labels`, `policy`, `telemetry_to_controller`, \
                           `listen_extra`, and nothing else";

/// `POST /fire/v1/attachment`.
pub(crate) const ATTACH: Writer = Writer {
    body: Some(body::<fire_types::AttachmentRequest>(ATTACH_BODY)),
    keyed: true,
    command: |asked| {
        let request = fire_types::AttachmentRequest::read(value_of(asked, ATTACH_BODY)?)
            .map_err(|problem| attachment_refused(&problem))?;
        Ok(Command::Attach {
            request: Box::new(request),
            idempotency_key: idempotency_key(asked)?,
            by: holder(asked)?,
        })
    },
    answers: Answers::Attached,
};

/// `POST /fire/v1/attachment/change`.
pub(crate) const CHANGE_ATTACHMENT: Writer = Writer {
    body: Some(body::<fire_types::AttachmentChange>(CHANGE_BODY)),
    keyed: false,
    command: |asked| {
        let change = fire_types::AttachmentChange::read(value_of(asked, CHANGE_BODY)?)
            .map_err(|problem| attachment_refused(&problem))?;
        Ok(Command::ChangeAttachment {
            change: Box::new(change),
            by: holder(asked)?,
        })
    },
    answers: Answers::Attachment,
};

/// `POST /fire/v1/attachment/controller-token`.
pub(crate) const ROTATE_CONTROLLER_TOKEN: Writer = Writer {
    body: None,
    keyed: true,
    command: |asked| {
        Ok(Command::RotateControllerToken {
            idempotency_key: idempotency_key(asked)?,
            by: holder(asked)?,
        })
    },
    answers: Answers::ControllerToken,
};

/// `POST /fire/v1/attachment/detach`.
pub(crate) const DETACH: Writer = Writer {
    body: None,
    keyed: false,
    command: |asked| Ok(Command::Detach { by: holder(asked)? }),
    answers: Answers::Attachment,
};

/// `POST /fire/v1/kb/sync`.
pub(crate) const KB_SYNC: Writer = Writer {
    body: None,
    keyed: false,
    command: |_| Ok(Command::KbSync),
    answers: Answers::Operation,
};

/// `POST /fire/v1/kb/candidates` (spec F12, D-F12-145).
pub(crate) const KB_CANDIDATES: Writer = Writer {
    body: None,
    keyed: false,
    command: |_| Ok(Command::KbCandidates),
    answers: Answers::Operation,
};

/// `POST /fire/v1/machine/profile`.
pub(crate) const PROFILE_SAVE: Writer = Writer {
    body: None,
    keyed: false,
    command: |_| Ok(Command::SaveProfile),
    answers: Answers::Operation,
};

/// `POST /fire/v1/brain/selection`.
pub(crate) const BRAIN_SELECT: Writer = Writer {
    body: Some(body::<BrainChoice>(BRAIN_BODY)),
    keyed: false,
    command: |asked| {
        let choice: BrainChoice = read(asked, BRAIN_BODY)?;
        Ok(Command::SelectBrain {
            kind: choice.kind,
            id: choice.id,
        })
    },
    answers: Answers::Brain,
};

/// `POST /fire/v1/auth/device`.
pub(crate) const SIGN_IN: Writer = Writer {
    body: None,
    keyed: false,
    command: |_| Ok(Command::SignIn),
    answers: Answers::Operation,
};

/// `POST /fire/v1/auth/sign-out`.
pub(crate) const SIGN_OUT: Writer = Writer {
    body: None,
    keyed: false,
    command: |_| Ok(Command::SignOut),
    answers: Answers::SignedOut,
};

/// `POST /fire/v1/runs`.
pub(crate) const CREATE_RUN: Writer = Writer {
    body: Some(body::<RunRequest>(RUN_BODY)),
    keyed: true,
    command: |asked| {
        let request: RunRequest = read(asked, RUN_BODY)?;
        // `--slots`'s rule (D-F09-94): at least one, each once.
        if let Some(slots) = &request.slots {
            let named_twice = slots
                .iter()
                .enumerate()
                .any(|(at, slot)| slots[..at].contains(slot));
            if slots.is_empty() || named_twice {
                return Err(ApiError::refused(Reason::BodyInvalid).with_message(RUN_BODY));
            }
        }
        // The other slots' models (D-F09-146): not the text slot's again, and only slots the run
        // plans.
        if let Some(models) = &request.models {
            let planned = request.slots.as_deref().unwrap_or(&[Slot::Text]);
            if models
                .keys()
                .any(|slot| *slot == Slot::Text || !planned.contains(slot))
            {
                return Err(ApiError::refused(Reason::BodyInvalid).with_message(RUN_BODY));
            }
        }
        if request.licence_use.as_ref().is_some_and(Vec::is_empty) {
            return Err(ApiError::refused(Reason::BodyInvalid).with_message(RUN_BODY));
        }
        let request_sha256 = digest_of(&request)?;
        Ok(Command::CreateRun {
            request: RunPlan {
                intent: request.intent,
                workload: request.workload,
                model: request.model,
                models: request.models.unwrap_or_default().into_iter().collect(),
                untested: request.untested,
                licence_use: request.licence_use.unwrap_or_default(),
                max_class: request.max_class.map(MaxClass::class),
                device: request.device,
                slots: request.slots,
            },
            idempotency_key: idempotency_key(asked)?,
            request_sha256,
        })
    },
    answers: Answers::Run,
};

/// `POST /fire/v1/runs/{run_id}/picks`.
pub(crate) const PICK: Writer = Writer {
    body: Some(body::<PickRequest>(PICK_BODY)),
    keyed: false,
    command: |asked| {
        let pick: PickRequest = read(asked, PICK_BODY)?;
        Ok(Command::Pick {
            run_id: run_id(asked)?,
            slot: pick.slot,
            model: pick.model,
        })
    },
    answers: Answers::Run,
};

/// `POST /fire/v1/runs/{run_id}/answers`.
pub(crate) const ANSWER: Writer = Writer {
    body: Some(body::<AnswerRequest>(ANSWER_BODY)),
    keyed: false,
    command: |asked| {
        let answer: AnswerRequest = read(asked, ANSWER_BODY)?;
        Ok(Command::Answer {
            run_id: run_id(asked)?,
            question: answer.question,
            option: answer.option,
        })
    },
    answers: Answers::Run,
};

/// `POST /fire/v1/runs/{run_id}/approval`.
pub(crate) const APPROVE: Writer = Writer {
    body: Some(body::<ApprovalRequest>(APPROVAL_BODY)),
    keyed: false,
    command: |asked| {
        let approval: ApprovalRequest = read(asked, APPROVAL_BODY)?;
        let mut consent = approval.consent;
        consent.sort_unstable_by_key(|flag| flag.as_str());
        consent.dedup();
        Ok(Command::Approve {
            run_id: run_id(asked)?,
            actions_sha256: approval.actions_sha256,
            consent,
            reboot: approval.reboot,
        })
    },
    answers: Answers::Run,
};

/// `POST /fire/v1/runs/{run_id}/cancel`.
pub(crate) const CANCEL: Writer = Writer {
    body: None,
    keyed: false,
    command: |asked| {
        Ok(Command::Cancel {
            run_id: run_id(asked)?,
        })
    },
    answers: Answers::Run,
};

/// `POST /fire/v1/runs/{run_id}/resume`.
pub(crate) const RESUME: Writer = Writer {
    body: None,
    keyed: false,
    command: |asked| {
        Ok(Command::Resume {
            run_id: run_id(asked)?,
        })
    },
    answers: Answers::Run,
};

/// `POST /fire/v1/runs/{run_id}/restart`.
pub(crate) const RESTART: Writer = Writer {
    body: None,
    keyed: false,
    command: |asked| {
        Ok(Command::Restart {
            run_id: run_id(asked)?,
        })
    },
    answers: Answers::Run,
};

/// `POST /fire/v1/runs/{run_id}/undo`.
pub(crate) const UNDO: Writer = Writer {
    body: Some(body::<UndoRequest>(UNDO_BODY)),
    keyed: false,
    command: |asked| {
        let undo: UndoRequest = read(asked, UNDO_BODY)?;
        Ok(Command::Undo {
            run_id: run_id(asked)?,
            models: undo.models,
        })
    },
    answers: Answers::Operation,
};

/// The sentences of the update routes' refusals.
const UPDATE_APPLY_BODY: &str = "the body is `{ \"sequence\": n }`, with `allow_layout` and `downgrade` as \
                                 true or false when they are given";
const UPDATE_CHANNEL_BODY: &str = "the body is `{ \"channel\": \"stable\" | \"beta\" | \"edge\" }`";
const UPDATE_COMMIT_BODY: &str = "the body is `{ \"sequence\": n }`";

/// `POST /fire/v1/update/check`.
pub(crate) const UPDATE_CHECK: Writer = Writer {
    body: None,
    keyed: false,
    command: |_| Ok(Command::UpdateCheck),
    answers: Answers::Operation,
};

/// `POST /fire/v1/update/apply`.
pub(crate) const UPDATE_APPLY: Writer = Writer {
    body: Some(body::<UpdateApplyRequest>(UPDATE_APPLY_BODY)),
    keyed: false,
    command: |asked| {
        let apply: UpdateApplyRequest = read(asked, UPDATE_APPLY_BODY)?;
        Ok(Command::UpdateApply {
            sequence: apply.sequence,
            allow_layout: apply.allow_layout,
            downgrade: apply.downgrade,
        })
    },
    answers: Answers::Operation,
};

/// `POST /fire/v1/update/channel`.
pub(crate) const UPDATE_CHANNEL: Writer = Writer {
    body: Some(body::<UpdateChannelRequest>(UPDATE_CHANNEL_BODY)),
    keyed: false,
    command: |asked| {
        let channel: UpdateChannelRequest = read(asked, UPDATE_CHANNEL_BODY)?;
        Ok(Command::UpdateChannel {
            channel: channel.channel,
        })
    },
    answers: Answers::Update,
};

/// `POST /fire/v1/update/commit`.
pub(crate) const UPDATE_COMMIT: Writer = Writer {
    body: Some(body::<UpdateCommitRequest>(UPDATE_COMMIT_BODY)),
    keyed: false,
    command: |asked| {
        let commit: UpdateCommitRequest = read(asked, UPDATE_COMMIT_BODY)?;
        Ok(Command::UpdateCommit {
            sequence: commit.sequence,
        })
    },
    answers: Answers::Update,
};

/// `POST /fire/v1/keys`.
pub(crate) const CREATE_KEY: Writer = Writer {
    body: Some(body::<KeyRequest>(KEY_BODY)),
    keyed: true,
    command: |asked| {
        let key: KeyRequest = read(asked, KEY_BODY)?;
        Ok(Command::CreateKey {
            name: key.name,
            idempotency_key: idempotency_key(asked)?,
            by: asked.by,
        })
    },
    answers: Answers::Key,
};

/// `POST /fire/v1/keys/{key_id}/revoke`.
pub(crate) const REVOKE_KEY: Writer = Writer {
    body: None,
    keyed: false,
    command: |asked| {
        Ok(Command::RevokeKey {
            key_id: asked.params.key_id.ok_or_else(ApiError::failed)?,
        })
    },
    answers: Answers::KeyRow,
};

/// The model the path names. The table gives one with every path that has a place for it.
fn model(asked: &Asked<'_>) -> Result<ModelName, ApiError> {
    asked.params.model.clone().ok_or_else(ApiError::failed)
}

/// The engine instance the path names. The table gives one with every path that has a place
/// for one.
fn service_id(asked: &Asked<'_>) -> Result<fire_types::ServiceId, ApiError> {
    asked.params.service_id.ok_or_else(ApiError::failed)
}

const SETTINGS_BODY: &str = "the body of this path names at least one of `keyless_loopback` (true or false) and `updates_mode` (`ask`, `auto_patch` or `managed`), and nothing else";

/// `POST /fire/v1/settings` (spec F14, `AR-F12-F14-8`): one or more settings, by name.
pub(crate) const SETTINGS: Writer = Writer {
    body: Some(body::<crate::documents::SettingsChange>(SETTINGS_BODY)),
    keyed: false,
    command: |asked| {
        let change: crate::documents::SettingsChange = read(asked, SETTINGS_BODY)?;
        if change.keyless_loopback.is_none() && change.updates_mode.is_none() {
            return Err(ApiError::refused(Reason::BodyInvalid).with_message(SETTINGS_BODY));
        }
        Ok(Command::ChangeSettings(change))
    },
    answers: Answers::Settings,
};

/// `POST /fire/v1/services/{service_id}/start` (spec F14, `AR-F12-F14-4`): its model loaded.
pub(crate) const START_SERVICE: Writer = Writer {
    body: None,
    keyed: false,
    command: |asked| {
        Ok(Command::StartService {
            service_id: service_id(asked)?,
        })
    },
    answers: Answers::Residency,
};

/// `POST /fire/v1/services/{service_id}/stop` (spec F14, `AR-F12-F14-4`): its model unloaded.
pub(crate) const STOP_SERVICE: Writer = Writer {
    body: None,
    keyed: false,
    command: |asked| {
        Ok(Command::StopService {
            service_id: service_id(asked)?,
        })
    },
    answers: Answers::Residency,
};

/// `POST /fire/v1/services/{service_id}/restart` (spec F14, `AR-F12-F14-4`).
pub(crate) const RESTART_SERVICE: Writer = Writer {
    body: None,
    keyed: false,
    command: |asked| {
        Ok(Command::RestartService {
            service_id: service_id(asked)?,
        })
    },
    answers: Answers::Residency,
};

/// `POST /fire/v1/models/{model}/load` (D-F12-102).
pub(crate) const LOAD_MODEL: Writer = Writer {
    body: None,
    keyed: false,
    command: |asked| {
        Ok(Command::LoadModel {
            model: model(asked)?,
        })
    },
    answers: Answers::Residency,
};

/// `POST /fire/v1/models/{model}/unload` (D-F12-102).
pub(crate) const UNLOAD_MODEL: Writer = Writer {
    body: None,
    keyed: false,
    command: |asked| {
        Ok(Command::UnloadModel {
            model: model(asked)?,
        })
    },
    answers: Answers::Residency,
};

/// The body of `POST /fire/v1/sharing`: on or off (spec F18, D-F18-16).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SharingSwitch {
    /// Whether anonymous benchmark results are shared.
    pub results: bool,
}

const SHARING_BODY: &str = "the body must be {\"results\": true} or {\"results\": false}";

/// `POST /fire/v1/sharing`.
pub(crate) const SET_SHARING: Writer = Writer {
    body: Some(body::<SharingSwitch>(SHARING_BODY)),
    keyed: false,
    command: |asked| {
        let switch: SharingSwitch = read(asked, SHARING_BODY)?;
        Ok(Command::SetSharing {
            results: switch.results,
        })
    },
    answers: Answers::Sharing,
};

/// `POST /fire/v1/sharing/send`.
pub(crate) const SEND_SHARES: Writer = Writer {
    body: None,
    keyed: false,
    command: |_| Ok(Command::SendShares),
    answers: Answers::Operation,
};

/// The SHA-256 of a request's canonical JSON: its keys sorted, no space between tokens, every
/// value as this build writes it — so two spellings of one request have one digest (D-F12-61).
pub fn digest_of(value: &impl Serialize) -> Result<Sha256Hex, ApiError> {
    let value = serde_json::to_value(value).map_err(|_| ApiError::failed())?;
    let text = crate::openapi::canonical(&value);
    let digest = Sha256::digest(text.as_bytes());
    let mut hex = String::with_capacity(64);
    for byte in digest {
        hex.push(char::from(HEX[usize::from(byte >> 4)]));
        hex.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    hex.parse().map_err(|_| ApiError::failed())
}

const HEX: &[u8; 16] = b"0123456789abcdef";

/// What came of checks 9w to 13w.
pub(crate) enum Checked {
    /// Every check passed: the command for the `Host`.
    Command(Command),
    /// A check refused.
    Refused(ApiError),
    /// The client went away in the middle of its own body: nobody to answer.
    Gone,
}

/// Checks 9w to 13w and the idempotency key, in that order, for one writing route.
pub(crate) fn check(
    stream: &mut TcpStream,
    request: &Request,
    writer: &Writer,
    (params, by): (Params, Option<fire_types::ActedBy>),
    deadline: std::time::Duration,
) -> Checked {
    // 9w: a length is stated; nought where the route takes no body. Check 3 has already held it
    // to `max_command_bytes`.
    let Some(length) = request.content_length else {
        return Checked::Refused(ApiError::refused(Reason::LengthRequired));
    };
    if writer.body.is_none() && length > 0 {
        return Checked::Refused(
            ApiError::refused(Reason::BodyTooLarge)
                .with_message("this path takes no body: `Content-Length: 0`"),
        );
    }
    // 10w: the body, inside its deadline.
    let body = if length == 0 {
        Vec::new()
    } else {
        let Ok(length) = usize::try_from(length) else {
            return Checked::Refused(ApiError::refused(Reason::BodyTooLarge));
        };
        match read_body(stream, &request.body_start, length, deadline) {
            Ok(body) => body,
            Err(NoBody::Late) => {
                return Checked::Refused(ApiError::refused(Reason::RequestTimeout));
            }
            Err(NoBody::Short) => return Checked::Gone,
        }
    };
    // 11w: the media type.
    if !media_type_is_json(&request.media_types, writer.body.is_some()) {
        return Checked::Refused(ApiError::refused(Reason::MediaTypeNotAllowed));
    }
    // 12w: a browser's write comes from the page itself.
    if !request.fetch_site.iter().all(|site| site == "same-origin") {
        return Checked::Refused(ApiError::refused(Reason::OriginNotAllowed));
    }
    // The idempotency key, judged from the header before the body is read as a document.
    let key = if writer.keyed {
        match request.idempotency_keys.as_slice() {
            [] => return Checked::Refused(ApiError::refused(Reason::IdempotencyKeyRequired)),
            [key] if is_an_idempotency_key(key) => Some(key.as_str()),
            _ => return Checked::Refused(ApiError::refused(Reason::IdempotencyKeyInvalid)),
        }
    } else {
        None
    };
    // 13w: the body as the route's closed type, and the command made of it.
    let asked = Asked {
        params,
        body: &body,
        idempotency_key: key,
        by,
    };
    match (writer.command)(&asked) {
        Ok(command) => Checked::Command(command),
        Err(refusal) => Checked::Refused(refusal),
    }
}

/// 16 to 64 characters of `A-Z a-z 0-9 _ -` (D-F12-61).
fn is_an_idempotency_key(key: &str) -> bool {
    (16..=64).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

/// Check 11w: one `Content-Type`, `application/json` with at most `; charset=utf-8`; or none at
/// all for a route that takes no body.
fn media_type_is_json(sent: &[String], takes_a_body: bool) -> bool {
    match sent {
        [] => !takes_a_body,
        [one] => {
            let mut parts = one.split(';');
            let media = parts.next().unwrap_or_default().trim();
            if !media.eq_ignore_ascii_case("application/json") {
                return false;
            }
            match (parts.next(), parts.next()) {
                (None, _) => true,
                (Some(parameter), None) => {
                    let parameter = parameter.trim();
                    parameter.split_once('=').is_some_and(|(name, value)| {
                        name.trim().eq_ignore_ascii_case("charset")
                            && value.trim().trim_matches('"').eq_ignore_ascii_case("utf-8")
                    })
                }
                _ => false,
            }
        }
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_media_type_is_json_and_nothing_else() {
        let one = |text: &str| vec![text.to_owned()];
        for good in [
            "application/json",
            "Application/JSON",
            "application/json; charset=utf-8",
            "application/json;charset=UTF-8",
            "application/json; charset=\"utf-8\"",
        ] {
            assert!(media_type_is_json(&one(good), true), "{good}");
        }
        for bad in [
            "text/plain",
            "application/x-www-form-urlencoded",
            "multipart/form-data; boundary=x",
            "application/json; charset=latin1",
            "application/json; charset=utf-8; x=y",
            "application/jsonx",
            "",
        ] {
            assert!(!media_type_is_json(&one(bad), true), "{bad}");
        }
        assert!(!media_type_is_json(&[], true));
        assert!(media_type_is_json(&[], false));
        assert!(media_type_is_json(&one("application/json"), false));
        assert!(!media_type_is_json(
            &[
                String::from("application/json"),
                String::from("application/json")
            ],
            true
        ));
    }

    #[test]
    fn an_idempotency_key_has_its_shape() {
        assert!(is_an_idempotency_key("abcdefghijklmnop"));
        assert!(is_an_idempotency_key(&"A-_9".repeat(16)));
        assert!(!is_an_idempotency_key("short"));
        assert!(!is_an_idempotency_key(&"a".repeat(65)));
        assert!(!is_an_idempotency_key("abcdefghijklmno p"));
        assert!(!is_an_idempotency_key("abcdefghijklmnop/"));
    }

    #[test]
    fn a_body_is_its_closed_type_and_nothing_else() {
        let ok: RunRequest =
            serde_json::from_str(r#"{"kind":"setup","intent":"balanced","max_class":"S4"}"#)
                .unwrap();
        assert_eq!(ok.max_class, Some(MaxClass::S4));
        for refused in [
            r#"{"kind":"setup"}"#,
            r#"{"kind":"setup","intent":"balanced","slots":["text","speech"]}"#,
            r#"{"kind":"tune","intent":"balanced"}"#,
            r#"{"kind":"setup","intent":"balanced","max_class":"S1"}"#,
            r#"{"kind":"setup","intent":"balanced","workload":"Chat"}"#,
            r#"{"kind":"setup","intent":"balanced","device":"GPU 0"}"#,
            r"[]",
            "",
        ] {
            assert!(
                serde_json::from_str::<RunRequest>(refused).is_err(),
                "{refused}"
            );
        }
        assert!(serde_json::from_str::<KeyRequest>(r#"{"name":"laptop"}"#).is_ok());
        assert!(serde_json::from_str::<KeyRequest>(r#"{"name":""}"#).is_err());
        assert!(serde_json::from_str::<KeyRequest>(r#"{"name":"a\nb"}"#).is_err());
        assert!(
            serde_json::from_str::<KeyRequest>(&format!(r#"{{"name":"{}"}}"#, "é".repeat(64)))
                .is_ok()
        );
        assert!(serde_json::from_str::<UndoRequest>(r"{}").is_err());
        let approval: ApprovalRequest = serde_json::from_str(&format!(
            r#"{{"actions_sha256":"{}","consent":[]}}"#,
            "0".repeat(64)
        ))
        .unwrap();
        assert_eq!(approval.reboot, Reboot::Later);
    }

    #[test]
    fn two_spellings_of_one_request_have_one_digest() {
        let a: RunRequest =
            serde_json::from_str(r#"{"kind":"setup","intent":"balanced","model":"m-1"}"#).unwrap();
        let b: RunRequest = serde_json::from_str(
            "{ \"model\" : \"m-1\",\n \"intent\":\"balanced\", \"kind\":\"setup\", \"device\": null }",
        )
        .unwrap();
        assert_eq!(digest_of(&a).unwrap(), digest_of(&b).unwrap());
        let c: RunRequest =
            serde_json::from_str(r#"{"kind":"setup","intent":"balanced","model":"m-2"}"#).unwrap();
        assert_ne!(digest_of(&a).unwrap(), digest_of(&c).unwrap());
    }

    #[test]
    fn a_refusal_of_a_body_names_nothing_that_was_sent() {
        let asked = Asked {
            params: Params::default(),
            body: br#"{"kind":"setup","intent":"secret-word-here"}"#,
            idempotency_key: Some("abcdefghijklmnop"),
            by: Some(fire_types::ActedBy::Admin),
        };
        let Err(refusal) = (CREATE_RUN.command)(&asked) else {
            panic!("an intent that is no intent was read");
        };
        assert_eq!(refusal.reason(), Some("BODY_INVALID"));
        assert_eq!(refusal.message(), RUN_BODY);
        assert!(!refusal.message().contains("secret-word-here"));
    }
    #[test]
    fn a_run_names_its_slots_each_once_in_order() {
        // D-F09-121: the slots join the command, in order; none is `text`.
        let asked = |body: &'static [u8]| Asked {
            params: Params::default(),
            body,
            idempotency_key: Some("abcdefghijklmnop"),
            by: Some(fire_types::ActedBy::Admin),
        };
        let Ok(Command::CreateRun { request, .. }) = (CREATE_RUN.command)(&asked(
            br#"{"kind":"setup","intent":"balanced","slots":["text","embeddings","stt"]}"#,
        )) else {
            panic!("a run of three slots was refused");
        };
        assert_eq!(
            request.slots,
            Some(vec![
                fire_types::kb::Slot::Text,
                fire_types::kb::Slot::Embeddings,
                fire_types::kb::Slot::Stt
            ])
        );
        let Ok(Command::CreateRun { request, .. }) =
            (CREATE_RUN.command)(&asked(br#"{"kind":"setup","intent":"balanced"}"#))
        else {
            panic!("a run of no slots was refused");
        };
        assert_eq!(request.slots, None);
        for refused in [
            &br#"{"kind":"setup","intent":"balanced","slots":[]}"#[..],
            &br#"{"kind":"setup","intent":"balanced","slots":["text","stt","text"]}"#[..],
            &br#"{"kind":"setup","intent":"balanced","slots":["speech"]}"#[..],
        ] {
            let Err(refusal) = (CREATE_RUN.command)(&asked(refused)) else {
                panic!("{} was read", String::from_utf8_lossy(refused));
            };
            assert_eq!(refusal.reason(), Some("BODY_INVALID"));
        }
    }
}
