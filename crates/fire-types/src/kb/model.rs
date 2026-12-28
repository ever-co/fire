// SPDX-License-Identifier: Apache-2.0
//! A model entry and a model family, typed to the knowledge base's signed schema (specs F05, F06).
//!
//! `ever-co/fire-kb/schema/1/article-model.schema.json` and `article-family.schema.json` are the
//! contract, and these types follow them field for field: what the schema requires is required
//! here, what it leaves optional is optional here, and every closed enumeration has exactly the
//! schema's members. Where this file and the schema disagree, the schema is right and this file is
//! wrong; `tests/kb_schema_drift.rs` compares the two whenever a checkout of the schema is at hand.
//!
//! `index/models.json` carries both shapes as plain frontmatter ([`ArticleMeta`]), so that a
//! release with an entry a slightly older Fire cannot read still loads. [`ModelEntry::from_meta`]
//! and [`FamilyEntry::from_meta`] are the doors: the catalog (F05) reads each entry through them
//! and reports the ones that do not fit, one by one, instead of losing the whole release.

use std::collections::BTreeMap;
use std::fmt;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Intent;
use crate::kb::article::{ArticleMeta, SourceRef};
use crate::kb::predicate::Predicate;
use crate::kb::time::KbDate;
use crate::kb::vocab::{ArticleStatus, ArticleType, Slot};

const fn active() -> ArticleStatus {
    ArticleStatus::Active
}

/// One model, as `models/<family>/<model>.md` states it in its frontmatter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelEntry {
    /// `model.<slug>`; permanent.
    pub id: String,
    /// Always `model`.
    #[serde(rename = "type")]
    pub article_type: ArticleType,
    /// The model's plain name.
    pub title: String,
    /// What a brain and a user read first. Description only, never an instruction.
    pub brief: String,
    /// Other names people use for the same model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// The condition under which the model is offered at all. Absent means everywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applies_to: Option<Predicate>,
    /// The common frontmatter's slot list. The planner reads [`ModelEntry::slot`], which every
    /// model has exactly one of.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<Slot>,
    /// Whether the model is still offered.
    #[serde(default = "active")]
    pub status: ArticleStatus,
    /// The model that replaced this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    /// Where the entry's facts come from.
    pub sources: Vec<SourceRef>,
    /// When the entry was last reviewed.
    pub reviewed: KbDate,

    /// The family the model belongs to, `family.<slug>`.
    pub family: String,
    /// The one slot the model serves.
    pub slot: Slot,
    /// Where the publisher keeps it, pinned to an immutable revision.
    pub hub: ModelHub,
    /// The licence and what it allows.
    pub licence: ModelLicence,
    /// Whether the hub hands the files only to an account that accepted the publisher's terms.
    pub gated: bool,
    /// What goes in and what comes out.
    pub modalities: Modalities,
    /// What the model can do beyond producing text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Capabilities>,
    /// How large it is.
    pub params: ModelParams,
    /// Its context lengths. The schema requires this of every text model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<ModelContext>,
    /// Its layers, as the memory planner needs them. The schema requires this of every text
    /// model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<ModelArchitecture>,
    /// The files it can be run from, each a reference into the artifact pins.
    pub artifacts: Vec<ModelArtifact>,
    /// What is known about how good it is, per task and per quantisation.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub quality: Vec<QualityEntry>,
    /// The size class the intents policy keys its quantisation floors on.
    pub size_class: SizeClass,
    /// The intents the entry's author suggests the model for.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub intents_hint: Vec<Intent>,
    /// Troubleshooting articles (`fix.<slug>`) that describe a known problem with this model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub known_issues: Vec<String>,
    /// When the entry's facts were last checked against the publisher.
    pub verified: KbDate,
    /// What a model of a slot other than `text` is planned, benchmarked and documented at (the
    /// knowledge base's D-K07-16; spec F06, D-F06-65, D-F06-67). Absent: the entry states
    /// none — every text entry — and a slot that needs it is `SERVING_NOT_STATED`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub serving: Option<Serving>,

    /// Fields a newer knowledge base of the same major added. Kept, never read (spec F03,
    /// Q-F03-8).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl ModelEntry {
    /// Reads a model entry out of the frontmatter `index/models.json` carries.
    ///
    /// An entry that does not fit the schema is an error for **that entry**: the catalog reports
    /// it with a code and carries on, so one unreadable model never hides the others.
    pub fn from_meta(meta: &ArticleMeta) -> Result<Self, serde_json::Error> {
        serde_json::from_value(serde_json::to_value(meta)?)
    }

    /// Reads a model entry part by part (spec F03, D-F03-63): a build of `artifacts`, a row of
    /// `quality` and a hint of `intents_hint` that does not read is left out, and said in what
    /// comes back beside the entry; the rest is read as it stands. Every other member stays
    /// strict, as [`ModelEntry::from_meta`] reads it: it decides what the model is.
    ///
    /// # Errors
    ///
    /// The entry's own members do not fit the schema this Fire reads.
    pub fn from_meta_by_parts(
        meta: &ArticleMeta,
    ) -> Result<(Self, Vec<UnreadPart>), serde_json::Error> {
        let mut value = serde_json::to_value(meta)?;
        let mut unread = Vec::new();
        if let Value::Object(object) = &mut value {
            keep_readable::<ModelArtifact>(object, "artifacts", &mut unread, |item| {
                item.get("artifact")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            });
            keep_readable::<QualityEntry>(object, "quality", &mut unread, |_| None);
            keep_readable::<Intent>(object, "intents_hint", &mut unread, |item| {
                item.as_str().map(str::to_owned)
            });
        }
        let entry = serde_json::from_value(value)?;
        Ok((entry, unread))
    }

    /// The artifact with this id, when the entry names it.
    pub fn artifact(&self, id: &str) -> Option<&ModelArtifact> {
        self.artifacts.iter().find(|found| found.artifact == id)
    }
}

