// SPDX-License-Identifier: Apache-2.0
//! The model endpoint's documents (spec F11): what is configured now, the data-plane keys, what
//! one request leaves behind, and the two members the error document gains on `/v1`.
//!
//! M6 adds (spec F11 §11.1): the table of every route — its method, its path, its body kind and
//! its slot — a model that is loaded on demand, the jobs Fire keeps for a model that answers
//! later, and the administrator's view of what is loaded where.
//!
//! A figure nobody stated is absent. It is never nought.

use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::kb::Sha256Hex;
use crate::kb::vocab::Slot;
use crate::service::{MemoryClaim, ServiceState, StartError};
use crate::{Act, JobId, KbRef, KeyId, MachineId, RunId, ServiceId, Timestamp};

/// The words of the model endpoint's routes. Named once, beside the knowledge base's adapter
/// that lists them (`crate::service`); its table — method, path, body kind and slot — is here.
pub use crate::service::Route;

// ── the route table ──────────────────────────────────────────────────────────

/// How a route's request carries what it asks (spec F11, D-F11-40).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BodyKind {
    /// A JSON object; the model is its member `model`.
    Json,
    /// A `multipart/form-data` form; the model is its field `model`.
    Multipart,
    /// No body; a job's route names its job in the path.
    None,
    /// No body: the connection is upgraded to a WebSocket, and the model is the query's one
    /// parameter `model`.
    Upgrade,
}

impl BodyKind {
    /// The word as it is written.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Multipart => "multipart",
            Self::None => "none",
            Self::Upgrade => "upgrade",
        }
    }
}

/// A method the model endpoint answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "UPPERCASE")]
pub enum RouteMethod {
    /// Read.
    Get,
    /// Send a body.
    Post,
    /// Remove what the path names.
    Delete,
}

impl RouteMethod {
    /// The method as it is written in a request line.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Post => "POST",
            Self::Delete => "DELETE",
        }
    }
}

/// The one variable segment a path of the table may hold: a job's id (spec F11, D-F11-47).
pub const JOB_ID_SEGMENT: &str = "{job_id}";

/// One method and path of a route, with the body that path takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RoutePath {
    /// The method.
    pub method: RouteMethod,
    /// The path, from `/v1`, compared byte for byte. [`JOB_ID_SEGMENT`] stands for a job's id
    /// where a path holds one; no other part of a path varies.
    pub path: &'static str,
    /// What the request carries.
    pub body: BodyKind,
}

/// One row of the table, written as a literal so that the table is a constant.
macro_rules! at {
    ($method:expr, $path:literal, $body:expr) => {
        RoutePath {
            method: $method,
            path: $path,
            body: $body,
        }
    };
}

impl Route {
    /// Every route, in the order of the table of spec F11 §11.1.
    pub const ALL: [Self; 14] = [
        Self::Chat,
        Self::Completions,
        Self::Responses,
        Self::Messages,
        Self::Embeddings,
        Self::Rerank,
        Self::AudioTranscriptions,
        Self::AudioTranslations,
        Self::AudioSpeech,
        Self::ImagesGenerations,
        Self::ImagesEdits,
        Self::Videos,
        Self::Realtime,
        Self::Models,
    ];

    /// The route's word, as the knowledge base's adapter writes it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Completions => "completions",
            Self::Responses => "responses",
            Self::Messages => "messages",
            Self::Embeddings => "embeddings",
            Self::Rerank => "rerank",
            Self::AudioTranscriptions => "audio_transcriptions",
            Self::AudioTranslations => "audio_translations",
            Self::AudioSpeech => "audio_speech",
            Self::ImagesGenerations => "images_generations",
            Self::ImagesEdits => "images_edits",
            Self::Videos => "videos",
            Self::Realtime => "realtime",
            Self::Models => "models",
        }
    }

    /// Every method and path the route is asked at, the one that names the model first (spec
    /// F11, D-F11-39). Only `videos` has more than one: the submit, and the job's three reads.
    pub const fn paths(self) -> &'static [RoutePath] {
        use BodyKind::{Json, Multipart, None, Upgrade};
        use RouteMethod::{Delete, Get, Post};
        match self {
            Self::Chat => &[at!(Post, "/v1/chat/completions", Json)],
            Self::Completions => &[at!(Post, "/v1/completions", Json)],
            Self::Responses => &[at!(Post, "/v1/responses", Json)],
            Self::Messages => &[at!(Post, "/v1/messages", Json)],
            Self::Embeddings => &[at!(Post, "/v1/embeddings", Json)],
            Self::Rerank => &[at!(Post, "/v1/rerank", Json)],
            Self::AudioTranscriptions => &[at!(Post, "/v1/audio/transcriptions", Multipart)],
            Self::AudioTranslations => &[at!(Post, "/v1/audio/translations", Multipart)],
            Self::AudioSpeech => &[at!(Post, "/v1/audio/speech", Json)],
            Self::ImagesGenerations => &[at!(Post, "/v1/images/generations", Json)],
            Self::ImagesEdits => &[at!(Post, "/v1/images/edits", Multipart)],
            Self::Videos => &[
                at!(Post, "/v1/videos", Json),
                at!(Get, "/v1/videos/{job_id}", None),
                at!(Get, "/v1/videos/{job_id}/content", None),
                at!(Delete, "/v1/videos/{job_id}", None),
            ],
            Self::Realtime => &[at!(Get, "/v1/realtime", Upgrade)],
            Self::Models => &[at!(Get, "/v1/models", None)],
        }
    }

    /// The body kind of the path that names the model: the first of [`Route::paths`].
    pub const fn body_kind(self) -> BodyKind {
        self.paths()[0].body
    }

    /// The one slot whose models serve the route (spec F11, D-F11-39). `None` for `models`,
    /// which lists every slot's and is served by none.
    pub const fn slot(self) -> Option<Slot> {
        match self {
            Self::Chat | Self::Completions | Self::Responses | Self::Messages => Some(Slot::Text),
            Self::Embeddings => Some(Slot::Embeddings),
            Self::Rerank => Some(Slot::Rerank),
            Self::AudioTranscriptions | Self::AudioTranslations => Some(Slot::Stt),
            Self::AudioSpeech => Some(Slot::Tts),
            Self::ImagesGenerations | Self::ImagesEdits => Some(Slot::Image),
            Self::Videos => Some(Slot::Video),
            Self::Realtime => Some(Slot::Realtime),
            Self::Models => Option::None,
        }
    }
}

impl fmt::Display for Route {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

// ── active.json ──────────────────────────────────────────────────────────────

/// `active.json`: what is configured now. Written atomically when a run publishes; its inverse
/// restores what was there. **The file absent means nothing is set up**; it is never written
/// with an empty list to say so.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ActiveConfig {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The machine.
    pub machine_id: MachineId,
    /// The run that published this configuration.
    pub run_id: RunId,
    /// The knowledge-base release the run planned against.
    pub kb_release: u64,
    /// When it was published.
    pub at: Timestamp,
    /// One entry per slot that is set up.
    pub slots: Vec<ActiveSlot>,
    /// How on-demand models are let go (spec F09, D-F09-100; F11, D-F11-51). Absent: nothing
    /// is unloaded for being idle — every file published before M6 reads so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub residency: Option<ActiveResidency>,
    /// The memory the plan may use on each device it used, its headroom already taken off: the
    /// residency manager's budget (spec F11, D-F11-52). Empty, as in every file published
    /// before M6: there is no budget, and nothing is loaded on demand.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub devices: Vec<DeviceBudget>,
}

