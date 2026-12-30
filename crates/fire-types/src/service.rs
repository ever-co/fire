// SPDX-License-Identifier: Apache-2.0
//! Services: the knowledge base's **definition**, and Fire's **instance** of one (spec F10).
//!
//! The two are never the same string and are never called the same thing (D-F10-8):
//!
//! - a **definition** is the knowledge base's: one file per engine or runtime, named by a slug
//!   and carried as a [`KbRef`]. [`ServiceDefinition`] follows
//!   `ever-co/fire-kb/schema/1/service.schema.json` field for field, and the schema wins over
//!   this type;
//! - an **instance** is Fire's: one registered copy of a definition, for one slot and one model
//!   file, with an id of its own, [`ServiceId`] (`svc_<ULID>`). Two instances of one definition
//!   can exist. Every record below that is Fire's names its instance by that id.
//!
//! A figure the operating system did not give is absent. It is never nought.
//!
//! The types that follow the knowledge base's schema are **closed**, because the schema's
//! objects are: a field they do not name is refused. Fire's own records follow F01's rule
//! instead (D-F01-6): they grow by optional fields, and a reader ignores one it does not know.

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::confine::Confinement;
use crate::kb::{Backend, MemoryPool};
use crate::measure::LoadReport;
use crate::recipe::{
    ArgvItem, Env, FirePath, HttpExpect, HttpMethod, KeyText, NameEnding, ParamRef,
};
use crate::{Act, KbRef, RunId, ServiceId, Timestamp};

// ── the definition: the knowledge base's ─────────────────────────────────────

/// Whether Fire starts the service itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Lifecycle {
    /// Fire starts, watches and stops the process.
    Managed,
    /// The process is somebody else's; Fire only asks it to do things. Not started by M3.
    External,
}

/// For an external service: what controlling it touches.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ServiceScope {
    /// The user's session.
    User,
    /// The system; elevation is needed.
    System,
}

/// A program's path for each operating-system family a definition is run on (spec F10,
/// D-F10-62). Each member is optional; the knowledge base's schema asks for at least one.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PerSystem {
    /// On Windows.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub windows: Option<FirePath>,
    /// On Linux.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub linux: Option<FirePath>,
    /// On macOS.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub macos: Option<FirePath>,
}

/// The program a definition runs: one path, or one per operating-system family (spec F10,
/// D-F10-62). A string reads as [`ProgramPath::One`] and is written back as it was; an object
/// reads as [`ProgramPath::PerSystem`]; nothing else reads.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, JsonSchema)]
#[serde(untagged)]
pub enum ProgramPath {
    /// The same path on every system.
    One(FirePath),
    /// A path per family.
    PerSystem(PerSystem),
}

impl<'de> Deserialize<'de> for ProgramPath {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Program;
        impl<'de> serde::de::Visitor<'de> for Program {
            type Value = ProgramPath;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a path, or an object of one path per operating-system family")
            }

            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<ProgramPath, E> {
                text.parse::<FirePath>()
                    .map(ProgramPath::One)
                    .map_err(E::custom)
            }

            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                map: A,
            ) -> Result<ProgramPath, A::Error> {
                PerSystem::deserialize(serde::de::value::MapAccessDeserializer::new(map))
                    .map(ProgramPath::PerSystem)
            }
        }
        deserializer.deserialize_any(Program)
    }
}

impl ProgramPath {
    /// The path for a machine whose `os.family` is `family` (`windows`, `linux`, `macos`).
    /// `None`: the definition names no program for that family.
    pub fn for_family(&self, family: &str) -> Option<&FirePath> {
        match self {
            Self::One(path) => Some(path),
            Self::PerSystem(per) => match family {
                "windows" => per.windows.as_ref(),
                "linux" => per.linux.as_ref(),
                "macos" => per.macos.as_ref(),
                _ => None,
            },
        }
    }

    /// Every path the definition states, each with the family it is for (`None` for a path
    /// that is the same on every system), in the order windows, linux, macos.
    pub fn paths(&self) -> Vec<(Option<&'static str>, &FirePath)> {
        match self {
            Self::One(path) => vec![(None, path)],
            Self::PerSystem(per) => [
                ("windows", per.windows.as_ref()),
                ("linux", per.linux.as_ref()),
                ("macos", per.macos.as_ref()),
            ]
            .into_iter()
            .filter_map(|(family, path)| path.map(|path| (Some(family), path)))
            .collect(),
        }
    }
}

impl From<FirePath> for ProgramPath {
    fn from(path: FirePath) -> Self {
        Self::One(path)
    }
}

/// What a managed service runs. `bin` and every reference are resolved by `fire-recipe` from
/// the parameters of the recipe variant that registers the definition; a definition has no
/// parameters of its own.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceExec {
    /// The program: a file an unpack manifest lists as executable. One path, or one per
    /// operating-system family, chosen for the machine when the definition is registered.
    /// Exactly one of `bin` and `container` is stated; the schema holds that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bin: Option<ProgramPath>,
    /// The service runs as a container instead of a program (the knowledge base's K07,
    /// D-K07-31; spec F10 §11). Absent: it runs as `bin`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<ContainerExec>,
    /// The arguments. The secret is never one of them: another user of the machine can read a
    /// process's arguments. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<ArgvItem>,
    /// Environment values added to the launcher's own. Empty: none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub env: Env,
    /// The form of the file [`ServiceRef::UpstreamKeyFile`] names. Absent: the file holds the
    /// secret alone. Stated only where that reference is used: `fire-recipe`'s check holds that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_file: Option<KeyFile>,
}

/// The form of the file that holds the start's secret, for a program that reads its key from a
/// settings file and from nowhere safer (spec F10, D-F10-142; the knowledge base's `R-K18-3`).
/// The file holds `text_before`, then the secret, and nothing after it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeyFile {
    /// What stands before the secret, on the same line.
    pub text_before: KeyText,
    /// How the file's name ends.
    pub name_ends: NameEnding,
}

/// A service that runs as a container: the image by its pin, the port its server listens on
/// inside, and whether the runtime is given the cards. Offered on Linux only.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ContainerExec {
    /// The image, by its pin's id.
    pub image: KbRef,
    /// The port the server listens on inside the container.
    pub port: u16,
    /// Whether the runtime is given the cards. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gpus: Option<ContainerGpus>,
    /// The container's shared-memory size, in mebibytes, 1 to [`SHM_MIB_MAX`] (spec F10,
    /// D-F10-124; the knowledge base's `KR-FREQ-10`). Absent: the runtime's default. Never the
    /// host's own shared memory. A size outside the range reads, so that the definition can be
    /// refused by name: `fire-recipe`'s check does (`RECIPE_INVALID`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schemars(range(min = 1, max = 1_048_576))]
    pub shm_mib: Option<u32>,
}

/// The largest shared-memory size a container definition may state, in mebibytes: the signed
/// schema's bound.
pub const SHM_MIB_MAX: u32 = 1_048_576;

/// Whether a container is given the machine's cards.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ContainerGpus {
    /// Every card.
    All,
    /// None.
    None,
}

/// The references that are a service definition's own, a closed list. Fire fills each in at
/// the moment it starts the process and at no other; none is ever in a plan or a journal.
///
/// They are written like a parameter's reference, and [`ServiceRef::of`] is the one function
/// that tells them from one. Every other reference in a definition is a parameter of the
/// recipe that registers it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum ServiceRef {
    /// The loopback port Fire chose for this start. One whole argument or environment value.
    #[serde(rename = "{port}")]
    Port,
    /// The secret Fire made for this start. Only ever one whole environment value.
    #[serde(rename = "{upstream_key}")]
    UpstreamKey,
    /// The path of a file under the instance's own folder, readable only by its owner, that
    /// holds that secret. One whole argument or environment value.
    #[serde(rename = "{upstream_key_file}")]
    UpstreamKeyFile,
    /// A folder of the instance's own that its program may write, kept across restarts and
    /// removed with the instance (spec F10, D-F10-122; the knowledge base's `KR-FREQ-9`). One
    /// whole argument or environment value, or the reference of a prefixed one.
    #[serde(rename = "{state_dir}")]
    StateDir,
}

impl ServiceRef {
    /// The reference as a definition writes it, braces included.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Port => "{port}",
            Self::UpstreamKey => "{upstream_key}",
            Self::UpstreamKeyFile => "{upstream_key_file}",
            Self::StateDir => "{state_dir}",
        }
    }

    /// The service's own reference a `{name}` in a definition is, if it is one of them and not
    /// a parameter of the registering recipe.
    pub fn of(reference: &ParamRef) -> Option<Self> {
        [
            Self::Port,
            Self::UpstreamKey,
            Self::UpstreamKeyFile,
            Self::StateDir,
        ]
        .into_iter()
        .find(|own| own.as_str().trim_matches(['{', '}']) == reference.name())
    }
}

/// The request of a `ready` or `proof` probe.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProbeHttp {
    /// The method.
    pub method: HttpMethod,
    /// The path and query, starting with `/`.
    pub path: String,
    /// The body: a file of the release, by its path there. Absent: the request has no such
    /// body. Never stated together with `multipart`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub body_ref: Option<String>,
    /// A form, as a recipe's request sends one: part name to a literal or an artifact (the
    /// knowledge base's K07, D-K07-13). Absent: the request has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub multipart: Option<BTreeMap<String, crate::recipe::MultipartValue>>,
}

/// One request to the service on the loopback address, and what its answer must be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceProbe {
    /// The request.
    pub http: ProbeHttp,
    /// What the answer must be.
    pub expect: HttpExpect,
    /// How long the probe is asked before it counts as failed, in seconds. Stated by every
    /// definition: a request with no bound is a start that can hang.
    pub timeout_s: u32,
}

/// The signal a process is asked to end with, on the systems that have signals.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StopSignal {
    /// The termination signal.
    Term,
    /// The interrupt signal.
    Int,
    /// The kill signal: no asking.
    Kill,
}

/// How the process is asked to end, and how long it is given before it is ended for certain.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StopPolicy {
    /// The signal it is asked with.
    pub signal: StopSignal,
    /// Seconds it is given after being asked. `0` is stated and means none; it is never the
    /// meaning of an absent value, because the field is required.
    pub grace_s: u32,
}

/// Whether a process that ends by itself is started again.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum RestartMode {
    /// Never.
    Never,
    /// When it ended by itself, up to the stated number of times in ten minutes.
    OnFailure,
}

/// What happens when the process ends by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RestartPolicy {
    /// The policy.
    pub policy: RestartMode,
    /// The number of ends by itself inside ten minutes at which the instance is no longer
    /// started again: fewer are each followed by a restart, and the end that makes this many
    /// is `degraded` (spec F10, D-F10-19). Required by the schema with `on-failure`. Absent
    /// with `on-failure` (a release that predates the requirement): no restart is made — an
    /// unstated limit is not "unlimited" (spec F10, §3.3).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_in_10_min: Option<u32>,
}

/// Whether the plan's memory for the slot is checked against the machine before a start.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryClaimMode {
    /// The planner's figure for the slot is the claim.
    Planner,
    /// The service claims nothing; nothing is checked.
    None,
}