/// A part of a model entry left out because this Fire does not read it (spec F03, D-F03-63).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnreadPart {
    /// The list it was in: `artifacts`, `quality` or `intents_hint`.
    pub list: &'static str,
    /// What it is: a build's `artifact` or a hint's word where they read, else its place in the
    /// list.
    pub subject: String,
    /// Why it does not read.
    pub detail: String,
}

impl UnreadPart {
    /// Whether it is a build.
    pub fn is_build(&self) -> bool {
        self.list == "artifacts"
    }
}

/// Keeps the items of `object[list]` that read as `Item`, and says each one that does not.
fn keep_readable<Item: serde::de::DeserializeOwned>(
    object: &mut serde_json::Map<String, Value>,
    list: &'static str,
    unread: &mut Vec<UnreadPart>,
    name: impl Fn(&Value) -> Option<String>,
) {
    let Some(Value::Array(items)) = object.get_mut(list) else {
        return;
    };
    let mut place = 0_usize;
    items.retain(|item| {
        let at = place;
        place += 1;
        match serde_json::from_value::<Item>(item.clone()) {
            Ok(_) => true,
            Err(error) => {
                unread.push(UnreadPart {
                    list,
                    subject: name(item).unwrap_or_else(|| format!("{list}[{at}]")),
                    detail: error.to_string(),
                });
                false
            }
        }
    });
}

/// Where the publisher keeps a model.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelHub {
    /// `<owner>/<name>` on the model hub.
    pub repo: String,
    /// The full commit id the entry was written against. Never a branch or a tag.
    pub revision: String,
    /// When the publisher released it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created: Option<KbDate>,
}

/// A model's licence. Exactly one of `spdx` and `custom` is present.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelLicence {
    /// An SPDX expression.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spdx: Option<String>,
    /// The name of a licence SPDX does not list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom: Option<String>,
    /// Where the licence text is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Whether commercial use is allowed. Three words in the schema, not a boolean.
    pub commercial: Commercial,
    /// What the licence restricts. A word of a newer knowledge base reads as
    /// [`Restriction::Unknown`]: the entry is read, and the model is kept out for it.
    #[serde(deserialize_with = "restriction_or_unknown")]
    pub restricted: Restriction,
    /// Whether the licence asks for the model to run in a process of its own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub boundary: Option<LicenceBoundary>,
}

/// Whether a licence allows commercial use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Commercial {
    /// Allowed.
    Yes,
    /// Not allowed.
    No,
    /// Allowed within limits the licence states.
    Limited,
}

/// What a licence restricts.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum Restriction {
    /// Nothing that affects a local install.
    None,
    /// No commercial use.
    NonCommercial,
    /// Commercial use below a revenue or user threshold only.
    RevenueCapped,
    /// Use excluded in named places: people or companies of a named place get no rights.
    Territorial,
    /// Nothing for whoever installs and runs it; duties for whoever passes it on or changes it.
    Copyleft,
    /// Use for what the publisher's use policy names is excluded, and the policy passes on with
    /// the model.
    UsePolicy,
    /// Use by a named kind of business is excluded without a licence of its own.
    BusinessRestricted,
    /// Research or evaluation only.
    ResearchOnly,
    /// A restriction this Fire has no word for. Fire's own word, which no knowledge base writes:
    /// a model's entry that states its restriction in a word of a newer knowledge base is read
    /// with this in its place, so that the model is kept out by name and for that reason (spec
    /// F03, D-F03-53). No class of a licences policy is ever the class of it.
    Unknown,
}

/// Reads a model entry's `restricted`: a word this Fire knows, or [`Restriction::Unknown`] for
/// any other word. Anything that is not a word is still an error of the entry.
fn restriction_or_unknown<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<Restriction, D::Error> {
    let word = String::deserialize(deserializer)?;
    Ok(serde_json::from_value(Value::String(word)).unwrap_or(Restriction::Unknown))
}

impl Restriction {
    /// The restriction as written in files. The licences policy names its classes with the same
    /// words, which is how a restriction finds the class that says what the user must do.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::NonCommercial => "non-commercial",
            Self::RevenueCapped => "revenue-capped",
            Self::Territorial => "territorial",
            Self::Copyleft => "copyleft",
            Self::UsePolicy => "use-policy",
            Self::BusinessRestricted => "business-restricted",
            Self::ResearchOnly => "research-only",
            Self::Unknown => "unknown",
        }
    }
}