/// `active.json`'s `residency`: what the plan's residency rule said of idle models.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
pub struct ActiveResidency {
    /// Seconds without a use after which an on-demand model is unloaded. Absent: none is
    /// unloaded for being idle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_unload_s: Option<u64>,
}

/// The budget of one device: what the plan was allowed to use there, less its headroom.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeviceBudget {
    /// The device: [`crate::RAM_DEVICE`], or a card's stable id in the machine profile.
    pub device: String,
    /// The bytes the plan's slots may hold there together.
    pub budget_bytes: u64,
}

/// One configured slot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ActiveSlot {
    /// The slot, as the knowledge base names it.
    pub slot: String,
    /// The engine.
    pub engine: KbRef,
    /// The model, by the knowledge base's id. It is the one name a client sends as `model`.
    pub model: KbRef,
    /// The model file, by its pin's id.
    pub artifact: KbRef,
    /// The service **instance** that serves it. Never a definition's slug.
    pub service_id: ServiceId,
    /// The context the engine was started with, in tokens. Absent: the slot has no context.
    /// Absent is never nought.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// How many sequences the engine was started to serve at once. At least 1.
    pub sequences: u32,
    /// Whether the slot's instance is started with the server and kept loaded. `false` is
    /// stated and means it is loaded on demand.
    pub resident: bool,
    /// The knobs a tuning of the run varied, each with the value the instance's record holds
    /// and the engine is started with: the configuration the tuning kept, or the plan's own
    /// when it kept none (spec F06, D-F06-41). Empty: the run tuned nothing, and the engine
    /// is started as its plan says.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub knobs: crate::tuning::Configuration,
}

// ── keys.json ────────────────────────────────────────────────────────────────

/// One data-plane key as stored. **The key itself is not in it**, and no field of this type
/// could hold it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyRecord {
    /// The key's id. A revoked key keeps it, so that it is never given to another.
    pub key_id: KeyId,
    /// The name the user gave it.
    pub name: String,
    /// The SHA-256 of the key's text, as 64 lower-case hexadecimal characters.
    pub sha256: Sha256Hex,
    /// When it was made.
    pub created: Timestamp,
    /// When it was revoked. Absent: the key is live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked: Option<Timestamp>,
    /// Which token made it (spec F19, `AR-F11-F19-1`): the controller's keys are revoked when it
    /// detaches (D-F19-26). Absent: the admin token, or a key made before M8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub made_by: Option<crate::attachment::ActedBy>,
    /// The attachment whose controller token made it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment_id: Option<crate::AttachmentId>,
}

impl KeyRecord {
    /// Whether the key may still open the endpoint.
    pub const fn is_live(&self) -> bool {
        self.revoked.is_none()
    }
}

/// `keys.json`: every data-plane key that was ever made, revoked ones included. **The file
/// absent means no key was ever made.** Readable only by its owner.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyStore {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The keys, in the order they were made.
    #[serde(default)]
    pub keys: Vec<KeyRecord>,
}

impl Default for KeyStore {
    /// A store with no key in it, at this build's schema major.
    fn default() -> Self {
        Self {
            schema_version: crate::SCHEMA_VERSION,
            keys: Vec::new(),
        }
    }
}

/// The one document that holds a key: given once, when the key is made, and never again.
///
/// It can be written and cannot be read back: nothing in Fire parses a key out of a document.
/// Its debug output does not show the key.
#[derive(Clone, PartialEq, Eq, Serialize, JsonSchema)]
pub struct NewKey {
    /// The key's id.
    pub key_id: KeyId,
    /// The name the user gave it.
    pub name: String,
    /// The key's text. Shown once.
    pub key: String,
}

impl fmt::Debug for NewKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("NewKey")
            .field("key_id", &self.key_id)
            .field("name", &self.name)
            .field("key", &"[redacted]")
            .finish()
    }
}

/// One key as `fire keys list` and `GET /fire/v1/keys` show it: never its text, and not its
/// digest either, which is of use to nobody who reads a list (spec F15, D-F15-22; spec F12,
/// D-F12-63).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyShown {
    /// The key's id.
    pub key_id: KeyId,
    /// The name the user gave it.
    pub name: String,
    /// When it was made.
    pub created: Timestamp,
    /// When it was revoked. Absent: the key is live.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revoked: Option<Timestamp>,
    /// The acts the server would accept for it now (D-F01-52): `revoke` for a live key. Empty:
    /// none, or the list was not made by a server that offers acts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<Act>,
}

impl From<KeyRecord> for KeyShown {
    fn from(record: KeyRecord) -> Self {
        Self {
            key_id: record.key_id,
            name: record.name,
            created: record.created,
            revoked: record.revoked,
            offers: Vec::new(),
        }
    }
}

/// The document `fire keys list --json` prints and `GET /fire/v1/keys` answers: every key ever
/// made, in the order they were made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KeyList {
    /// The keys.
    pub keys: Vec<KeyShown>,
}

// ── GET /v1/models ───────────────────────────────────────────────────────────

/// What a client needs to know of a configured model. Why a model is `unavailable` is in the
/// `reason` of the answer a request for it gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelState {
    /// Its instance is ready: a request is forwarded.
    Ready,
    /// Its instance is loading or being started again.
    Starting,
    /// Its instance is not running and will not come by itself.
    Unavailable,
    /// It is loaded on demand and is not loaded now: a request loads it, and waits for it
    /// (spec F11, D-F11-54, D-F11-57).
    Cold,
}

/// Whether a configured model stays loaded (spec F11, D-F11-51).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResidencyMode {
    /// Started with the server and never unloaded by the residency manager.
    Resident,
    /// Loaded by the first request for it, unloaded when idle or to make room.
    OnDemand,
}

impl ResidencyMode {
    /// The word as it is written.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Resident => "resident",
            Self::OnDemand => "on_demand",
        }
    }
}

/// The word clients of this shape expect in a model card's `object`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelObject {
    /// A model.
    #[default]
    Model,
}

/// Fire's own part of a model card.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelCardFire {
    /// The slot the model is configured for.
    pub slot: String,
    /// Whether it can be asked now.
    pub state: ModelState,
    /// The context the engine was started with, in tokens. Absent: the slot has no context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// How many sequences the engine was started to serve at once.
    pub sequences: u32,
    /// The routes this model serves here: those of its slot that its engine's adapter lists
    /// (spec F11, D-F11-39, D-F11-57). Empty: the card does not say, as no card before M6 did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub routes: Vec<Route>,
    /// Whether it stays loaded. Absent: the card does not say, as no card before M6 did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub residency: Option<ResidencyMode>,
}

/// One entry of the list of models.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelCard {
    /// The model's id: the knowledge base's, and the name a client sends as `model`.
    pub id: KbRef,
    /// Always `model`.
    pub object: ModelObject,
    /// When the configuration that holds the model was published, in seconds since
    /// 1970-01-01 UTC, as clients of this shape expect.
    pub created: i64,
    /// Who the list says the model belongs to: one fixed word of the router's.
    pub owned_by: String,
    /// What Fire adds.
    pub fire: ModelCardFire,
}