/// A switch the knowledge base states as a word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Switch {
    /// On.
    On,
    /// Off.
    Off,
}

/// What the program is known to do beside serving. Each member is absent when the knowledge
/// base does not state it, which is shown as "not stated" and is never read as `off`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Hardening {
    /// Whether the program replaces its own files. A managed definition must state `off`; one
    /// that states `on` is refused, because it is no longer the artifact that was pinned.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub self_update: Option<Switch>,
    /// Whether it reports how it is used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage_stats: Option<Switch>,
    /// Whether it uses services outside the machine.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cloud_features: Option<Switch>,
    /// What network its processes use (the knowledge base's `KR-49`; spec F10, D-F10-65).
    /// Stated on a service definition only. Absent: not stated, which a start asks for as
    /// `none`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<NetworkUse>,
}

/// What network a service's processes use, as its definition states it (spec F10, D-F10-65).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NetworkUse {
    /// They open no connection, though they may listen on their port.
    None,
    /// They connect to each other on the loopback address.
    Loopback,
    /// They connect beyond the machine.
    Any,
}

impl NetworkUse {
    /// The word as the knowledge base writes it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Loopback => "loopback",
            Self::Any => "any",
        }
    }
}

/// Which of Fire's protocol shapes an engine uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AdapterKind {
    /// The engine is asked at its prefix followed by Fire's own path; nothing is rewritten.
    Passthrough,
    /// Requests and answers are mapped field by field.
    Rewrite,
    /// A job is submitted, polled and fetched.
    SubmitPollFetch,
    /// A socket is relayed.
    WsProxy,
}

/// A route of the model endpoint, as the knowledge base names it.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    /// Chat completions.
    Chat,
    /// Text completions.
    Completions,
    /// Responses.
    Responses,
    /// Messages.
    Messages,
    /// Embeddings.
    Embeddings,
    /// Reranking.
    Rerank,
    /// Speech to text.
    AudioTranscriptions,
    /// Speech to translated text.
    AudioTranslations,
    /// Text to speech.
    AudioSpeech,
    /// Images from text.
    ImagesGenerations,
    /// Images edited.
    ImagesEdits,
    /// Video.
    Videos,
    /// A realtime session.
    Realtime,
    /// The list of models.
    Models,
}

/// How a request carries the per-start secret to a service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum UpstreamAuth {
    /// The program takes no credential, and its port is then open to every program on the
    /// machine. Said in the preview and in the status; never hidden.
    None,
    /// As a bearer credential in the authorisation header.
    Bearer,
}

/// What a service speaks.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceApi {
    /// The protocol shape.
    pub adapter: AdapterKind,
    /// The routes it serves, at least one.
    pub routes: Vec<Route>,
    /// How the per-start secret is presented.
    pub auth: UpstreamAuth,
}

/// One service as `service.schema.json` defines it: the object under `service` in the
/// knowledge base's file, which is what `index/services.json` carries per engine.
///
/// The schema requires `exec`, `stop`, `restart`, `hardening` and `api` of a `managed`
/// definition and forbids it `scope`; the type keeps them optional because the schema's object
/// does, and `fire-engines` refuses a managed definition that lacks one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ServiceDefinition {
    /// The definition's slug. Not an instance: see the module's note.
    pub id: KbRef,
    /// Whether Fire starts it.
    pub lifecycle: Lifecycle,
    /// For an external service: what controlling it touches. Absent for a managed one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<ServiceScope>,
    /// What is run. Absent: the definition is not one Fire can start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exec: Option<ServiceExec>,
    /// Asked until each holds or its time is up, while the process is watched. At least one.
    /// Ready means only that the program answers.
    pub ready: Vec<ServiceProbe>,
    /// Made once on every start, after `ready`: a real request. Empty: the definition states
    /// no proof, the start is ready after `ready` alone, and the status says the instance was
    /// never proven.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub proof: Vec<ServiceProbe>,
    /// How it is stopped. Absent: not stated; Fire's own bound applies, never "no grace".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stop: Option<StopPolicy>,
    /// Whether it is restarted. Absent: not stated, and no restart is made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restart: Option<RestartPolicy>,
    /// Whether the plan's memory is checked before a start. Absent: as `none` — nothing is
    /// checked, and the status says so.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub memory_claim: Option<MemoryClaimMode>,
    /// What the program does beside serving. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hardening: Option<Hardening>,
    /// What it speaks. Absent: not stated; the engine's adapter file is then the only
    /// statement of its routes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub api: Option<ServiceApi>,
    /// How the program numbers devices and how one is selected, per backend of the builds it
    /// serves (spec F10, D-F10-63). Empty: nothing is ever selected, and the definition is
    /// written as it was before there could be.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub devices: BTreeMap<Backend, DeviceSelect>,
}

/// How a program numbers the devices of one backend (spec F10, D-F10-63).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeviceOrder {
    /// The Vulkan loader's list.
    Loader,
    /// The vendor runtime's own order.
    Runtime,
    /// The platform's list.
    Platform,
    /// One device only: nothing is ever selected.
    Single,
}

/// What a program's device selector takes (spec F10, D-F10-63).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeviceIdentifier {
    /// The vendor's id of the device, as the probe reads it (`gpus[].uuid`).
    Uuid,
    /// The device's position in the Vulkan loader's list, read at the start and found by the
    /// device's Vulkan UUID (`gpus[].vulkan_uuid`).
    VulkanIndex,
    /// Nothing to select one device by.
    None,
}

impl DeviceIdentifier {
    /// The word the knowledge base writes.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Uuid => "uuid",
            Self::VulkanIndex => "vulkan_index",
            Self::None => "none",
        }
    }
}

/// One backend's devices, as a definition states them (spec F10, D-F10-63).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeviceSelect {
    /// How the program numbers them.
    pub order: DeviceOrder,
    /// What the selector takes. Absent exactly with `order: single`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identifier: Option<DeviceIdentifier>,
    /// The environment variable the selector is handed in. Present exactly with `uuid` and
    /// `vulkan_index`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
}

/// The one device an instance is started on, as F04 resolved it when it registered the
/// instance (spec F04, D-F04-117): what a start maps to the program's selector (D-F10-63).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeviceChoice {
    /// The plan's device, by its stable id in the machine profile.
    pub device: String,
    /// The backend of the build the instance runs.
    pub backend: Backend,
    /// What the selector takes.
    pub identifier: DeviceIdentifier,
    /// The device's identifier of that kind, as the profile states it: its UUID, or its Vulkan
    /// UUID — or what `key_kind` says it is instead.
    pub key: String,
    /// What `key` is where it is not the identifier's own kind (spec F04, D-F04-145; F10,
    /// D-F10-85). Absent: it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_kind: Option<DeviceKeyKind>,
    /// The environment variable the selector is handed in.
    pub env: String,
}

/// What a [`DeviceChoice`]'s key is, where it is not the identifier's own kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeviceKeyKind {
    /// The device's bus address, `0000:01:00.0`: the plan was made before the Vulkan loader that
    /// reads the device's Vulkan UUID was installed, and each start finds the device in the
    /// loader's list by the bus address the loader reports for it (spec F04, D-F04-145; F10,
    /// D-F10-85).
    BusAddress,
}

impl DeviceKeyKind {
    /// The word a record writes.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::BusAddress => "bus_address",
        }
    }
}

/// A change made to a request before it is sent to an engine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub enum RequestPre {
    /// Audio is converted to 16 kHz WAV.
    #[serde(rename = "audio_to_wav_16k")]
    AudioToWav16k,
    /// An image is converted to PNG.
    #[serde(rename = "image_to_png")]
    ImageToPng,
    /// Fields the engine does not know are removed.
    #[serde(rename = "strip_unknown_fields")]
    StripUnknownFields,
}

/// A part of an answer Fire fills in when the engine does not give it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ResponseFill {
    /// Subtitles in the SRT form.
    Srt,
    /// Subtitles in the VTT form.
    Vtt,
    /// Plain text.
    Text,
    /// The verbose JSON form.
    VerboseJson,
    /// An image as base-64 inside JSON.
    B64Json,
    /// The usage counts.
    Usage,
}

/// An engine's adapter as `adapter.schema.json` defines it: the object under `adapter` in the
/// knowledge base's file, which is what `index/adapters.json` carries per engine. It is the one
/// statement of an engine's routes Fire reads; a service's `api` repeats it, and where both are
/// there and differ the model is not served (spec F11, D-F11-13).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdapterDefinition {
    /// The protocol shape.
    pub kind: AdapterKind,
    /// The routes the engine serves, at least one.
    pub routes: Vec<Route>,
    /// What stands before Fire's own path when the engine is asked. Absent: nothing does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path_prefix: Option<String>,
    /// Changes made to a request first. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub request_pre: Vec<RequestPre>,
    /// Parts of an answer Fire fills in. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub response_fill: Vec<ResponseFill>,
    /// For `rewrite`: request fields, Fire's name to the engine's. Absent: none is mapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_map: Option<BTreeMap<String, String>>,
    /// For `rewrite`: answer fields, the engine's name to Fire's. Absent: none is mapped.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub response_map: Option<BTreeMap<String, String>>,
    /// For `submit_poll_fetch`: the workflow, a file of the release. Absent: there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub workflow: Option<String>,
    /// How many sessions the engine holds at once. Absent: not stated, which is not "one" and
    /// not "any number".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_sessions: Option<u32>,
    /// Whether one process serves exactly one model. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub one_model_per_process: Option<bool>,
    /// What the engine lacks that makes this adapter more than a `passthrough` with no helper,
    /// in one sentence (spec F11, `R-F-M6-1`). Absent: it is not more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Per route, the top-level request members the engine accepts: what
    /// `strip_unknown_fields` keeps (spec F11, D-F11-44, `R-F-M6-2`). Absent: no list, and an
    /// adapter that asks to strip is not used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub accepted_fields: Option<BTreeMap<Route, Vec<String>>>,
    /// Per route and media helper, the form part the helper converts (spec F11, D-F11-46,
    /// `R-F-M6-3`). Absent: the public shape's own part.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media_parts: Option<BTreeMap<Route, BTreeMap<MediaHelper, String>>>,
    /// How the engine's own jobs are submitted, followed and fetched (spec F11, D-F11-47,
    /// `R-F-M6-4`). Absent: the engine states none, and `submit_poll_fetch` cannot be used.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub jobs: Option<AdapterJobs>,
}

/// A media helper that converts one part of a form (spec F11, D-F11-46): the two words of
/// [`RequestPre`] that convert a file.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
pub enum MediaHelper {
    /// Audio to 16 kHz WAV.
    #[serde(rename = "audio_to_wav_16k")]
    AudioToWav16k,
    /// An image to PNG.
    #[serde(rename = "image_to_png")]
    ImageToPng,
}

