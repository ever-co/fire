// SPDX-License-Identifier: Apache-2.0
//! What is already on the machine: engines, model stores and the model files in them
//! (spec F02, D-F02-22 and D-F02-23), plus the scan specification that says where to look.
//!
//! The specification is an **input** to the probe. *Where* an engine or a store lives is knowledge
//! and belongs to the knowledge base (knowledge-base design §4.11); *how to read a store's shape*
//! is code and lives in `fire-probe`. So this module defines the shapes the probe can read as a
//! closed enumeration and the locations as plain data that the knowledge-base client supplies.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::facts::Provenance;
use crate::ids::KbRef;

/// The number of model files one store scan reports before it is truncated (spec F02, Q-F02-13).
pub const DEFAULT_MAX_FILES: u32 = 2_000;
/// How deep into a store's folder tree one scan walks (spec F02, Q-F02-13).
pub const DEFAULT_MAX_DEPTH: u32 = 8;

/// Where the scan specification the probe used came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ScanSpecSource {
    /// The signed knowledge base (spec F03).
    Kb,
    /// The probe's own bridge list, used until a knowledge base is available (Q-F02-6).
    #[default]
    Fallback,
    /// The caller passed its own, which is how tests and a controller pin the scan.
    Caller,
}

/// The shape of a model store, as the probe knows how to read it.
///
/// Closed, because each value is a reader. A new *location* is knowledge-base data and needs no
/// change here; a new *shape* is code and does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StoreLayout {
    /// Model files anywhere in a folder tree.
    FlatFiles,
    /// `<publisher>/<model>/<file>`.
    PublisherTree,
    /// A manifest tree that points at blobs named after their digest.
    ContentAddressed,
    /// A model hub's cache: `models--<org>--<name>/{blobs,refs,snapshots/<commit>}`, where a
    /// snapshot entry is a link to a blob on some systems and a copy of it on others.
    HubCache,
}

/// One place to look for model files.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StoreScanSpec {
    /// The knowledge base's slug for this store.
    pub kind: KbRef,
    /// A name for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Where to look, `~`-relative or absolute, in order. The first that exists wins.
    #[serde(default)]
    pub paths: Vec<String>,
    /// Environment variables that replace `paths` when one of them is set.
    #[serde(default)]
    pub env_overrides: Vec<String>,
    /// The shape to read it as.
    pub layout: StoreLayout,
    /// How many model files to report before truncating.
    #[serde(default = "default_max_files")]
    pub max_files: u32,
    /// How deep to walk.
    #[serde(default = "default_max_depth")]
    pub max_depth: u32,
    /// Where to look on each system, as the release's scan specification says (spec F02,
    /// D-F02-73): `~/…`, `{env:NAME}/…` or absolute. The probe reads the ones for its own
    /// system after `paths`. Empty: the specification is not the release's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub per_system: Vec<LibraryPath>,
}

impl StoreScanSpec {
    /// A store of `kind` at `paths`, read as `layout`, with the default caps.
    pub fn new(kind: &str, layout: StoreLayout, paths: &[&str]) -> Self {
        Self {
            kind: KbRef::from(kind),
            label: None,
            paths: paths.iter().map(|path| (*path).to_owned()).collect(),
            env_overrides: Vec::new(),
            layout,
            max_files: DEFAULT_MAX_FILES,
            max_depth: DEFAULT_MAX_DEPTH,
            per_system: Vec::new(),
        }
    }

    /// Reads one item of the release's scan index (spec F02, D-F02-73): `Some` for a
    /// specification of kind `model-store` that states its id, a layout this build reads and at
    /// least one place; `None` for any other item, and for one whose layout is a word this build
    /// does not read — the others are read all the same.
    pub fn from_scan_item(item: &serde_json::Value) -> Option<Self> {
        if item.get("kind").and_then(serde_json::Value::as_str) != Some("model-store") {
            return None;
        }
        let id = item.get("id").and_then(serde_json::Value::as_str)?;
        let layout =
            StoreLayout::from_kb_word(item.get("layout").and_then(serde_json::Value::as_str)?)?;
        let per_system = places_of(item)?;
        (!per_system.is_empty()).then(|| Self {
            kind: KbRef::from(id),
            label: label_of(item),
            paths: Vec::new(),
            env_overrides: overrides_of(item),
            layout,
            max_files: DEFAULT_MAX_FILES,
            max_depth: DEFAULT_MAX_DEPTH,
            per_system,
        })
    }