// ── what a request leaves behind ─────────────────────────────────────────────

/// Who wrote an answer: the value of the `Fire-Source` header.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AnswerSource {
    /// The engine: its status and its bytes, forwarded.
    Engine,
    /// Fire's router: one of its own documents.
    Router,
}

/// What one request leaves behind. It holds no part of the request's or the answer's text, no
/// header, no address and no path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RequestTiming {
    /// When the request's body had been read.
    pub at: Timestamp,
    /// Which of the endpoint's routes was asked. Absent: the path is none this build serves.
    /// The path itself is never recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<Route>,
    /// The model the request named. Absent: it named none, or the name is not a configured
    /// model's — what a client sent is not recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<KbRef>,
    /// The stored key that opened the endpoint. Absent: no stored key was matched — the
    /// request was refused, or it used a run's own key, which is never stored.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<KeyId>,
    /// The status of the answer.
    pub status: u16,
    /// Whether the answer was relayed as a stream.
    pub stream: bool,
    /// Who wrote the answer.
    pub source: AnswerSource,
    /// How many requests were being served by the same instance when this one arrived. `0` is
    /// a count: none were.
    pub in_flight: u32,
    /// From the moment the body was read to the moment the request was let through to the
    /// engine, in milliseconds on the monotonic clock. `0` is a measurement: it did not wait.
    pub queued_ms: u64,
    /// From sending the request to the engine to the first byte of its answer's body, in
    /// milliseconds on the monotonic clock. Absent: the request never reached an engine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream_first_byte_ms: Option<u64>,
    /// From the moment the body was read to the last byte written to the client, in
    /// milliseconds on the monotonic clock.
    pub total_ms: u64,
    /// Bytes of the request's body.
    pub request_bytes: u64,
    /// Bytes of the answer's body.
    pub response_bytes: u64,
    /// Tokens of the prompt, as the engine's own answer counted them. Absent: the engine's
    /// answer did not state one. Fire counts no token itself, so absent is never nought.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_tokens: Option<u64>,
    /// Tokens generated, as the engine's own answer counted them. Absent: the engine's answer
    /// did not state one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completion_tokens: Option<u64>,
    /// How long the request waited for its model to be loaded, in milliseconds on the
    /// monotonic clock (spec F11, D-F11-54). Absent: it did not wait for a load. `0` is a
    /// measurement.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_wait_ms: Option<u64>,
    /// How long the media helpers took to convert its file, in milliseconds on the monotonic
    /// clock (spec F11, D-F11-46). Absent: nothing was converted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub convert_ms: Option<u64>,
    /// The job the request made or read (spec F11, D-F11-47). Absent: it is not about a job.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub job: Option<JobId>,
}

// ── the error document on /v1 ────────────────────────────────────────────────

/// The `type` clients of this shape read, by the class of the failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorType {
    /// No key, or one that does not open this plane.
    AuthenticationError,
    /// A key that may not do this.
    PermissionError,
    /// The request itself cannot be read.
    InvalidRequestError,
    /// The route or the model is not there.
    NotFoundError,
    /// No engine can serve the request now.
    ServiceUnavailableError,
}

/// Why a request to the model endpoint is not served: the `reason` of an error document,
/// beside its class. The list is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum RefusalReason {
    /// The request states no length for its body.
    LengthRequired,
    /// The body is larger than the endpoint accepts.
    BodyTooLarge,
    /// The body is not a JSON object.
    BodyNotJson,
    /// The body names no model.
    ModelMissing,
    /// A path this build does not serve, or one the engine's adapter does not list.
    RouteNotServed,
    /// The model named is not a slot's model.
    ModelNotConfigured,
    /// Nothing is set up.
    NotConfigured,
    /// The instance is registered or stopped.
    NotRunning,
    /// The instance is loading.
    Starting,
    /// It ended by itself and its restart is pending.
    Restarting,
    /// It ended by itself too often and is not started again.
    Degraded,
    /// Every sequence is busy and the wait is full or over.
    QueueFull,
    /// The engine closed before it answered.
    UpstreamClosed,
    /// The engine sent nothing in time.
    UpstreamTimeout,
    /// The engine's adapter is a shape this build does not carry out.
    AdapterNotBuilt,
    /// Two places of the release disagree about the engine's adapter.
    AdapterConflict,
    // ── M6 (spec F11 §11.3) ──
    /// The model is configured, and its slot is not the route's or its engine's adapter does
    /// not list the route. 404, `not_found`.
    ModelDoesNotServeRoute,
    /// No job of that id for this key: never made, made with another key, or removed. 404,
    /// `not_found`.
    JobNotFound,
    /// The content of a job that has not finished. 409, `conflict`, with a `Retry-After`.
    JobNotDone,
    /// A form route's body is not `multipart/form-data` with a boundary. 415, `bad_request`.
    MediaTypeNotAllowed,
    /// The form cannot be read inside its bounds. 400, `bad_request`.
    MultipartInvalid,
    /// A field asks for something Fire does not offer on this route; `param` names it. 400,
    /// `bad_request`.
    FieldNotSupported,
    /// A conversion the adapter asks for cannot read this file's format. 415, `bad_request`.
    MediaFormatNotSupported,
    /// The file is not what its own header says. 400, `bad_request`.
    MediaNotDecodable,
    /// Decoded, the file would pass a bound of length or of size. 413, `bad_request`.
    MediaTooLarge,
    /// An on-demand model was not ready within the wait for its load. 503,
    /// `engine_unavailable`, with a `Retry-After`.
    Loading,
    /// An on-demand model's start failed; the start's own code is in the administrator's view.
    /// 503, `engine_unavailable`.
    LoadFailed,
    /// The model cannot be loaded now, because what would have to be unloaded is busy. 503,
    /// `overloaded`, with a `Retry-After`.
    NoRoom,
    /// The model cannot be loaded even with every idle on-demand model unloaded. 503,
    /// `engine_unavailable`.
    MemoryNotAvailable,
    /// A realtime model already holds as many sessions as its adapter allows. 503,
    /// `overloaded`, with a `Retry-After`.
    TooManySessions,
    /// Under `rewrite`, or for a job, the engine's answer is not what the adapter says it is.
    /// 502, `engine_unavailable`.
    UpstreamInvalid,
    /// The adapter's kind is built and its statement cannot be used: a map, a workflow or a job
    /// description this build cannot read, or one that is missing. 503, `engine_unavailable`.
    AdapterInvalid,
}

impl RefusalReason {
    /// Every reason, in the order of the tables of spec F11 §3.3 and §11.3.
    pub const ALL: [Self; 32] = [
        Self::LengthRequired,
        Self::BodyTooLarge,
        Self::BodyNotJson,
        Self::ModelMissing,
        Self::RouteNotServed,
        Self::ModelNotConfigured,
        Self::NotConfigured,
        Self::NotRunning,
        Self::Starting,
        Self::Restarting,
        Self::Degraded,
        Self::QueueFull,
        Self::UpstreamClosed,
        Self::UpstreamTimeout,
        Self::AdapterNotBuilt,
        Self::AdapterConflict,
        Self::ModelDoesNotServeRoute,
        Self::JobNotFound,
        Self::JobNotDone,
        Self::MediaTypeNotAllowed,
        Self::MultipartInvalid,
        Self::FieldNotSupported,
        Self::MediaFormatNotSupported,
        Self::MediaNotDecodable,
        Self::MediaTooLarge,
        Self::Loading,
        Self::LoadFailed,
        Self::NoRoom,
        Self::MemoryNotAvailable,
        Self::TooManySessions,
        Self::UpstreamInvalid,
        Self::AdapterInvalid,
    ];