/// How an engine's own jobs are submitted, followed and fetched (spec F11, D-F11-47). Each path
/// is the engine's, from its root. After submission, paths may use `{id}` once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdapterJobs {
    /// Where a job is submitted, with the client's body.
    pub submit: String,
    /// Where its status is asked.
    pub status: String,
    /// Where its result is fetched. May include one `{result}` segment with `result_at`.
    pub result: String,
    /// Where it is cancelled. Absent: the engine has no way to, and a job deleted while it runs
    /// is dropped by Fire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancel: Option<String>,
    /// Where the engine's id of the job is in the submit's answer, a dotted path.
    pub id_at: String,
    /// Dotted path to a filename in the finished job's status (D-F11-119).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_at: Option<String>,
    /// Name of the single query parameter to carry the filename from `result_at`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_param: Option<String>,
    /// Dotted path to the submitted job's id in every status. Required with `result_param`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status_id_at: Option<String>,
    /// When the status answer says the job is done.
    pub done_when: JobCondition,
    /// When the status answer says the job failed.
    pub failed_when: JobCondition,
    /// When the engine reports cancellation, independently of the optional cancel request.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cancelled_when: Option<JobCondition>,
}

/// A condition on a status answer: the value at a dotted path equals a stated value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct JobCondition {
    /// The dotted path, `status` or `data[0].state`.
    pub path: String,
    /// The value it must equal.
    pub eq: JobValue,
}

/// A value a job's condition compares with: a string, a number with every digit it was written
/// with, or a boolean.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum JobValue {
    /// A boolean.
    Bool(bool),
    /// A number.
    Number(serde_json::Number),
    /// A string.
    Text(String),
}

// ── the instance: Fire's ─────────────────────────────────────────────────────

/// One argument or environment value of a registered instance, after `fire-recipe` resolved
/// the definition against the recipe's parameters.
///
/// A JSON string is always text and is used exactly as it is, braces included. One of the
/// service's own references is an object, so that text which happens to look like a reference
/// — a parameter's value may hold a brace — can never be taken for one.
///
/// Two more values are objects for the same reason, and for one more: **where a person's state
/// root is, and where the store keeps a file, are never written into a plan, a review or the
/// digest of an action list** (spec F04, D-F04-45). Both are a place on this machine, and each
/// becomes the absolute path, with this system's separators, at the moment a program is started
/// and at no other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum ResolvedValue {
    /// Text, final.
    Text(String),
    /// A value only a start has: `{ "late": "{port}" }`.
    Late {
        /// Which of the service's own references is filled in when the process starts.
        late: ServiceRef,
    },
    /// A file or a folder under the state root: `{ "path": "engines/example/b1" }`. Whoever
    /// starts the program hands it the absolute path on this machine, exactly as it does for
    /// the program's own `bin`.
    Path {
        /// The path relative to the state root, with forward slashes. Never absolute, never
        /// `..`, never empty.
        path: String,
    },
    /// The stored file of an artifact: `{ "stored": "<pin id>" }`. The store gives its path,
    /// and only once the file is verified, so an action that was resolved before the file was
    /// fetched names the pin and nothing else. The executor replaces it with the `path` the
    /// store answers before a service is registered or a program is run; an instance's record
    /// never holds one, and a start that finds one refuses it.
    Stored {
        /// The artifact, by its pin's id.
        stored: KbRef,
    },
    /// The folder of a model's build: `{ "stored_folder": "<pin id>" }`, the build named by
    /// its main pin (spec F04, D-F04-175). The store lays the folder out and gives its path,
    /// and only once every file of it is verified. The executor replaces it with that `path`
    /// exactly as it replaces `stored`; an instance's record never holds one, and a start that
    /// finds one refuses it.
    StoredFolder {
        /// The build, by the id of its main pin.
        stored_folder: KbRef,
    },
    /// A literal and, after it, a place on this machine or a value only a start has, as **one**
    /// value: `{ "prefix": "127.0.0.1:", "then": { "late": "{port}" } }` (spec F04, D-F04-172).
    /// It is joined at the moment the program is started and at no other, so that a plan, a
    /// review and a digest never hold the absolute path. A prefixed text is not this: it is
    /// text, joined when the recipe is resolved.
    Prefixed {
        /// The literal the value begins with.
        prefix: String,
        /// What follows it.
        then: JoinedValue,
    },
}

/// What follows the literal of a prefixed value (spec F04, D-F04-172): one of the values that
/// are not text. Never text, which is joined when the recipe is resolved, and never another
/// prefixed value.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum JoinedValue {
    /// A value only a start has: the port, the secret's file or the instance's own folder.
    /// Never the secret itself, which is only ever one whole environment value.
    Late {
        /// Which of the service's own references is filled in when the process starts.
        late: ServiceRef,
    },
    /// A file or a folder under the state root.
    Path {
        /// The path relative to the state root, with forward slashes.
        path: String,
    },
    /// The stored file of an artifact, which the executor replaces with its `path`.
    Stored {
        /// The artifact, by its pin's id.
        stored: KbRef,
    },
    /// The folder of a model's build, which the executor replaces with its `path`.
    StoredFolder {
        /// The build, by the id of its main pin.
        stored_folder: KbRef,
    },
}

/// A resolved value as what it is, whatever literal stands before it: what
/// [`ResolvedValue::split`] answers, so that whoever reads a value reads a whole one and a
/// prefixed one in one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Whole<'a> {
    /// Text, final.
    Text(&'a str),
    /// A value only a start has.
    Late(ServiceRef),
    /// A path under the state root.
    Path(&'a str),
    /// The stored file of an artifact, by its pin's id.
    Stored(&'a KbRef),
    /// The folder of a model's build, by the id of the build's main pin.
    StoredFolder(&'a KbRef),
}

impl ResolvedValue {
    /// The literal that stands before the value — empty where there is none — and the value.
    pub fn split(&self) -> (&str, Whole<'_>) {
        match self {
            Self::Text(text) => ("", Whole::Text(text)),
            Self::Late { late } => ("", Whole::Late(*late)),
            Self::Path { path } => ("", Whole::Path(path)),
            Self::Stored { stored } => ("", Whole::Stored(stored)),
            Self::StoredFolder { stored_folder } => ("", Whole::StoredFolder(stored_folder)),
            Self::Prefixed { prefix, then } => (
                prefix,
                match then {
                    JoinedValue::Late { late } => Whole::Late(*late),
                    JoinedValue::Path { path } => Whole::Path(path),
                    JoinedValue::Stored { stored } => Whole::Stored(stored),
                    JoinedValue::StoredFolder { stored_folder } => {
                        Whole::StoredFolder(stored_folder)
                    }
                },
            ),
        }
    }
}

/// What an instance runs, with every parameter resolved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecordedExec {
    /// The program, relative to the state root, with forward slashes. Empty, and not written,
    /// for an instance that runs as a container: a record holds exactly one of the two (spec
    /// F10, D-F10-102).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub bin: String,
    /// The container the instance runs as, in place of a program (spec F10, D-F10-102). Absent:
    /// it runs `bin`, and the record is written as it was before there could be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub container: Option<RecordedContainer>,
    /// The arguments, in order. The port is a late value; the secret is never an argument; a
    /// folder or a file under the state root is a `path`, never text.
    #[serde(default)]
    pub args: Vec<ResolvedValue>,
    /// The definition's environment values by name. The secret is a late value: its text is
    /// never in this record.
    #[serde(default)]
    pub env: BTreeMap<String, ResolvedValue>,
    /// The form of the secret's file, as the definition states it (D-F10-142). Absent: the file
    /// holds the secret alone, and the record is written as it was before there could be one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key_file: Option<KeyFile>,
}

/// The container an instance runs as (spec F10, D-F10-102): the image by its digest, on the
/// runtime the profile reported, with the port its server listens on inside.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct RecordedContainer {
    /// The runtime, by its kind. Never a path: the probe's table says where its program is.
    pub runtime: crate::profile::ContainerRuntime,
    /// The image, by its pin's id.
    pub image: KbRef,
    /// The image by its digest: `<image>@sha256:<the pin's digest>`.
    pub reference: String,
    /// The port the server listens on inside the container.
    pub port: u16,
    /// Whether the runtime is given every card.
    #[serde(default)]
    pub gpus: bool,
    /// The container's shared-memory size, in mebibytes, as its definition states it (spec
    /// F10, D-F10-124). Absent: the runtime's default, and the record is written as it was
    /// before a definition could state one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shm_mib: Option<u32>,
}

/// Where Fire's files appear inside a container instance (spec F10, D-F10-104): each path under
/// the state root a value names, read-only, at `<this>/<path>`, and the instance's own folder,
/// read-write, at `<this>/instance`.
pub const CONTAINER_ROOT: &str = "/fire";

/// The folder of [`CONTAINER_ROOT`] the instance's own folder is mounted at.
pub const CONTAINER_INSTANCE: &str = "instance";

/// A container as its runtime reports it (spec F04, D-F04-150; F10, D-F10-101).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct InspectedContainer {
    /// The digest of the image it was made from, `sha256:` and 64 hexadecimal characters, as
    /// the runtime wrote it. `None`: it said none.
    pub image_digest: Option<String>,
    /// When the runtime says it started the container, exactly as it wrote it: an identity,
    /// compared as text. `None`: it said none.
    pub started: Option<String>,
    /// Whether it runs now.
    pub running: bool,
    /// Its labels.
    pub labels: BTreeMap<String, String>,
}

/// What the engine of an instance was registered to serve: the values its process is started
/// with, which are the ones the plan's memory was computed for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServedWith {
    /// The context served, in tokens. Absent: the slot has no context (it is not a text slot).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// How many sequences the engine serves at once. At least 1.
    pub sequences: u32,
}

/// What has to stay available beside a claim on memory the whole machine lives in (spec F10,
/// D-F10-141): the larger of a fixed amount and a share of what is available, and what the
/// thresholds keep on top. The knowledge base's margin, carried as it was stated, so that a start
/// works it out from the memory that is available then.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MemoryFloor {
    /// At least this much, in bytes.
    pub bytes: u64,
    /// At least this share of what is available, in hundredths of a per cent: 1500 is 15 %.
    /// Absent: the rule states no share.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub share_per_10000: Option<u32>,
    /// What is kept on top of the larger of the two, in bytes. Absent: nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub headroom_bytes: Option<u64>,
}

impl MemoryFloor {
    /// The whole a share is counted in.
    const WHOLE: u128 = 10_000;