impl fmt::Display for Restriction {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Whether a licence asks for a process boundary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum LicenceBoundary {
    /// No boundary is asked for.
    None,
    /// The licensed thing must run in a process of its own.
    SeparateProcess,
}

/// The licence class of a family, as the licences policy names its classes.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum LicenceClass {
    /// Commercial use without conditions that affect a local install.
    Permissive,
    /// Commercial use below a stated threshold.
    RevenueCapped,
    /// No commercial use.
    NonCommercial,
    /// Use excluded in named places: people or companies of a named place get no rights.
    Territorial,
    /// The family's members differ, so each member's own licence decides.
    Mixed,
    /// Any use, and duties for whoever passes the model on or changes it. Never shown as
    /// permissive.
    Copyleft,
    /// Use except for what the publisher's use policy names, which passes on with the model.
    UsePolicy,
    /// Use except by a named kind of business, which needs a licence of its own.
    BusinessRestricted,
    /// Research or evaluation only, which is narrower than non-commercial.
    ResearchOnly,
}

impl LicenceClass {
    /// The class as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Permissive => "permissive",
            Self::RevenueCapped => "revenue-capped",
            Self::NonCommercial => "non-commercial",
            Self::Territorial => "territorial",
            Self::Mixed => "mixed",
            Self::Copyleft => "copyleft",
            Self::UsePolicy => "use-policy",
            Self::BusinessRestricted => "business-restricted",
            Self::ResearchOnly => "research-only",
        }
    }
}

/// What a model takes in and gives out.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Modalities {
    /// What it accepts.
    pub input: Vec<Modality>,
    /// What it produces.
    pub output: Vec<Modality>,
}

/// One kind of content.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Modality {
    /// Text.
    Text,
    /// Still images.
    Image,
    /// Sound.
    Audio,
    /// Moving images.
    Video,
    /// A vector of numbers: what an embedding model gives (the knowledge base's D-K07-18).
    Embedding,
    /// A relevance score: what a reranker gives (D-K07-18).
    Score,
}

/// What a model or a family can do beyond producing text.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Capabilities {
    /// Whether it calls tools.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<bool>,
    /// Whether it reasons before it answers, and whether that can be switched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning: Option<Reasoning>,
    /// Whether it reads images.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vision: Option<bool>,
    /// Whether it reads sound.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub audio: Option<bool>,
    /// Whether it can be held to a schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured_output: Option<bool>,
}

/// Whether a model reasons before it answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum Reasoning {
    /// It does not.
    None,
    /// It always does.
    Always,
    /// It can be switched per request.
    Toggle,
}

/// How large a model is, in billions of parameters.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelParams {
    /// All of them.
    pub total_b: f64,
    /// The ones one token passes through. Equal to `total_b` for a dense model; smaller for a
    /// model that routes each token through a few of its experts.
    pub active_b: f64,
    /// Whether it is a mixture of experts.
    pub moe: bool,
}

/// A model's context lengths, in tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelContext {
    /// The length it was trained for.
    pub native: u64,
    /// A longer length the publisher states it can be run at.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extended: Option<u64>,
}

/// A model's layers, as the memory planner needs them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelArchitecture {
    /// How many layers it has.
    pub layers: u32,
    /// The size of its vocabulary.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vocab: Option<u64>,
    /// Its layers, grouped by how each keeps what it has read. The context cache is summed over
    /// these groups, never over "every layer".
    pub attention: Vec<AttentionGroup>,
    /// How many layers hold routed experts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expert_layers: Option<u32>,
    /// The context cache per token at 16-bit precision, computed from the groups and then
    /// confirmed from an engine's log.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kv_bytes_per_token_f16: Option<u64>,
}

/// A group of layers that keep what they have read in the same way.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct AttentionGroup {
    /// How the layers of the group attend.
    #[serde(rename = "type")]
    pub kind: AttentionKind,
    /// How many layers are in the group.
    pub layers: u32,
    /// The number of key and value heads of a layer.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kv_heads: Option<u32>,
    /// The width of one head.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_dim: Option<u32>,
    /// For a sliding-window layer: how many tokens it keeps.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<u64>,
    /// For a layer that keeps a fixed state instead of a cache: its size per sequence.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub state_bytes_per_seq: Option<u64>,
}

/// How a layer attends, which decides what it costs to keep a context.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum AttentionKind {
    /// Over the whole context: a cache entry per token.
    Full,
    /// A fixed state per sequence, whatever the context length.
    Linear,
    /// Over a window: a cache entry per token up to the window, and no more after it.
    Sliding,
}