    /// The reason as it is written in an answer's `reason`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LengthRequired => "LENGTH_REQUIRED",
            Self::BodyTooLarge => "BODY_TOO_LARGE",
            Self::BodyNotJson => "BODY_NOT_JSON",
            Self::ModelMissing => "MODEL_MISSING",
            Self::RouteNotServed => "ROUTE_NOT_SERVED",
            Self::ModelNotConfigured => "MODEL_NOT_CONFIGURED",
            Self::NotConfigured => "NOT_CONFIGURED",
            Self::NotRunning => "NOT_RUNNING",
            Self::Starting => "STARTING",
            Self::Restarting => "RESTARTING",
            Self::Degraded => "DEGRADED",
            Self::QueueFull => "QUEUE_FULL",
            Self::UpstreamClosed => "UPSTREAM_CLOSED",
            Self::UpstreamTimeout => "UPSTREAM_TIMEOUT",
            Self::AdapterNotBuilt => "ADAPTER_NOT_BUILT",
            Self::AdapterConflict => "ADAPTER_CONFLICT",
            Self::ModelDoesNotServeRoute => "MODEL_DOES_NOT_SERVE_ROUTE",
            Self::JobNotFound => "JOB_NOT_FOUND",
            Self::JobNotDone => "JOB_NOT_DONE",
            Self::MediaTypeNotAllowed => "MEDIA_TYPE_NOT_ALLOWED",
            Self::MultipartInvalid => "MULTIPART_INVALID",
            Self::FieldNotSupported => "FIELD_NOT_SUPPORTED",
            Self::MediaFormatNotSupported => "MEDIA_FORMAT_NOT_SUPPORTED",
            Self::MediaNotDecodable => "MEDIA_NOT_DECODABLE",
            Self::MediaTooLarge => "MEDIA_TOO_LARGE",
            Self::Loading => "LOADING",
            Self::LoadFailed => "LOAD_FAILED",
            Self::NoRoom => "NO_ROOM",
            Self::MemoryNotAvailable => "MEMORY_NOT_AVAILABLE",
            Self::TooManySessions => "TOO_MANY_SESSIONS",
            Self::UpstreamInvalid => "UPSTREAM_INVALID",
            Self::AdapterInvalid => "ADAPTER_INVALID",
        }
    }
}

// ── jobs (spec F11, D-F11-47) ────────────────────────────────────────────────

/// Where a job stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobState {
    /// Made; the engine has not taken it yet.
    Queued,
    /// The engine took it; it is polled.
    Running,
    /// Its output was fetched whole.
    Done,
    /// It ended without an output; its `error` says why.
    Failed,
    /// The engine reported cancellation or the client deleted a running job.
    Cancelled,
}

impl JobState {
    /// The word as it is written.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
            Self::Cancelled => "cancelled",
        }
    }

    /// Whether the job has ended: nothing will change it but its removal.
    pub const fn is_ended(self) -> bool {
        matches!(self, Self::Done | Self::Failed | Self::Cancelled)
    }
}

/// Why a job ended without its output. The list is closed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum JobError {
    /// The engine said the job failed, or refused it.
    EngineFailed,
    /// The server ended while the job was queued or running, and its engine with it.
    EngineRestarted,
    /// The engine had not finished when the job's deadline passed.
    JobTimeout,
    /// The output was larger than a job may keep; what was written of it is removed.
    OutputTooLarge,
    /// The engine's answer was not what its adapter says it is.
    UpstreamInvalid,
    /// The completed job did not give a usable output filename.
    ResultNameRefused,
    /// The engine reported cancellation or the client deleted a running job.
    Cancelled,
}

impl JobError {
    /// Every code.
    pub const ALL: [Self; 7] = [
        Self::EngineFailed,
        Self::EngineRestarted,
        Self::JobTimeout,
        Self::OutputTooLarge,
        Self::UpstreamInvalid,
        Self::ResultNameRefused,
        Self::Cancelled,
    ];

    /// The code as it is written.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EngineFailed => "ENGINE_FAILED",
            Self::EngineRestarted => "ENGINE_RESTARTED",
            Self::JobTimeout => "JOB_TIMEOUT",
            Self::OutputTooLarge => "OUTPUT_TOO_LARGE",
            Self::UpstreamInvalid => "UPSTREAM_INVALID",
            Self::ResultNameRefused => "RESULT_NAME_REFUSED",
            Self::Cancelled => "CANCELLED",
        }
    }

    /// The code's one sentence, for a person. Built from nothing a client sent.
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::EngineFailed => "The engine said the job failed.",
            Self::EngineRestarted => {
                "The server stopped while the job was running, so it could not finish."
            }
            Self::JobTimeout => "The job did not finish in the time a job is given.",
            Self::OutputTooLarge => "The job's output was larger than a job may keep.",
            Self::UpstreamInvalid => "The engine's answer was not in the shape its adapter states.",
            Self::ResultNameRefused => "The completed job did not give a usable output filename.",
            Self::Cancelled => "The job was cancelled.",
        }
    }
}

/// A job's output as it was fetched and kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct JobOutput {
    /// Its length, in bytes.
    pub bytes: u64,
    /// The content type the engine gave it.
    pub content_type: String,
    /// The SHA-256 of its bytes, taken while they were written.
    pub sha256: Sha256Hex,
}

/// `jobs/<job_id>/job.json`: a job Fire keeps for a model that answers later. Written whole at
/// each change of its state, readable by its owner only. **No field of the request is in it**:
/// not its prompt, not a member of its body, not a header.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct JobRecord {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The job.
    pub job_id: JobId,
    /// The route it was made on.
    pub route: Route,
    /// The model it was made for.
    pub model: KbRef,
    /// The model's slot.
    pub slot: String,
    /// The stored key that made it: the only key it is shown to. Absent: the run's own key made
    /// it, which is never stored, and the job is removed when the run ends.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_id: Option<KeyId>,
    /// Where it stands.
    pub state: JobState,
    /// When it was made.
    pub created: Timestamp,
    /// When this record was last written.
    pub updated: Timestamp,
    /// When it ended. Absent: it has not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished: Option<Timestamp>,
    /// Its output, kept in `jobs/<job_id>/output`. Absent: nothing was fetched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<JobOutput>,
    /// Why it failed. Present exactly when `state` is `failed` or `cancelled`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<JobError>,
}

/// The word clients of this shape expect in a job document's `object`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum JobObject {
    /// A video.
    #[default]
    Video,
}

/// Why a job failed, as its document shows it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct JobFailure {
    /// The code.
    pub code: JobError,
    /// The code's sentence.
    pub message: String,
}

impl From<JobError> for JobFailure {
    fn from(code: JobError) -> Self {
        Self {
            code,
            message: code.sentence().to_owned(),
        }
    }
}