    /// A margin as the knowledge base states it: a fixed amount, a share in per cent, and what
    /// the thresholds keep on top. `None`: it keeps nothing.
    pub fn stated(bytes: u64, percent: Option<f64>, headroom_bytes: u64) -> Option<Self> {
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss)]
        let share_per_10000 = percent
            .map(|percent| (percent * 100.0).round().clamp(0.0, 10_000.0) as u32)
            .filter(|share| *share > 0);
        let keeps = bytes > 0 || share_per_10000.is_some() || headroom_bytes > 0;
        keeps.then_some(Self {
            bytes,
            share_per_10000,
            headroom_bytes: (headroom_bytes > 0).then_some(headroom_bytes),
        })
    }

    /// How much has to stay available where `available` bytes are.
    pub fn kept(&self, available: u64) -> u64 {
        let share = u128::from(available) * self.share() / Self::WHOLE;
        self.bytes
            .max(u64::try_from(share).unwrap_or(u64::MAX))
            .saturating_add(self.headroom_bytes.unwrap_or(0))
    }

    /// How much more has to become available, where `available` bytes are, before `claimed`
    /// bytes can be taken and the floor stays. Nought: they can be taken now.
    pub fn short(&self, claimed: u64, available: u64) -> u64 {
        if claimed <= available.saturating_sub(self.kept(available)) {
            return 0;
        }
        let claimed = claimed.saturating_add(self.headroom_bytes.unwrap_or(0));
        // The least that holds the claim beside a share of itself, the share rounded down as
        // `kept` rounds it.
        let by_share = Self::WHOLE
            .checked_sub(self.share())
            .filter(|rest| *rest > 0)
            .map_or(u128::MAX, |rest| {
                u128::from(claimed.saturating_sub(1)) * Self::WHOLE / rest + 1
            });
        let wanted = claimed
            .saturating_add(self.bytes)
            .max(u64::try_from(by_share).unwrap_or(u64::MAX));
        wanted.saturating_sub(available)
    }

    fn share(&self) -> u128 {
        u128::from(self.share_per_10000.unwrap_or(0)).min(Self::WHOLE)
    }
}

/// One part of what the plan says an instance will hold.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ClaimedMemory {
    /// The device: `ram`, or a stable device id of the machine profile.
    pub device: String,
    /// The kind of memory on that device.
    pub pool: MemoryPool,
    /// How much, in bytes.
    pub bytes: u64,
    /// What has to stay available beside it when an instance is started (spec F10, D-F10-141).
    /// Absent: the plan's budget did not come from the memory that was available, and a start
    /// compares the claim with what is available and nothing more.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub floor: Option<MemoryFloor>,
}

/// What the plan says an instance will hold, per device. Which bytes of a memory plan are the
/// claim is F06's to say.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct MemoryClaim(pub Vec<ClaimedMemory>);

/// What an instance is registered as: a definition with every parameter of the registering
/// recipe resolved, for one slot and one model file. `fire-recipe` makes it; `fire-engines`
/// gives it an id and writes it as a [`ServiceRecord`]. It is the one shape the two crates
/// hand each other.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServiceSpec {
    /// The definition it is an instance of, by the knowledge base's slug.
    pub definition: KbRef,
    /// The engine or runtime the definition belongs to.
    pub engine: KbRef,
    /// The slot it serves.
    pub slot: String,
    /// The model it serves, by the knowledge base's id.
    pub model: KbRef,
    /// The model file, by its pin's id.
    pub artifact: KbRef,
    /// What is run.
    pub exec: RecordedExec,
    /// The definition's `ready` probes, at least one.
    pub ready: Vec<ServiceProbe>,
    /// The definition's `proof` probes. Empty: the definition states none.
    #[serde(default)]
    pub proof: Vec<ServiceProbe>,
    /// How it is stopped.
    pub stop: StopPolicy,
    /// Whether it is restarted.
    pub restart: RestartPolicy,
    /// What the engine is started to serve.
    pub serve: ServedWith,
    /// What the plan says it will hold. Absent: the definition says `memory_claim: none` or
    /// states nothing, or the plan stated no memory. Then nothing is checked before a start;
    /// it is never read as a claim of nought.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<MemoryClaim>,
    /// What it speaks.
    pub api: ServiceApi,
    /// The one device the instance is started on (spec F04, D-F04-117; F10, D-F10-63).
    /// Absent: nothing is selected — one card, the processor, or a backend of one device — and
    /// the record is written as it was before there could be.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<DeviceChoice>,
    /// What network the definition says its processes use, copied when the instance is
    /// registered (spec F10, D-F10-65). Absent: the definition does not state it, which a
    /// start asks for as `none`; a record written before there could be reads as it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<NetworkUse>,
    /// How the engine is started to draft tokens (spec F06, D-F06-114). Absent: the knowledge
    /// base does not say, which is never read as "it drafts nothing".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drafting: Option<Drafting>,
    /// For an instance of an install Fire did not make, which Fire never starts, stops,
    /// updates or removes: where the scan found it answering (spec F10, D-F10-130). Its `exec`
    /// is then empty. Absent: Fire starts the instance itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external: Option<ExternalInstall>,
}

/// How an engine drafts tokens ahead and checks them, in place of making each in turn (spec F06,
/// D-F06-114). How much that gains depends on the text, so a speed measured with it is compared
/// with no speed measured without.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Drafting {
    /// The method, in the knowledge base's word for it: `none` where nothing is drafted, and
    /// `unstated` where it is not known.
    pub method: String,
    /// The file that drafts. Absent: nothing is drafted, or the model drafts by itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drafter: Option<Drafter>,
}

impl Drafting {
    /// Nothing is drafted.
    pub const NONE: &'static str = "none";
    /// Not known, which is not the same as [`Drafting::NONE`].
    pub const UNSTATED: &'static str = "unstated";
    /// A second model drafts: the meaning of a build's part of role [`Drafting::PART`].
    pub const DRAFT_MODEL: &'static str = "draft-model";
    /// The role of the part of a build that drafts for it (the knowledge base's R-F06-7).
    pub const PART: &'static str = "draft";

    /// Whether tokens are drafted, as far as it is known.
    pub fn is_on(&self) -> bool {
        self.method != Self::NONE && self.method != Self::UNSTATED
    }
}

/// The file that drafts for a model, as a pin of the release.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Drafter {
    /// The file, by its pin's id.
    pub artifact: KbRef,
    /// The file's SHA-256.
    pub sha256: String,
}

/// An install Fire did not make, as an instance of it is registered (spec F10, D-F10-130).
/// Everything here is what the scan found; nothing of it was checked by Fire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExternalInstall {
    /// The loopback port its server answered on when the scan asked it.
    pub port: u16,
    /// What controlling it would touch: the user's session or the system.
    pub scope: ServiceScope,
    /// Where the install is, as the probe shows it. Absent: the probe did not say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub install: Option<String>,
    /// The scan specification that found it, by the knowledge base's id.
    pub found_by: KbRef,
    /// The accounts its server may run as, as the system writes each (`uid:<n>` on Linux and
    /// macOS, an account's identifier on Windows): at `user` scope the person Fire runs as, who
    /// owns the install's files; at `system` scope the install's service account and the
    /// system's own accounts. A socket on its port owned by any other is not the install's
    /// (`EXTERNAL_NOT_ITS_OWNER`). Empty: none is known, and nothing is asked of it.
    #[serde(default)]
    pub owners: Vec<String>,
}

/// `services/<service_id>/service.json`: an instance as it was registered. Written once and
/// never rewritten; a changed parameter is a new instance.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServiceRecord {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The instance.
    pub service_id: ServiceId,
    /// The run that registered it.
    pub run_id: RunId,
    /// The knowledge-base release the definition was read from.
    pub kb_release: u64,
    /// When it was registered.
    pub registered: Timestamp,
    /// What it was registered as. Its members are members of this document.
    #[serde(flatten)]
    pub spec: ServiceSpec,
}

/// The states of an instance. The list is closed, and so are the moves (spec F10, D-F10-18).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ServiceState {
    /// The record exists; nothing has been started.
    Registered,
    /// A process exists and is not ready.
    Starting,
    /// Ready and proven; requests may be routed to it.
    Ready,
    /// Fire is ending it.
    Stopping,
    /// Ended because Fire was asked to.
    Stopped,
    /// Ended by itself, or failed to start; the status carries the report.
    Exited,
    /// Ended by itself more often than its limit allows; not started again until asked.
    Degraded,
}

impl ServiceState {
    /// Every state.
    pub const ALL: [Self; 7] = [
        Self::Registered,
        Self::Starting,
        Self::Ready,
        Self::Stopping,
        Self::Stopped,
        Self::Exited,
        Self::Degraded,
    ];

    /// Whether an instance in this state may move to `next`. A move that is not in the table
    /// is refused and changes nothing. From `degraded` the one move is made only on an
    /// explicit request, which clears the count.
    ///
    /// `degraded` is reached from `exited` and from nowhere else: every end by itself is
    /// `exited` first, and the one that is as many as the limit allows is then `degraded`.
    pub const fn may_move_to(self, next: Self) -> bool {
        matches!(
            (self, next),
            (
                Self::Registered | Self::Stopped | Self::Exited | Self::Degraded,
                Self::Starting
            ) | (Self::Starting, Self::Ready | Self::Exited | Self::Stopping)
                | (Self::Ready, Self::Exited | Self::Stopping)
                | (Self::Stopping, Self::Stopped)
                | (Self::Exited, Self::Degraded)
        )
    }

    /// Whether an instance in this state may be unregistered: only when no process exists.
    pub const fn may_unregister(self) -> bool {
        matches!(
            self,
            Self::Registered | Self::Stopped | Self::Exited | Self::Degraded
        )
    }

    /// Whether a process exists for an instance in this state.
    pub const fn has_process(self) -> bool {
        matches!(self, Self::Starting | Self::Ready | Self::Stopping)
    }
}

/// The clock a process's creation time was read from. The systems do not count alike, so the
/// figure is kept as the system gave it and is compared only with a reading of the same clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StartClock {
    /// Windows: intervals of 100 nanoseconds since 1601-01-01 UTC.
    WindowsFiletime,
    /// Linux: clock ticks since the machine booted.
    LinuxBootTicks,
    /// macOS: microseconds since 1970-01-01 UTC.
    UnixMicros,
}

/// The system's own creation time of a process, exactly as the system reported it.
///
/// It is an identity, not a time to show: two readings name the same process only when both
/// members are equal. It is never converted, so nothing is lost to rounding.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
pub struct ProcessStart {
    /// The count, in the unit of `clock`.
    pub ticks: u64,
    /// The clock the count is of.
    pub clock: StartClock,
}

/// `services/<service_id>/pid.json`: enough to recognise a process as one Fire started.
/// Written after a spawn, removed at stop. A process is the recorded one only if it exists,
/// its creation time equals `started` and its program is `exe`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct PidRecord {
    /// The process id.
    pub pid: u32,
    /// The system's own creation time of that process.
    pub started: ProcessStart,
    /// The program's file, relative to the state root, with forward slashes.
    pub exe: String,
    /// The loopback port the process was told to listen on.
    pub port: u16,
    /// The process id of the Fire that started it.
    pub fire_pid: u32,
    /// When this record was written.
    pub at: Timestamp,
    /// How the launcher confined the process, as it applied it (spec F10, D-F10-70). Absent:
    /// a record written before there could be — "not recorded", never "confined".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confinement: Option<Confinement>,
    /// The account the process runs as, when it is not Fire's own: the engines' account at
    /// system scope (spec F19, D-F19-62). Absent: Fire's own account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

/// Who ended a process.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EndedBy {
    /// It ended without Fire asking: it exited, crashed, or something else ended it.
    Itself,
    /// Fire ended it: a stop, a failed start, a cancel, or Fire's own end.
    Fire,
}

