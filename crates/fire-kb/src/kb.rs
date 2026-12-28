// SPDX-License-Identifier: Apache-2.0
//! The knowledge base of one machine, as the rest of Fire sees it (spec F03, §6).
//!
//! One handle over the state root: what is in use, what it says, and what may be done with it.
//! Opening it takes no lock and parses the release once; only [`Kb::sync`] writes.

use std::sync::Arc;

use fire_state::StateLock;
use fire_types::Channel;
use fire_types::kb::{CurrentRelease, HostPolicy};

use crate::error::{KbError, Result};
use crate::facts::Facts;
use crate::hosts::{HostDecision, host_allowed};
use crate::keys::TrustedKeys;
use crate::lexical::LexicalIndex;
use crate::profile::{ProfileSummary, summarise};
use crate::release::Release;
use crate::retrieve::{RetrieveRequest, Retrieved, retrieve};
use crate::source::BundleSource;
use crate::store::KbStore;
use crate::sync::{KbPosture, SyncOptions, SyncOutcome, sync};

/// The knowledge base in one state root.
#[derive(Debug)]
pub struct Kb {
    store: KbStore,
    current: Option<CurrentRelease>,
    release: Option<Arc<Release>>,
    last_sync_failed: bool,
}

impl Kb {
    /// Opens the knowledge base of the state root at `root`, loading the release in use.
    ///
    /// A root with nothing synced opens fine: the posture is then `none` and every knowledge
    /// question fails with [`KbError::NotSynced`], which is an answer, not a failure to read.
    pub fn open(root: impl Into<std::path::PathBuf>) -> Result<Self> {
        Self::with_store(KbStore::new(root))
    }

    /// Opens the knowledge base over an existing store.
    pub fn with_store(store: KbStore) -> Result<Self> {
        let current = store.current()?;
        let release = match &current {
            None => None,
            Some(current) => {
                let manifest_bytes = store.read_manifest(current.release)?;
                let manifest = serde_json::from_slice(&manifest_bytes)
                    .map_err(|error| crate::RejectReason::ManifestInvalid(error.to_string()))?;
                let files = store.read_release(current.release)?;
                let mut release = Release::load(manifest, current.manifest_sha256.clone(), &files)?;
                // What a person named of the release's tier is carried by the release in use,
                // wherever it is opened (spec F03, D-F03-59). A record that does not read carries
                // nothing, and the tier's status says why.
                if let Ok((pins, taken)) = crate::candidates::carried(&store, &release) {
                    Release::carry_taken(&mut release, pins, taken);
                }
                Some(release)
            }
        };
        Ok(Self {
            store,
            current,
            release,
            last_sync_failed: false,
        })
    }

    /// The store, for a caller that needs a path under `kb/`.
    pub const fn store(&self) -> &KbStore {
        &self.store
    }

    /// Which release is in use, if any.
    pub const fn current(&self) -> Option<&CurrentRelease> {
        self.current.as_ref()
    }

    /// The release in use.
    pub fn release(&self) -> Result<&Arc<Release>> {
        self.release.as_ref().ok_or(KbError::NotSynced)
    }

    /// What Fire is working with at `now` (seconds since the Unix epoch).
    pub fn posture(&self, now: i64) -> KbPosture {
        KbPosture::of(self.current.as_ref(), now, self.last_sync_failed)
    }

    /// Records that a sync attempt failed, which makes the posture `stale`.
    pub const fn note_sync_failed(&mut self) {
        self.last_sync_failed = true;
    }

    /// Fetches, verifies and installs the newest release a source offers.
    pub fn sync(
        &mut self,
        lock: &StateLock,
        source: &dyn BundleSource,
        options: &SyncOptions<'_>,
    ) -> Result<SyncOutcome> {
        match sync(&self.store, lock, source, options) {
            Ok(outcome) => {
                self.last_sync_failed = false;
                let reopened = Self::with_store(self.store.clone())?;
                self.current = reopened.current;
                self.release = reopened.release;
                Ok(outcome)
            }
            Err(error) => {
                self.last_sync_failed = true;
                Err(error)
            }
        }
    }

