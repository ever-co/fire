// SPDX-License-Identifier: Apache-2.0
//! A verified release, loaded (spec F03, D-F03-23).
//!
//! The fourteen indices are parsed once, their envelopes are checked, and every pattern they
//! carry is compiled, so an ill-formed condition is a refusal at load time rather than a surprise
//! during a run. After that the release is read-only and shared behind an `Arc`.

use std::collections::BTreeMap;
use std::sync::Arc;

use fire_types::kb::{
    AdaptersIndex, ArticleEntry, ArticlesIndex, ArtifactEntry, ArtifactsIndex, BenchIndex,
    BrainsIndex, BundleManifest, ClassRules, ClassesIndex, HostPolicy, INDEX_NAMES, IndexName,
    ModelsIndex, PolicyIndex, PromptsIndex, ProvidersIndex, RecipeEntry, RecipesIndex,
    ResultsIndex, ScanIndex, ServicesIndex,
};
use serde::de::DeserializeOwned;

use crate::error::{RejectReason, Result};
use crate::predicate::check_patterns;

/// Everything one release holds.
#[derive(Debug)]
pub struct Release {
    manifest: BundleManifest,
    manifest_sha256: String,
    articles: ArticlesIndex,
    recipes: RecipesIndex,
    models: ModelsIndex,
    artifacts: ArtifactsIndex,
    classes: ClassesIndex,
    policy: PolicyIndex,
    services: ServicesIndex,
    adapters: AdaptersIndex,
    bench: BenchIndex,
    scan: ScanIndex,
    providers: ProvidersIndex,
    brains: BrainsIndex,
    prompts: PromptsIndex,
    results: ResultsIndex,
    files: BTreeMap<String, Vec<u8>>,
    /// The builds of the model candidates a person named on this machine, each a pin Fire wrote
    /// from the candidate's line (spec F03, D-F03-59; F05, D-F05-40). None of them is a file of
    /// the release; [`Release::artifact`] finds them after the release's own.
    untested: Vec<ArtifactEntry>,
    /// The lines they were written from: what a person took, of this release's tier.
    taken: Vec<fire_types::candidate::TakenCandidate>,
}

/// The file of a bundle that marks a test build of the knowledge base (its spec K16, D-K16-6):
/// `kb compile --test` writes it, and nothing else does.
pub const TEST_BUILD_MARK: &str = "files/test/README.md";

impl Release {
    /// Parses the indices of a verified release.
    ///
    /// All fourteen must be there (`INDEX_MISSING`) and must parse against their types, with the
    /// envelope naming the index the file is (`INDEX_INVALID`).
    pub fn load(
        manifest: BundleManifest,
        manifest_sha256: String,
        files: &BTreeMap<String, Vec<u8>>,
    ) -> Result<Arc<Self>> {
        for name in INDEX_NAMES {
            if !files.contains_key(&name.bundle_path()) {
                return Err(RejectReason::IndexMissing(name.bundle_path()).into());
            }
        }
        let release = Self {
            articles: index(files, IndexName::Articles)?,
            recipes: index(files, IndexName::Recipes)?,
            models: index(files, IndexName::Models)?,
            artifacts: index(files, IndexName::Artifacts)?,
            classes: index(files, IndexName::Classes)?,
            policy: index(files, IndexName::Policy)?,
            services: index(files, IndexName::Services)?,
            adapters: index(files, IndexName::Adapters)?,
            bench: index(files, IndexName::Bench)?,
            scan: index(files, IndexName::Scan)?,
            providers: index(files, IndexName::Providers)?,
            brains: index(files, IndexName::Brains)?,
            prompts: index(files, IndexName::Prompts)?,
            results: index(files, IndexName::Results)?,
            files: files
                .iter()
                .filter(|(path, _)| path.starts_with("files/"))
                .map(|(path, data)| (path.clone(), data.clone()))
                .collect(),
            manifest,
            manifest_sha256,
            untested: Vec::new(),
            taken: Vec::new(),
        };
        release.check_envelopes()?;
        release.check_conditions()?;
        Ok(Arc::new(release))
    }