    /// The same store, with environment variables that override its paths.
    #[must_use]
    pub fn with_env_overrides(mut self, variables: &[&str]) -> Self {
        self.env_overrides = variables.iter().map(|name| (*name).to_owned()).collect();
        self
    }

    /// The same store, with a name for a person.
    #[must_use]
    pub fn with_label(mut self, label: &str) -> Self {
        self.label = Some(label.to_owned());
        self
    }
}

const fn default_max_files() -> u32 {
    DEFAULT_MAX_FILES
}

const fn default_max_depth() -> u32 {
    DEFAULT_MAX_DEPTH
}

/// One engine to look for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EngineScanSpec {
    /// The knowledge base's slug for the engine.
    pub id: KbRef,
    /// A name for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Executable names or paths that mean the engine is installed.
    #[serde(default)]
    pub executables: Vec<String>,
    /// Read-only endpoints that would say whether it is running. Carried for F10; the probe does
    /// not contact them (spec F02, Q-F02-9).
    #[serde(default)]
    pub endpoints: Vec<String>,
    /// Where an install is on each system, as the release's scan specification says (spec F02,
    /// D-F02-73): a program or its folder, `~/…`, `{env:NAME}/…` or absolute. One that is there
    /// is the engine installed. Empty: the specification is not the release's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub per_system: Vec<LibraryPath>,
    /// Environment variables that name the address its server answers on instead of the
    /// liveness port: `host:port`, or an address with a scheme.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env_overrides: Vec<String>,
    /// The requests that tell whether its server answers, tried in order, the first that answers
    /// winning (spec F02, D-F02-73; the knowledge base's `KR-S5-3`): one, or up to
    /// [`MAX_LIVENESS`] for a server whose default port moved between builds. One probe is a list
    /// of one, and a document that states one object still reads. Empty: none. The probe asks
    /// nothing: it says the first one's address, and its caller asks.
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "one_or_list"
    )]
    pub liveness: Vec<LivenessSpec>,
}

/// A value of an override as an address on the loopback address: `host:port`, `host`, or either
/// with a scheme before it. `None`: another host.
fn loopback_of(value: &str, port: u16) -> Option<String> {
    let bare = value.split_once("://").map_or(value, |(_, rest)| rest);
    let bare = bare.split('/').next().unwrap_or(bare);
    let (host, at) = match bare.rsplit_once(':') {
        Some((host, at)) if !host.ends_with(':') && at.parse::<u16>().is_ok() => {
            (host, at.parse::<u16>().ok()?)
        }
        _ => (bare, port),
    };
    let host = host.trim_start_matches('[').trim_end_matches(']');
    if host.eq_ignore_ascii_case("localhost") || host.is_empty() {
        return Some(format!("127.0.0.1:{at}"));
    }
    match host.parse::<std::net::IpAddr>().ok()? {
        // A server told to listen on every address answers on the loopback address too: that
        // is the one asked, never another host.
        std::net::IpAddr::V4(address) if address.is_unspecified() => {
            Some(format!("127.0.0.1:{at}"))
        }
        std::net::IpAddr::V6(address) if address.is_unspecified() => Some(format!("[::1]:{at}")),
        std::net::IpAddr::V4(address) if address.is_loopback() => Some(format!("{address}:{at}")),
        std::net::IpAddr::V6(address) if address.is_loopback() => Some(format!("[{address}]:{at}")),
        _ => None,
    }
}

/// How many liveness probes one install may state (the knowledge base's `scan.schema.json`,
/// `maxItems`; `KR-S5-3`).
pub const MAX_LIVENESS: usize = 4;

/// One value, or a list of them, read as the list: a document that states one object still
/// reads, as a list of one.
fn one_or_list<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum OneOrList<T> {
        List(Vec<T>),
        One(T),
    }
    Ok(match OneOrList::deserialize(deserializer)? {
        OneOrList::List(list) => list,
        OneOrList::One(one) => vec![one],
    })
}