    /// The tier of model candidates of the release in use, when it is on this machine (spec
    /// F03, D-F03-58). Nothing is fetched.
    ///
    /// # Errors
    ///
    /// Nothing is synced, or [`KbError::Tier`]: the release has no tier, one this Fire cannot
    /// read, or one that is not on this machine.
    pub fn candidates(&self) -> Result<crate::candidates::Tier> {
        crate::candidates::Tier::open(&self.store, self.release()?.manifest())
    }

    /// Fetches the tier of the release in use from `source`, checked against its signed
    /// manifest (spec F03, D-F03-57). An archive already here is not asked for again.
    ///
    /// # Errors
    ///
    /// As [`crate::candidates::fetch`].
    pub fn fetch_candidates(
        &self,
        lock: &StateLock,
        source: &dyn BundleSource,
    ) -> Result<crate::candidates::Fetched> {
        self.fetch_candidates_of(lock, source, crate::candidates::Kinds::Files)
    }

    /// The same, for the archives of the kinds asked for (spec F03, D-F03-62): the archives of
    /// folder lines only when they are asked for.
    ///
    /// # Errors
    ///
    /// As [`crate::candidates::fetch`].
    pub fn fetch_candidates_of(
        &self,
        lock: &StateLock,
        source: &dyn BundleSource,
        kinds: crate::candidates::Kinds,
    ) -> Result<crate::candidates::Fetched> {
        let release = self.release()?;
        let major = self.current.as_ref().map_or(1, |current| current.major);
        crate::candidates::fetch(&self.store, lock, release.manifest(), major, source, kinds)
    }

    /// The profile summary the class rules derive from a machine's facts, with the card
    /// table's figure for the best device laid over it (spec F03, D-F03-49).
    ///
    /// `None` when the release ships no rule set: Fire holds no fallback class, because a class
    /// boundary in code is exactly what this crate exists to avoid.
    pub fn summary(&self, facts: &dyn Facts) -> Result<Option<ProfileSummary>> {
        let release = self.release()?;
        Ok(release.class_rules().map(|rules| {
            let mut summary = summarise(rules, facts);
            crate::cards::rate_best_device(&mut summary, &release.classes().cards, facts);
            summary
        }))
    }

    /// The lexical index of the release in use, from the cache or freshly built.
    pub fn lexical(&self) -> Result<LexicalIndex> {
        let release = self.release()?;
        let cache = self.store.lexical_cache(release.manifest_sha256())?;
        LexicalIndex::load_or_build(release, &cache)
    }

    /// Searches the release and cuts the answer to the budget (stages 3 and 4).
    pub fn retrieve(&self, request: &RetrieveRequest) -> Result<Retrieved> {
        let release = self.release()?;
        let index = self.lexical()?;
        Ok(retrieve(release, &index, request))
    }

    /// The hosts the release's manifest allows.
    pub fn allowed_hosts(&self) -> Result<&[String]> {
        Ok(self.release()?.allowed_hosts())
    }

    /// The release's host policy.
    pub fn host_policy(&self) -> Result<Option<&HostPolicy>> {
        Ok(self.release()?.host_policy())
    }

    /// Whether an address may be fetched (spec F03, D-F03-37). F05 calls this on every request
    /// and on every redirect.
    pub fn host_allowed(&self, url: &str, after_redirect: bool) -> Result<HostDecision> {
        let release = self.release()?;
        Ok(host_allowed(
            url,
            release.allowed_hosts(),
            release.host_policy(),
            after_redirect,
        ))
    }

