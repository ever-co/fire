// SPDX-License-Identifier: Apache-2.0
//! A model nobody has run, ranked over a real release and a recorded machine (spec F06, §18.3:
//! A-F06-58).
//!
//! The release is a real compiled one (`crates/fire-types/tests/kb/edge-43/`); the candidates
//! are lines of the knowledge base's unverified tier written for the test, taken as a person
//! naming them would take them. Nothing below names a model the test did not find in the data.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use fire_estimate::{Inputs, rank};
use fire_kb::profile_facts;
use fire_store::{catalog, untested_catalog};
use fire_types::candidate::TakenCandidate;
use fire_types::kb::{
    ArticlesIndex, ArtifactEntry, ArtifactsIndex, Backend, ClassesIndex, ModelsIndex, PolicyIndex,
    ResultsIndex, Slot,
};
use fire_types::{Catalog, Intent, MachineProfile, RankRequest, Ranking, ReasonCode, UntestedAsk};
use serde_json::{Value, json};

const MODELS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/models.json");
const ARTIFACTS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/artifacts.json");
const CLASSES: &str = include_str!("../../fire-types/tests/kb/edge-43/index/classes.json");
const POLICY: &str = include_str!("../../fire-types/tests/kb/edge-43/index/policy.json");
const RESULTS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/results.json");
const ARTICLES: &str = include_str!("../../fire-types/tests/kb/edge-43/index/articles.json");
const THIS_MACHINE: &str = include_str!("../../fire-probe/tests/profiles/this-machine.json");

struct Release {
    models: ModelsIndex,
    artifacts: ArtifactsIndex,
    classes: ClassesIndex,
    policy: PolicyIndex,
    results: ResultsIndex,
    articles: ArticlesIndex,
}

impl Release {
    fn real() -> Self {
        Self {
            models: serde_json::from_str(MODELS).unwrap(),
            artifacts: serde_json::from_str(ARTIFACTS).unwrap(),
            classes: serde_json::from_str(CLASSES).unwrap(),
            policy: serde_json::from_str(POLICY).unwrap(),
            results: serde_json::from_str(RESULTS).unwrap(),
            articles: serde_json::from_value(articles()).unwrap(),
        }
    }

    fn catalog(&self) -> Catalog {
        catalog(&self.models, &self.artifacts.items)
    }

    fn rank(&self, untested: Option<&Catalog>, request: &RankRequest) -> Ranking {
        let curated = self.catalog();
        let machine = machine();
        let facts = profile_facts(&machine);
        let mut inputs = Inputs::from_parts(
            &curated,
            self.classes.rules.as_ref(),
            &self.policy,
            &self.results,
            &self.articles.items,
            &facts,
        );
        if let Some(untested) = untested {
            inputs = inputs.with_untested(untested);
        }
        rank(&inputs, request)
    }
}

/// The release's articles. Release 43 is from before an engine's article listed its recipes;
/// the knowledge base's articles have stated them since (`recipes: [install, serve, verify]` on
/// the llama.cpp article), and a candidate without `like` is loaded by an engine that serves its
/// format, so the list is written in as the knowledge base writes it now.
fn articles() -> Value {
    let mut index: Value = serde_json::from_str(ARTICLES).unwrap();
    for item in index["items"].as_array_mut().unwrap() {
        let meta = &mut item["meta"];
        let serves_gguf = meta["formats"]
            .as_array()
            .is_some_and(|formats| formats.iter().any(|format| format == "gguf"));
        if serves_gguf && meta["recipes"].as_array().is_some_and(Vec::is_empty) {
            meta["recipes"] = json!(["install", "serve", "verify"]);
        }
    }
    index
}

fn machine() -> MachineProfile {
    let mut profile: MachineProfile = serde_json::from_str(THIS_MACHINE).unwrap();
    profile.memory.measured_bandwidth_gbps = Some(20.0);
    profile
}

fn request(release: &Release, intent: Intent, untested: UntestedAsk) -> RankRequest {
    let mut request = RankRequest::new(intent, Slot::Text);
    for engine in release
        .catalog()
        .entries
        .iter()
        .flat_map(|entry| entry.artifacts.clone())
        .flat_map(|file| file.engines)
    {
        request.backends.insert(engine, Backend::Cpu);
    }
    request.untested = untested;
    request
}

