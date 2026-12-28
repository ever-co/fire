// SPDX-License-Identifier: Apache-2.0
//! The fourteen compiled indices of a bundle (spec F03, §3.5 and D-F03-21).
//!
//! Each file is one object in the envelope `{"schema": "ever-fire/kb@1", "index": "<name>", …}`.
//! What this crate's callers reason about is typed; what belongs to another spec is carried as an
//! open JSON object and tightened by the spec that owns it, without a schema major (D-F03-22).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::SafetyClass;
use crate::kb::article::{ArticleMeta, Section};
use crate::kb::cards::CardRow;
use crate::kb::classes::ClassRules;
use crate::kb::hosts::HostPolicy;
use crate::kb::priors::SpeedPrior;
use crate::kb::vocab::{ArticleType, ConsentFlag, IndexName, PinKind, SupplyChain};

/// An open JSON object: the shape belongs to another spec, which tightens it later.
type Open = BTreeMap<String, Value>;

/// The envelope every index file carries.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct IndexEnvelope {
    /// The release's schema: `ever-fire/kb@1`.
    pub schema: String,
    /// Which index this file is.
    pub index: IndexName,
}

// ── index/articles.json ──────────────────────────────────────────────────────

/// `index/articles.json`: every article's frontmatter and its body split at the H2 sections.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArticlesIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `articles`.
    pub index: IndexName,
    /// How `tokens` was counted. `chars-div-4` needs no tokenizer (D-F03-34).
    pub token_estimator: String,
    /// Every article, sorted by id.
    pub items: Vec<ArticleEntry>,
}

/// One article in the index.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArticleEntry {
    /// The article's id.
    pub id: String,
    /// Its type.
    #[serde(rename = "type")]
    pub article_type: ArticleType,
    /// Its path in the knowledge-base repository, for display and for an "edit this" link.
    pub path: String,
    /// The frontmatter.
    pub meta: ArticleMeta,
    /// The token count of `brief`.
    pub brief_tokens: u64,
    /// The body, split at the H2 headings.
    pub sections: Vec<Section>,
}

// ── index/recipes.json ───────────────────────────────────────────────────────

/// `index/recipes.json`: every validated recipe with what the validator computed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RecipesIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `recipes`.
    pub index: IndexName,
    /// Every recipe, sorted by id.
    pub items: Vec<RecipeEntry>,
}

/// One recipe, with its computed safety facts.
///
/// The recipe body itself is an open object: it is F04's to type, and nothing in this crate reads
/// a step. Its knowledge-base file references have already been rewritten to `files/…` paths.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RecipeEntry {
    /// The recipe's path in the knowledge-base repository.
    pub path: String,
    /// The recipe as written and validated (F04).
    pub recipe: Open,
    /// The highest safety class among the recipe's steps.
    pub safety: SafetyClass,
    /// The union of the steps' consent flags.
    #[serde(default)]
    pub consent: Vec<ConsentFlag>,
    /// The same facts per variant.
    #[serde(default)]
    pub variants: Vec<RecipeVariantFacts>,
}

impl RecipeEntry {
    /// The recipe's id, `<subject>/<verb>`.
    pub fn id(&self) -> Option<&str> {
        self.recipe.get("id").and_then(Value::as_str)
    }

    /// The computed facts of one variant.
    pub fn variant(&self, id: &str) -> Option<&RecipeVariantFacts> {
        self.variants.iter().find(|variant| variant.id == id)
    }
}

/// What the validator computed for one variant of a recipe.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RecipeVariantFacts {
    /// The variant's id.
    pub id: String,
    /// Its safety class.
    pub safety: SafetyClass,
    /// What the user has to agree to.
    #[serde(default)]
    pub consent: Vec<ConsentFlag>,
    /// Whether the knowledge base required a second reviewer for it (`S3` and above).
    pub second_reviewer: bool,
    /// What it downloads, by artifact id.
    #[serde(default)]
    pub downloads: Vec<VariantDownload>,
    /// The total of `downloads`, plus the largest value of each artifact parameter.
    pub download_bytes: u64,
}

/// One download of a variant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct VariantDownload {
    /// The artifact's id.
    pub artifact: String,
    /// Its size in bytes.
    pub bytes: u64,
}