    /// One document saying where the knowledge base stands, for `fire kb status` and for F12.
    pub fn status(&self, now: i64) -> Status {
        let posture = self.posture(now);
        Status {
            posture,
            allows_system_steps: posture.allows(fire_types::SafetyClass::S3),
            channel: self.current.as_ref().map(|current| current.channel),
            major: self.current.as_ref().map(|current| current.major),
            release: self.current.as_ref().map(|current| current.release),
            created: self
                .current
                .as_ref()
                .map(|current| current.created.to_string()),
            expires: self
                .current
                .as_ref()
                .map(|current| current.expires.to_string()),
            trust: self
                .current
                .as_ref()
                .map(|current| current.trust.as_str().to_owned()),
            roles: self.current.as_ref().map_or_else(Vec::new, |current| {
                current
                    .roles
                    .iter()
                    .map(|role| role.as_str().to_owned())
                    .collect()
            }),
            keys_next: self.current.as_ref().map_or_else(Vec::new, |current| {
                current
                    .keys_next
                    .iter()
                    .map(|key| key.as_str().to_owned())
                    .collect()
            }),
            source_repo: self
                .current
                .as_ref()
                .map(|current| current.source_repo.clone()),
            source_commit: self
                .current
                .as_ref()
                .map(|current| current.source_commit.clone()),
            manifest_sha256: self
                .current
                .as_ref()
                .map(|current| current.manifest_sha256.clone()),
            accepted: self
                .current
                .as_ref()
                .map(|current| current.accepted.to_string()),
            counts: self
                .release
                .as_ref()
                .map(|release| {
                    release
                        .counts()
                        .into_iter()
                        .map(|(name, count)| (name.to_owned(), count))
                        .collect()
                })
                .unwrap_or_default(),
            // A tier that cannot be read is said by its status, never a failure of the status.
            candidates: self.release.as_ref().and_then(|release| {
                crate::candidates::status(&self.store, release.manifest())
                    .ok()
                    .flatten()
            }),
            test_build: self
                .release
                .as_ref()
                .is_some_and(|release| release.is_test_build()),
            trusted_keys: TrustedKeys::compiled_in(
                self.current
                    .as_ref()
                    .map_or(Channel::Edge, |current| current.channel),
            )
            .ids()
            .into_iter()
            .map(|(role, id)| format!("{}:{id}", role.as_str()))
            .collect(),
        }
    }
}

/// Where the knowledge base stands.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, schemars::JsonSchema)]
// Named for what it is the status of, so that it cannot be taken for another crate's `Status`
// in a document that describes several.
#[schemars(rename = "KbStatus")]
pub struct Status {
    /// `fresh`, `stale`, `expired` or `none`.
    pub posture: KbPosture,
    /// Whether a new system-level step may be started (spec F03, D-F03-20).
    pub allows_system_steps: bool,
    /// The channel in use.
    pub channel: Option<Channel>,
    /// The knowledge base's schema major.
    pub major: Option<u32>,
    /// The release in use.
    pub release: Option<u64>,
    /// When it was compiled.
    pub created: Option<String>,
    /// When it expires.
    pub expires: Option<String>,
    /// How its signatures were trusted.
    pub trust: Option<String>,
    /// Which roles signed it.
    pub roles: Vec<String>,
    /// The keys announced for the next release. Shown, never trusted.
    pub keys_next: Vec<String>,
    /// The repository it was compiled from.
    pub source_repo: Option<String>,
    /// The commit it was compiled from.
    pub source_commit: Option<String>,
    /// The manifest's SHA-256.
    pub manifest_sha256: Option<String>,
    /// When Fire accepted it.
    pub accepted: Option<String>,
    /// How many entries each index holds.
    pub counts: std::collections::BTreeMap<String, usize>,
    /// The release's tier of model candidates and where it stands here (spec F03, §12.4).
    /// Absent: the release has none, and nothing was taken from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candidates: Option<crate::candidates::TierStatus>,
    /// Whether the release in use is a test build of the knowledge base: its test models
    /// laid over the catalogue, for the nightly (spec F03, D-F03-61). Absent: it is not.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub test_build: bool,
    /// The keys this build trusts for the channel, as `<role>:<key id>`.
    pub trusted_keys: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::{BundleBuilder, NOW};
    use fire_types::SafetyClass;

    fn synced() -> (tempfile::TempDir, Kb) {
        synced_from(BundleBuilder::new())
    }

    fn synced_from(builder: BundleBuilder) -> (tempfile::TempDir, Kb) {
        let root = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let source = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let bundle = builder.build();
        bundle
            .write_to(source.path())
            .unwrap_or_else(|error| panic!("{error}"));

        let lock =
            StateLock::acquire(root.path(), "test", "0").unwrap_or_else(|error| panic!("{error}"));
        let mut kb = Kb::open(root.path()).unwrap_or_else(|error| panic!("{error}"));
        let keys = bundle.keys.clone();
        let options = SyncOptions::new(Channel::Edge, NOW, &keys);
        let dir = crate::DirSource::open(source.path()).unwrap_or_else(|error| panic!("{error}"));
        let outcome = kb
            .sync(&lock, &dir, &options)
            .unwrap_or_else(|error| panic!("{error}"));
        assert!(outcome.changed);
        drop(lock);
        (root, kb)
    }