/// A line of the tier, taken: one build of `bytes`, as the knowledge base's generator writes it.
fn taken(
    repo: &str,
    like: Option<&str>,
    params: Option<u64>,
    bytes: u64,
    digit: char,
) -> TakenCandidate {
    let mut written = json!({
        "repo": repo,
        "revision": "0123456789abcdef0123456789abcdef01234567",
        "slot": "text",
        "licence": { "tag": "apache-2.0", "spdx": "Apache-2.0", "class": "permissive",
                     "commercial": "yes", "restricted": "none" },
        "gated": false,
        "popularity": 4,
        "builds": [{ "format": "gguf", "quant": "Q4_K_M", "file": "model-Q4_K_M.gguf",
                     "bytes": bytes, "sha256": digit.to_string().repeat(64) }],
        "context": 32768
    });
    if let Some(like) = like {
        written["like"] = json!(like);
    }
    if let Some(params) = params {
        written["params"] = json!(params);
    }
    serde_json::from_value(json!({
        "line": written,
        "archive_sha256": "e".repeat(64),
        "repo_sha256": digit.to_string().repeat(64),
        "taken_at": "2026-11-21T00:00:00Z"
    }))
    .unwrap()
}

/// The pin the release carries for each build of what was taken.
fn pins(taken: &[TakenCandidate]) -> Vec<ArtifactEntry> {
    taken
        .iter()
        .flat_map(|held| {
            held.line.builds.iter().map(|build| {
                serde_json::from_value::<Value>(json!({
                    "group": "candidates",
                    "pin": {
                        "id": fire_types::untested_pin_id(&held.repo_sha256, &build.sha256),
                        "kind": "model-file",
                        "urls": [format!("https://example.org/{}/resolve/{}/{}",
                                         held.line.repo, held.line.revision, build.file)],
                        "bytes": build.bytes,
                        "sha256": build.sha256.as_str(),
                        "licence": "Apache-2.0",
                        "supply_chain": "hashed-archive",
                        "restricted": "none",
                        "requires_acceptance": false,
                        "gated": false
                    },
                    "bundle_path": null
                }))
                .and_then(serde_json::from_value)
                .unwrap()
            })
        })
        .collect()
}

fn untested(release: &Release, taken: &[TakenCandidate]) -> Catalog {
    untested_catalog(
        taken,
        &pins(taken),
        &release.catalog(),
        &release.articles.items,
    )
}

/// The curated model the ranking puts first here, and the size of its first file.
fn first_curated(release: &Release) -> (String, u64) {
    let ranking = release.rank(None, &request(release, Intent::Balanced, UntestedAsk::None));
    let first = &ranking.ranked[0].candidate;
    (
        first.model.as_str().to_owned(),
        first.weights_bytes.unwrap(),
    )
}

/// A-F06-58: with no ask the tier changes nothing, to the byte; asked, every curated candidate
/// keeps its place and stands before every one of the tier.
#[test]
fn the_tier_moves_no_curated_candidate_and_stands_after_every_one() {
    let release = Release::real();
    let (like, bytes) = first_curated(&release);
    let tier = untested(
        &release,
        &[
            taken("Maker/Like-GGUF", Some(&like), None, bytes, 'a'),
            taken(
                "Solo/Small-GGUF",
                None,
                Some(1_500_000_000),
                1_000_000_000,
                'b',
            ),
        ],
    );
    assert_eq!(tier.problems, [], "both lines are written");
    for intent in [Intent::Fastest, Intent::Balanced, Intent::Smartest] {
        let without = release.rank(None, &request(&release, intent, UntestedAsk::None));
        let not_asked = release.rank(Some(&tier), &request(&release, intent, UntestedAsk::None));
        assert_eq!(
            serde_json::to_value(&not_asked).unwrap(),
            serde_json::to_value(&without).unwrap(),
            "{intent:?}: a ranking nobody asked the tier into is the ranking without it"
        );

        let asked = release.rank(Some(&tier), &request(&release, intent, UntestedAsk::All));
        let curated = without.ranked.len();
        assert_eq!(
            serde_json::to_value(&asked.ranked[..curated]).unwrap(),
            serde_json::to_value(&without.ranked).unwrap(),
            "{intent:?}: every curated candidate keeps its place"
        );
        assert!(
            asked.ranked[curated..]
                .iter()
                .all(|ranked| fire_types::is_untested_model(ranked.candidate.model.as_str())),
            "{intent:?}"
        );
        // Numbered after them, never from one.
        let ranks: Vec<u32> = asked.ranked.iter().map(|ranked| ranked.rank).collect();
        let expected: Vec<u32> = (1..=u32::try_from(ranks.len()).unwrap()).collect();
        assert_eq!(ranks, expected, "{intent:?}");
    }
}