    /// Every envelope must name the index its file is, so two indices cannot be swapped.
    fn check_envelopes(&self) -> Result<()> {
        let expected = fire_types::kb::KB_SCHEMA;
        let named: [(IndexName, &str, IndexName); 14] = [
            (
                IndexName::Articles,
                &self.articles.schema,
                self.articles.index,
            ),
            (IndexName::Recipes, &self.recipes.schema, self.recipes.index),
            (IndexName::Models, &self.models.schema, self.models.index),
            (
                IndexName::Artifacts,
                &self.artifacts.schema,
                self.artifacts.index,
            ),
            (IndexName::Classes, &self.classes.schema, self.classes.index),
            (IndexName::Policy, &self.policy.schema, self.policy.index),
            (
                IndexName::Services,
                &self.services.schema,
                self.services.index,
            ),
            (
                IndexName::Adapters,
                &self.adapters.schema,
                self.adapters.index,
            ),
            (IndexName::Bench, &self.bench.schema, self.bench.index),
            (IndexName::Scan, &self.scan.schema, self.scan.index),
            (
                IndexName::Providers,
                &self.providers.schema,
                self.providers.index,
            ),
            (IndexName::Brains, &self.brains.schema, self.brains.index),
            (IndexName::Prompts, &self.prompts.schema, self.prompts.index),
            (IndexName::Results, &self.results.schema, self.results.index),
        ];
        for (file, schema, found) in named {
            if schema != expected {
                return Err(RejectReason::IndexInvalid {
                    file: file.bundle_path(),
                    detail: format!("its schema is `{schema}`, not `{expected}`"),
                }
                .into());
            }
            if found != file {
                return Err(RejectReason::IndexInvalid {
                    file: file.bundle_path(),
                    detail: format!("its envelope says it is the `{found}` index"),
                }
                .into());
            }
        }
        Ok(())
    }

    /// Every condition's pattern must compile, so a bad one is found now and not during a run.
    fn check_conditions(&self) -> Result<()> {
        let mut conditions = Vec::new();
        for article in &self.articles.items {
            if let Some(applies_to) = &article.meta.applies_to {
                conditions.push((article.id.clone(), applies_to));
            }
        }
        if let Some(rules) = &self.classes.rules {
            for rule in &rules.usable_model_memory {
                conditions.push((format!("classes/{}", rule.id), &rule.when));
            }
            for rule in &rules.tags {
                conditions.push((format!("classes/tag/{}", rule.id), &rule.when));
            }
            for rule in &rules.families {
                if let Some(when) = &rule.when {
                    conditions.push((format!("classes/family/{}", rule.id), when));
                }
            }
        }
        for (where_it_is, condition) in conditions {
            check_patterns(condition).map_err(|detail| RejectReason::IndexInvalid {
                file: where_it_is,
                detail,
            })?;
        }
        if let Some(hosts) = self.host_policy() {
            for host in &hosts.hosts {
                for pattern in &host.immutable_paths {
                    crate::pattern::Pattern::compile(pattern).map_err(|detail| {
                        RejectReason::IndexInvalid {
                            file: format!("policy/hosts/{}", host.host),
                            detail,
                        }
                    })?;
                }
            }
        }
        Ok(())
    }

    /// The release's manifest.
    pub const fn manifest(&self) -> &BundleManifest {
        &self.manifest
    }

    /// Whether this release is a test build of the knowledge base: its own test models and
    /// proofs laid over the catalogue, for the nightly (spec F03, D-F03-61). The knowledge base
    /// marks one by a file of its bundle, [`TEST_BUILD_MARK`].
    pub fn is_test_build(&self) -> bool {
        self.manifest()
            .files
            .iter()
            .any(|file| file.path == TEST_BUILD_MARK)
    }

    /// The manifest's SHA-256, which keys the lexical cache.
    pub fn manifest_sha256(&self) -> &str {
        &self.manifest_sha256
    }

    /// The release number.
    pub const fn release(&self) -> u64 {
        self.manifest.release
    }

    /// Every article, sorted by id.
    pub fn articles(&self) -> &[ArticleEntry] {
        &self.articles.items
    }

    /// One article by its id.
    pub fn article(&self, id: &str) -> Option<&ArticleEntry> {
        self.articles
            .items
            .binary_search_by(|entry| entry.id.as_str().cmp(id))
            .ok()
            .and_then(|at| self.articles.items.get(at))
    }

    /// Every recipe.
    pub fn recipes(&self) -> &[RecipeEntry] {
        &self.recipes.items
    }

    /// One recipe by its id, `<subject>/<verb>`.
    pub fn recipe(&self, id: &str) -> Option<&RecipeEntry> {
        self.recipes
            .items
            .iter()
            .find(|entry| entry.id() == Some(id))
    }

    /// Every artifact pin. The one list a download may come from.
    pub fn artifacts(&self) -> &[ArtifactEntry] {
        &self.artifacts.items
    }