    #[test]
    fn an_unsynced_root_answers_rather_than_failing_to_read() {
        let root = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let kb = Kb::open(root.path()).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(kb.posture(NOW), KbPosture::None);
        assert!(kb.current().is_none());
        assert!(matches!(kb.release(), Err(KbError::NotSynced)));

        let status = kb.status(NOW);
        assert_eq!(status.posture, KbPosture::None);
        assert!(!status.allows_system_steps);
        assert_eq!(status.release, None);
        assert_eq!(status.counts.len(), 0);
    }

    #[test]
    fn a_synced_root_serves_the_release_it_accepted() {
        let (_root, kb) = synced();
        assert_eq!(kb.posture(NOW), KbPosture::Fresh);
        let status = kb.status(NOW);
        assert_eq!(status.release, Some(7));
        assert_eq!(status.channel, Some(Channel::Edge));
        assert_eq!(status.trust.as_deref(), Some("built_in"));
        assert_eq!(status.roles, vec!["dev".to_owned()]);
        assert!(status.allows_system_steps);
        assert_eq!(status.counts["articles"], 5);
        assert_eq!(kb.release().unwrap_or_else(|e| panic!("{e}")).release(), 7);
    }

    #[test]
    fn reopening_the_root_finds_the_same_release() {
        let (root, _kb) = synced();
        let reopened = Kb::open(root.path()).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(reopened.current().map(|current| current.release), Some(7));
        assert_eq!(reopened.posture(NOW), KbPosture::Fresh);
    }

    /// Spec F03 A-F03-40: a release whose bundle holds the knowledge base's mark of a test
    /// build says so in its status, and any other release says nothing of it.
    #[test]
    fn a_test_build_says_so_and_any_other_release_says_nothing() {
        let (_root, kb) = synced();
        let status = kb.status(NOW);
        assert!(!status.test_build);
        let document = serde_json::to_value(&status).unwrap_or_else(|error| panic!("{error}"));
        assert!(document.get("test_build").is_none(), "{document}");

        let (_root, kb) = synced_from(
            BundleBuilder::new().with_file(
                crate::release::TEST_BUILD_MARK,
                b"A test build: the test models laid over the catalogue.
"
                .to_vec(),
            ),
        );
        let status = kb.status(NOW);
        assert!(status.test_build);
        let document = serde_json::to_value(&status).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(document["test_build"], true);
    }

    #[test]
    fn past_expiry_it_keeps_serving_and_refuses_new_system_level_work() {
        let (_root, kb) = synced();
        let later = crate::test_support::EXPIRES + 1;
        assert_eq!(kb.posture(later), KbPosture::Expired);

        let status = kb.status(later);
        assert!(!status.allows_system_steps);
        assert_eq!(status.release, Some(7), "it keeps serving what it has");
        assert!(kb.posture(later).allows(SafetyClass::S2));
        assert!(!kb.posture(later).allows(SafetyClass::S3));
        assert_eq!(
            kb.release().map(|release| release.articles().len()).ok(),
            Some(5)
        );
    }

    #[test]
    fn a_failed_sync_makes_the_posture_stale_without_losing_the_release() {
        let (root, mut kb) = synced();
        let empty = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        let lock =
            StateLock::acquire(root.path(), "test", "0").unwrap_or_else(|error| panic!("{error}"));
        let keys = crate::TrustedKeys::compiled_in(Channel::Edge);
        let options = SyncOptions::new(Channel::Edge, NOW, &keys);
        let source = crate::ReleaseAssetSource::new(
            crate::NoTransport,
            format!("https://example.org/{}", empty.path().display()),
        );
        assert!(kb.sync(&lock, &source, &options).is_err());
        assert_eq!(kb.posture(NOW), KbPosture::Stale);
        assert_eq!(kb.current().map(|current| current.release), Some(7));
        assert!(
            kb.status(NOW).allows_system_steps,
            "stale still allows work"
        );
    }