/// A model nobody has run whose licence class has no row of the release's licences policy is kept
/// out, whatever it restricts, so it is never planned without the step its class would ask.
#[test]
fn a_candidate_whose_class_has_no_row_is_kept_out_for_it() {
    let release = Release::real();
    let mut held = taken(
        "Solo/Strict-GGUF",
        None,
        Some(1_500_000_000),
        1_000_000_000,
        'e',
    );
    // Release 43's policy has no row for `use-policy`.
    held.line.licence.class = fire_types::kb::LicenceClass::UsePolicy;
    held.line.licence.restricted = fire_types::kb::Restriction::UsePolicy;
    let tier = untested(&release, &[held]);
    let named = tier.entries[0].model.id.clone();
    let ranking = release.rank(
        Some(&tier),
        &request(
            &release,
            Intent::Fastest,
            UntestedAsk::Named(named.as_str().into()),
        ),
    );
    assert!(
        ranking
            .ranked
            .iter()
            .all(|ranked| ranked.candidate.model.as_str() != named),
        "it was ranked"
    );
    let out = ranking
        .filtered
        .iter()
        .find(|filtered| filtered.candidate.model.as_str() == named)
        .unwrap_or_else(|| panic!("it was not judged"));
    assert!(
        out.reasons
            .iter()
            .any(|reason| reason.code == ReasonCode::LicenceClassUnknown),
        "{:?}",
        out.reasons
    );
}

/// A-F06-58: a candidate like a curated entry is planned as that entry is, at the same size.
#[test]
fn a_candidate_like_a_curated_entry_is_planned_as_it_is_and_says_it_was_not_tested() {
    let release = Release::real();
    let (like, bytes) = first_curated(&release);
    let tier = untested(
        &release,
        &[taken("Maker/Like-GGUF", Some(&like), None, bytes, 'a')],
    );
    let named = tier.entries[0].model.id.clone();
    let ranking = release.rank(
        Some(&tier),
        &request(
            &release,
            Intent::Balanced,
            UntestedAsk::Named(named.as_str().into()),
        ),
    );
    let curated = ranking
        .ranked
        .iter()
        .find(|ranked| ranked.candidate.model.as_str() == like)
        .unwrap();
    let theirs = ranking
        .ranked
        .iter()
        .find(|ranked| ranked.candidate.model.as_str() == named)
        .unwrap_or_else(|| panic!("{:?}", ranking.filtered));
    assert_eq!(theirs.memory.devices, curated.memory.devices);
    assert_eq!(theirs.memory.context, curated.memory.context);
    assert_eq!(theirs.memory.layers, curated.memory.layers);
    assert!(
        theirs
            .notes
            .iter()
            .any(|note| note.code == ReasonCode::NotYetTested)
    );
    assert!(
        theirs
            .notes
            .iter()
            .all(|note| note.code != ReasonCode::ContextCacheNotCounted)
    );
}