/// Fire's own document of a job: what `POST /v1/videos` answers at once and `GET
/// /v1/videos/{job_id}` answers after, with `Fire-Source: router` (spec F11, D-F11-47). Built
/// from a [`JobRecord`]; no engine's id of the job is in it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct JobDocument {
    /// The job's id.
    pub id: JobId,
    /// Always `video`.
    pub object: JobObject,
    /// The model it was made for.
    pub model: KbRef,
    /// Where it stands, in Fire's words.
    pub status: JobState,
    /// When it was made, in seconds since 1970-01-01 UTC, as clients of this shape expect.
    pub created_at: i64,
    /// When it ended, in the same unit. Absent: it has not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub completed_at: Option<i64>,
    /// Why it failed. Absent: it did not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<JobFailure>,
}

// ── residency (spec F11, D-F11-50 … D-F11-58) ────────────────────────────────

/// One device of the residency manager's ledger.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeviceLedger {
    /// The device: [`crate::RAM_DEVICE`], or a card's stable id.
    pub device: String,
    /// What the plan may hold there, from `active.json`.
    pub budget_bytes: u64,
    /// The claims of every instance that is starting, ready, or stopping and not yet reported
    /// gone, summed.
    pub held_bytes: u64,
    /// What the machine says is free there now, in bytes. Absent: the machine did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub free_now_bytes: Option<u64>,
}

/// Why an on-demand instance was last unloaded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UnloadCause {
    /// It was idle longer than `idle_unload_s`.
    Idle,
    /// Its memory was needed to load another model.
    Room,
    /// A person unloaded it through the administrator's route.
    ByHand,
}

/// The last unload of an instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Unloaded {
    /// When it was asked.
    pub at: Timestamp,
    /// Why.
    pub cause: UnloadCause,
    /// With `room`: the model whose load needed the memory. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub for_model: Option<KbRef>,
}

/// What the administrator's view must say of an instance that is less than whole. The list is
/// closed.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum ResidencyNote {
    /// Its last release was completed without the card being seen to give its memory back:
    /// the card's list of processes could not be read, or still named the process when the
    /// wait ended (spec F10, D-F10-78).
    ReleaseUnobserved,
}

/// One instance in the residency manager's view.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct InstanceResidency {
    /// The instance.
    pub service_id: ServiceId,
    /// The model it serves.
    pub model: KbRef,
    /// Its slot.
    pub slot: String,
    /// Whether it stays loaded.
    pub residency: ResidencyMode,
    /// Its state, as the supervisor says it.
    pub state: ServiceState,
    /// What it holds, per device, while it is starting, ready or stopping. Absent: its
    /// definition claims nothing, and the ledger counts it as holding the whole budget of
    /// every device (spec F11, D-F11-52).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<MemoryClaim>,
    /// What keeps it busy now: requests served or waiting for it, realtime sessions and jobs
    /// running on it. `0` is a count.
    pub in_flight: u32,
    /// When its last use ended: an answer, a session or a job's fetch. Absent: it was never
    /// asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_used: Option<Timestamp>,
    /// Since when it has been ready with nothing in flight. Absent: it is busy, or not ready.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_since: Option<Timestamp>,
    /// Its last unload. Absent: it has not been unloaded since the server started.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unloaded: Option<Unloaded>,
    /// Why the last request for its load was refused (`NO_ROOM`, `MEMORY_NOT_AVAILABLE`,
    /// `LOAD_FAILED`, `LOADING`). Absent: none was, since its last load.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load_refused: Option<RefusalReason>,
    /// With `LOAD_FAILED`: the start's own code (spec F10, D-F10-17), which the data plane never
    /// shows. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_error: Option<StartError>,
    /// What is less than whole about it. Empty: nothing is.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<ResidencyNote>,
    /// The acts the server would accept for it now (D-F01-52): `load`, `unload`, in that order.
    /// Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<Act>,
}

/// `GET /fire/v1/residency`: the administrator's view of the ledger — every device's budget and
/// what is held there, and every instance with what it holds and why it is or is not loaded
/// (spec F11, D-F11-58).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ResidencyView {
    /// Seconds without a use after which an on-demand model is unloaded. Absent: none is
    /// unloaded for being idle.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub idle_unload_s: Option<u64>,
    /// Every device of `active.json`'s budget. Empty: the configuration states no budget (one
    /// published before M6), and nothing is loaded on demand.
    pub devices: Vec<DeviceLedger>,
    /// Every configured instance, in the order of `active.json`.
    pub instances: Vec<InstanceResidency>,
}

/// What went wrong, on the model endpoint: the local API's error body with two more members,
/// `type` and `param`, because clients of this shape read those two.
///
/// The four members spec F11 takes from the local API's body — `code`, `exit_code`, `message`
/// and `reason` — are here under the same names and with the same meaning, so this document
/// parses as that one. That body's `holder_pid` belongs to one class the endpoint never
/// answers with, and is not here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EndpointErrorBody {
    /// The class of the failure: one name, one number.
    pub code: String,
    /// What a `fire` command that ran into this failure exits with.
    pub exit_code: u8,
    /// One fixed sentence for a person, built from nothing the client sent.
    pub message: String,
    /// The exact cause. Absent: the class has only one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<RefusalReason>,
    /// The kind of failure, as clients of this shape name it.
    #[serde(rename = "type")]
    pub kind: ErrorType,
    /// The field of the request's body the answer is about. Written as `null` when the answer
    /// is about no field: clients of this shape expect the member to be there.
    pub param: Option<String>,
}