/// One request that tells whether an install's server answers (spec F02, D-F02-73): asked once,
/// on the loopback address, by the probe's caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LivenessSpec {
    /// The port it answers on unless an override variable names another.
    pub port: u16,
    /// The request's method.
    pub method: String,
    /// The request's path.
    pub path: String,
}

impl EngineScanSpec {
    /// An engine identified by the executables it installs.
    pub fn new(id: &str, executables: &[&str]) -> Self {
        Self {
            id: KbRef::from(id),
            label: None,
            executables: executables.iter().map(|name| (*name).to_owned()).collect(),
            endpoints: Vec::new(),
            per_system: Vec::new(),
            env_overrides: Vec::new(),
            liveness: Vec::new(),
        }
    }

    /// The loopback address a liveness probe on `port` is asked on (spec F02, D-F02-73): that
    /// port, or the host and port a set override variable names when that host is a loopback
    /// address — the same for every probe of the list. `Err`: the override names another host,
    /// which is never asked — the reason, for the profile.
    pub fn liveness_address(
        &self,
        port: u16,
        env: &dyn Fn(&str) -> Option<std::ffi::OsString>,
    ) -> Result<String, String> {
        for entry in &self.env_overrides {
            // An address is the variable's whole value: a folder after its name means nothing.
            let name = entry
                .split_once('/')
                .map_or(entry.as_str(), |(name, _)| name);
            let Some(value) = env(name).and_then(|value| value.into_string().ok()) else {
                continue;
            };
            if value.trim().is_empty() {
                continue;
            }
            return loopback_of(value.trim(), port).ok_or_else(|| {
                format!(
                    "LIVENESS_NOT_ASKED: `{name}` names an address that is not the loopback address"
                )
            });
        }
        Ok(format!("127.0.0.1:{port}"))
    }

    /// Reads one item of the release's scan index (spec F02, D-F02-73): `Some` for a
    /// specification of kind `engine-install` that states its id and at least one place, `None`
    /// for any other item.
    pub fn from_scan_item(item: &serde_json::Value) -> Option<Self> {
        if item.get("kind").and_then(serde_json::Value::as_str) != Some("engine-install") {
            return None;
        }
        let id = item.get("id").and_then(serde_json::Value::as_str)?;
        let per_system = places_of(item)?;
        // One probe, or a list of one to four, each a probe this build reads (KR-S5-3); any
        // other shape leaves the item out, and the rest of the release is read all the same.
        let liveness = match item.get("liveness") {
            None => Vec::new(),
            Some(serde_json::Value::Array(probes)) => {
                if !(1..=MAX_LIVENESS).contains(&probes.len()) {
                    return None;
                }
                probes
                    .iter()
                    .map(|probe| serde_json::from_value::<LivenessSpec>(probe.clone()).ok())
                    .collect::<Option<Vec<_>>>()?
            }
            Some(one) => vec![serde_json::from_value::<LivenessSpec>(one.clone()).ok()?],
        };
        (!per_system.is_empty()).then(|| Self {
            id: KbRef::from(id),
            label: label_of(item),
            executables: Vec::new(),
            endpoints: Vec::new(),
            per_system,
            env_overrides: overrides_of(item),
            liveness,
        })
    }

    /// The same engine, with the endpoints F10 will ask.
    #[must_use]
    pub fn with_endpoints(mut self, endpoints: &[&str]) -> Self {
        self.endpoints = endpoints.iter().map(|url| (*url).to_owned()).collect();
        self
    }

    /// The same engine, with a name for a person.
    #[must_use]
    pub fn with_label(mut self, label: &str) -> Self {
        self.label = Some(label.to_owned());
        self
    }
}

/// The file a system's loader is asked for, on one system (spec F02, D-F02-83).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryFile {
    /// The system it applies to.
    pub os: crate::profile::OsFamily,
    /// The file name, never a path (`libgomp.so.1`).
    pub file: String,
}

/// A folder to look in besides the loader's own, on one system (spec F02, D-F02-83).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryPath {
    /// The system it applies to.
    pub os: crate::profile::OsFamily,
    /// `~/…`, `{env:NAME}/…` or an absolute folder.
    pub path: String,
}