/// A-F06-58: a candidate that states no layers is planned from its bytes at the working
/// context, says what it left out, and takes a curated entry's size class, which it names.
#[test]
fn a_candidate_without_layers_is_planned_from_its_bytes_and_says_what_it_left_out() {
    let release = Release::real();
    let bytes = 1_000_000_000_u64;
    let tier = untested(
        &release,
        &[taken(
            "Solo/Small-GGUF",
            None,
            Some(1_500_000_000),
            bytes,
            'b',
        )],
    );
    let named = tier.entries[0].model.id.clone();
    let ranking = release.rank(
        Some(&tier),
        &request(
            &release,
            Intent::Balanced,
            UntestedAsk::Named(named.as_str().into()),
        ),
    );
    let theirs = ranking
        .ranked
        .iter()
        .find(|ranked| ranked.candidate.model.as_str() == named)
        .unwrap_or_else(|| panic!("{:?}", ranking.filtered));
    let codes: Vec<ReasonCode> = theirs
        .notes
        .iter()
        .chain(&theirs.memory.notes)
        .map(|note| note.code)
        .collect();
    for code in [
        ReasonCode::NotYetTested,
        ReasonCode::ContextCacheNotCounted,
        ReasonCode::SizeClassAssumed,
    ] {
        assert!(codes.contains(&code), "{code:?} in {codes:?}");
    }
    assert_eq!(theirs.memory.layers, None);
    assert_eq!(theirs.memory.layers_on_best_device, None);
    assert_eq!(theirs.memory.devices.len(), 1, "never split");
    let device = &theirs.memory.devices[0];
    assert_eq!(device.weights_bytes, bytes);
    assert_eq!(device.kv_bytes, 0);
    assert!(device.planned_bytes >= bytes);
    assert!(
        theirs.speed.is_some(),
        "the speed of a dense model of its parameters"
    );
    // Planned at the working context, never above it.
    let policy: fire_types::kb::IntentsPolicy =
        fire_types::kb::IntentsPolicy::from_open(release.policy.intents.as_ref().unwrap()).unwrap();
    let floor = policy.intent(Intent::Balanced).unwrap().min_context;
    assert_eq!(theirs.memory.context, floor.or(Some(32_768)));
}

#[test]
fn a_candidate_that_states_no_parameter_count_is_kept_out_for_it() {
    let release = Release::real();
    let tier = untested(
        &release,
        &[taken("Solo/Unknown-GGUF", None, None, 1_000_000_000, 'c')],
    );
    let named = tier.entries[0].model.id.clone();
    let ranking = release.rank(
        Some(&tier),
        &request(
            &release,
            Intent::Balanced,
            UntestedAsk::Named(named.as_str().into()),
        ),
    );
    assert!(
        ranking
            .ranked
            .iter()
            .all(|ranked| ranked.candidate.model.as_str() != named)
    );
    let out = ranking
        .filtered
        .iter()
        .find(|filtered| filtered.candidate.model.as_str() == named)
        .unwrap();
    assert!(
        out.reasons
            .iter()
            .any(|reason| reason.code == ReasonCode::PlanningFieldsMissing),
        "{:?}",
        out.reasons
    );
}

/// D-F09-142's first wall, at the estimator: a request that names one model of the tier judges
/// that one and no other.
#[test]
fn a_named_candidate_is_judged_and_no_other_of_the_tier() {
    let release = Release::real();
    let tier = untested(
        &release,
        &[
            taken(
                "Solo/One-GGUF",
                None,
                Some(1_500_000_000),
                1_000_000_000,
                'b',
            ),
            taken(
                "Solo/Two-GGUF",
                None,
                Some(1_500_000_000),
                1_000_000_000,
                'd',
            ),
        ],
    );
    let one = tier.entries[0].model.id.clone();
    let ranking = release.rank(
        Some(&tier),
        &request(
            &release,
            Intent::Balanced,
            UntestedAsk::Named(one.as_str().into()),
        ),
    );
    let seen: std::collections::BTreeSet<&str> = ranking
        .ranked
        .iter()
        .map(|ranked| ranked.candidate.model.as_str())
        .chain(
            ranking
                .filtered
                .iter()
                .map(|out| out.candidate.model.as_str()),
        )
        .filter(|model| fire_types::is_untested_model(model))
        .collect();
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), [one.as_str()]);
}