/// One file a model can be run from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelArtifact {
    /// The pin's id in `index/artifacts.json`. Size, address and SHA-256 live there.
    pub artifact: String,
    /// The file format.
    pub format: KbModelFormat,
    /// The quantisation's name, as the format names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quant: Option<String>,
    /// Bits per weight.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bpw: Option<f64>,
    /// Who made the file.
    pub trust: ArtifactTrust,
    /// The engines that load it, `engine.<slug>` each.
    pub engines: Vec<String>,
    /// The other files the model needs beside this one — a text encoder, a decoder, a codec
    /// — each a pin of kind `model-file` (the knowledge base's D-K07-14). Fetched with the
    /// model and counted in its weights. Empty: the model is this one file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub parts: Vec<ModelPart>,
    /// The build is a folder: every file of it, each under the path an engine finds it by, the
    /// build's own `artifact` among them exactly once (spec F05, D-F05-34; the knowledge base's
    /// `KR-FREQ-8`). Never with `parts`. Empty: the build is not a folder.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub folder: Vec<FolderFile>,
    /// Known problems of this build with one engine (spec F06, D-F06-99; `KR-FREQ-14`). Empty:
    /// none is stated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<BuildIssue>,
}

/// One file of a build that is a folder (D-F05-34).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FolderFile {
    /// Where the file lies in the folder, relative to it, as the release writes it. It is text
    /// here, so that one path the catalog refuses keeps its build out and not the whole entry:
    /// the catalog holds it to the form of [`crate::recipe::FolderPath`], and to the rules of
    /// D-F05-34, before it names anything on the disk.
    pub path: String,
    /// The file's pin in `index/artifacts.json`, of kind `model-file`.
    pub artifact: String,
    /// Members a newer knowledge base of the same major added. Kept, and **not ignored**: a
    /// member this Fire does not read may say how the file is to be placed, so a build whose
    /// folder carries one is not laid out by this Fire, and the catalog says so instead of
    /// laying it out differently (spec F05, D-F05-34; the rule an engine's buffer term follows).
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// A build's known problem with one engine: the fix article that says why that engine's pinned
/// build cannot read the file (D-F06-99).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct BuildIssue {
    /// The engine, `engine.<slug>`: one of the build's `engines`.
    pub engine: String,
    /// The fix article, `fix.<slug>`.
    pub fix: String,
    /// Members a newer knowledge base of the same major added. Kept, never read (spec F03,
    /// Q-F03-8): an issue keeps its build off its engine where its fix applies, whatever else
    /// a later release says of it, which errs on the side of not offering.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// One more file of a model, beside its main file (D-K07-14).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ModelPart {
    /// What the file is to the engine, a slug (`text-encoder`, `vae`); a recipe reads the part
    /// by it.
    pub role: String,
    /// The pin's id in `index/artifacts.json`.
    pub artifact: String,
}

/// What a model of a slot other than `text` is planned and benchmarked at (D-K07-16).
///
/// Every member is optional here; which ones a slot needs is the knowledge base's validator's
/// rule, and the planner says which one is missing instead of planning without it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Serving {
    /// For `embeddings` and `rerank`: the longest input, in tokens — the plan's fixed context
    /// (spec F06, D-F06-65). At most the native context.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input_tokens: Option<u64>,
    /// For `image` and `video`: the width planned and benchmarked by default, in pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u64>,
    /// For `image` and `video`: the height, in pixels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u64>,
    /// For `image` and `video`: `width` × `height`, stated for the arithmetic.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pixels: Option<u64>,
    /// The other sizes the model is published for, as `<w>x<h>`. Empty: none stated.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sizes: Vec<String>,
    /// For `image` and `video`: the sampling steps planned and benchmarked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub steps: Option<u64>,
    /// For `video`: the frames of one clip.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub frames: Option<u64>,
    /// Members of the route's request the model needs and a client may not know, sent as they
    /// are by a benchmark and a verification after the profile's own (D-K07-28). Empty: none.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub request: BTreeMap<String, Value>,
    /// What the model holds beyond its weights and its engine's buffers, term by term (spec
    /// F06, D-F06-67). Empty: it states none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub working_set: Vec<WorkingSetTerm>,
    /// Fields a newer knowledge base of the same major added. Kept, never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// One term of a model's working set, in one of two shapes: a fixed size (`gib`), or a size per
/// pixel (`bytes_per_pixel`) times the plan's pixels, and its frames for a video (spec F06,
/// D-F06-67; D-K07-22). The schema allows exactly one of the two; a reader checks it again.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WorkingSetTerm {
    /// The term's name.
    pub id: String,
    /// A fixed size, in gibibytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gib: Option<f64>,
    /// Bytes per pixel of one image or frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bytes_per_pixel: Option<f64>,
    /// What the term rests on.
    pub basis: crate::kb::engine::BufferBasis,
    /// For a measured term: how many recorded loads the figure rests on, at least one. Absent
    /// for every other basis.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rows: Option<u64>,
    /// What the knowledge base says of the term. Required of a proposal: what it rests on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    /// Fields a newer knowledge base of the same major added. Kept, and **not ignored**: a
    /// field this Fire does not read may be a third shape, so a term that carries one cannot be
    /// sized, and the planner says so (`WORKING_SET_UNKNOWN`) instead of planning less.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// A weight-file format the knowledge base can pin.