/// A shared library the system must provide, as a scan specification of kind `shared-library`
/// of the release names it (spec F02, D-F02-83; the knowledge base's `scan.schema.json`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LibraryScanSpec {
    /// The specification's id (`scan.libgomp`).
    pub id: KbRef,
    /// The file the loader is asked for, per system.
    pub library: Vec<LibraryFile>,
    /// Further folders to look in.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub paths: Vec<LibraryPath>,
}

impl LibraryScanSpec {
    /// Reads one item of the release's scan index: `Some` for a specification of kind
    /// `shared-library` that states its id and at least one file, `None` for any other item
    /// (an engine install, a model store) — those are group A2's (spec F02, D-F02-73).
    pub fn from_scan_item(item: &serde_json::Value) -> Option<Self> {
        if item.get("kind").and_then(serde_json::Value::as_str) != Some("shared-library") {
            return None;
        }
        let id = item.get("id").and_then(serde_json::Value::as_str)?;
        let library: Vec<LibraryFile> =
            serde_json::from_value(item.get("library")?.clone()).ok()?;
        let paths: Vec<LibraryPath> = item
            .get("paths")
            .map(|paths| serde_json::from_value(paths.clone()))
            .transpose()
            .ok()?
            .unwrap_or_default();
        (!library.is_empty()).then(|| Self {
            id: KbRef::from(id),
            library,
            paths,
        })
    }

    /// The file this specification names for `os`, if it names one.
    pub fn file_for(&self, os: crate::profile::OsFamily) -> Option<&str> {
        self.library
            .iter()
            .find(|entry| entry.os == os)
            .map(|entry| entry.file.as_str())
    }
}

/// An item's places, one per system and path. `None`: they do not read.
fn places_of(item: &serde_json::Value) -> Option<Vec<LibraryPath>> {
    item.get("paths")
        .map(|paths| serde_json::from_value(paths.clone()))
        .transpose()
        .ok()
        .map(Option::unwrap_or_default)
}

/// An item's variables that move what it names.
fn overrides_of(item: &serde_json::Value) -> Vec<String> {
    item.get("env_overrides")
        .and_then(|names| serde_json::from_value(names.clone()).ok())
        .unwrap_or_default()
}

/// The tool an item names, for a person.
fn label_of(item: &serde_json::Value) -> Option<String> {
    item.get("tool")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
}

impl StoreLayout {
    /// The layout a word of the knowledge base's scan specification names (spec F02,
    /// D-F02-73). `None`: a word this build does not read.
    pub fn from_kb_word(word: &str) -> Option<Self> {
        match word {
            "plain-files" => Some(Self::FlatFiles),
            "publisher-tree" => Some(Self::PublisherTree),
            "content-addressed-manifests" => Some(Self::ContentAddressed),
            "hub-cache" => Some(Self::HubCache),
            _ => None,
        }
    }
}

/// Everything the probe is asked to look for. The probe holds no path of its own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ScanSpec {
    /// Model stores to scan.
    #[serde(default)]
    pub stores: Vec<StoreScanSpec>,
    /// Engines to look for.
    #[serde(default)]
    pub engines: Vec<EngineScanSpec>,
    /// Shared libraries the release's specifications name (spec F02, D-F02-83). Empty: none was
    /// given, and `found.libraries` is then not stated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub libraries: Vec<LibraryScanSpec>,
    /// Where this specification came from, recorded in the profile.
    #[serde(default)]
    pub source: ScanSpecSource,
    /// The release's items of a kind the probe reads that it left out, each with why, for the
    /// profile's `unknown[]` (spec F02, D-F02-73). Empty: none was.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skipped: Vec<SkippedScanItem>,
}

/// An item of the release's scan index the probe left out (spec F02, D-F02-73).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct SkippedScanItem {
    /// The item's id, or the empty string when it states none.
    pub id: String,
    /// Why, beginning with its code: `SCAN_LAYOUT_UNKNOWN` for a layout word this build does
    /// not read, `SCAN_ITEM_UNREADABLE` for an item that does not read.
    pub reason: String,
}