/// The same line as [`taken`], changed by `change` as JSON before it is read.
fn taken_as(base: &TakenCandidate, change: impl Fn(&mut Value)) -> TakenCandidate {
    let mut written = serde_json::to_value(base).unwrap();
    change(&mut written["line"]);
    let held: TakenCandidate = serde_json::from_value(written).unwrap();
    held.line.check().unwrap();
    held
}

/// The pins of a folder build: one per file, as `fire_kb::candidates::pins_of` writes them.
fn folder_pins(held: &TakenCandidate) -> Vec<ArtifactEntry> {
    held.line.builds[0]
        .folder
        .iter()
        .map(|file| {
            serde_json::from_value(json!({
                "group": "candidates",
                "pin": {
                    "id": fire_types::untested_pin_id(&held.repo_sha256, &file.sha256),
                    "kind": "model-file",
                    "urls": [format!("https://example.org/{}/resolve/{}/{}",
                                     held.line.repo, held.line.revision, file.path)],
                    "bytes": file.bytes,
                    "sha256": file.sha256.as_str(),
                    "licence": "Apache-2.0",
                    "supply_chain": "hashed-archive",
                    "restricted": "none",
                    "requires_acceptance": false,
                    "gated": false
                },
                "bundle_path": null
            }))
            .unwrap()
        })
        .collect()
}

/// Spec F06 D-F06-103 (A-F06-60 in part; the knowledge base's R-K17-4): a line that states its
/// layers, heads and head width is planned with the cache of its context, and the plan does not
/// say the cache was left out.
#[test]
fn a_candidate_that_states_its_layers_is_planned_with_its_cache() {
    let release = Release::real();
    let held = taken_as(
        &taken(
            "Solo/Small-GGUF",
            None,
            Some(1_500_000_000),
            1_000_000_000,
            'b',
        ),
        |line| {
            line["arch"] =
                json!({ "layers": 28, "kv_heads": 8, "head_dim": 128, "vocab": 151_936 });
        },
    );
    let tier = untested(&release, std::slice::from_ref(&held));
    assert_eq!(tier.problems, []);
    let named = tier.entries[0].model.id.clone();
    let architecture = tier.entries[0].model.architecture.as_ref().unwrap();
    assert_eq!(
        (architecture.layers, architecture.vocab),
        (28, Some(151_936))
    );
    let ranking = release.rank(
        Some(&tier),
        &request(
            &release,
            Intent::Balanced,
            UntestedAsk::Named(named.as_str().into()),
        ),
    );
    let theirs = ranking
        .ranked
        .iter()
        .find(|ranked| ranked.candidate.model.as_str() == named)
        .unwrap_or_else(|| panic!("{:?}", ranking.filtered));
    let codes: Vec<ReasonCode> = theirs
        .notes
        .iter()
        .chain(&theirs.memory.notes)
        .map(|note| note.code)
        .collect();
    assert!(
        !codes.contains(&ReasonCode::ContextCacheNotCounted),
        "{codes:?}"
    );
    assert!(codes.contains(&ReasonCode::NotYetTested), "{codes:?}");
    assert_eq!(theirs.memory.layers, Some(28));
    assert!(
        theirs
            .memory
            .devices
            .iter()
            .map(|device| device.kv_bytes)
            .sum::<u64>()
            > 0,
        "the cache of its context is planned"
    );
}