///
/// Not the probe's [`crate::ModelFormat`]: that one lists what a file found on disk can turn out
/// to be, including the formats Fire refuses to open, and this one lists what a model entry may
/// offer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum KbModelFormat {
    /// A single file with a typed metadata block in its header.
    Gguf,
    /// The older single-file tensor format.
    Ggml,
    /// A tensor file with a JSON header.
    Safetensors,
    /// A folder of arrays for the array framework of one vendor's unified-memory machines.
    Mlx,
    /// An exchange-format graph.
    Onnx,
    /// An intermediate representation of a pair of files.
    OpenvinoIr,
    /// A converted model for a translation-and-transcription runtime.
    Ctranslate2,
}

impl KbModelFormat {
    /// The format as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Gguf => "gguf",
            Self::Ggml => "ggml",
            Self::Safetensors => "safetensors",
            Self::Mlx => "mlx",
            Self::Onnx => "onnx",
            Self::OpenvinoIr => "openvino-ir",
            Self::Ctranslate2 => "ctranslate2",
        }
    }
}

/// Who made a model file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum ArtifactTrust {
    /// The model's publisher.
    Vendor,
    /// A mirror kept by someone the publisher or the project names.
    MaintainerMirror,
    /// Anyone else.
    Community,
}

impl ArtifactTrust {
    /// The trust level as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Vendor => "vendor",
            Self::MaintainerMirror => "maintainer-mirror",
            Self::Community => "community",
        }
    }
}

/// One thing known about how good a model is.
///
/// A row is either about a task (`task` and `score`) or about a quantisation (`quant`, `metric`
/// and `value`). A number that is not known is `null`, never a guess, and the ranking treats it
/// as not known (spec F06).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QualityEntry {
    /// The task the score is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The quantisation the value is for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quant: Option<String>,
    /// What `value` measures.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metric: Option<String>,
    /// The task score.
    #[serde(default)]
    pub score: Option<f64>,
    /// The metric's value.
    #[serde(default)]
    pub value: Option<f64>,
    /// Where the number comes from: `ours`, or an address. `null` while there is no number.
    pub source: Option<String>,
    /// Who measured it (spec F06, D-F06-45). Absent in a release from before the field.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub basis: Option<QualityBasis>,
}

/// Who measured a quality score (spec F06, D-F06-45): the intents policy says what factor each
/// is taken at.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum QualityBasis {
    /// The model's publisher, on its own card or paper.
    Publisher,
    /// Anyone else: another publisher's card, an independent index.
    ThirdParty,
    /// This project's own measurement.
    Measured,
}

impl QualityBasis {
    /// The basis as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Publisher => "publisher",
            Self::ThirdParty => "third_party",
            Self::Measured => "measured",
        }
    }
}

/// How large a model is, in the classes the intents policy keys its floors on.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "kebab-case")]
pub enum SizeClass {
    /// The smallest models.
    Tiny,
    /// Small models.
    Small,
    /// Mid-sized models.
    Medium,
    /// Large dense models.
    Large,
    /// A mixture of experts.
    Moe,
    /// A very large mixture of experts.
    XlMoe,
}

impl SizeClass {
    /// The class as written in files.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Tiny => "tiny",
            Self::Small => "small",
            Self::Medium => "medium",
            Self::Large => "large",
            Self::Moe => "moe",
            Self::XlMoe => "xl-moe",
        }
    }
}

impl fmt::Display for SizeClass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// A model family, as `models/<family>/family.md` states it in its frontmatter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct FamilyEntry {
    /// `family.<slug>`; permanent.
    pub id: String,
    /// Always `family`.
    #[serde(rename = "type")]
    pub article_type: ArticleType,
    /// The family's plain name.
    pub title: String,
    /// What a brain and a user read first.
    pub brief: String,
    /// Other names people use for the family.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub aliases: Vec<String>,
    /// The condition under which the family is offered at all.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applies_to: Option<Predicate>,
    /// Which slots its members serve.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<Slot>,
    /// Whether the family is still offered.
    #[serde(default = "active")]
    pub status: ArticleStatus,
    /// The family that replaced this one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub superseded_by: Option<String>,
    /// Where the article's facts come from.
    pub sources: Vec<SourceRef>,
    /// When the article was last reviewed.
    pub reviewed: KbDate,

    /// Who publishes the family.
    pub vendor: String,
    /// The licence class of the family as a whole.
    pub licence_class: LicenceClass,
    /// How the family's layers attend, in one word, for a reader. The planner reads each member's
    /// own layer groups instead.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub architecture: Option<FamilyArchitecture>,
    /// The family's members, `model.<slug>` each.
    pub sizes: Vec<String>,
    /// What the family can do.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub capabilities: Option<Capabilities>,
    /// Since which build each engine loads the family.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub engine_support: Vec<EngineSupport>,

    /// Fields a newer knowledge base of the same major added. Kept, never read.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