    /// One pin by its id: the release's own, or a build of a model candidate a person named on
    /// this machine (spec F03, D-F03-59).
    pub fn artifact(&self, id: &str) -> Option<&ArtifactEntry> {
        self.artifacts
            .pin(id)
            .or_else(|| self.untested.iter().find(|entry| entry.pin.id == id))
    }

    /// A pin the release itself signed: never one Fire wrote from a candidate a person named.
    /// What decides whether a measurement may be shared reads this, so a row never names a file
    /// by an id only this machine knows (spec F18, D-F18-54).
    pub fn signed_artifact(&self, id: &str) -> Option<&ArtifactEntry> {
        self.artifacts.pin(id)
    }

    /// The pins of the builds of the model candidates a person named on this machine. They are
    /// in no list of the release's own: a default plan never sees them.
    pub fn untested_pins(&self) -> &[ArtifactEntry] {
        &self.untested
    }

    /// The model candidates a person named on this machine, of this release's tier.
    pub fn taken(&self) -> &[fire_types::candidate::TakenCandidate] {
        &self.taken
    }

    /// What a document shows of the build a pin fetches, when it is a build of the tier a person
    /// took: where it is from, and its licence as the tier states it under this release's
    /// licences policy (spec F12, D-F12-144). `None` for every curated pin, for a pin of no
    /// taken build, and in a release whose tier block cannot be read.
    pub fn untested(&self, artifact: &str) -> Option<fire_types::Untested> {
        if !fire_types::is_untested_pin(artifact) {
            return None;
        }
        let block = self.manifest.candidates()?.ok()?;
        let licences = self
            .policy
            .licences
            .as_ref()
            .and_then(|policy| fire_types::kb::LicencesPolicy::from_open(policy).ok());
        self.taken.iter().find_map(|held| {
            let build = held.line.builds.iter().find(|build| {
                fire_types::untested_pin_id(&held.repo_sha256, &build.sha256) == artifact
            })?;
            Some(fire_types::Untested::of(
                &held.line,
                build,
                &block,
                licences.as_ref(),
            ))
        })
    }

    /// Carries what a person took into a release that was just loaded and is held nowhere else
    /// yet (spec F03, D-F03-59).
    pub(crate) fn carry_taken(
        release: &mut Arc<Self>,
        pins: Vec<ArtifactEntry>,
        taken: Vec<fire_types::candidate::TakenCandidate>,
    ) {
        if let Some(inner) = Arc::get_mut(release) {
            inner.untested = pins;
            inner.taken = taken;
        }
    }

    /// The model catalog.
    pub const fn models(&self) -> &ModelsIndex {
        &self.models
    }

    /// The class rules, when the release ships any.
    pub const fn class_rules(&self) -> Option<&ClassRules> {
        self.classes.rules.as_ref()
    }

    /// The class articles and rules.
    pub const fn classes(&self) -> &ClassesIndex {
        &self.classes
    }

    /// The policy files.
    pub const fn policy(&self) -> &PolicyIndex {
        &self.policy
    }

    /// The download host allowlist, when the release ships one.
    pub const fn host_policy(&self) -> Option<&HostPolicy> {
        self.policy.hosts.as_ref()
    }

    /// The hosts the manifest allows: the signed allowlist F05 enforces.
    pub fn allowed_hosts(&self) -> &[String] {
        &self.manifest.hosts
    }

    /// Service definitions per engine.
    pub const fn services(&self) -> &ServicesIndex {
        &self.services
    }

    /// Protocol adapters per engine.
    pub const fn adapters(&self) -> &AdaptersIndex {
        &self.adapters
    }

    /// Benchmark profiles.
    pub const fn bench(&self) -> &BenchIndex {
        &self.bench
    }

    /// Where other tools keep models.
    pub const fn scan(&self) -> &ScanIndex {
        &self.scan
    }

    /// The scan the release's specifications make (spec F02, D-F02-73): its model stores, its
    /// engine installs and its shared libraries, in place of the probe's own bridge list. An
    /// item that does not read, or whose layout this build does not read, is left out; the others
    /// are read all the same.
    pub fn scan_spec(&self) -> fire_types::ScanSpec {
        let items: Vec<serde_json::Value> = self
            .scan
            .items
            .iter()
            .map(|item| serde_json::Value::Object(item.clone().into_iter().collect()))
            .collect();
        fire_types::ScanSpec {
            stores: items
                .iter()
                .filter_map(fire_types::StoreScanSpec::from_scan_item)
                .collect(),
            engines: items
                .iter()
                .filter_map(fire_types::EngineScanSpec::from_scan_item)
                .collect(),
            libraries: self.library_scan_specs(),
            source: fire_types::ScanSpecSource::Kb,
            skipped: items
                .iter()
                .filter_map(fire_types::SkippedScanItem::of)
                .collect(),
        }
    }