impl SkippedScanItem {
    /// Whether the reader leaves `item` out, and why: `Some` for an item of kind `model-store` or
    /// `engine-install` that does not read as one, `None` for one that does and for any other
    /// kind (spec F02, D-F02-73).
    pub fn of(item: &serde_json::Value) -> Option<Self> {
        let kind = item.get("kind").and_then(serde_json::Value::as_str)?;
        let id = item
            .get("id")
            .and_then(serde_json::Value::as_str)
            .unwrap_or_default()
            .to_owned();
        let reason = match kind {
            "model-store" => {
                if StoreScanSpec::from_scan_item(item).is_some() {
                    return None;
                }
                match item.get("layout").and_then(serde_json::Value::as_str) {
                    Some(word) if StoreLayout::from_kb_word(word).is_none() => format!(
                        "SCAN_LAYOUT_UNKNOWN: the layout `{word}` is not one this build reads"
                    ),
                    _ => "SCAN_ITEM_UNREADABLE: the store does not read".to_owned(),
                }
            }
            "engine-install" => {
                if EngineScanSpec::from_scan_item(item).is_some() {
                    return None;
                }
                "SCAN_ITEM_UNREADABLE: the install does not read".to_owned()
            }
            _ => return None,
        };
        Some(Self { id, reason })
    }
}

impl ScanSpec {
    /// A specification that scans nothing. The probe then reports no store and no engine, rather
    /// than guessing.
    pub fn empty() -> Self {
        Self {
            stores: Vec::new(),
            engines: Vec::new(),
            libraries: Vec::new(),
            source: ScanSpecSource::Caller,
            skipped: Vec::new(),
        }
    }
}

/// A weight format, as far as the probe can tell without running anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ModelFormat {
    /// A single-file format with a typed metadata block in its header.
    Gguf,
    /// A tensor file with a JSON header.
    Safetensors,
    /// An exchange-format graph.
    Onnx,
    /// An intermediate representation of a pair of files.
    OpenvinoIr,
    /// The older single-file tensor format.
    Ggml,
    /// A pickle-based archive. **Never opened**: inspecting one means executing it
    /// (architecture §16.2).
    Pickle,
    /// A weight file of a shape the probe does not recognise.
    Unknown,
}

/// Which shard of a split model a file is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelSplit {
    /// This file's position, from 1.
    pub index: u32,
    /// How many files the model has.
    pub of: u32,
}

/// One model file found on the machine, described from its header alone.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelFile {
    /// Where it is, `~`-relative where it is under the home folder.
    pub path: String,
    /// What the probe identified it as.
    pub format: ModelFormat,
    /// Its size on disk.
    pub size_bytes: u64,
    /// Whether the probe read its header. `false` for a format it refuses to open.
    pub inspected: bool,
    /// The architecture the file declares. An opaque slug: the knowledge base gives it meaning.
    pub architecture: Option<KbRef>,
    /// The name the file declares.
    pub name: Option<String>,
    /// The file type the file declares, exactly as declared and not translated by a table in
    /// code (spec F02, D-F02-23).
    pub file_type: Option<String>,
    /// Bits per weight, derived from the tensor types and the file size.
    pub bits_per_weight: Option<f64>,
    /// The trained context length the file declares.
    pub context_length: Option<u64>,
    /// The number of blocks (layers) the file declares.
    pub block_count: Option<u64>,
    /// The embedding length the file declares.
    pub embedding_length: Option<u64>,
    /// The attention head count the file declares.
    pub head_count: Option<u64>,
    /// The key-value head count the file declares (equal to `head_count` without grouping).
    pub head_count_kv: Option<u64>,
    /// How many tensors the file holds.
    pub tensor_count: Option<u64>,
    /// Which shard this is, for a split model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub split: Option<ModelSplit>,
    /// The tag the store knows it by, where the store has tags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Its content digest, when the store names its files after it. The probe never hashes a
    /// model file itself: that is F05's job while it downloads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sha256: Option<String>,
}