// ── index/models.json ────────────────────────────────────────────────────────

/// `index/models.json`: the catalog, as frontmatter.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ModelsIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `models`.
    pub index: IndexName,
    /// Model families.
    pub families: Vec<ArticleMeta>,
    /// Model entries.
    pub models: Vec<ArticleMeta>,
}

// ── index/artifacts.json ─────────────────────────────────────────────────────

/// `index/artifacts.json`: every pin. The one list a download may come from (spec F03, §1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArtifactsIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `artifacts`.
    pub index: IndexName,
    /// Every pin, sorted by id.
    pub items: Vec<ArtifactEntry>,
}

impl ArtifactsIndex {
    /// The pin with this id.
    pub fn pin(&self, id: &str) -> Option<&ArtifactEntry> {
        self.items.iter().find(|entry| entry.pin.id == id)
    }
}

/// One pin and where it lives.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArtifactEntry {
    /// The file of `artifacts/` the pin was written in.
    pub group: String,
    /// The pin.
    pub pin: ArtifactPin,
    /// For a pin shipped inside the bundle: its path there. Absent for a download.
    pub bundle_path: Option<String>,
}

/// One downloadable thing, pinned by size and SHA-256.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ArtifactPin {
    /// The artifact's id. Recipes name only this.
    pub id: String,
    /// What it is.
    pub kind: PinKind,
    /// Immutable `https` addresses. Exactly one of `urls`, `image` or `kb_file` is present.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub urls: Vec<String>,
    /// A container image reference, pinned by digest.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<String>,
    /// A file shipped in the bundle, named by its repository path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kb_file: Option<String>,
    /// The size in bytes. A download that delivers more is aborted (F05).
    pub bytes: u64,
    /// The SHA-256, checked before any use.
    pub sha256: String,
    /// The licence: an SPDX expression or `custom:<name>`.
    pub licence: String,
    /// How well the origin is pinned.
    pub supply_chain: SupplyChain,
    /// Whether the licence restricts what the result may be used for.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub restricted: Option<String>,
    /// Whether the user has to accept a licence before the download.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requires_acceptance: Option<bool>,
    /// Whether the host gates the file behind the user's own account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gated: Option<bool>,
    /// What the file is, as the pin states it: an archive format for a pin that is unpacked.
    /// Absent: the pin does not state it. It is never guessed from an address or from the
    /// file's first bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub format: Option<String>,
    /// For an archive: the sum of the sizes of the files it unpacks to, in bytes. Absent: not
    /// stated, and a reader bounds the unpack by a ratio of its own. Absent is never nought.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unpacked_bytes: Option<u64>,
    /// For an archive: how many entries it holds, folders and links included. Absent: not
    /// stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entries: Option<u64>,
    /// For a recording or an image: its length and sample rate, or its size in pixels (the
    /// knowledge base's K07, D-K07-29; spec F11, `R-F-M6-7`). Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<PinMedia>,
    /// Fields of the pin another spec owns.
    #[serde(flatten)]
    pub extra: Open,
}

/// What a pin of a recording or an image states of it. At least one member is stated.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PinMedia {
    /// A recording's length, in seconds. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub seconds: Option<f64>,
    /// A recording's sample rate, in hertz. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sample_rate: Option<u32>,
    /// An image's width, in pixels. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    /// An image's height, in pixels. Absent: not stated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
}

// ── index/classes.json ───────────────────────────────────────────────────────

/// `index/classes.json`: the rules Fire evaluates, and the class articles.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ClassesIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `classes`.
    pub index: IndexName,
    /// The rule set. `null` when the knowledge base ships none yet.
    pub rules: Option<ClassRules>,
    /// The class family articles.
    pub classes: Vec<ArticleMeta>,
    /// The card table: what each card's memory is rated to move, in the knowledge base's order
    /// (spec F03, D-F03-49). Empty in a release from before it, which reads as before.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub cards: Vec<CardRow>,
}

// ── index/policy.json ────────────────────────────────────────────────────────