impl FamilyEntry {
    /// Reads a family out of the frontmatter `index/models.json` carries.
    pub fn from_meta(meta: &ArticleMeta) -> Result<Self, serde_json::Error> {
        serde_json::from_value(serde_json::to_value(meta)?)
    }
}

/// How a family's layers attend, for a reader.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FamilyArchitecture {
    /// The family's attention, in one word.
    pub attention: FamilyAttention,
    /// A sentence about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

/// A family's attention, in one word.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "kebab-case")]
pub enum FamilyAttention {
    /// Every layer attends over the whole context.
    Full,
    /// Layers of two kinds are interleaved.
    Hybrid,
    /// Every layer keeps a fixed state.
    Linear,
    /// Every layer attends over a window.
    Sliding,
    /// The members differ.
    Mixed,
}

/// Since which build an engine loads a family.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EngineSupport {
    /// The engine, `engine.<slug>`.
    pub engine: String,
    /// The first build or version that loads the family.
    pub since: String,
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod first_batch {
    use super::*;
    use serde_json::json;

    /// Spec F01, D-F01-56 and A-F01-33: a build that is a folder, and its issue with one engine,
    /// read and write back; a build that states neither is written as it was.
    #[test]
    fn a_build_states_its_folder_and_its_issue_with_an_engine() {
        let source = json!({
            "artifact": "example.weights", "format": "safetensors", "trust": "vendor",
            "engines": ["engine.example"],
            "folder": [
                { "path": "config.json", "artifact": "example.config" },
                { "path": "weights/model.safetensors", "artifact": "example.weights" }
            ],
            "issues": [{ "engine": "engine.example", "fix": "fix.example-problem" }]
        });
        let build: ModelArtifact = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(serde_json::to_value(&build).unwrap(), source);
        assert_eq!(build.folder[1].path, "weights/model.safetensors");
        assert_eq!(build.issues[0].fix, "fix.example-problem");

        // A path that leaves the folder still reads here: it is the catalog that refuses the
        // build for it (D-F05-34), and the form it is held to refuses this one.
        let mut leaves = source.clone();
        leaves["folder"][0]["path"] = json!("../config.json");
        let read: ModelArtifact = serde_json::from_value(leaves).unwrap();
        assert!(
            read.folder[0]
                .path
                .parse::<crate::recipe::FolderPath>()
                .is_err()
        );

        let plain = json!({
            "artifact": "example.weights", "format": "gguf", "trust": "vendor",
            "engines": ["engine.example"]
        });
        let build: ModelArtifact = serde_json::from_value(plain.clone()).unwrap();
        assert!(build.folder.is_empty() && build.issues.is_empty());
        assert_eq!(serde_json::to_value(&build).unwrap(), plain);

        // A member a later release of the same major adds is kept, as everywhere in a model
        // entry (Q-F03-8), and can be seen: a reader that must not lay a folder out it does
        // not fully read finds it here.
        let mut newer = source;
        newer["folder"][0]["placed"] = json!("copy");
        newer["issues"][0]["since"] = json!("b7000");
        let build: ModelArtifact = serde_json::from_value(newer.clone()).unwrap();
        assert_eq!(build.folder[0].extra["placed"], json!("copy"));
        assert!(build.folder[1].extra.is_empty());
        assert_eq!(build.issues[0].extra["since"], json!("b7000"));
        assert_eq!(serde_json::to_value(&build).unwrap(), newer);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// An entry with every field the schema knows, under neutral names.
    fn full_entry() -> Value {
        json!({
            "id": "model.example-9b",
            "type": "model",
            "title": "Example 9B",
            "brief": "A synthetic model entry.",
            "aliases": ["example nine"],
            "status": "active",
            "superseded_by": null,
            "sources": [{ "url": "https://example.org/model", "read": "2026-11-13" }],
            "reviewed": "2026-11-13",
            "family": "family.example",
            "slot": "text",
            "hub": { "repo": "example/Example-9B", "revision": "0123456789abcdef0123456789abcdef01234567", "created": "2026-08-05" },
            "licence": { "spdx": "Apache-2.0", "commercial": "yes", "restricted": "none", "url": "https://example.org/licence" },
            "gated": false,
            "modalities": { "input": ["text", "image"], "output": ["text"] },
            "capabilities": { "tools": true, "reasoning": "toggle" },
            "params": { "total_b": 9.2, "active_b": 9.2, "moe": false },
            "context": { "native": 131_072 },
            "architecture": {
                "layers": 32,
                "vocab": 151_936,
                "attention": [
                    { "type": "full", "layers": 8, "kv_heads": 4, "head_dim": 128 },
                    { "type": "sliding", "layers": 8, "kv_heads": 4, "head_dim": 128, "window": 1024 },
                    { "type": "linear", "layers": 16, "state_bytes_per_seq": 1_048_576 }
                ],
                "kv_bytes_per_token_f16": 32_768
            },
            "artifacts": [
                { "artifact": "example-9b.gguf.q4-k-m", "format": "gguf", "quant": "Q4_K_M", "bpw": 4.85,
                  "trust": "vendor", "engines": ["engine.example"] },
                { "artifact": "example-9b.openvino.int8", "format": "openvino-ir", "trust": "maintainer-mirror",
                  "engines": ["engine.other"] }
            ],
            "quality": [
                { "task": "chat", "score": null, "source": null },
                { "quant": "Q4_K_M", "metric": "kld_vs_full_precision", "value": 0.01, "source": "ours" }
            ],
            "size_class": "small",
            "intents_hint": ["balanced", "smarter"],
            "known_issues": [],
            "verified": "2026-11-13"
        })
    }

    #[test]
    fn a_full_entry_reads_field_for_field() {
        let entry: ModelEntry = serde_json::from_value(full_entry()).unwrap();
        assert_eq!(entry.slot, Slot::Text);
        assert_eq!(entry.licence.commercial, Commercial::Yes);
        assert_eq!(entry.licence.restricted, Restriction::None);
        assert_eq!(entry.context.unwrap().native, 131_072);
        let architecture = entry.architecture.as_ref().unwrap();
        assert_eq!(architecture.attention[1].kind, AttentionKind::Sliding);
        assert_eq!(architecture.attention[1].window, Some(1024));
        assert_eq!(
            architecture.attention[2].state_bytes_per_seq,
            Some(1_048_576)
        );
        assert_eq!(entry.artifacts[1].format, KbModelFormat::OpenvinoIr);
        assert_eq!(entry.artifacts[1].trust, ArtifactTrust::MaintainerMirror);
        assert_eq!(entry.artifacts[1].quant, None);
        assert_eq!(entry.quality[0].score, None);
        assert_eq!(entry.size_class, SizeClass::Small);
        assert_eq!(entry.intents_hint, [Intent::Balanced, Intent::Smarter]);
        assert!(entry.artifact("example-9b.gguf.q4-k-m").is_some());
        assert!(entry.artifact("nothing").is_none());
    }

    #[test]
    fn commercial_is_three_words_and_never_a_boolean() {
        // The schema says `yes`, `no` or `limited`. A boolean here was one of the defects of the
        // first milestone, so it is refused rather than read as one of the words.
        let mut source = full_entry();
        source["licence"]["commercial"] = json!(true);
        assert!(serde_json::from_value::<ModelEntry>(source).is_err());

        let mut limited = full_entry();
        limited["licence"]["commercial"] = json!("limited");
        limited["licence"]["restricted"] = json!("revenue-capped");
        let entry: ModelEntry = serde_json::from_value(limited).unwrap();
        assert_eq!(entry.licence.commercial, Commercial::Limited);
        assert_eq!(entry.licence.restricted.as_str(), "revenue-capped");
    }

    #[test]
    fn what_the_schema_requires_is_required_here() {
        for field in [
            "id",
            "type",
            "title",
            "brief",
            "sources",
            "reviewed",
            "family",
            "slot",
            "hub",
            "licence",
            "gated",
            "modalities",
            "params",
            "artifacts",
            "size_class",
            "verified",
        ] {
            let mut source = full_entry();
            source.as_object_mut().unwrap().remove(field);
            assert!(
                serde_json::from_value::<ModelEntry>(source).is_err(),
                "`{field}` is required by the schema and was accepted as missing"
            );
        }
    }

    #[test]
    fn an_unknown_member_of_a_closed_list_is_refused_and_an_unknown_field_is_kept() {
        let mut source = full_entry();
        source["size_class"] = json!("enormous");
        assert!(serde_json::from_value::<ModelEntry>(source).is_err());

        let mut newer = full_entry();
        newer["something_new"] = json!({ "a": 1 });
        let entry: ModelEntry = serde_json::from_value(newer).unwrap();
        assert_eq!(entry.extra["something_new"], json!({ "a": 1 }));
    }

    /// Spec F03, D-F03-53: the one closed word of an entry that is read all the same. A model
    /// whose licence restricts something in a word of a newer knowledge base is an entry Fire
    /// can name, so that it is kept out for that and not dropped without a word.
    #[test]
    fn a_restriction_in_a_word_of_a_newer_knowledge_base_reads_as_unknown() {
        let mut source = full_entry();
        source["licence"]["restricted"] = json!("field-of-use");
        let entry: ModelEntry = serde_json::from_value(source).unwrap();
        assert_eq!(entry.licence.restricted, Restriction::Unknown);
        assert_eq!(Restriction::Unknown.as_str(), "unknown");

        // Every word this Fire knows still reads as itself.
        for word in [
            "none",
            "non-commercial",
            "revenue-capped",
            "territorial",
            "copyleft",
            "use-policy",
            "business-restricted",
            "research-only",
        ] {
            let mut source = full_entry();
            source["licence"]["restricted"] = json!(word);
            let entry: ModelEntry = serde_json::from_value(source).unwrap();
            assert_eq!(entry.licence.restricted.as_str(), word);
            assert_ne!(entry.licence.restricted, Restriction::Unknown);
        }

        // What is not a word is the entry's error, as before; and so is a missing one.
        for wrong in [json!(true), json!(3), json!(null), json!(["none"])] {
            let mut source = full_entry();
            source["licence"]["restricted"] = wrong;
            assert!(serde_json::from_value::<ModelEntry>(source).is_err());
        }
        let mut missing = full_entry();
        missing["licence"]
            .as_object_mut()
            .unwrap()
            .remove("restricted");
        assert!(serde_json::from_value::<ModelEntry>(missing).is_err());

        // Only there: a pin, a policy and an operator's list still take the closed words only.
        assert!(serde_json::from_value::<Restriction>(json!("field-of-use")).is_err());
    }

    #[test]
    fn a_model_of_another_slot_needs_no_context_and_no_layers() {
        let mut source = full_entry();
        let object = source.as_object_mut().unwrap();
        object.remove("context");
        object.remove("architecture");
        object.insert("slot".to_owned(), json!("stt"));
        let entry: ModelEntry = serde_json::from_value(source).unwrap();
        assert!(entry.context.is_none());
        assert!(entry.architecture.is_none());
    }

    #[test]
    fn an_entry_is_read_out_of_the_frontmatter_the_index_carries() {
        let meta: ArticleMeta = serde_json::from_value(full_entry()).unwrap();
        let entry = ModelEntry::from_meta(&meta).unwrap();
        assert_eq!(entry.id, "model.example-9b");
        assert_eq!(entry.params.total_b, 9.2);

        // Frontmatter of another type is not a model entry.
        let guide: ArticleMeta =
            serde_json::from_value(json!({ "id": "guide.x", "type": "guide", "title": "X" }))
                .unwrap();
        assert!(ModelEntry::from_meta(&guide).is_err());
    }

    #[test]
    fn a_family_reads_field_for_field() {
        let source = json!({
            "id": "family.example",
            "type": "family",
            "title": "Example",
            "brief": "A synthetic family.",
            "sources": [{ "url": "https://example.org/family", "read": "2026-11-13" }],
            "reviewed": "2026-11-13",
            "vendor": "Example Lab",
            "licence_class": "mixed",
            "architecture": { "attention": "hybrid", "note": "Two kinds of layer, interleaved." },
            "sizes": ["model.example-9b"],
            "capabilities": { "tools": true, "vision": true },
            "engine_support": [{ "engine": "engine.example", "since": "b100" }]
        });
        let family: FamilyEntry = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(family.licence_class, LicenceClass::Mixed);
        assert_eq!(
            family.architecture.as_ref().unwrap().attention,
            FamilyAttention::Hybrid
        );
        assert_eq!(family.engine_support[0].since, "b100");
        let meta: ArticleMeta = serde_json::from_value(source).unwrap();
        assert_eq!(FamilyEntry::from_meta(&meta).unwrap(), family);
    }

    #[test]
    fn a_serving_block_its_working_set_and_a_models_parts_read_as_the_knowledge_base_writes_them() {
        let serving: Serving = serde_json::from_value(json!({
            "width": 512, "height": 512, "pixels": 262_144, "steps": 8,
            "sizes": ["768x768", "1024x1024"],
            "request": { "sample_steps": 8 },
            "working_set": [
                { "id": "latents", "bytes_per_pixel": 4096.0, "basis": "proposal",
                  "note": "One step's latents and activations at the default size." },
                { "id": "decoder", "gib": 1.5, "basis": "measured", "rows": 3 }
            ]
        }))
        .unwrap();
        assert_eq!(serving.pixels, Some(262_144));
        assert_eq!(serving.max_input_tokens, None);
        assert_eq!(serving.working_set[0].bytes_per_pixel, Some(4096.0));
        assert_eq!(
            serving.working_set[1].basis,
            crate::kb::engine::BufferBasis::Measured
        );
        assert!(serving.working_set.iter().all(|term| term.extra.is_empty()));
        // A shape this build does not read is kept, so that the term is known to be unsizable.
        let unknown: WorkingSetTerm = serde_json::from_value(json!({
            "id": "frames", "bytes_per_frame": 1024, "basis": "proposal", "note": "A guess."
        }))
        .unwrap();
        assert!(unknown.extra.contains_key("bytes_per_frame"));

        let artifact: ModelArtifact = serde_json::from_value(json!({
            "artifact": "example-img.q4", "format": "gguf", "trust": "maintainer-mirror",
            "engines": ["engine.example"],
            "parts": [{ "role": "text-encoder", "artifact": "example-encoder.q4" },
                      { "role": "vae", "artifact": "example-vae" }]
        }))
        .unwrap();
        assert_eq!(artifact.parts[1].role, "vae");
        // A file of one part writes no list.
        let one = ModelArtifact {
            parts: Vec::new(),
            ..artifact
        };
        assert!(
            !serde_json::to_value(&one)
                .unwrap()
                .as_object()
                .unwrap()
                .contains_key("parts")
        );
        for (modality, word) in [
            (Modality::Embedding, "embedding"),
            (Modality::Score, "score"),
        ] {
            assert_eq!(serde_json::to_value(modality).unwrap(), json!(word));
        }
    }
}