    /// The shared libraries the release's scan specifications name (spec F02, D-F02-83), for
    /// the probe to look for. Items of every other kind are left out; an item of this kind that
    /// does not read is left out too, as a predicate on it is then simply unknown.
    pub fn library_scan_specs(&self) -> Vec<fire_types::inventory::LibraryScanSpec> {
        self.scan
            .items
            .iter()
            .filter_map(|item| {
                let item = serde_json::Value::Object(item.clone().into_iter().collect());
                fire_types::inventory::LibraryScanSpec::from_scan_item(&item)
            })
            .collect()
    }

    /// Cloud provider capabilities.
    pub const fn providers(&self) -> &ProvidersIndex {
        &self.providers
    }

    /// The setup brain catalogue.
    pub const fn brains(&self) -> &BrainsIndex {
        &self.brains
    }

    /// The agent's prompts, questions and reasons.
    pub const fn prompts(&self) -> &PromptsIndex {
        &self.prompts
    }

    /// What the measured results add up to.
    pub const fn results(&self) -> &ResultsIndex {
        &self.results
    }

    /// A knowledge-base file the release ships, by its path inside the bundle.
    ///
    /// Only a `files/…` path the manifest listed resolves, so a `body_ref` or a `template` can
    /// never reach anything else — which is what makes a rewritten reference safe to follow.
    pub fn file(&self, bundle_path: &str) -> Option<&[u8]> {
        self.files.get(bundle_path).map(Vec::as_slice)
    }

    /// How many entries each index holds, for `fire kb status`.
    pub fn counts(&self) -> BTreeMap<&'static str, usize> {
        let mut counts = BTreeMap::new();
        counts.insert("articles", self.articles.items.len());
        counts.insert("recipes", self.recipes.items.len());
        counts.insert("models", self.models.models.len());
        counts.insert("families", self.models.families.len());
        counts.insert("artifacts", self.artifacts.items.len());
        counts.insert("classes", self.classes.classes.len());
        counts.insert("services", self.services.items.len());
        counts.insert("adapters", self.adapters.items.len());
        counts.insert("bench", self.bench.items.len());
        counts.insert("scan", self.scan.items.len());
        counts.insert("providers", self.providers.items.len());
        counts.insert("brains", self.brains.items.len());
        counts.insert("prompts", self.prompts.prompts.len());
        counts.insert("questions", self.prompts.questions.len());
        counts.insert("reasons", self.prompts.reasons.len());
        counts.insert("results", self.results.exact.len());
        counts.insert("files", self.files.len());
        counts
    }
}