    /// Spec F03, D-F03-54: a release that is signed and whole, and that this Fire cannot read,
    /// is refused before it is written. The release in use stays the one in use, the floor
    /// stays where it was, and the state root opens as before.
    #[test]
    fn a_release_this_fire_cannot_read_is_refused_at_sync_and_the_one_in_use_stays() {
        let (root, mut kb) = synced();
        // What a newer knowledge base may write: a safety class this Fire has no word for, in
        // an index that is read whole.
        let newer = BundleBuilder::new()
            .release(8)
            .with_index(
                fire_types::kb::IndexName::Recipes,
                &serde_json::json!({
                    "schema": fire_types::kb::KB_SCHEMA,
                    "index": "recipes",
                    "items": [{
                        "path": "x", "recipe": {}, "safety": "S9", "consent": [], "variants": []
                    }]
                }),
            )
            .build();
        let source = tempfile::tempdir().unwrap_or_else(|error| panic!("{error}"));
        newer
            .write_to(source.path())
            .unwrap_or_else(|error| panic!("{error}"));
        let lock =
            StateLock::acquire(root.path(), "test", "0").unwrap_or_else(|error| panic!("{error}"));
        let keys = newer.keys.clone();
        let options = SyncOptions::new(Channel::Edge, NOW, &keys);
        let dir = crate::DirSource::open(source.path()).unwrap_or_else(|error| panic!("{error}"));

        let error = match kb.sync(&lock, &dir, &options) {
            Ok(outcome) => panic!("release {} was accepted", outcome.current.release),
            Err(error) => error,
        };
        assert_eq!(error.reason_code(), Some("INDEX_INVALID"));
        assert!(error.to_string().contains("index/recipes.json"));
        drop(lock);

        // Nothing of release 8 was written, and nothing about release 7 changed.
        assert_eq!(kb.current().map(|current| current.release), Some(7));
        assert_eq!(kb.posture(NOW), KbPosture::Stale);
        assert_eq!(
            kb.store().releases_on_disk().unwrap_or_default(),
            vec![7],
            "no folder for the release that was refused"
        );
        assert_eq!(kb.store().floor(Channel::Edge).ok().flatten(), Some(7));
        let reopened = Kb::open(root.path()).unwrap_or_else(|error| panic!("{error}"));
        assert_eq!(reopened.current().map(|current| current.release), Some(7));
        assert_eq!(
            reopened.release().map(|release| release.release()).ok(),
            Some(7)
        );
    }

    #[test]
    fn the_lexical_cache_is_written_under_the_manifest_hash() {
        let (root, kb) = synced();
        let index = kb.lexical().unwrap_or_else(|error| panic!("{error}"));
        assert_ne!(index.len(), 0);
        let hash = kb
            .current()
            .map(|current| current.manifest_sha256.clone())
            .unwrap_or_default();
        let cache = root
            .path()
            .join("kb")
            .join("index")
            .join(hash)
            .join("lexical.json");
        assert!(cache.is_file());
    }

    #[test]
    fn the_host_allowlist_comes_from_the_release() {
        let (_root, kb) = synced();
        assert_eq!(
            kb.allowed_hosts().unwrap_or_else(|e| panic!("{e}")).len(),
            2
        );
        let decision = kb
            .host_allowed("https://example.org/releases/download/b100/x", false)
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(decision.is_allowed());
        let decision = kb
            .host_allowed("https://elsewhere.example/x", false)
            .unwrap_or_else(|e| panic!("{e}"));
        assert_eq!(decision.code(), Some("KB_HOST_NOT_ALLOWED"));
    }

    #[test]
    fn the_summary_comes_from_the_release_s_rules() {
        let (_root, kb) = synced();
        let facts = crate::JsonFacts::new(serde_json::json!({
            "cpu": { "vendor": "other" },
            "memory": { "available_bytes": 25_769_803_776_u64 },
            "gpus": [{ "id": "gpu:1", "vram_bytes": 17_179_869_184_u64 }],
            "storage": { "model_store": { "seq_read_mbps": 420 } },
            "os": { "container": false },
            "summary": { "best_device_id": "gpu:1" }
        }));
        let summary = kb
            .summary(&facts)
            .unwrap_or_else(|e| panic!("{e}"))
            .unwrap_or_else(|| panic!("the release ships rules"));
        assert_eq!(summary.hardware_class.as_deref(), Some("example.m"));
        assert_eq!(summary.tags, vec!["slow-disk".to_owned()]);
    }
}