/// `index/policy.json`: the policy files, each `null` when the knowledge base ships none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PolicyIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `policy`.
    pub index: IndexName,
    /// What each intent weighs (F06, F09).
    pub intents: Option<Open>,
    /// Which slots stay resident (F11).
    pub residency: Option<Open>,
    /// Which licences need which treatment (F05).
    pub licences: Option<Open>,
    /// Thresholds the estimator and the consent flags use (F06).
    pub thresholds: Option<Open>,
    /// The download host allowlist (D-F03-37).
    pub hosts: Option<HostPolicy>,
}

// ── index/services.json and index/adapters.json ──────────────────────────────

/// `index/services.json`: one service definition per engine (F10).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ServicesIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `services`.
    pub index: IndexName,
    /// Every service definition, sorted by service id.
    pub items: Vec<ServiceEntry>,
}

/// One service definition and the engine it belongs to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ServiceEntry {
    /// The engine's article id.
    pub engine: String,
    /// The definition (F10). Its `body_ref` values are already bundle paths.
    pub service: Open,
}

/// `index/adapters.json`: one protocol adapter per engine (F11).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AdaptersIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `adapters`.
    pub index: IndexName,
    /// Every adapter, sorted by engine.
    pub items: Vec<AdapterEntry>,
}

/// One adapter and the engine it belongs to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AdapterEntry {
    /// The engine's article id.
    pub engine: String,
    /// The adapter (F11). Its `workflow` value is already a bundle path.
    pub adapter: Open,
}

// ── index/bench.json, index/scan.json, index/providers.json, index/brains.json ──

/// `index/bench.json`: the benchmark profiles (F06).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BenchIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `bench`.
    pub index: IndexName,
    /// Every profile, sorted by id. Its `prompts` values are already bundle paths.
    pub items: Vec<Open>,
}

/// `index/scan.json`: where other tools keep models (F02).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ScanIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `scan`.
    pub index: IndexName,
    /// Every scan specification, sorted by id.
    pub items: Vec<Open>,
}

/// `index/providers.json`: what each cloud provider can do (F07).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProvidersIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `providers`.
    pub index: IndexName,
    /// Every provider, sorted by id.
    pub items: Vec<Open>,
}

/// `index/brains.json`: the setup brain catalogue (F07).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct BrainsIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `brains`.
    pub index: IndexName,
    /// Every brain, sorted by id.
    pub items: Vec<Open>,
}

// ── index/prompts.json ───────────────────────────────────────────────────────

/// `index/prompts.json`: the agent's prompts, questions and reasons (F09).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PromptsIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `prompts`.
    pub index: IndexName,
    /// Every prompt template, sorted by id.
    pub prompts: Vec<PromptEntry>,
    /// The prepared questions.
    pub questions: Vec<Open>,
    /// The prepared reasons.
    pub reasons: Vec<Open>,
}

/// One prompt template.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PromptEntry {
    /// The template's frontmatter: its id, the state it serves, its placeholders (F09).
    pub meta: Open,
    /// The template text.
    pub text: String,
    /// Its token count, as `chars-div-4`.
    pub tokens: u64,
}

// ── index/results.json ───────────────────────────────────────────────────────

/// `index/results.json`: what the measured results add up to.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ResultsIndex {
    /// The release's schema.
    pub schema: String,
    /// Always `results`.
    pub index: IndexName,
    /// How many rows the aggregates were computed over.
    pub rows_total: u64,
    /// The estimator's pooled prior table, in the order of its source file: for one
    /// coefficient the first row that applies is the prior, so the order is the rule (F06).
    /// Empty in a release that ships no table.
    #[serde(default)]
    pub priors: Vec<SpeedPrior>,
    /// Exact-hit medians per device, engine build, artifact, test and context bucket.
    #[serde(default)]
    pub exact: Vec<ExactResult>,
}