/// Parses one index out of the release's files.
fn index<T: DeserializeOwned>(files: &BTreeMap<String, Vec<u8>>, name: IndexName) -> Result<T> {
    let path = name.bundle_path();
    let bytes = files
        .get(&path)
        .ok_or_else(|| RejectReason::IndexMissing(path.clone()))?;
    serde_json::from_slice(bytes).map_err(|error| {
        RejectReason::IndexInvalid {
            file: path,
            detail: error.to_string(),
        }
        .into()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{BundleBuilder, sample_files};
    use serde_json::json;

    fn loaded() -> Arc<Release> {
        let bundle = BundleBuilder::new().build();
        let keys = bundle.keys.clone();
        let verified = crate::verify(crate::Request {
            manifest_bytes: &bundle.manifest_bytes,
            signature_text: Some(&bundle.signature_text),
            keys: &keys,
            channel: fire_types::Channel::Edge,
            now: crate::test_support::NOW,
            floor: None,
            fire_version: "0.1.0",
            content: crate::Content::Archive(&bundle.archive),
            limits: crate::Limits::default(),
        })
        .unwrap_or_else(|reason| panic!("{reason}"));
        Release::load(
            verified.manifest.clone(),
            verified.manifest_sha256.clone(),
            &verified.files,
        )
        .unwrap_or_else(|error| panic!("{error}"))
    }

    fn load_files(files: &BTreeMap<String, Vec<u8>>) -> Result<Arc<Release>> {
        let bundle = BundleBuilder::new().build();
        let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes)
            .unwrap_or_else(|error| panic!("{error}"));
        Release::load(manifest, bundle.manifest_sha256.clone(), files)
    }

    #[test]
    fn the_indices_are_typed_and_the_articles_are_findable() {
        let release = loaded();
        assert_eq!(release.release(), 7);
        assert_eq!(release.articles().len(), 5);
        assert_eq!(
            release
                .article("engine.example")
                .map(|entry| entry.meta.title.as_str()),
            Some("Example engine")
        );
        assert!(release.article("engine.nothing").is_none());
        assert_eq!(release.recipes().len(), 1);
        assert_eq!(
            release
                .recipe("engine.example/install")
                .map(|entry| entry.safety),
            Some(fire_types::SafetyClass::S1)
        );
        assert!(release.artifact("example.linux-x64").is_some());
        assert_eq!(
            release.class_rules().map(|rules| rules.rules_version),
            Some(1)
        );
        assert_eq!(
            release.host_policy().map(|policy| policy.hosts.len()),
            Some(3)
        );
        assert_eq!(release.allowed_hosts().len(), 2);
        assert_eq!(release.counts()["articles"], 5);
    }

    #[test]
    fn a_shipped_knowledge_base_file_resolves_and_nothing_else_does() {
        let release = loaded();
        assert!(
            release
                .file("files/engines/example/proof/one-token.json")
                .is_some()
        );
        assert!(release.file("index/articles.json").is_none());
        assert!(release.file("../outside").is_none());
        assert!(release.file("files/nothing").is_none());
    }

    #[test]
    fn a_missing_index_is_refused_by_name() {
        let mut files = sample_files();
        files.remove(&IndexName::Scan.bundle_path());
        let error = load_files(&files).unwrap_err();
        assert_eq!(error.reason_code(), Some("INDEX_MISSING"));
        assert!(error.to_string().contains("index/scan.json"));
    }

    #[test]
    fn an_index_whose_envelope_names_another_index_is_refused() {
        let mut files = sample_files();
        files.insert(
            IndexName::Scan.bundle_path(),
            crate::test_support::canonical(&json!({
                "schema": fire_types::kb::KB_SCHEMA,
                "index": "bench",
                "items": []
            }))
            .into_bytes(),
        );
        let error = load_files(&files).unwrap_err();
        assert_eq!(error.reason_code(), Some("INDEX_INVALID"));
        assert!(error.to_string().contains("bench"));
    }

    #[test]
    fn an_index_of_another_schema_is_refused() {
        let mut files = sample_files();
        files.insert(
            IndexName::Scan.bundle_path(),
            crate::test_support::canonical(&json!({
                "schema": "ever-fire/kb@2",
                "index": "scan",
                "items": []
            }))
            .into_bytes(),
        );
        let error = load_files(&files).unwrap_err();
        assert_eq!(error.reason_code(), Some("INDEX_INVALID"));
    }

    #[test]
    fn an_index_that_does_not_parse_is_refused_with_where_it_broke() {
        let mut files = sample_files();
        files.insert(
            IndexName::Recipes.bundle_path(),
            crate::test_support::canonical(&json!({
                "schema": fire_types::kb::KB_SCHEMA,
                "index": "recipes",
                "items": [{ "path": "x", "recipe": {}, "safety": "S9", "consent": [], "variants": [] }]
            }))
            .into_bytes(),
        );
        let error = load_files(&files).unwrap_err();
        assert_eq!(error.reason_code(), Some("INDEX_INVALID"));
        assert!(error.to_string().contains("index/recipes.json"));
    }

    #[test]
    fn a_condition_whose_pattern_does_not_compile_is_refused_at_load_time() {
        let mut files = sample_files();
        let articles = json!({
            "schema": fire_types::kb::KB_SCHEMA,
            "index": "articles",
            "token_estimator": "chars-div-4",
            "items": [{
                "id": "engine.example",
                "type": "engine",
                "path": "engines/example/article.md",
                "meta": {
                    "id": "engine.example", "type": "engine", "title": "Example engine",
                    "status": "active",
                    "applies_to": { "fact": "summary.hardware_class", "matches": "^(unclosed" }
                },
                "brief_tokens": 0,
                "sections": []
            }]
        });
        files.insert(
            IndexName::Articles.bundle_path(),
            crate::test_support::canonical(&articles).into_bytes(),
        );
        let error = load_files(&files).unwrap_err();
        assert_eq!(error.reason_code(), Some("INDEX_INVALID"));
        assert!(error.to_string().contains("engine.example"));
    }
}