/// When in an instance's life its process ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ExitPhase {
    /// Before it was ready: while loading, or during its proof.
    Starting,
    /// While it was ready.
    Ready,
    /// While Fire was stopping it.
    Stopping,
}

/// How a process ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ExitReport {
    /// When Fire saw that it had ended.
    pub at: Timestamp,
    /// The exit code as the system reports it. Absent: it was ended by a signal or by Fire and
    /// no code exists. Absent is never `0`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<i64>,
    /// The signal that ended it, as the system numbers it. Absent: it was not ended by a
    /// signal, or the system has none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub signal: Option<i32>,
    /// Who ended it.
    pub by: EndedBy,
    /// When in its life it ended.
    pub phase: ExitPhase,
    /// The ids of the release's troubleshooting articles whose declared signal matched the
    /// exit code or the end of the captured output. Empty: no article's signal matched — which
    /// says nothing about why it ended.
    #[serde(default)]
    pub fixes: Vec<KbRef>,
    /// Where the captured output is, relative to the state root, with forward slashes.
    pub log: String,
}

/// Why a start fails. The list is closed and each code has one sentence (spec F10, D-F10-17).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum StartError {
    /// The definition's lifecycle is one this build does not start.
    LifecycleNotBuilt,
    /// The definition says the program replaces its own files.
    HardeningRefused,
    /// The definition sets an environment name that changes what a process loads.
    EnvReserved,
    /// The definition never uses the port Fire chooses.
    PortNotTaken,
    /// The program is not the one that was unpacked.
    ManifestMismatch,
    /// The claim exceeds what is free now.
    MemoryNotAvailable,
    /// The system would not create the process.
    SpawnRefused,
    /// Every attempt found its port taken by someone else.
    PortUnavailable,
    /// The process ended while loading.
    ExitedBeforeReady,
    /// A `ready` probe did not hold within its time.
    ReadyTimeout,
    /// A `proof` probe did not hold.
    ProofFailed,
    /// The program listens on more than the loopback address.
    NotLoopback,
    /// The device the plan was made for is not among those the machine lists now (D-F10-63).
    DeviceNotFound,
    /// An instance Fire did not install does not answer, and Fire does not start it
    /// (D-F10-130).
    ExternalNotRunning,
    /// An instance Fire did not install was asked to be stopped, restarted or changed, which
    /// Fire never does (D-F10-130).
    ExternalNotFires,
    /// What listens on the port of an instance Fire did not install is another account's than
    /// the install's, or its owner could not be read (D-F10-130).
    ExternalNotItsOwner,
    /// The caller's cancel flag was set.
    Cancelled,
}

impl StartError {
    /// Every code.
    pub const ALL: [Self; 17] = [
        Self::LifecycleNotBuilt,
        Self::HardeningRefused,
        Self::EnvReserved,
        Self::PortNotTaken,
        Self::ManifestMismatch,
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
    ];

    /// The code as it is written in a journal line, a status and a command's `reason`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::LifecycleNotBuilt => "LIFECYCLE_NOT_BUILT",
            Self::HardeningRefused => "HARDENING_REFUSED",
            Self::EnvReserved => "ENV_RESERVED",
            Self::PortNotTaken => "PORT_NOT_TAKEN",
            Self::ManifestMismatch => "MANIFEST_MISMATCH",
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
        }
    }

    /// The code's one sentence, for a person.
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::LifecycleNotBuilt => {
                "The service is one this version of Fire does not start itself."
            }
            Self::HardeningRefused => {
                "The service's program replaces its own files, so it is not started."
            }
            Self::EnvReserved => {
                "The service sets an environment name that changes what a program loads."
            }
            Self::PortNotTaken => {
                "The service never uses the port Fire chooses, so Fire would not know where it listens."
            }
            Self::ManifestMismatch => "The program on disk is not the one that was unpacked.",
            Self::MemoryNotAvailable => {
                "The memory the plan claims is more than the machine has free now."
            }
            Self::SpawnRefused => "The system would not create the process.",
            Self::PortUnavailable => "Every port that was tried was taken by another program.",
            Self::ExitedBeforeReady => "The process ended while it was loading.",
            Self::ReadyTimeout => "The process did not become ready within its time.",
            Self::ProofFailed => {
                "The process was ready and did not answer a real request as it should."
            }
            Self::NotLoopback => {
                "The process listens on more than the loopback address, so it was ended."
            }
            Self::DeviceNotFound => {
                "The device the plan was made for is not among those the machine lists now."
            }
            Self::ExternalNotRunning => {
                "The service was not installed by Fire and does not answer; Fire does not start it."
            }
            Self::ExternalNotFires => {
                "The service was not installed by Fire, which never starts, stops, restarts or updates it."
            }
            Self::ExternalNotItsOwner => {
                "What answers on the service's port is not run by the account the install belongs to, so nothing is sent to it."
            }
            Self::Cancelled => "The start was cancelled.",
        }
    }
}

/// A start that failed, with what the code carries. Every optional member is absent unless the
/// code is the one named for it; absent is never nought.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StartFailure {
    /// Why.
    pub code: StartError,
    /// With `EXITED_BEFORE_READY`: how the process ended.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit: Option<ExitReport>,
    /// With `SPAWN_REFUSED`: the system's own error code, carried as it was given.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system_code: Option<i64>,
    /// With `MEMORY_NOT_AVAILABLE`: what the plan claims in system memory, in bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claimed_bytes: Option<u64>,
    /// With `MEMORY_NOT_AVAILABLE`: what the system said was available at that moment, in
    /// bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub available_bytes: Option<u64>,
    /// With `MEMORY_NOT_AVAILABLE`: the device whose free memory was less than the claim on
    /// it — `ram`, or a card's stable id (spec F10, D-F10-76). Absent: the check was of main
    /// memory alone, as every start before M6.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub device: Option<String>,
    /// With `MEMORY_NOT_AVAILABLE`: what has to stay available beside the claim, worked out at
    /// that moment, in bytes (spec F10, D-F10-141). Absent: the claim states no floor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept_bytes: Option<u64>,
    /// With `kept_bytes`: how much more has to be available before the start is not refused, in
    /// bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub short_bytes: Option<u64>,
    /// With `kept_bytes`: what the instances Fire runs already claim of that memory, in bytes.
    /// Nought: none of what is in use is theirs.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held_bytes: Option<u64>,
    /// With `MANIFEST_MISMATCH`: which file of the program's unpacked folder is not what was
    /// unpacked, and how (spec F10, D-F10-129). Absent: the start failed for another reason,
    /// and the failure is written as it was before it could say.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

impl StartFailure {
    /// What a start refused below a claim's floor says: what the plan holds, what has to stay
    /// available, what is, and how much to free where (spec F10, D-F10-141). `None`: the claim
    /// stated no floor, or the start failed for another reason.
    pub fn what_to_free(&self) -> Option<String> {
        let claimed = self.claimed_bytes?;
        let available = self.available_bytes?;
        let kept = self.kept_bytes?;
        let short = self.short_bytes?;
        let held = match self.held_bytes {
            Some(held) if held > 0 => format!(
                "Stop another engine Fire runs (they hold {}) or close",
                gigabytes(held, f64::round)
            ),
            _ => "Close".to_owned(),
        };
        Some(format!(
            "the plan holds {} of the memory the processor and the graphics processor share, {} \
             has to stay available beside it so that the system goes on, and {} is available \
             now. {held} programs that use memory, until {} more is available",
            gigabytes(claimed, f64::round),
            gigabytes(kept, f64::round),
            gigabytes(available, f64::floor),
            gigabytes(short, f64::ceil),
        ))
    }
}

/// Bytes in decimal gigabytes with one decimal, rounded the way the figure is read: what is
/// available never up, what is missing never down.
fn gigabytes(bytes: u64, round: fn(f64) -> f64) -> String {
    #[allow(clippy::cast_precision_loss)]
    let tenths = round(bytes as f64 / 1e8);
    format!("{:.1} GB", tenths / 10.0)
}

// ── what several instances hold (spec F10, D-F10-77) ─────────────────────────

/// One instance's part of what a device holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HeldClaim {
    /// The instance.
    pub service_id: ServiceId,
    /// What its claim names on the device, in bytes.
    pub bytes: u64,
}

/// What one device holds: the claims of every instance that is starting, ready, or stopping
/// and not yet released.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct DeviceHeld {
    /// The device: `ram`, or a card's stable id.
    pub device: String,
    /// The sum of `claims`, in bytes.
    pub held_bytes: u64,
    /// Each instance's claim on it, in the order the instances were started.
    pub claims: Vec<HeldClaim>,
}

/// What the supervisor's instances hold, as `Supervisor::held()` answers it: the facts the
/// residency manager's ledger keeps. The supervisor does not decide whether a load fits.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HeldMemory {
    /// Per device, every device some claim names. Empty: nothing is held.
    pub devices: Vec<DeviceHeld>,
    /// The instances starting, ready or stopping whose definition claims nothing. The ledger
    /// counts each as holding the whole budget of every device (spec F11, D-F11-52). Empty:
    /// none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unclaimed: Vec<ServiceId>,
}

// ── a container instance (spec F10, D-F10-81) ────────────────────────────────

/// `services/<service_id>/container.json`: enough to recognise a container as one Fire
/// started, in place of a [`PidRecord`] — a container's processes are the runtime's, not
/// Fire's children. Written after the runtime started it, removed at stop. Found again by its
/// labels, never by its name alone.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ContainerRecord {
    /// The container's name: `ever-fire-<service_id>`.
    pub name: String,
    /// The image, by its pin's id in the knowledge base.
    pub image: KbRef,
    /// The image's digest as the runtime reported it, `sha256:` and 64 hexadecimal
    /// characters.
    pub digest: String,
    /// When the runtime says it started the container, exactly as it wrote it. An identity,
    /// compared as text; never converted.
    pub started: String,
    /// The loopback port the container's port is published on.
    pub port: u16,
    /// The process id of the Fire that started it.
    pub fire_pid: u32,
    /// When this record was written.
    pub at: Timestamp,
    /// How it is confined, as Fire found it. Absent: not recorded.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confinement: Option<Confinement>,
    /// The account its process runs as, when it is not the image's own: the engines' account
    /// at system scope (spec F19, D-F19-70). Absent: the image's own user.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
}