/// One exact-hit median over accepted result rows.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExactResult {
    /// The GPU or processor model the rows were measured on.
    pub device: String,
    /// The engine's article id.
    pub engine: String,
    /// The engine build the rows share.
    pub build_family: String,
    /// The backend.
    pub backend: String,
    /// The model artifact's id.
    pub artifact: String,
    /// Which test was run.
    pub test: String,
    /// The context-depth bucket.
    pub depth_bucket: u64,
    /// The median value.
    pub median: f64,
    /// How many rows it came from.
    pub count: u64,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_articles_index_round_trips() {
        let source = json!({
            "schema": "ever-fire/kb@1",
            "index": "articles",
            "token_estimator": "chars-div-4",
            "items": [{
                "id": "engine.example",
                "type": "engine",
                "path": "engines/example/article.md",
                "meta": { "id": "engine.example", "type": "engine", "title": "Example engine", "status": "active" },
                "brief_tokens": 7,
                "sections": [{ "heading": "When to use", "anchor": "when-to-use", "text": "Always.", "tokens": 2 }]
            }]
        });
        let index: ArticlesIndex = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(index.index, IndexName::Articles);
        assert_eq!(index.token_estimator, "chars-div-4");
        assert_eq!(index.items[0].sections[0].anchor, "when-to-use");
        assert_eq!(serde_json::to_value(&index).unwrap(), source);
    }

    #[test]
    fn a_recipes_index_keeps_the_body_open_and_types_the_safety_facts() {
        let source = json!({
            "schema": "ever-fire/kb@1",
            "index": "recipes",
            "items": [{
                "path": "engines/example/recipes/install.yaml",
                "recipe": { "id": "engine.example/install", "variants": [] },
                "safety": "S1",
                "consent": ["metered_network"],
                "variants": [{
                    "id": "linux-x64",
                    "safety": "S1",
                    "consent": ["metered_network"],
                    "second_reviewer": false,
                    "downloads": [{ "artifact": "example.linux-x64", "bytes": 1024 }],
                    "download_bytes": 1024
                }]
            }]
        });
        let index: RecipesIndex = serde_json::from_value(source.clone()).unwrap();
        let entry = &index.items[0];
        assert_eq!(entry.id(), Some("engine.example/install"));
        assert_eq!(entry.safety, SafetyClass::S1);
        assert_eq!(entry.consent, [ConsentFlag::MeteredNetwork]);
        assert_eq!(entry.variant("linux-x64").unwrap().download_bytes, 1024);
        assert_eq!(entry.variant("win-x64"), None);
        assert_eq!(serde_json::to_value(&index).unwrap(), source);
    }

    #[test]
    fn an_artifacts_index_round_trips_and_finds_a_pin() {
        let source = json!({
            "schema": "ever-fire/kb@1",
            "index": "artifacts",
            "items": [{
                "group": "example",
                "pin": {
                    "id": "example.linux-x64",
                    "kind": "engine-archive",
                    "urls": ["https://example.org/releases/download/b100/example.tar.zst"],
                    "bytes": 1024,
                    "sha256": "e".repeat(64),
                    "licence": "MIT",
                    "supply_chain": "hashed-archive"
                },
                "bundle_path": null
            }]
        });
        let index: ArtifactsIndex = serde_json::from_value(source.clone()).unwrap();
        let entry = index.pin("example.linux-x64").unwrap();
        assert_eq!(entry.pin.kind, PinKind::EngineArchive);
        assert_eq!(entry.pin.supply_chain, SupplyChain::HashedArchive);
        assert_eq!(entry.bundle_path, None);
        assert!(index.pin("nothing").is_none());
        assert_eq!(serde_json::to_value(&index).unwrap(), source);
    }

    #[test]
    fn a_policy_index_accepts_nulls_for_files_that_are_not_there_yet() {
        let source = json!({
            "schema": "ever-fire/kb@1",
            "index": "policy",
            "intents": null,
            "residency": null,
            "licences": null,
            "thresholds": { "large_download_bytes": 2_147_483_648_u64 },
            "hosts": null
        });
        let index: PolicyIndex = serde_json::from_value(source.clone()).unwrap();
        assert!(index.intents.is_none());
        assert!(index.thresholds.is_some());
        assert_eq!(serde_json::to_value(&index).unwrap(), source);
    }

    #[test]
    fn the_envelope_refuses_another_index_name() {
        let source = json!({ "schema": "ever-fire/kb@1", "index": "nothing" });
        assert!(serde_json::from_value::<IndexEnvelope>(source).is_err());
        let good = json!({ "schema": "ever-fire/kb@1", "index": "results" });
        let envelope: IndexEnvelope = serde_json::from_value(good).unwrap();
        assert_eq!(envelope.index, IndexName::Results);
    }
}