impl ModelFile {
    /// A file identified only by its name and size: nothing was read from inside it.
    pub fn uninspected(path: impl Into<String>, format: ModelFormat, size_bytes: u64) -> Self {
        Self {
            path: path.into(),
            format,
            size_bytes,
            inspected: false,
            architecture: None,
            name: None,
            file_type: None,
            bits_per_weight: None,
            context_length: None,
            block_count: None,
            embedding_length: None,
            head_count: None,
            head_count_kv: None,
            tensor_count: None,
            split: None,
            tag: None,
            sha256: None,
        }
    }
}

/// One model store, as found.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelStore {
    /// The knowledge base's slug for the store.
    pub kind: KbRef,
    /// A name for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Where it is, `~`-relative where it is under the home folder.
    pub path: String,
    /// Whether the folder is there.
    pub exists: bool,
    /// Whether this process could read it. A store that exists and cannot be read is **not**
    /// absent: it is someone else's store that the user owns (spec F02, D-F02-22).
    pub readable: bool,
    /// The shape it was read as.
    pub layout: StoreLayout,
    /// Whether the scan stopped at a cap.
    pub truncated: bool,
    /// The model files found, in path order.
    #[serde(default)]
    pub models: Vec<ModelFile>,
    /// Where each field of this block came from.
    #[serde(default, skip_serializing_if = "Provenance::is_empty")]
    pub sources: Provenance,
}

/// Who supervises an engine that is installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EngineManagedBy {
    /// Nobody: the files are there and nothing runs them.
    None,
    /// Fire installed it and supervises it.
    Fire,
    /// Something else on the machine installed it.
    Other,
}