/// An instance now. Built when asked; never written to a file.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ServiceStatus {
    /// The instance.
    pub service_id: ServiceId,
    /// The definition it is an instance of.
    pub definition: KbRef,
    /// The engine or runtime.
    pub engine: KbRef,
    /// The slot it serves.
    pub slot: String,
    /// The model it serves.
    pub model: KbRef,
    /// Its state.
    pub state: ServiceState,
    /// Since when it has been in that state.
    pub since: Timestamp,
    /// The process id. Absent: no process is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pid: Option<u32>,
    /// The loopback port the process listens on, for the person who runs the machine. Absent:
    /// no process is running. It is never the contract of the model endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// How many times it was started again after ending by itself, inside the last ten
    /// minutes.
    pub restarts: u32,
    /// How the per-start secret is presented. `none` says the engine's port is open to every
    /// program on the machine.
    pub upstream_auth: UpstreamAuth,
    /// How its last process ended. Absent: none has ended yet.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_exit: Option<ExitReport>,
    /// The measurement of its last successful start. Absent: it has not been started
    /// successfully by this supervisor.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub load: Option<LoadReport>,
    /// Where its captured output is, relative to the state root, with forward slashes.
    pub log: String,
    /// How its running process is confined, as the launcher applied it (spec F10, D-F10-70).
    /// Absent: no process is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confinement: Option<Confinement>,
    /// The account its running process runs as, when that is not Fire's own: the engines'
    /// account at system scope (spec F19, D-F19-71). Absent: it runs as Fire's own account, or
    /// no process is running.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The acts the server would accept for it now (D-F01-52): `start`, `stop`, `restart`, in
    /// that order. Empty: none, or the document was not made by a server that offers acts.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub offers: Vec<Act>,
    /// For an instance of an install Fire did not make: where it answers, its scope and the
    /// install, so that every reader shows it as not installed by Fire, which never starts,
    /// stops or updates it (spec F10, D-F10-130). Absent: Fire starts the instance itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub external: Option<ExternalInstall>,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod first_batch {
    use super::*;
    use serde_json::json;

    /// Spec F01, D-F01-56 and A-F01-33: a definition that states the instance's own folder, a
    /// prefixed address and a container's shared memory reads and writes back.
    #[test]
    fn a_definition_states_its_own_folder_a_prefixed_value_and_shared_memory() {
        let source = json!({
            "id": "example-server", "lifecycle": "managed",
            "exec": {
                "container": { "image": "example.image", "port": 8000, "shm_mib": 8192 },
                "args": [{ "prefix": "--listen=0.0.0.0:", "ref": "{port}" }, "--home", "{state_dir}"],
                "env": { "EXAMPLE_HOME": "{state_dir}",
                         "EXAMPLE_KEY_FILE": { "prefix": "file:", "ref": "{upstream_key_file}" } }
            },
            "ready": [{ "http": { "method": "GET", "path": "/health" },
                        "expect": { "status": 200 }, "timeout_s": 60 }]
        });
        let definition: ServiceDefinition = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(serde_json::to_value(&definition).unwrap(), source);
        let exec = definition.exec.unwrap();
        assert_eq!(exec.container.unwrap().shm_mib, Some(8192));
        assert_eq!(
            exec.env["EXAMPLE_HOME"]
                .reference()
                .and_then(ServiceRef::of),
            Some(ServiceRef::StateDir)
        );
        assert_eq!(ServiceRef::StateDir.as_str(), "{state_dir}");
        assert_eq!(
            serde_json::to_value(ServiceRef::StateDir).unwrap(),
            json!("{state_dir}")
        );

        // A member the schema does not state is still refused beside them.
        let mut unknown = source;
        unknown["exec"]["container"]["shm"] = json!("8g");
        assert!(serde_json::from_value::<ServiceDefinition>(unknown).is_err());

        // The generated schema states the signed schema's bounds of the size.
        let schema = serde_json::to_value(schemars::schema_for!(ContainerExec)).unwrap();
        let size = &schema["properties"]["shm_mib"];
        assert_eq!(size["minimum"], json!(1), "{size}");
        assert_eq!(size["maximum"], json!(SHM_MIB_MAX), "{size}");
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod a_key_in_a_settings_file {
    use super::*;
    use serde_json::{Value, json};

    fn exec(form: &Value) -> Result<ServiceExec, serde_json::Error> {
        serde_json::from_value(json!({
            "bin": "{engine_dir}/example-server",
            "args": ["--config", "{upstream_key_file}"],
            "key_file": form
        }))
    }

    /// Spec F10, D-F10-142 and A-F10-60: a definition's form reads and writes back.
    #[test]
    fn a_definition_states_the_form_of_its_secrets_file() {
        let form = json!({ "text_before": "api-key: ", "name_ends": ".yaml" });
        let read = exec(&form).unwrap();
        let stated = read.key_file.as_ref().unwrap();
        assert_eq!(stated.text_before.as_str(), "api-key: ");
        assert_eq!(stated.name_ends.as_str(), ".yaml");
        assert_eq!(serde_json::to_value(&read).unwrap()["key_file"], form);

        // Every printable character but a brace may stand before the secret.
        let every: String = (' '..='~').filter(|c| !matches!(c, '{' | '}')).collect();
        for text in [&every[..64], &every[64..], " "] {
            assert!(
                exec(&json!({ "text_before": text, "name_ends": ".yaml" })).is_ok(),
                "{text}"
            );
        }
    }

    /// The text is one line and no template, and the ending names no folder.
    #[test]
    fn a_form_of_several_lines_or_of_another_folder_does_not_read() {
        let long = "k".repeat(65);
        for text in [
            "",
            "port: 1\napi-key: ",
            "api-key: \r",
            "api-key:\t",
            "api-key: \u{2028}",
            "cl\u{e9}: ",
            "api-key: {port}",
            "{",
            "}",
            "\u{7f}",
            &long,
        ] {
            let form = json!({ "text_before": text, "name_ends": ".yaml" });
            assert!(exec(&form).is_err(), "{text:?}");
        }
        for ending in [
            "",
            ".",
            "yaml",
            ".YAML",
            ".yaml\n",
            ".tar.gz",
            "/../x",
            "./x",
            ".a b",
            ".ninechars",
        ] {
            let form = json!({ "text_before": "api-key: ", "name_ends": ending });
            assert!(exec(&form).is_err(), "{ending:?}");
        }
        for form in [
            json!({ "text_before": "api-key: " }),
            json!({ "name_ends": ".yaml" }),
            json!({ "text_before": "a", "name_ends": ".yaml", "text_after": "b" }),
        ] {
            assert!(exec(&form).is_err(), "{form}");
        }
    }

    /// A record of an instance whose definition states no form is written as it always was.
    #[test]
    fn a_record_without_a_form_is_written_as_before() {
        let before = json!({ "bin": "engines/example/server", "args": [], "env": {} });
        let read: RecordedExec = serde_json::from_value(before.clone()).unwrap();
        assert_eq!(read.key_file, None);
        assert_eq!(serde_json::to_value(&read).unwrap(), before);
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A managed definition, with neutral names, shaped as the index carries one.
    fn definition() -> serde_json::Value {
        json!({
            "id": "example-server",
            "lifecycle": "managed",
            "exec": {
                "bin": "{engine_dir}/example-server.exe",
                "args": ["--listen-on", "{port}", "--weights", "{model_path}"],
                "env": { "EXAMPLE_KEY": "{upstream_key}" }
            },
            "ready": [{ "http": { "method": "GET", "path": "/health" },
                        "expect": { "status": 200 }, "timeout_s": 900 }],
            "stop": { "signal": "term", "grace_s": 10 },
            "restart": { "policy": "on-failure", "max_in_10_min": 3 },
            "hardening": { "self_update": "off" },
            "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "bearer" }
        })
    }

    #[test]
    fn a_definition_round_trips_and_says_what_it_leaves_out() {
        let read: ServiceDefinition = serde_json::from_value(definition()).unwrap();
        assert_eq!(read.lifecycle, Lifecycle::Managed);
        // Not stated is absent: no proof, no claim, two hardening switches not known.
        assert_eq!(read.proof.len(), 0);
        assert_eq!(read.memory_claim, None);
        let hardening = read.hardening.unwrap();
        assert_eq!(hardening.self_update, Some(Switch::Off));
        assert_eq!(hardening.usage_stats, None);
        assert_eq!(read.restart.unwrap().policy, RestartMode::OnFailure);
        assert_eq!(serde_json::to_value(&read).unwrap(), definition());
    }

    #[test]
    fn an_unknown_field_and_an_unknown_member_are_refused() {
        for pointer in [
            "",
            "/exec",
            "/ready/0",
            "/ready/0/http",
            "/stop",
            "/restart",
            "/hardening",
            "/api",
        ] {
            let mut source = definition();
            source
                .pointer_mut(pointer)
                .unwrap()
                .as_object_mut()
                .unwrap()
                .insert("something_new".to_owned(), json!(1));
            assert!(
                serde_json::from_value::<ServiceDefinition>(source).is_err(),
                "an unknown field at `{pointer}` was accepted"
            );
        }
        for (pointer, value) in [
            ("/lifecycle", json!("adopted")),
            ("/stop/signal", json!("hup")),
            ("/restart/policy", json!("always")),
            ("/hardening/self_update", json!("maybe")),
            ("/api/adapter", json!("proxy")),
            ("/api/routes/0", json!("tokenize")),
            ("/api/auth", json!("basic")),
        ] {
            let mut source = definition();
            *source.pointer_mut(pointer).unwrap() = value;
            assert!(
                serde_json::from_value::<ServiceDefinition>(source).is_err(),
                "{pointer}"
            );
        }
        // A probe without its bound does not read: the field is required.
        let mut source = definition();
        source["ready"][0]
            .as_object_mut()
            .unwrap()
            .remove("timeout_s");
        assert!(serde_json::from_value::<ServiceDefinition>(source).is_err());
    }

    /// A definition states per backend how its program numbers devices and how one is selected
    /// (D-F10-63, A-F10-23); one that states none reads and writes as it did.
    #[test]
    fn a_definition_states_its_device_selectors_per_backend() {
        let mut source = definition();
        source["devices"] = json!({
            "cuda13": { "order": "runtime", "identifier": "uuid", "env": "EXAMPLE_SELECT" },
            "vulkan": { "order": "loader", "identifier": "vulkan_index", "env": "EXAMPLE_VK" },
            "metal": { "order": "single" }
        });
        let read: ServiceDefinition = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(read.devices.len(), 3);
        let cuda = &read.devices[&Backend::Cuda13];
        assert_eq!(cuda.order, DeviceOrder::Runtime);
        assert_eq!(cuda.identifier, Some(DeviceIdentifier::Uuid));
        assert_eq!(read.devices[&Backend::Metal].identifier, None);
        assert_eq!(serde_json::to_value(&read).unwrap(), source);

        let none: ServiceDefinition = serde_json::from_value(definition()).unwrap();
        assert!(none.devices.is_empty());
        assert_eq!(serde_json::to_value(&none).unwrap(), definition());

        for bad in [
            json!({ "gpu": { "order": "single" } }),
            json!({ "cuda13": { "order": "fastest" } }),
            json!({ "cuda13": { "order": "runtime", "identifier": "serial" } }),
            json!({ "cuda13": { "order": "runtime", "identifier": "uuid", "env": "X", "more": 1 } }),
        ] {
            let mut source = definition();
            source["devices"] = bad.clone();
            assert!(
                serde_json::from_value::<ServiceDefinition>(source).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_program_is_one_path_or_one_per_system() {
        // One path reads as the one program, and writes back as it was (A-F10-22).
        let one: ServiceDefinition = serde_json::from_value(definition()).unwrap();
        let bin = one.exec.as_ref().unwrap().bin.as_ref().unwrap();
        assert!(matches!(bin, ProgramPath::One(_)));
        assert_eq!(
            bin.for_family("linux").map(FirePath::as_str),
            Some("{engine_dir}/example-server.exe")
        );
        assert_eq!(serde_json::to_value(&one).unwrap(), definition());

        // A path per family: each family reads its own, a family it does not name has none.
        let mut source = definition();
        source["exec"]["bin"] = json!({
            "windows": "{engine_dir}/example-server.exe",
            "linux": "{engine_dir}/example-{pin.build}/example-server"
        });
        let per: ServiceDefinition = serde_json::from_value(source.clone()).unwrap();
        let bin = per.exec.as_ref().unwrap().bin.as_ref().unwrap();
        assert_eq!(
            bin.for_family("linux").map(FirePath::as_str),
            Some("{engine_dir}/example-{pin.build}/example-server")
        );
        assert_eq!(bin.for_family("macos"), None);
        assert_eq!(bin.for_family("other"), None);
        assert_eq!(
            bin.paths()
                .into_iter()
                .map(|(family, _)| family)
                .collect::<Vec<_>>(),
            [Some("windows"), Some("linux")]
        );
        assert_eq!(serde_json::to_value(&per).unwrap(), source);

        // A member that is not a family, or not a path, is refused.
        for bad in [
            json!({ "bsd": "{engine_dir}/server" }),
            json!({ "linux": "/usr/bin/server" }),
            json!({ "linux": 1 }),
            json!(["{engine_dir}/server"]),
        ] {
            let mut source = definition();
            source["exec"]["bin"] = bad.clone();
            assert!(
                serde_json::from_value::<ServiceDefinition>(source).is_err(),
                "{bad}"
            );
        }
    }

    #[test]
    fn the_services_own_references_are_told_from_a_parameter_by_one_function() {
        let port: ParamRef = "{port}".parse().unwrap();
        let key: ParamRef = "{upstream_key}".parse().unwrap();
        let file: ParamRef = "{upstream_key_file}".parse().unwrap();
        let parameter: ParamRef = "{model_path}".parse().unwrap();
        assert_eq!(ServiceRef::of(&port), Some(ServiceRef::Port));
        assert_eq!(ServiceRef::of(&key), Some(ServiceRef::UpstreamKey));
        assert_eq!(ServiceRef::of(&file), Some(ServiceRef::UpstreamKeyFile));
        assert_eq!(ServiceRef::of(&parameter), None);
        for own in [
            ServiceRef::Port,
            ServiceRef::UpstreamKey,
            ServiceRef::UpstreamKeyFile,
        ] {
            assert_eq!(serde_json::to_value(own).unwrap(), json!(own.as_str()));
        }
    }

    #[test]
    fn a_late_value_is_never_text_and_text_is_never_a_late_value() {
        let args: Vec<ResolvedValue> =
            serde_json::from_value(json!(["--listen-on", { "late": "{port}" }, "{port}"])).unwrap();
        assert_eq!(args[0], ResolvedValue::Text("--listen-on".to_owned()));
        assert_eq!(
            args[1],
            ResolvedValue::Late {
                late: ServiceRef::Port
            }
        );
        // Text that looks like the reference is text: it came from a parameter's value.
        assert_eq!(args[2], ResolvedValue::Text("{port}".to_owned()));
        assert_eq!(
            serde_json::to_value(&args).unwrap(),
            json!(["--listen-on", { "late": "{port}" }, "{port}"])
        );
    }

    #[test]
    fn a_place_on_this_machine_is_never_text() {
        let args: Vec<ResolvedValue> = serde_json::from_value(json!([
            { "path": "engines/example/b1" },
            { "stored": "example-9b.q4" },
            "engines/example/b1"
        ]))
        .unwrap();
        assert_eq!(
            args[0],
            ResolvedValue::Path {
                path: "engines/example/b1".to_owned()
            }
        );
        assert_eq!(
            args[1],
            ResolvedValue::Stored {
                stored: KbRef::from("example-9b.q4")
            }
        );
        // Text that happens to be a path stays text: nobody makes it absolute.
        assert_eq!(
            args[2],
            ResolvedValue::Text("engines/example/b1".to_owned())
        );
        assert_eq!(
            serde_json::to_value(&args).unwrap(),
            json!([{ "path": "engines/example/b1" }, { "stored": "example-9b.q4" }, "engines/example/b1"])
        );
        // An object that is none of the three is no value.
        assert!(serde_json::from_value::<ResolvedValue>(json!({ "file": "x" })).is_err());
    }

    #[test]
    fn the_folder_of_a_build_is_named_by_its_main_pin_and_never_by_a_path() {
        let written = json!([
            { "stored_folder": "example-9b.weights" },
            { "prefix": "--weights-dir=", "then": { "stored_folder": "example-9b.weights" } },
            { "stored": "example-9b.weights" }
        ]);
        let args: Vec<ResolvedValue> = serde_json::from_value(written.clone()).unwrap();
        let build = KbRef::from("example-9b.weights");
        assert_eq!(
            args[0],
            ResolvedValue::StoredFolder {
                stored_folder: build.clone()
            }
        );
        assert_eq!(args[0].split(), ("", Whole::StoredFolder(&build)));
        assert_eq!(
            args[1].split(),
            ("--weights-dir=", Whole::StoredFolder(&build))
        );
        // The build's own file, by the same pin, is another value: one is a file, one a folder.
        assert_eq!(args[2].split(), ("", Whole::Stored(&build)));
        assert_eq!(serde_json::to_value(&args).unwrap(), written);
    }

    #[test]
    fn a_prefixed_value_is_a_literal_and_one_value_that_is_not_text() {
        let written = json!([
            { "prefix": "127.0.0.1:", "then": { "late": "{port}" } },
            { "prefix": "--folder=", "then": { "path": "engines/example/b1" } },
            { "prefix": "--weights=", "then": { "stored": "example-9b.q4" } },
            { "late": "{state_dir}" }
        ]);
        let args: Vec<ResolvedValue> = serde_json::from_value(written.clone()).unwrap();
        assert_eq!(
            args[0],
            ResolvedValue::Prefixed {
                prefix: "127.0.0.1:".to_owned(),
                then: JoinedValue::Late {
                    late: ServiceRef::Port
                },
            }
        );
        assert_eq!(serde_json::to_value(&args).unwrap(), written);
        // Read whole or after its literal, a value is the same value.
        assert_eq!(
            args[0].split(),
            ("127.0.0.1:", Whole::Late(ServiceRef::Port))
        );
        assert_eq!(
            args[1].split(),
            ("--folder=", Whole::Path("engines/example/b1"))
        );
        assert_eq!(
            args[2].split(),
            ("--weights=", Whole::Stored(&KbRef::from("example-9b.q4")))
        );
        assert_eq!(args[3].split(), ("", Whole::Late(ServiceRef::StateDir)));
        assert_eq!(
            ResolvedValue::Text("{port}".to_owned()).split(),
            ("", Whole::Text("{port}"))
        );
        // What follows a literal is never text and never another prefixed value: a prefixed
        // text is text.
        for refused in [
            json!({ "prefix": "a=", "then": "text" }),
            json!({ "prefix": "a=", "then": { "prefix": "b=", "then": { "late": "{port}" } } }),
            json!({ "prefix": "a=" }),
        ] {
            assert!(
                serde_json::from_value::<ResolvedValue>(refused.clone()).is_err(),
                "{refused}"
            );
        }
    }

    #[test]
    fn every_start_error_has_one_sentence() {
        let mut sentences = std::collections::BTreeSet::new();
        let mut codes = std::collections::BTreeSet::new();
        for error in StartError::ALL {
            let sentence = error.sentence();
            assert!(sentence.ends_with('.'), "{sentence}");
            assert_eq!(
                sentence.matches(". ").count(),
                0,
                "one sentence: {sentence}"
            );
            assert!(sentences.insert(sentence), "said twice: {sentence}");
            // The written form is the code, in capitals.
            assert_eq!(serde_json::to_value(error).unwrap(), json!(error.as_str()));
            assert!(codes.insert(error.as_str()));
        }
        assert_eq!(codes.len(), StartError::ALL.len());
        assert!(serde_json::from_value::<StartError>(json!("OUT_OF_MEMORY")).is_err());
    }

    #[test]
    fn the_moves_between_states_are_the_table_and_nothing_else() {
        use ServiceState::{Degraded, Exited, Ready, Registered, Starting, Stopped, Stopping};
        let allowed = [
            (Registered, Starting),
            (Starting, Ready),
            (Starting, Exited),
            (Starting, Stopping),
            (Ready, Exited),
            (Ready, Stopping),
            (Stopping, Stopped),
            (Stopped, Starting),
            (Exited, Starting),
            // The one way into `degraded`: an end by itself that is one too many.
            (Exited, Degraded),
            (Degraded, Starting),
        ];
        // Every state but the first can be reached; `degraded` could not, before.
        for to in ServiceState::ALL {
            assert!(
                to == Registered || allowed.iter().any(|(_, reached)| *reached == to),
                "{to:?} cannot be reached"
            );
        }
        for from in ServiceState::ALL {
            for to in ServiceState::ALL {
                assert_eq!(
                    from.may_move_to(to),
                    allowed.contains(&(from, to)),
                    "{from:?} to {to:?}"
                );
            }
            // An instance can be removed exactly when it has no process.
            assert_eq!(from.may_unregister(), !from.has_process(), "{from:?}");
        }
    }

    #[test]
    fn an_exit_without_a_code_has_no_code_and_a_status_without_a_process_has_no_port() {
        let report = ExitReport {
            at: Timestamp::now(),
            code: None,
            signal: Some(9),
            by: EndedBy::Itself,
            phase: ExitPhase::Starting,
            fixes: Vec::new(),
            log: "services/svc_01JD3W5N8Q0000000000000009/logs/engine.log".to_owned(),
        };
        let written = serde_json::to_value(&report).unwrap();
        assert!(!written.as_object().unwrap().contains_key("code"));
        assert_eq!(written["fixes"], json!([]));

        let status: ServiceStatus = serde_json::from_value(json!({
            "service_id": "svc_01JD3W5N8Q0000000000000009",
            "definition": "example-server", "engine": "engine.example", "slot": "text",
            "model": "model.example-9b", "state": "stopped",
            "since": "2026-11-14T10:00:00.000Z", "restarts": 0, "upstream_auth": "none",
            "log": "services/svc_01JD3W5N8Q0000000000000009/logs/engine.log"
        }))
        .unwrap();
        assert_eq!((status.pid, status.port), (None, None));
        assert!(status.load.is_none());
        let written = serde_json::to_value(&status).unwrap();
        for absent in ["pid", "port", "last_exit", "load"] {
            assert!(
                !written.as_object().unwrap().contains_key(absent),
                "{absent}"
            );
        }
        // A record of Fire's own reads when a newer Fire added a member to it (D-F01-6), and
        // refuses a clock it does not know: an unknown clock cannot be compared.
        let newer = json!({
            "pid": 1, "started": { "ticks": 1, "clock": "unix_micros" },
            "exe": "engines/example/b1/example-server", "port": 4000, "fire_pid": 2,
            "at": "2026-11-14T10:00:00.000Z", "something_new": true
        });
        assert_eq!(
            serde_json::from_value::<PidRecord>(newer.clone())
                .unwrap()
                .pid,
            1
        );
        let mut unknown_clock = newer;
        unknown_clock["started"]["clock"] = json!("sundial");
        assert!(serde_json::from_value::<PidRecord>(unknown_clock).is_err());
    }

    #[test]
    fn an_adapter_reads_as_the_index_carries_it() {
        let adapter: AdapterDefinition = serde_json::from_value(
            json!({ "kind": "passthrough", "routes": ["chat", "completions"] }),
        )
        .unwrap();
        assert_eq!(adapter.routes, [Route::Chat, Route::Completions]);
        assert_eq!(adapter.path_prefix, None);
        assert_eq!(adapter.max_sessions, None);
        assert_eq!(
            serde_json::to_value(RequestPre::AudioToWav16k).unwrap(),
            json!("audio_to_wav_16k")
        );
        assert_eq!(
            serde_json::to_value(ResponseFill::B64Json).unwrap(),
            json!("b64_json")
        );
    }

    /// Spec F01: the adapter's four members of the knowledge base's K07, read and
    /// written back as they are.
    #[test]
    fn an_adapter_of_m6_reads_its_jobs_parts_fields_and_why() {
        let source = json!({
            "kind": "submit_poll_fetch",
            "routes": ["videos"],
            "why": "The engine answers a video later, as a job of its own.",
            "accepted_fields": { "videos": ["model", "prompt", "seconds"] },
            "media_parts": { "audio_transcriptions": { "audio_to_wav_16k": "file" } },
            "jobs": {
                "submit": "/jobs",
                "status": "/jobs/{id}",
                "result": "/jobs/{id}/result",
                "id_at": "data.id",
                "done_when": { "path": "data.state", "eq": "done" },
                "failed_when": { "path": "data.code", "eq": 3 }
            }
        });
        let adapter: AdapterDefinition = serde_json::from_value(source.clone()).unwrap();
        let jobs = adapter.jobs.as_ref().unwrap();
        assert_eq!(jobs.cancel, None);
        assert_eq!(jobs.result_at, None);
        let mut named = source.clone();
        named["jobs"]["result"] = json!("/jobs/{id}/{result}");
        named["jobs"]["result_at"] = json!("data.outputs[0].name");
        named["jobs"]["cancelled_when"] = json!({ "path": "data.stopped", "eq": true });
        let with_name: AdapterDefinition = serde_json::from_value(named.clone()).unwrap();
        assert_eq!(serde_json::to_value(with_name).unwrap(), named);
        assert_eq!(jobs.done_when.eq, JobValue::Text("done".to_owned()));
        assert!(matches!(jobs.failed_when.eq, JobValue::Number(_)));
        assert!(jobs.cancelled_when.is_none());
        assert_eq!(
            adapter.media_parts.as_ref().unwrap()[&Route::AudioTranscriptions]
                [&MediaHelper::AudioToWav16k],
            "file"
        );
        assert_eq!(serde_json::to_value(&adapter).unwrap(), source);
        // A member the knowledge base does not state is still refused.
        let mut unknown = source;
        unknown["jobs"]["poll_every"] = json!(2);
        assert!(serde_json::from_value::<AdapterDefinition>(unknown).is_err());
    }

    /// Spec F01: a service runs a program or a container; the type reads either, and
    /// the recipe's check holds that exactly one is stated.
    #[test]
    fn a_service_runs_a_program_or_a_container() {
        let mut source = definition();
        source["exec"] = json!({
            "container": { "image": "example-server-image", "port": 8080, "gpus": "all" }
        });
        let container: ServiceDefinition = serde_json::from_value(source.clone()).unwrap();
        let exec = container.exec.as_ref().unwrap();
        assert_eq!(exec.bin, None);
        assert_eq!(
            exec.container.as_ref().map(|it| (it.port, it.gpus)),
            Some((8080, Some(ContainerGpus::All)))
        );
        assert_eq!(serde_json::to_value(&container).unwrap(), source);
        // A probe that sends a form reads too.
        let mut form = definition();
        form["ready"][0]["http"]["multipart"] = json!({ "model": "m" });
        let read: ServiceDefinition = serde_json::from_value(form).unwrap();
        assert!(read.ready[0].http.multipart.is_some());
    }

    #[test]
    fn what_several_instances_hold_is_per_device_and_an_unclaimed_one_is_named() {
        let held = HeldMemory {
            devices: vec![DeviceHeld {
                device: "ram".to_owned(),
                held_bytes: 12 << 30,
                claims: vec![
                    HeldClaim {
                        service_id: "svc_01JD3W5N8Q0000000000000009".parse().unwrap(),
                        bytes: 8 << 30,
                    },
                    HeldClaim {
                        service_id: "svc_01JD3W5N8Q000000000000000A".parse().unwrap(),
                        bytes: 4 << 30,
                    },
                ],
            }],
            unclaimed: vec!["svc_01JD3W5N8Q000000000000000B".parse().unwrap()],
        };
        let written = serde_json::to_value(&held).unwrap();
        assert_eq!(serde_json::from_value::<HeldMemory>(written).unwrap(), held);
        // Nothing held is two empty lists, and the second is not written.
        assert_eq!(
            serde_json::to_value(HeldMemory::default()).unwrap(),
            json!({ "devices": [] })
        );
    }

    #[test]
    fn a_start_refused_for_a_cards_memory_names_the_card_and_one_of_m3_reads_as_before() {
        let before: StartFailure = serde_json::from_value(json!({
            "code": "MEMORY_NOT_AVAILABLE", "claimed_bytes": 9, "available_bytes": 8
        }))
        .unwrap();
        assert_eq!(before.device, None);
        assert_eq!(
            serde_json::to_value(&before).unwrap(),
            json!({ "code": "MEMORY_NOT_AVAILABLE", "claimed_bytes": 9, "available_bytes": 8 })
        );
        let card = StartFailure {
            device: Some("gpu:pci:0000:01:00.0".to_owned()),
            ..before
        };
        assert_eq!(
            serde_json::to_value(&card).unwrap()["device"],
            json!("gpu:pci:0000:01:00.0")
        );
    }

    #[test]
    fn a_floor_is_worked_out_from_what_is_available_then() {
        const GIB: u64 = 1 << 30;
        // The larger of 8 GiB and 15 per cent.
        let floor: MemoryFloor =
            serde_json::from_value(json!({ "bytes": 8 * GIB, "share_per_10000": 1500 })).unwrap();
        assert_eq!(floor.kept(100 * GIB), 15 * GIB);
        assert_eq!(floor.kept(20 * GIB), 8 * GIB);
        assert_eq!(floor.kept(0), 8 * GIB);

        // At the floor nothing is short; a byte above it, the rest has to grow.
        assert_eq!(floor.short(85 * GIB, 100 * GIB), 0);
        assert!(floor.short(85 * GIB + 1, 100 * GIB) > 0);
        // What it asks for is enough, and a byte less is not.
        for (claimed, available) in [(85 * GIB + 1, 100 * GIB), (30 * GIB, 20 * GIB), (GIB, 0)] {
            let short = floor.short(claimed, available);
            assert_eq!(floor.short(claimed, available + short), 0);
            assert!(floor.short(claimed, available + short - 1) > 0);
        }

        // A fixed margin alone, with what the thresholds keep on top.
        let fixed = MemoryFloor {
            bytes: 4 * GIB,
            share_per_10000: None,
            headroom_bytes: Some(GIB),
        };
        assert_eq!(fixed.kept(100 * GIB), 5 * GIB);
        assert_eq!(fixed.short(96 * GIB, 100 * GIB), GIB);
        assert_eq!(fixed.short(95 * GIB, 100 * GIB), 0);

        // As the knowledge base states it, and a margin of nothing is none.
        assert_eq!(
            MemoryFloor::stated(8 * GIB, Some(15.0), 0),
            Some(MemoryFloor {
                bytes: 8 * GIB,
                share_per_10000: Some(1500),
                headroom_bytes: None,
            })
        );
        assert_eq!(MemoryFloor::stated(4 * GIB, None, GIB), Some(fixed));
        assert_eq!(MemoryFloor::stated(0, Some(0.0), 0), None);

        // A share of everything leaves nothing to take, and is no division by nought.
        let all = MemoryFloor {
            bytes: 0,
            share_per_10000: Some(10_000),
            headroom_bytes: None,
        };
        assert_eq!(all.short(1, GIB), u64::MAX - GIB);
    }

    #[test]
    fn a_refusal_below_a_floor_says_how_much_to_free() {
        let refused = StartFailure {
            code: StartError::MemoryNotAvailable,
            exit: None,
            system_code: None,
            claimed_bytes: Some(80_000_000_000),
            available_bytes: Some(90_490_000_000),
            device: None,
            kept_bytes: Some(13_573_500_000),
            short_bytes: Some(3_627_647_059),
            held_bytes: Some(20_000_000_000),
            detail: None,
        };
        let said = refused.what_to_free().unwrap();
        for part in [
            "holds 80.0 GB",
            "13.6 GB has to stay available",
            "90.4 GB is available now",
            "they hold 20.0 GB",
            "until 3.7 GB more is available",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }
        // Nothing of it is Fire's: no engine of its own is named.
        let others = StartFailure {
            held_bytes: Some(0),
            ..refused.clone()
        };
        assert!(!others.what_to_free().unwrap().contains("Fire"));
        // A refusal of a claim without a floor is worded as before, by its figures.
        let plain = StartFailure {
            kept_bytes: None,
            ..refused
        };
        assert_eq!(plain.what_to_free(), None);
    }

    #[test]
    fn a_claim_without_a_floor_is_written_as_it_was() {
        let before = json!([{ "device": "ram", "pool": "ram", "bytes": 9 }]);
        let claim: MemoryClaim = serde_json::from_value(before.clone()).unwrap();
        assert_eq!(claim.0[0].floor, None);
        assert_eq!(serde_json::to_value(&claim).unwrap(), before);
    }

    #[test]
    fn a_container_record_round_trips() {
        let source = json!({
            "name": "ever-fire-svc_01JD3W5N8Q0000000000000009",
            "image": "container-image.example",
            "digest": "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
            "started": "2026-11-17T10:00:00.123456789Z",
            "port": 41234, "fire_pid": 4242, "at": "2026-11-17T10:00:01.000Z"
        });
        let record: ContainerRecord = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(record.confinement, None);
        assert_eq!(serde_json::to_value(&record).unwrap(), source);
    }

    #[test]
    fn drafting_is_on_only_where_a_method_is_named() {
        let of = |method: &str| Drafting {
            method: method.to_owned(),
            drafter: None,
        };
        assert!(of(Drafting::DRAFT_MODEL).is_on());
        assert!(!of(Drafting::NONE).is_on());
        assert!(!of(Drafting::UNSTATED).is_on());
    }
}