/// Spec F09 D-F09-147, F05 D-F05-44, F06 D-F06-103 (A-F09-79, A-F06-60 in part): a folder
/// build of the tier is in the catalogue with its folder, by its files' pins, and its weights
/// are its weights files'; no engine of the release serves its format, so it is judged and kept
/// out with `ENGINE_NOT_USABLE`, whose sentence names the format.
#[test]
fn a_folder_candidate_no_engine_serves_is_kept_out_naming_its_format() {
    let release = Release::real();
    let weights = [3_000_000_000_u64, 1_500_000_000];
    let held = taken_as(
        &taken(
            "Maker/Small-Folder",
            None,
            Some(1_500_000_000),
            weights[0],
            'c',
        ),
        |line| {
            let file = |path: &str, bytes: u64, digit: char| json!({ "path": path, "bytes": bytes, "sha256": digit.to_string().repeat(64) });
            line["builds"] = json!([{
                "format": "safetensors", "quant": "BF16",
                "file": "model-00001-of-00002.safetensors",
                "bytes": weights[0], "sha256": "c".repeat(64),
                "folder": [
                    file("config.json", 1_000, '1'),
                    file("model-00001-of-00002.safetensors", weights[0], 'c'),
                    file("model-00002-of-00002.safetensors", weights[1], 'd'),
                    file("tokenizer.json", 7_000_000, '2')
                ]
            }]);
        },
    );
    let tier = untested_catalog(
        std::slice::from_ref(&held),
        &folder_pins(&held),
        &release.catalog(),
        &release.articles.items,
    );
    assert_eq!(tier.problems, []);
    let file = &tier.entries[0].artifacts[0];
    assert_eq!(file.folder.len(), 4);
    assert_eq!(
        file.bytes,
        Some(weights.iter().sum()),
        "the weights files alone"
    );
    assert!(
        file.engines.is_empty(),
        "no engine of the release serves the format"
    );

    let named = tier.entries[0].model.id.clone();
    let ranking = release.rank(
        Some(&tier),
        &request(
            &release,
            Intent::Balanced,
            UntestedAsk::Named(named.as_str().into()),
        ),
    );
    assert!(
        ranking
            .ranked
            .iter()
            .all(|ranked| ranked.candidate.model.as_str() != named)
    );
    let kept = ranking
        .filtered
        .iter()
        .find(|filtered| filtered.candidate.model.as_str() == named)
        .unwrap_or_else(|| panic!("the folder build is not judged: {:?}", ranking.problems));
    let reason = kept
        .reasons
        .iter()
        .find(|reason| reason.code == ReasonCode::EngineNotUsable)
        .unwrap_or_else(|| panic!("{:?}", kept.reasons));
    assert!(reason.detail.contains("`safetensors`"), "{}", reason.detail);
}

/// Spec F06 D-F06-102 (the knowledge base's R-K17-3, answered with no Fire change): a
/// folder build's label (`BF16`, `AWQ-4bit` …) is read by its place on the release's ladder and
/// by nothing else; off the ladder, under an intent that sets a floor for its size class, the
/// build is kept out as unjudged (`QUANT_FLOOR_UNRESOLVED`), as any such label is.
#[test]
fn a_folder_label_off_the_ladder_is_kept_out_as_unjudged() {
    let release = Release::real();
    let weights = 3_000_000_000_u64;
    let held = taken_as(
        &taken(
            "Maker/Small-Folder",
            None,
            Some(1_500_000_000),
            weights,
            'c',
        ),
        |line| {
            let file = |path: &str, bytes: u64, digit: char| json!({ "path": path, "bytes": bytes, "sha256": digit.to_string().repeat(64) });
            line["builds"] = json!([{
                "format": "safetensors", "quant": "AWQ-4bit", "file": "model.safetensors",
                "bytes": weights, "sha256": "c".repeat(64),
                "folder": [file("config.json", 1_000, '1'), file("model.safetensors", weights, 'c')]
            }]);
        },
    );
    let tier = untested_catalog(
        std::slice::from_ref(&held),
        &folder_pins(&held),
        &release.catalog(),
        &release.articles.items,
    );
    let named = tier.entries[0].model.id.clone();
    let ranking = release.rank(
        Some(&tier),
        &request(
            &release,
            Intent::Balanced,
            UntestedAsk::Named(named.as_str().into()),
        ),
    );
    let kept = ranking
        .filtered
        .iter()
        .find(|filtered| filtered.candidate.model.as_str() == named)
        .unwrap_or_else(|| panic!("the folder build is not judged: {:?}", ranking.problems));
    let reason = kept
        .reasons
        .iter()
        .find(|reason| reason.code == ReasonCode::QuantFloorUnresolved)
        .unwrap_or_else(|| panic!("{:?}", kept.reasons));
    assert!(reason.detail.contains("`AWQ-4bit`"), "{}", reason.detail);
    assert!(
        reason.detail.contains("not on this release's ladder"),
        "{}",
        reason.detail
    );
}