/// The body of every answer Fire itself writes on `/v1/*`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EndpointErrorDocument {
    /// The failure.
    pub error: EndpointErrorBody,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use schemars::schema_for;
    use serde_json::json;

    fn timing() -> RequestTiming {
        RequestTiming {
            at: serde_json::from_value(json!("2026-11-14T10:00:00.000Z")).unwrap(),
            route: Some(Route::Chat),
            model: Some(KbRef::from("model.example-9b")),
            key_id: None,
            status: 200,
            stream: true,
            source: AnswerSource::Engine,
            in_flight: 0,
            queued_ms: 0,
            upstream_first_byte_ms: Some(840),
            total_ms: 9_100,
            request_bytes: 412,
            response_bytes: 2_048,
            prompt_tokens: None,
            completion_tokens: None,
            convert_ms: None,
            job: None,
            load_wait_ms: None,
        }
    }

    #[test]
    fn an_absent_token_count_is_absent_and_not_zero() {
        let written = serde_json::to_value(timing()).unwrap();
        let fields = written.as_object().unwrap();
        assert!(!fields.contains_key("prompt_tokens"));
        assert!(!fields.contains_key("completion_tokens"));
        assert!(!fields.contains_key("key_id"));
        // What was measured as nought is written as nought.
        assert_eq!(written["queued_ms"], json!(0));
        assert_eq!(written["in_flight"], json!(0));
        assert_eq!(
            serde_json::from_value::<RequestTiming>(written).unwrap(),
            timing()
        );

        // A request that never reached an engine has no first byte, and says so by absence.
        let mut refused = timing();
        refused.source = AnswerSource::Router;
        refused.status = 503;
        refused.upstream_first_byte_ms = None;
        refused.route = None;
        let written = serde_json::to_value(&refused).unwrap();
        assert!(
            !written
                .as_object()
                .unwrap()
                .contains_key("upstream_first_byte_ms")
        );
        assert!(!written.as_object().unwrap().contains_key("route"));
    }

    #[test]
    fn a_key_record_holds_no_key() {
        // No property of the stored documents is called `key`, at any depth.
        fn names(value: &serde_json::Value, out: &mut Vec<String>) {
            match value {
                serde_json::Value::Object(fields) => {
                    if let Some(properties) = fields
                        .get("properties")
                        .and_then(serde_json::Value::as_object)
                    {
                        out.extend(properties.keys().cloned());
                    }
                    for inner in fields.values() {
                        names(inner, out);
                    }
                }
                serde_json::Value::Array(items) => {
                    for item in items {
                        names(item, out);
                    }
                }
                _ => {}
            }
        }
        for schema in [schema_for!(KeyRecord), schema_for!(KeyStore)] {
            let mut found = Vec::new();
            names(schema.as_value(), &mut found);
            assert!(found.contains(&"sha256".to_owned()));
            assert!(!found.contains(&"key".to_owned()), "{found:?}");
        }
        // And a stored document that carried one would lose it on the way through the type:
        // nothing reads it, so nothing can write it back.
        let record: KeyRecord = serde_json::from_value(json!({
            "key_id": "key_01JD3W5N8Q0000000000000004", "name": "chat",
            "sha256": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            "created": "2026-11-14T10:00:00.000Z",
            "key": "fire_key_0000"
        }))
        .unwrap();
        assert!(
            !serde_json::to_string(&record)
                .unwrap()
                .contains("fire_key_0000")
        );
        assert!(!format!("{record:?}").contains("fire_key_0000"));

        let new = NewKey {
            key_id: KeyId::generate(),
            name: "chat".to_owned(),
            key: "fire_key_0000".to_owned(),
        };
        assert!(!format!("{new:?}").contains("fire_key_0000"));
        assert_eq!(
            serde_json::to_value(&new).unwrap()["key"],
            json!("fire_key_0000")
        );
    }

    #[test]
    fn a_revoked_key_stays_in_the_file_and_is_not_live() {
        let store: KeyStore = serde_json::from_value(json!({
            "schema_version": 1,
            "keys": [
                { "key_id": "key_01JD3W5N8Q0000000000000004", "name": "chat",
                  "sha256": "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
                  "created": "2026-11-14T10:00:00.000Z" },
                { "key_id": "key_01JD3W5N8Q0000000000000005", "name": "old",
                  "sha256": "2c26b46b68ffc68ff99b453c1d30413413422d706483bfa0f98a5e886266e7ae",
                  "created": "2026-11-13T10:00:00.000Z", "revoked": "2026-11-14T09:00:00.000Z" }
            ]
        }))
        .unwrap();
        assert!(store.keys[0].is_live());
        assert!(!store.keys[1].is_live());
        assert_eq!(KeyStore::default().keys.len(), 0);
    }

    #[test]
    fn an_active_slot_without_a_context_states_none() {
        let source = json!({
            "schema_version": 1,
            "machine_id": "mch_01JD3W5N8Q0000000000000003",
            "run_id": "run_01JD3W5N8Q0000000000000002",
            "kb_release": 66,
            "at": "2026-11-14T10:00:00.000Z",
            "slots": [{
                "slot": "embeddings", "engine": "engine.example", "model": "model.example-embed",
                "artifact": "example-embed.q8", "service_id": "svc_01JD3W5N8Q0000000000000009",
                "sequences": 1, "resident": true
            }]
        });
        let active: ActiveConfig = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(active.slots[0].context, None);
        assert_eq!(serde_json::to_value(&active).unwrap(), source);
        // The instance is an instance: a definition's slug in its place does not read.
        let mut wrong = source;
        wrong["slots"][0]["service_id"] = json!("example-server");
        assert!(serde_json::from_value::<ActiveConfig>(wrong).is_err());
    }

    #[test]
    fn the_error_document_carries_the_two_members_and_writes_a_null_param() {
        let document = EndpointErrorDocument {
            error: EndpointErrorBody {
                code: "engine_unavailable".to_owned(),
                exit_code: 51,
                message: "The model is loading.".to_owned(),
                reason: Some(RefusalReason::Starting),
                kind: ErrorType::ServiceUnavailableError,
                param: None,
            },
        };
        assert_eq!(
            serde_json::to_value(&document).unwrap(),
            json!({ "error": {
                "code": "engine_unavailable", "exit_code": 51,
                "message": "The model is loading.", "reason": "STARTING",
                "type": "service_unavailable_error", "param": null
            } })
        );
        assert_eq!(
            serde_json::to_value(ErrorType::InvalidRequestError).unwrap(),
            json!("invalid_request_error")
        );
        assert!(serde_json::from_value::<RefusalReason>(json!("BUSY")).is_err());
    }

    // ── M6 (spec F11 §11.1) ──────────────────────────────────────────────────

    /// Every word an enumeration writes is its `as_str`, and reads back as itself.
    fn words<T>(all: &[T], word: impl Fn(&T) -> &'static str)
    where
        T: Serialize + serde::de::DeserializeOwned + PartialEq + fmt::Debug,
    {
        for value in all {
            let written = serde_json::to_value(value).unwrap();
            assert_eq!(written, json!(word(value)), "{value:?}");
            assert_eq!(&serde_json::from_value::<T>(written).unwrap(), value);
        }
    }

    #[test]
    // The table of spec F11 §11.1, row for row, is one statement: split up, it would be in pieces.
    #[allow(clippy::too_many_lines)]
    fn a_route_has_one_slot_one_path_and_one_body_kind() {
        words(&Route::ALL, |route| route.as_str());
        let table: Vec<(Route, &str, &str, &str, Option<&str>)> = Route::ALL
            .iter()
            .map(|route| {
                let first = route.paths()[0];
                (
                    *route,
                    first.method.as_str(),
                    first.path,
                    route.body_kind().as_str(),
                    route.slot().map(Slot::as_str),
                )
            })
            .collect();
        // The table of spec F11 §11.1, row for row.
        assert_eq!(
            table,
            vec![
                (
                    Route::Chat,
                    "POST",
                    "/v1/chat/completions",
                    "json",
                    Some("text")
                ),
                (
                    Route::Completions,
                    "POST",
                    "/v1/completions",
                    "json",
                    Some("text")
                ),
                (
                    Route::Responses,
                    "POST",
                    "/v1/responses",
                    "json",
                    Some("text")
                ),
                (
                    Route::Messages,
                    "POST",
                    "/v1/messages",
                    "json",
                    Some("text")
                ),
                (
                    Route::Embeddings,
                    "POST",
                    "/v1/embeddings",
                    "json",
                    Some("embeddings")
                ),
                (Route::Rerank, "POST", "/v1/rerank", "json", Some("rerank")),
                (
                    Route::AudioTranscriptions,
                    "POST",
                    "/v1/audio/transcriptions",
                    "multipart",
                    Some("stt")
                ),
                (
                    Route::AudioTranslations,
                    "POST",
                    "/v1/audio/translations",
                    "multipart",
                    Some("stt")
                ),
                (
                    Route::AudioSpeech,
                    "POST",
                    "/v1/audio/speech",
                    "json",
                    Some("tts")
                ),
                (
                    Route::ImagesGenerations,
                    "POST",
                    "/v1/images/generations",
                    "json",
                    Some("image")
                ),
                (
                    Route::ImagesEdits,
                    "POST",
                    "/v1/images/edits",
                    "multipart",
                    Some("image")
                ),
                (Route::Videos, "POST", "/v1/videos", "json", Some("video")),
                (
                    Route::Realtime,
                    "GET",
                    "/v1/realtime",
                    "upgrade",
                    Some("realtime")
                ),
                (Route::Models, "GET", "/v1/models", "none", None),
            ]
        );
        // A job is read, fetched and removed at its own path; nothing else has a variable part.
        let videos: Vec<(&str, &str, BodyKind)> = Route::Videos
            .paths()
            .iter()
            .map(|path| (path.method.as_str(), path.path, path.body))
            .collect();
        assert_eq!(
            videos,
            vec![
                ("POST", "/v1/videos", BodyKind::Json),
                ("GET", "/v1/videos/{job_id}", BodyKind::None),
                ("GET", "/v1/videos/{job_id}/content", BodyKind::None),
                ("DELETE", "/v1/videos/{job_id}", BodyKind::None),
            ]
        );
        let mut seen = std::collections::BTreeSet::new();
        for route in Route::ALL {
            for path in route.paths() {
                assert!(path.path.starts_with("/v1/"), "{}", path.path);
                assert!(
                    seen.insert((path.method.as_str(), path.path)),
                    "{} {} is in the table twice",
                    path.method.as_str(),
                    path.path
                );
                let variable = path.path.matches('{').count();
                assert!(variable == 0 || (route == Route::Videos && variable == 1));
                assert!(variable == 0 || path.path.contains(JOB_ID_SEGMENT));
            }
        }
        // The fourteen words, as the knowledge base's adapter writes them, and one more is not.
        assert_eq!(seen.len(), 17);
        assert!(serde_json::from_value::<Route>(json!("audio")).is_err());
    }

    #[test]
    fn every_new_word_is_written_as_the_spec_names_it() {
        words(
            &[
                BodyKind::Json,
                BodyKind::Multipart,
                BodyKind::None,
                BodyKind::Upgrade,
            ],
            |kind| kind.as_str(),
        );
        words(
            &[RouteMethod::Get, RouteMethod::Post, RouteMethod::Delete],
            |method| method.as_str(),
        );
        words(
            &[ResidencyMode::Resident, ResidencyMode::OnDemand],
            |mode| mode.as_str(),
        );
        words(
            &[
                JobState::Queued,
                JobState::Running,
                JobState::Done,
                JobState::Failed,
                JobState::Cancelled,
            ],
            |state| state.as_str(),
        );
        words(&JobError::ALL, |code| code.as_str());
        words(&RefusalReason::ALL, |reason| reason.as_str());
        assert_eq!(
            serde_json::to_value(ModelState::Cold).unwrap(),
            json!("cold")
        );
        assert_eq!(
            serde_json::to_value(JobObject::Video).unwrap(),
            json!("video")
        );
        assert_eq!(
            serde_json::to_value(UnloadCause::ByHand).unwrap(),
            json!("by_hand")
        );
        assert_eq!(
            serde_json::to_value(ResidencyNote::ReleaseUnobserved).unwrap(),
            json!("RELEASE_UNOBSERVED")
        );
        // Each closed list refuses a word it does not hold.
        assert!(serde_json::from_value::<JobError>(json!("ENGINE_GONE")).is_err());
        assert!(serde_json::from_value::<ModelState>(json!("warm")).is_err());
        for code in JobError::ALL {
            assert!(code.sentence().ends_with('.'), "{code:?}");
        }
        assert!(JobState::Done.is_ended() && !JobState::Running.is_ended());
    }

    /// `active.json` as a run of M3 to M5 writes it.
    fn active_of_m3() -> serde_json::Value {
        json!({
            "schema_version": 1,
            "machine_id": "mch_01JD3W5N8Q0000000000000003",
            "run_id": "run_01JD3W5N8Q0000000000000002",
            "kb_release": 66,
            "at": "2026-11-14T10:00:00.000Z",
            "slots": [{
                "slot": "text", "engine": "engine.example", "model": "model.example-9b",
                "artifact": "example-9b.q4", "service_id": "svc_01JD3W5N8Q0000000000000009",
                "context": 8192, "sequences": 1, "resident": true
            }]
        })
    }

    #[test]
    fn an_active_config_of_m3_reads_without_devices_or_residency() {
        // The bytes a run of M3 to M5 wrote, in the order it wrote them.
        let bytes = concat!(
            r#"{"schema_version":1,"machine_id":"mch_01JD3W5N8Q0000000000000003","#,
            r#""run_id":"run_01JD3W5N8Q0000000000000002","kb_release":66,"#,
            r#""at":"2026-11-14T10:00:00.000Z","slots":[{"slot":"text","#,
            r#""engine":"engine.example","model":"model.example-9b","artifact":"example-9b.q4","#,
            r#""service_id":"svc_01JD3W5N8Q0000000000000009","context":8192,"sequences":1,"#,
            r#""resident":true}]}"#
        );
        let source = active_of_m3();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(bytes).unwrap(),
            source
        );
        let active: ActiveConfig = serde_json::from_str(bytes).unwrap();
        assert_eq!(active.devices, Vec::new());
        assert_eq!(active.residency, None);
        // Written back byte for byte: nothing absent is written as nought or as an empty list.
        assert_eq!(serde_json::to_string(&active).unwrap(), bytes);

        // A file of M6 states both.
        let mut m6 = source;
        m6["residency"] = json!({ "idle_unload_s": 300 });
        m6["devices"] = json!([{ "device": "ram", "budget_bytes": 25_769_803_776_u64 }]);
        let active: ActiveConfig = serde_json::from_value(m6.clone()).unwrap();
        assert_eq!(
            active.residency,
            Some(ActiveResidency {
                idle_unload_s: Some(300)
            })
        );
        assert_eq!(active.devices[0].device, crate::RAM_DEVICE);
        assert_eq!(serde_json::to_value(&active).unwrap(), m6);
        // A residency that states no idle time says nothing is unloaded for being idle.
        assert_eq!(
            serde_json::to_value(ActiveResidency::default()).unwrap(),
            json!({})
        );
    }

    #[test]
    fn a_model_card_of_m3_reads_and_writes_as_before() {
        // The bytes the list of models answered in M3 to M5, in the order they were written.
        let bytes = concat!(
            r#"{"id":"model.example-9b","object":"model","created":1763114400,"#,
            r#""owned_by":"ever-fire","fire":{"slot":"text","state":"ready","context":8192,"#,
            r#""sequences":1}}"#
        );
        let card: ModelCard = serde_json::from_str(bytes).unwrap();
        assert_eq!(card.fire.routes, Vec::<Route>::new());
        assert_eq!(card.fire.residency, None);
        assert_eq!(serde_json::to_string(&card).unwrap(), bytes);

        // A card of M6: a cold model says which routes it serves and that a request loads it.
        let cold = json!({
            "id": "model.example-asr", "object": "model", "created": 1_763_114_400,
            "owned_by": "ever-fire",
            "fire": { "slot": "stt", "state": "cold", "sequences": 1,
                      "routes": ["audio_transcriptions", "audio_translations"],
                      "residency": "on_demand" }
        });
        let card: ModelCard = serde_json::from_value(cold.clone()).unwrap();
        assert_eq!(card.fire.state, ModelState::Cold);
        assert_eq!(card.fire.residency, Some(ResidencyMode::OnDemand));
        assert_eq!(serde_json::to_value(&card).unwrap(), cold);
    }

    #[test]
    fn a_timing_states_a_load_wait_a_conversion_and_a_job_only_where_there_was_one() {
        // The timing of M3 has none of the three, and is written as it was.
        let written = serde_json::to_value(timing()).unwrap();
        for member in ["load_wait_ms", "convert_ms", "job"] {
            assert!(
                !written.as_object().unwrap().contains_key(member),
                "{member}"
            );
        }
        let mut waited = timing();
        waited.route = Some(Route::Videos);
        waited.load_wait_ms = Some(0);
        waited.convert_ms = Some(12);
        waited.job = Some("job_01JD3W5N8Q0000000000000007".parse().unwrap());
        let written = serde_json::to_value(&waited).unwrap();
        // A wait measured as nought is written as nought: it was measured.
        assert_eq!(written["load_wait_ms"], json!(0));
        assert_eq!(written["convert_ms"], json!(12));
        assert_eq!(written["job"], json!("job_01JD3W5N8Q0000000000000007"));
        assert_eq!(written["route"], json!("videos"));
        assert_eq!(
            serde_json::from_value::<RequestTiming>(written).unwrap(),
            waited
        );
    }

    fn job() -> JobRecord {
        JobRecord {
            schema_version: crate::SCHEMA_VERSION,
            job_id: "job_01JD3W5N8Q0000000000000007".parse().unwrap(),
            route: Route::Videos,
            model: KbRef::from("model.example-video"),
            slot: "video".to_owned(),
            key_id: Some("key_01JD3W5N8Q0000000000000004".parse().unwrap()),
            state: JobState::Done,
            created: serde_json::from_value(json!("2026-11-17T10:00:00.000Z")).unwrap(),
            updated: serde_json::from_value(json!("2026-11-17T10:04:00.000Z")).unwrap(),
            finished: Some(serde_json::from_value(json!("2026-11-17T10:04:00.000Z")).unwrap()),
            output: Some(JobOutput {
                bytes: 1_048_576,
                content_type: "video/mp4".to_owned(),
                sha256: serde_json::from_value(json!(
                    "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08"
                ))
                .unwrap(),
            }),
            error: None,
        }
    }

    #[test]
    fn a_job_record_holds_no_field_of_the_request() {
        // The record's members are exactly the table of spec F11 §11.1: no prompt, no member of
        // a body, no header, no address.
        let schema = serde_json::to_value(schema_for!(JobRecord)).unwrap();
        let mut members: Vec<&str> = schema["properties"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        members.sort_unstable();
        assert_eq!(
            members,
            [
                "created",
                "error",
                "finished",
                "job_id",
                "key_id",
                "model",
                "output",
                "route",
                "schema_version",
                "slot",
                "state",
                "updated",
            ]
        );
        // A record round-trips; a running job of the run's own key has no key, no end and no
        // output, and says so by absence.
        let done = job();
        let written = serde_json::to_value(&done).unwrap();
        assert_eq!(serde_json::from_value::<JobRecord>(written).unwrap(), done);
        let mut running = job();
        running.key_id = None;
        running.state = JobState::Running;
        running.finished = None;
        running.output = None;
        let written = serde_json::to_value(&running).unwrap();
        for member in ["key_id", "finished", "output", "error"] {
            assert!(
                !written.as_object().unwrap().contains_key(member),
                "{member}"
            );
        }
    }

    #[test]
    fn a_job_document_is_fires_own_and_says_why_a_job_failed() {
        let document = JobDocument {
            id: "job_01JD3W5N8Q0000000000000007".parse().unwrap(),
            object: JobObject::Video,
            model: KbRef::from("model.example-video"),
            status: JobState::Failed,
            created_at: 1_763_373_600,
            completed_at: Some(1_763_377_200),
            error: Some(JobError::JobTimeout.into()),
        };
        assert_eq!(
            serde_json::to_value(&document).unwrap(),
            json!({
                "id": "job_01JD3W5N8Q0000000000000007", "object": "video",
                "model": "model.example-video", "status": "failed",
                "created_at": 1_763_373_600, "completed_at": 1_763_377_200,
                "error": { "code": "JOB_TIMEOUT",
                           "message": "The job did not finish in the time a job is given." }
            })
        );
        // At the submit, the document is the five members of D-F11-47 and no more.
        let queued = JobDocument {
            status: JobState::Queued,
            completed_at: None,
            error: None,
            ..document
        };
        let written = serde_json::to_value(&queued).unwrap();
        let mut members: Vec<&String> = written.as_object().unwrap().keys().collect();
        members.sort_unstable();
        assert_eq!(members, ["created_at", "id", "model", "object", "status"]);
    }

    #[test]
    fn the_residency_view_says_what_is_held_where_and_why_a_model_is_not_loaded() {
        let source = json!({
            "idle_unload_s": 300,
            "devices": [
                { "device": "ram", "budget_bytes": 25_769_803_776_u64,
                  "held_bytes": 9_663_676_416_u64, "free_now_bytes": 14_000_000_000_u64 },
                { "device": "gpu:pci:0000:01:00.0", "budget_bytes": 7_516_192_768_u64,
                  "held_bytes": 0 }
            ],
            "instances": [
                { "service_id": "svc_01JD3W5N8Q0000000000000009", "model": "model.example-9b",
                  "slot": "text", "residency": "resident", "state": "ready",
                  "claim": [{ "device": "ram", "pool": "ram", "bytes": 9_663_676_416_u64 }],
                  "in_flight": 1, "last_used": "2026-11-17T10:00:00.000Z" },
                { "service_id": "svc_01JD3W5N8Q000000000000000A", "model": "model.example-asr",
                  "slot": "stt", "residency": "on_demand", "state": "stopped",
                  "in_flight": 0,
                  "unloaded": { "at": "2026-11-17T10:02:00.000Z", "cause": "room",
                                "for_model": "model.example-tts" },
                  "load_refused": "NO_ROOM",
                  "notes": ["RELEASE_UNOBSERVED"] },
                { "service_id": "svc_01JD3W5N8Q000000000000000B", "model": "model.example-img",
                  "slot": "image", "residency": "on_demand", "state": "degraded",
                  "in_flight": 0, "load_refused": "LOAD_FAILED",
                  "start_error": "READY_TIMEOUT" }
            ]
        });
        let view: ResidencyView = serde_json::from_value(source.clone()).unwrap();
        // The machine said nothing of the card: absent, never nought.
        assert_eq!(view.devices[1].free_now_bytes, None);
        // An instance whose definition claims nothing is told apart from one that claims nought.
        assert_eq!(view.instances[1].claim, None);
        assert_eq!(
            view.instances[2].start_error,
            Some(StartError::ReadyTimeout)
        );
        assert_eq!(serde_json::to_value(&view).unwrap(), source);
    }
}