/// One engine, as found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EngineInventory {
    /// The knowledge base's slug for the engine.
    pub id: KbRef,
    /// A name for a person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// Whether an executable of the engine was found.
    pub installed: bool,
    /// Whether it is running. `null` until F10 asks the endpoints (spec F02, Q-F02-9).
    pub running: Option<bool>,
    /// Its version, where it could be read without running it.
    pub version: Option<String>,
    /// The endpoint the scan specification carries, where one is known.
    pub endpoint: Option<String>,
    /// Where the executable is, `~`-relative where it is under the home folder.
    pub path: Option<String>,
    /// Who supervises it.
    pub managed_by: EngineManagedBy,
    /// Where each field of this block came from.
    #[serde(default, skip_serializing_if = "Provenance::is_empty")]
    pub sources: Provenance,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_store_specification_has_the_default_caps() {
        let spec = StoreScanSpec::new("store.example", StoreLayout::FlatFiles, &["~/models"]);
        assert_eq!(spec.max_files, 2_000);
        assert_eq!(spec.max_depth, 8);
        let round_trip: StoreScanSpec =
            serde_json::from_value(serde_json::to_value(&spec).unwrap()).unwrap();
        assert_eq!(round_trip, spec);
    }

    #[test]
    fn the_caps_default_when_a_specification_omits_them() {
        let spec: StoreScanSpec = serde_json::from_value(json!({
            "kind": "store.example",
            "paths": ["~/models"],
            "layout": "hub_cache"
        }))
        .unwrap();
        assert_eq!(spec.max_files, DEFAULT_MAX_FILES);
        assert_eq!(spec.max_depth, DEFAULT_MAX_DEPTH);
        assert_eq!(spec.layout, StoreLayout::HubCache);
    }

    #[test]
    fn an_empty_specification_says_the_caller_chose_it() {
        let spec = ScanSpec::empty();
        assert_eq!(spec.source, ScanSpecSource::Caller);
        assert!(spec.stores.is_empty() && spec.engines.is_empty());
    }

    #[test]
    fn a_layout_and_a_format_are_closed() {
        assert!(serde_json::from_value::<StoreLayout>(json!("some_tree")).is_err());
        assert!(serde_json::from_value::<ModelFormat>(json!("pt")).is_err());
        assert_eq!(
            serde_json::to_value(ModelFormat::OpenvinoIr).unwrap(),
            json!("openvino_ir")
        );
    }

    #[test]
    fn an_uninspected_file_says_so() {
        let file = ModelFile::uninspected("~/models/a.pt", ModelFormat::Pickle, 7);
        assert!(!file.inspected);
        let json = serde_json::to_value(&file).unwrap();
        assert_eq!(json["inspected"], json!(false));
        assert_eq!(json["architecture"], json!(null));
        assert!(json.get("split").is_none());
    }

    #[test]
    fn an_engine_that_is_not_asked_reports_running_as_unknown() {
        let engine = EngineInventory {
            id: KbRef::from("engine.example"),
            label: None,
            installed: true,
            running: None,
            version: None,
            endpoint: Some("http://127.0.0.1:1/health".to_owned()),
            path: Some("~/bin/example".to_owned()),
            managed_by: EngineManagedBy::Other,
            sources: Provenance::new(),
        };
        let json = serde_json::to_value(&engine).unwrap();
        assert_eq!(json["running"], json!(null));
        assert_eq!(json["managed_by"], json!("other"));
    }

    /// A-F02-73 (D-F02-73): the release's items of the two kinds, as the knowledge base writes
    /// them; each layout word maps, an unknown one leaves its item out, and an item of another
    /// kind is neither.
    #[test]
    fn a_release_scan_item_is_a_store_or_an_install_by_its_kind() {
        let store = json!({
            "id": "scan.example-models", "tool": "Example", "kind": "model-store",
            "paths": [{ "os": "windows", "path": "~/.example/models" },
                      { "os": "linux", "path": "/usr/share/example/models" }],
            "env_overrides": ["EXAMPLE_MODELS"], "layout": "content-addressed-manifests",
            "formats": ["gguf"], "sources": [], "reviewed": "2026-11-19"
        });
        let read = StoreScanSpec::from_scan_item(&store).unwrap();
        assert_eq!(read.kind, KbRef::from("scan.example-models"));
        assert_eq!(read.label.as_deref(), Some("Example"));
        assert_eq!(read.layout, StoreLayout::ContentAddressed);
        assert_eq!(read.env_overrides, vec!["EXAMPLE_MODELS".to_owned()]);
        assert_eq!(read.per_system.len(), 2);
        assert_eq!(read.paths, Vec::<String>::new());
        assert_eq!(EngineScanSpec::from_scan_item(&store), None);
        for (word, layout) in [
            ("plain-files", StoreLayout::FlatFiles),
            ("publisher-tree", StoreLayout::PublisherTree),
            ("hub-cache", StoreLayout::HubCache),
        ] {
            let mut item = store.clone();
            item["layout"] = json!(word);
            assert_eq!(StoreScanSpec::from_scan_item(&item).unwrap().layout, layout);
        }
        let mut unknown = store.clone();
        unknown["layout"] = json!("a-layout-of-tomorrow");
        assert_eq!(StoreScanSpec::from_scan_item(&unknown), None);

        let install = json!({
            "id": "scan.example", "tool": "Example", "kind": "engine-install",
            "paths": [{ "os": "windows", "path": "{env:LOCALAPPDATA}/Programs/Example" }],
            "env_overrides": ["EXAMPLE_HOST"], "layout": "plain-files",
            "liveness": { "port": 11434, "method": "GET", "path": "/api/version" },
            "sources": [], "reviewed": "2026-11-19"
        });
        let read = EngineScanSpec::from_scan_item(&install).unwrap();
        assert_eq!(read.id, KbRef::from("scan.example"));
        let ports: Vec<u16> = read.liveness.iter().map(|liveness| liveness.port).collect();
        assert_eq!(ports, vec![11434], "one probe is a list of one");
        assert_eq!(read.env_overrides, vec!["EXAMPLE_HOST".to_owned()]);
        assert_eq!(read.executables, Vec::<String>::new());
        assert_eq!(StoreScanSpec::from_scan_item(&install), None);
        let library = json!({ "id": "scan.libx", "kind": "shared-library",
                              "library": [{ "os": "linux", "file": "libx.so.1" }] });
        assert_eq!(StoreScanSpec::from_scan_item(&library), None);
        assert_eq!(EngineScanSpec::from_scan_item(&library), None);

        // What is left out says why: an unknown layout word is SCAN_LAYOUT_UNKNOWN; an item that
        // reads, or of another kind, is not left out.
        let skipped = SkippedScanItem::of(&unknown).unwrap();
        assert_eq!(skipped.id, "scan.example-models");
        assert!(
            skipped.reason.starts_with("SCAN_LAYOUT_UNKNOWN"),
            "{}",
            skipped.reason
        );
        assert_eq!(SkippedScanItem::of(&store), None);
        assert_eq!(SkippedScanItem::of(&library), None);
        let mut broken = install.clone();
        broken["liveness"] = json!("not a request");
        assert!(
            SkippedScanItem::of(&broken)
                .unwrap()
                .reason
                .starts_with("SCAN_ITEM_UNREADABLE")
        );
    }

    /// `KR-S5-3`: a liveness is one probe or a list of one to four, read in order; a list of
    /// none, of more than four, or holding a probe this build does not read leaves the item out
    /// and says why, and the rest of the release is read all the same.
    #[test]
    fn a_liveness_is_one_probe_or_a_list_of_up_to_four_in_order() {
        let probe = |port: u16| json!({ "port": port, "method": "GET", "path": "/health" });
        let install = |liveness: serde_json::Value| {
            json!({
                "id": "scan.example", "tool": "Example", "kind": "engine-install",
                "paths": [{ "os": "linux", "path": "/opt/example" }],
                "layout": "plain-files", "liveness": liveness,
                "sources": [], "reviewed": "2026-11-27"
            })
        };
        let ports = |liveness: serde_json::Value| {
            EngineScanSpec::from_scan_item(&install(liveness)).map(|read| {
                read.liveness
                    .iter()
                    .map(|probe| probe.port)
                    .collect::<Vec<_>>()
            })
        };
        assert_eq!(ports(probe(9931)), Some(vec![9931]), "one is a list of one");
        assert_eq!(
            ports(json!([probe(9931), probe(8080)])),
            Some(vec![9931, 8080])
        );
        assert_eq!(
            ports(json!([probe(1), probe(2), probe(3), probe(4)])),
            Some(vec![1, 2, 3, 4])
        );
        for left_out in [
            json!([]),
            json!([probe(1), probe(2), probe(3), probe(4), probe(5)]),
            json!([probe(9931), "not a request"]),
        ] {
            assert_eq!(ports(left_out.clone()), None, "{left_out}");
            assert!(
                SkippedScanItem::of(&install(left_out))
                    .unwrap()
                    .reason
                    .starts_with("SCAN_ITEM_UNREADABLE")
            );
        }

        // A document Fire wrote with one probe still reads, as a list of one; a list writes back
        // as a list.
        let written = json!({ "id": "scan.example", "liveness": probe(11434) });
        let read: EngineScanSpec = serde_json::from_value(written).unwrap();
        assert_eq!(read.liveness.len(), 1);
        let listed = json!({ "id": "scan.example", "liveness": [probe(9931), probe(8080)] });
        let read: EngineScanSpec = serde_json::from_value(listed.clone()).unwrap();
        assert_eq!(
            serde_json::to_value(&read).unwrap()["liveness"],
            listed["liveness"]
        );
    }

    /// Why a release with a list needs no floor (`KR-S5-3`): a Fire that reads `liveness` as one
    /// `LivenessSpec` leaves an item out when it does not read (`.ok()?` in `from_scan_item`); a
    /// list is not one, so such a Fire leaves that item out — places and install with it — reads
    /// every other item, and keeps the bridge list's entry for that tool. A release's scan index is
    /// open maps in every Fire, so none refuses the release for it.
    #[test]
    fn a_fire_that_reads_one_probe_leaves_a_list_out_and_nothing_else() {
        let list = json!([
            { "port": 9931, "method": "GET", "path": "/health" },
            { "port": 8080, "method": "GET", "path": "/health" }
        ]);
        assert!(serde_json::from_value::<LivenessSpec>(list).is_err());
        let index: crate::kb::ScanIndex = serde_json::from_value(json!({
            "schema": "1", "index": "scan",
            "items": [
                { "id": "scan.llama-cpp", "kind": "engine-install", "liveness": [
                    { "port": 9931, "method": "GET", "path": "/health" },
                    { "port": 8080, "method": "GET", "path": "/health" } ] },
                { "id": "scan.other", "kind": "engine-install" }
            ]
        }))
        .unwrap();
        assert_eq!(
            index.items.len(),
            2,
            "the index reads whatever an item holds"
        );
    }
}
