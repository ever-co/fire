// SPDX-License-Identifier: Apache-2.0
//! The whole pipeline over a real release and recorded machines (spec F06, A-F06-9 to A-F06-12).
//!
//! The knowledge base here is the six indices of a real compiled release, copied byte for byte
//! out of a synced one (`crates/fire-types/tests/kb/edge-43/`), and the machines are the
//! profiles F02 recorded. Nothing below names a model, an engine or a quantisation: a test that
//! needs "a model that fits" or "the largest file" finds it in the data.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;

use fire_estimate::{Inputs, rank};
use fire_kb::profile_facts;
use fire_store::catalog;
use fire_types::kb::{
    ArticlesIndex, ArtifactsIndex, Backend, ClassesIndex, MemoryPool, ModelsIndex, PolicyIndex,
    PriorBasis, Restriction, ResultsIndex, Slot,
};
use fire_types::{
    Catalog, EvidenceLevel, Intent, KbRef, MachineProfile, PlacementKind, RankRequest, Ranking,
    ReasonCode,
};
use serde_json::Value;

const MODELS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/models.json");
const ARTIFACTS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/artifacts.json");
const CLASSES: &str = include_str!("../../fire-types/tests/kb/edge-43/index/classes.json");
const POLICY: &str = include_str!("../../fire-types/tests/kb/edge-43/index/policy.json");
const RESULTS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/results.json");
const ARTICLES: &str = include_str!("../../fire-types/tests/kb/edge-43/index/articles.json");

const THIS_MACHINE: &str = include_str!("../../fire-probe/tests/profiles/this-machine.json");
const NVIDIA_SERVER: &str =
    include_str!("../../fire-probe/tests/profiles/linux-nvidia-server.json");

const INTENTS: [Intent; 5] = [
    Intent::Fastest,
    Intent::Faster,
    Intent::Balanced,
    Intent::Smarter,
    Intent::Smartest,
];

/// One real release, held as its indices.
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
            articles: serde_json::from_str(ARTICLES).unwrap(),
        }
    }

    fn catalog(&self) -> Catalog {
        catalog(&self.models, &self.artifacts.items)
    }

    fn rank(&self, profile: &MachineProfile, request: &RankRequest) -> Ranking {
        let catalog = self.catalog();
        let facts = profile_facts(profile);
        let inputs = Inputs::from_parts(
            &catalog,
            self.classes.rules.as_ref(),
            &self.policy,
            &self.results,
            &self.articles.items,
            &facts,
        )
        .with_cards(&self.classes.cards);
        rank(&inputs, request)
    }
}

/// A recorded machine as a full probe would report it. The recorded profiles are fast probes,
/// which measure nothing; a full probe adds the memory bandwidth, and the figure here stands for
/// that measurement.
fn probed(text: &str, measured_gbps: f64) -> MachineProfile {
    let mut profile: MachineProfile = serde_json::from_str(text).unwrap();
    profile.memory.measured_bandwidth_gbps = Some(measured_gbps);
    profile
}

/// A request for the text slot with a backend stated for every engine the catalog names.
fn request(release: &Release, intent: Intent, backend: Backend) -> RankRequest {
    let mut request = RankRequest::new(intent, Slot::Text);
    for engine in release
        .catalog()
        .entries
        .iter()
        .flat_map(|entry| entry.artifacts.clone())
        .flat_map(|file| file.engines)
    {
        request.backends.insert(engine, backend);
    }
    request
}

/// How many candidates the catalog offers: one per model, file and engine.
fn candidates(catalog: &Catalog) -> usize {
    catalog
        .entries
        .iter()
        .flat_map(|entry| &entry.artifacts)
        .map(|file| file.engines.len())
        .sum()
}

fn codes(ranking: &Ranking) -> BTreeSet<ReasonCode> {
    ranking
        .filtered
        .iter()
        .flat_map(|filtered| filtered.reasons.iter().map(|reason| reason.code))
        .collect()
}

#[test]
fn every_candidate_is_ranked_or_kept_out_with_a_reason_for_every_intent() {
    let release = Release::real();
    let machine = probed(THIS_MACHINE, 20.0);
    let total = candidates(&release.catalog());
    assert!(total >= 30);

    for intent in INTENTS {
        let ranking = release.rank(&machine, &request(&release, intent, Backend::Cpu));
        assert_eq!(ranking.intent, intent);
        assert_eq!(
            ranking.ranked.len() + ranking.filtered.len(),
            total,
            "{intent:?}: every candidate has a verdict"
        );
        for filtered in &ranking.filtered {
            assert_ne!(
                filtered.reasons.len(),
                0,
                "{intent:?}: {} was kept out without a reason",
                filtered.candidate.artifact
            );
            for reason in &filtered.reasons {
                assert!(
                    reason.detail.ends_with('.'),
                    "a reason is a sentence: {reason:?}"
                );
            }
        }
        // Ranks run from one, without a gap, and no candidate is in both lists.
        for (position, ranked) in ranking.ranked.iter().enumerate() {
            assert_eq!(usize::try_from(ranked.rank).unwrap(), position + 1);
            assert!(ranked.why.starts_with("Ranked "));
            assert_eq!(ranked.speed.as_ref().unwrap().level, EvidenceLevel::Prior);
            assert!(
                ranked.speed.as_ref().unwrap().tg_tps.low
                    <= ranked.speed.as_ref().unwrap().tg_tps.mid
            );
            assert!(
                ranked.speed.as_ref().unwrap().tg_tps.mid
                    <= ranked.speed.as_ref().unwrap().tg_tps.high
            );
            assert!(ranked.memory.context.unwrap() >= 1);
        }
        let kept: BTreeSet<_> = ranking
            .ranked
            .iter()
            .map(|ranked| (&ranked.candidate.artifact, &ranked.candidate.engine))
            .collect();
        assert!(ranking.filtered.iter().all(|filtered| {
            !kept.contains(&(&filtered.candidate.artifact, &filtered.candidate.engine))
        }));
    }
}

#[test]
fn something_real_ranks_on_this_machine_and_its_speed_says_what_it_rests_on() {
    let release = Release::real();
    let machine = probed(THIS_MACHINE, 20.0);
    let ranking = release.rank(&machine, &request(&release, Intent::Balanced, Backend::Cpu));
    assert!(!ranking.ranked.is_empty(), "{:?}", ranking.problems);

    let first = &ranking.ranked[0];
    // A machine with no usable card: everything in main memory, read by the processor.
    assert_eq!(first.memory.placement, PlacementKind::Full);
    assert_eq!(first.memory.devices.len(), 1);
    assert_eq!(first.memory.devices[0].pool, MemoryPool::Ram);
    // The one row of the published table for a processor is a proposal with nothing measured
    // behind it, and the estimate, its notes and the sentence the user reads all say so.
    let basis = &first.speed.as_ref().unwrap().basis[0];
    assert_eq!(basis.basis, PriorBasis::Proposal);
    assert_eq!(basis.prior_rows, 0);
    assert_eq!(basis.bandwidth_gbps, Some(20.0));
    assert!(first.why.contains("proposal"), "{}", first.why);
    let noted: BTreeSet<_> = first.notes.iter().map(|note| note.code).collect();
    assert!(noted.contains(&ReasonCode::PriorIsAProposal));
    assert!(noted.contains(&ReasonCode::SpreadNotStated));
    assert!(noted.contains(&ReasonCode::BuffersNotStated));

    // The estimate in the shape the plan file keeps: a level and a range.
    let stored = serde_json::to_value(first.speed.as_ref().unwrap().to_estimate()).unwrap();
    assert_eq!(stored["level"], "prior");
    assert_eq!(stored["tg_tps"].as_array().unwrap().len(), 2);
}

#[test]
fn a_fast_probe_gives_fit_and_context_and_no_speed() {
    // As recorded: nothing was measured. Every candidate that fits still carries its memory
    // plan, and says which fact its speed is waiting for.
    let release = Release::real();
    let machine: MachineProfile = serde_json::from_str(THIS_MACHINE).unwrap();
    let ranking = release.rank(&machine, &request(&release, Intent::Balanced, Backend::Cpu));
    assert_eq!(ranking.ranked.len(), 0);

    let waiting: Vec<_> = ranking
        .filtered
        .iter()
        .filter(|filtered| {
            filtered
                .reasons
                .iter()
                .any(|reason| reason.code == ReasonCode::BandwidthUnknown)
        })
        .collect();
    assert_ne!(waiting.len(), 0);
    for filtered in waiting {
        let plan = filtered.memory.as_ref().expect("the planner got that far");
        assert!(plan.context.unwrap() >= 1);
        assert_eq!(filtered.speed, None);
    }
}

#[test]
fn a_release_without_a_prior_table_ranks_nothing_and_says_why() {
    let mut release = Release::real();
    release.results.priors.clear();
    let machine = probed(THIS_MACHINE, 20.0);
    let ranking = release.rank(&machine, &request(&release, Intent::Balanced, Backend::Cpu));
    assert_eq!(ranking.ranked.len(), 0);
    assert!(codes(&ranking).contains(&ReasonCode::NoSpeedPrior));
    assert!(
        ranking
            .filtered
            .iter()
            .filter(|filtered| filtered.memory.is_some())
            .all(|filtered| filtered
                .reasons
                .iter()
                .any(|reason| reason.code == ReasonCode::NoSpeedPrior)),
        "what fits and has no prior says so, with its memory plan attached"
    );
}

#[test]
fn moving_the_intent_re_ranks_through_the_policy_alone() {
    let release = Release::real();
    let machine = probed(THIS_MACHINE, 20.0);
    let order = |intent: Intent| -> Vec<(KbRef, KbRef)> {
        release
            .rank(&machine, &request(&release, intent, Backend::Cpu))
            .ranked
            .into_iter()
            .map(|ranked| (ranked.candidate.model, ranked.candidate.artifact))
            .collect()
    };
    let fastest = order(Intent::Fastest);
    let balanced = order(Intent::Balanced);
    assert!(!fastest.is_empty() && !balanced.is_empty());
    assert_ne!(
        fastest, balanced,
        "the two intents order the catalog differently"
    );

    // What leads is what the entry authors suggest for the intent, where such a model fits: the
    // first candidate is never further from the intent than any other that passed.
    for intent in INTENTS {
        let ranking = release.rank(&machine, &request(&release, intent, Backend::Cpu));
        let Some(first) = ranking.ranked.first() else {
            continue;
        };
        let nearest = ranking
            .ranked
            .iter()
            .filter_map(|ranked| ranked.intent_distance)
            .fold(f64::INFINITY, f64::min);
        assert_eq!(first.intent_distance, Some(nearest), "{intent:?}");
        if first.intent_distance == Some(0.0) {
            assert!(first.suggested_for_intent);
        }
    }

    // The intents that set a speed floor keep out what the others let through on a machine this
    // slow, and say so with the floor's own code.
    let floored = release.rank(&machine, &request(&release, Intent::Smarter, Backend::Cpu));
    assert!(codes(&floored).contains(&ReasonCode::BelowSpeedFloor));
    assert!(floored.ranked.len() < balanced.len());
}

#[test]
fn asking_for_one_model_shows_its_fit_and_its_estimate_whether_it_passes_or_not() {
    let release = Release::real();
    let machine = probed(THIS_MACHINE, 20.0);
    let catalog = release.catalog();
    let all = release.rank(&machine, &request(&release, Intent::Balanced, Backend::Cpu));

    // A model that ranks: asking for it alone gives its candidates and nothing else.
    let fits = all.ranked[0].candidate.model.clone();
    let mut only = request(&release, Intent::Balanced, Backend::Cpu);
    only.model = Some(fits.clone());
    let ranking = release.rank(&machine, &only);
    let files = catalog.entry(fits.as_str()).unwrap().artifacts.len();
    assert_eq!(ranking.ranked.len() + ranking.filtered.len(), files);
    assert!(
        ranking
            .ranked
            .iter()
            .all(|ranked| ranked.candidate.model == fits)
    );
    assert!(
        ranking
            .filtered
            .iter()
            .all(|filtered| filtered.candidate.model == fits)
    );
    assert_ne!(ranking.ranked.len(), 0);
    assert_eq!(ranking.ranked[0].rank, 1);

    // The model with the largest file: far too large for this machine, and the answer says by
    // how much rather than leaving it out.
    let largest = catalog
        .entries
        .iter()
        .max_by_key(|entry| entry.artifacts.iter().filter_map(|file| file.bytes).max())
        .unwrap();
    only.model = Some(KbRef(largest.model.id.clone()));
    let ranking = release.rank(&machine, &only);
    assert_eq!(ranking.ranked.len(), 0);
    assert_eq!(ranking.filtered.len(), largest.artifacts.len());
    for filtered in &ranking.filtered {
        let reason = filtered
            .reasons
            .iter()
            .find(|reason| reason.code == ReasonCode::DoesNotFit)
            .expect("it does not fit, and says so");
        assert!(reason.detail.contains("short by"), "{}", reason.detail);
    }

    // A model the release does not carry is said to be absent.
    only.model = Some(KbRef::from("model.not-in-this-release"));
    let ranking = release.rank(&machine, &only);
    assert_eq!(ranking.ranked.len() + ranking.filtered.len(), 0);
    assert!(
        ranking
            .problems
            .iter()
            .any(|problem| problem.code == ReasonCode::NoCandidates)
    );
}

#[test]
fn the_same_inputs_give_the_same_ranking_byte_for_byte() {
    let release = Release::real();
    let machine = probed(THIS_MACHINE, 20.0);
    for intent in INTENTS {
        let request = request(&release, intent, Backend::Cpu);
        let once = serde_json::to_string(&release.rank(&machine, &request)).unwrap();
        let again = serde_json::to_string(&Release::real().rank(&machine, &request)).unwrap();
        assert_eq!(once, again, "{intent:?}");
    }
}

#[test]
fn a_card_ranks_what_fits_on_it_splits_what_does_not_and_needs_its_backend_stated() {
    let release = Release::real();
    let machine = probed(NVIDIA_SERVER, 40.0);
    let ranking = release.rank(
        &machine,
        &request(&release, Intent::Smartest, Backend::Cuda13),
    );
    assert!(!ranking.ranked.is_empty(), "{:?}", ranking.problems);

    let whole: Vec<_> = ranking
        .ranked
        .iter()
        .filter(|ranked| ranked.memory.placement == PlacementKind::Full)
        .collect();
    let split: Vec<_> = ranking
        .ranked
        .iter()
        .filter(|ranked| ranked.memory.placement == PlacementKind::PartialOffload)
        .collect();
    assert!(
        !whole.is_empty(),
        "the card holds some of the catalog whole"
    );
    assert!(
        !split.is_empty(),
        "and the largest files only with main memory beside it"
    );

    for ranked in &whole {
        assert_eq!(ranked.memory.devices.len(), 1);
        assert_eq!(ranked.memory.devices[0].pool, MemoryPool::Vram);
        assert_eq!(ranked.speed.as_ref().unwrap().basis.len(), 1);
        assert_eq!(
            ranked.speed.as_ref().unwrap().basis[0].basis,
            PriorBasis::Derived
        );
        assert!(ranked.speed.as_ref().unwrap().basis[0].prior_rows > 0);
        assert!(
            ranked.speed.as_ref().unwrap().tg_tps.low < ranked.speed.as_ref().unwrap().tg_tps.high,
            "a real range"
        );
    }
    for ranked in &split {
        let [card, ram] = ranked.memory.devices.as_slice() else {
            panic!("a split has two devices");
        };
        assert_eq!((card.pool, ram.pool), (MemoryPool::Vram, MemoryPool::Ram));
        assert!(ranked.memory.layers_on_best_device.unwrap() < ranked.memory.layers.unwrap());
        assert_eq!(
            card.weights_bytes + ram.weights_bytes,
            ranked.candidate.weights_bytes.unwrap()
        );
        // One prior per side, and the side in main memory rests on the proposal.
        assert_eq!(ranked.speed.as_ref().unwrap().basis.len(), 2);
        assert_eq!(
            ranked.speed.as_ref().unwrap().basis[0].basis,
            PriorBasis::Derived
        );
        assert_eq!(
            ranked.speed.as_ref().unwrap().basis[1].basis,
            PriorBasis::Proposal
        );
        assert!(ranked.why.contains("layers on"), "{}", ranked.why);
    }

    // With no backend stated for the engine, the rows for a card apply to nothing: they were
    // measured on named backends, and none is borrowed.
    let unstated = release.rank(&machine, &RankRequest::new(Intent::Smartest, Slot::Text));
    assert_eq!(unstated.ranked.len(), 0);
    assert!(codes(&unstated).contains(&ReasonCode::NoSpeedPrior));
    assert!(unstated.filtered.iter().any(|filtered| {
        filtered
            .reasons
            .iter()
            .any(|reason| reason.detail.contains("no backend stated"))
    }));
}

#[test]
fn a_model_without_a_quality_score_is_ranked_on_what_is_known_and_never_last_for_it() {
    // The published catalog states a score for two of its ten models. On a machine where both
    // kinds pass, the ranking must not put the unscored ones behind the scored ones.
    let release = Release::real();
    let machine = probed(NVIDIA_SERVER, 40.0);
    let mut asked = request(&release, Intent::Balanced, Backend::Cuda13);
    let task = release
        .catalog()
        .entries
        .iter()
        .flat_map(|entry| entry.model.quality.clone())
        .find_map(|row| row.score.and(row.task))
        .expect("the release scores some model for some task");
    asked.task = Some(task);
    let ranking = release.rank(&machine, &asked);

    let scored = |ranked: &fire_types::RankedCandidate| ranked.utility.quality.is_some();
    let with: Vec<u32> = ranking
        .ranked
        .iter()
        .filter(|r| scored(r))
        .map(|r| r.rank)
        .collect();
    let without: Vec<u32> = ranking
        .ranked
        .iter()
        .filter(|r| !scored(r))
        .map(|r| r.rank)
        .collect();
    assert!(!with.is_empty() && !without.is_empty(), "both kinds passed");
    assert!(
        without.iter().min() < with.iter().max(),
        "an unscored model stands above a scored one: it was not sorted last for the gap"
    );

    // The term took part in no score, the ranking says so once, and each unscored candidate
    // says what is missing.
    assert!(
        ranking
            .problems
            .iter()
            .any(|problem| problem.code == ReasonCode::TermNotCompared)
    );
    for ranked in &ranking.ranked {
        if let Some(quality) = ranked.utility.quality {
            assert!(!quality.compared);
        } else {
            assert!(
                ranked
                    .notes
                    .iter()
                    .any(|note| note.code == ReasonCode::QualityUnknown)
            );
        }
        assert!(!ranked.utility.complete);
        assert!(ranked.utility.speed.unwrap().compared);
    }
    // The fidelity weight of the published policy has no term behind it yet.
    assert!(
        ranking
            .problems
            .iter()
            .any(|problem| problem.code == ReasonCode::TermNotComputed)
    );
}

#[test]
fn the_published_floors_keep_out_low_files_under_one_intent_and_admit_them_under_another() {
    let release = Release::real();
    let machine = probed(NVIDIA_SERVER, 40.0);
    let below = |intent: Intent| -> BTreeSet<KbRef> {
        release
            .rank(&machine, &request(&release, intent, Backend::Cuda13))
            .filtered
            .into_iter()
            .filter(|filtered| {
                filtered
                    .reasons
                    .iter()
                    .any(|reason| reason.code == ReasonCode::BelowQuantFloor)
            })
            .map(|filtered| filtered.candidate.artifact)
            .collect()
    };
    let balanced = below(Intent::Balanced);
    let smartest = below(Intent::Smartest);
    assert_ne!(balanced.len(), 0);
    assert!(smartest.len() < balanced.len());
    assert!(smartest.is_subset(&balanced));
}

#[test]
fn a_release_from_before_the_ladder_cannot_judge_a_floor_and_says_so() {
    let mut release = Release::real();
    release
        .policy
        .intents
        .as_mut()
        .unwrap()
        .remove("quant_ladder");
    let machine = probed(THIS_MACHINE, 20.0);
    let ranking = release.rank(&machine, &request(&release, Intent::Balanced, Backend::Cpu));
    assert!(
        ranking
            .problems
            .iter()
            .any(|problem| problem.code == ReasonCode::QuantLadderMissing)
    );
    assert!(codes(&ranking).contains(&ReasonCode::QuantFloorUnresolved));
    // A file whose label is the floor's own needs no ladder, so it is not among the unresolved.
    for filtered in &ranking.filtered {
        let unresolved = filtered
            .reasons
            .iter()
            .any(|reason| reason.code == ReasonCode::QuantFloorUnresolved);
        let floor = release_floor(&release, Intent::Balanced, &filtered.candidate);
        if floor.as_deref() == filtered.candidate.quant.as_deref() {
            assert!(!unresolved, "{}", filtered.candidate.artifact);
        }
    }
}

/// The floor the published policy sets for a candidate's size class under one intent.
fn release_floor(
    release: &Release,
    intent: Intent,
    candidate: &fire_types::Candidate,
) -> Option<String> {
    let intents = release
        .policy
        .intents
        .as_ref()?
        .get("intents")?
        .as_array()?;
    let wanted = serde_json::to_value(intent).ok()?;
    let policy = intents.iter().find(|found| found["id"] == wanted)?;
    let class = serde_json::to_value(candidate.size_class).ok()?;
    policy["quant_floors"][class.as_str()?]
        .as_str()
        .map(str::to_owned)
}

#[test]
fn an_engine_that_is_not_usable_keeps_its_files_out() {
    let release = Release::real();
    let machine = probed(THIS_MACHINE, 20.0);
    let mut asked = request(&release, Intent::Balanced, Backend::Cpu);
    asked.engines = Some(vec![KbRef::from("engine.not-on-this-machine")]);
    let ranking = release.rank(&machine, &asked);
    assert_eq!(ranking.ranked.len(), 0);
    assert!(ranking.filtered.iter().all(|filtered| {
        filtered
            .reasons
            .iter()
            .any(|reason| reason.code == ReasonCode::EngineNotUsable)
    }));
}

#[test]
fn a_restricted_licence_is_offered_only_when_it_is_switched_on() {
    // The published catalog is all permissive, so the restriction is put on one entry here, in
    // memory; the licences policy that judges it is the published one.
    let mut release = Release::real();
    let machine = probed(THIS_MACHINE, 20.0);
    let ranked_model = release
        .rank(&machine, &request(&release, Intent::Balanced, Backend::Cpu))
        .ranked[0]
        .candidate
        .model
        .clone();
    let mut models: Value = serde_json::to_value(&release.models).unwrap();
    for model in models["models"].as_array_mut().unwrap() {
        if model["id"] == ranked_model.as_str() {
            model["licence"]["restricted"] = Value::from("non-commercial");
            model["licence"]["commercial"] = Value::from("no");
        }
    }
    release.models = serde_json::from_value(models).unwrap();

    let mut asked = request(&release, Intent::Balanced, Backend::Cpu);
    asked.model = Some(ranked_model);
    let off = release.rank(&machine, &asked);
    assert_eq!(off.ranked.len(), 0);
    assert!(codes(&off).contains(&ReasonCode::LicenceNotEnabled));

    asked.licence.enabled = vec![Restriction::NonCommercial];
    let on = release.rank(&machine, &asked);
    assert_ne!(on.ranked.len(), 0);
    assert!(
        on.ranked[0]
            .notes
            .iter()
            .any(|note| note.code == ReasonCode::LicenceNeedsAcceptance)
    );
}

/// One entry of the release gets a restriction this Fire knows, in memory, and the published
/// licences policy gains what a newer knowledge base may write: a step in a new word on the
/// class of that entry, and a class in a new word.
fn with_words_of_a_newer_knowledge_base(release: &mut Release, restricted: &KbRef) {
    let mut models: Value = serde_json::to_value(&release.models).unwrap();
    for model in models["models"].as_array_mut().unwrap() {
        if model["id"] == restricted.as_str() {
            model["licence"]["restricted"] = Value::from("revenue-capped");
            model["licence"]["commercial"] = Value::from("limited");
        }
    }
    release.models = serde_json::from_value(models).unwrap();
    let classes = release
        .policy
        .licences
        .as_mut()
        .unwrap()
        .get_mut("classes")
        .unwrap()
        .as_array_mut()
        .unwrap();
    for class in classes.iter_mut() {
        if class["id"] == "revenue-capped" {
            class["ui"] = Value::from("accept-twice");
        }
    }
    classes.push(serde_json::json!({
        "id": "field-of-use", "ui": "accept", "describe": "A class of a newer knowledge base."
    }));
}

/// Spec F03, D-F03-53: a licences policy with words of a newer knowledge base costs the rows
/// that carry them. The model under a class that was left out is kept out with
/// `LICENCE_CLASS_UNKNOWN`, and every other candidate is ranked and kept out exactly as before.
#[test]
fn a_licence_class_this_fire_cannot_read_keeps_out_its_models_and_no_other() {
    let mut release = Release::real();
    let machine = probed(THIS_MACHINE, 20.0);
    let asked = request(&release, Intent::Balanced, Backend::Cpu);
    let before = release.rank(&machine, &asked);
    let restricted = before.ranked[0].candidate.model.clone();
    assert!(
        before
            .ranked
            .iter()
            .any(|ranked| ranked.candidate.model != restricted),
        "the release ranks more than one model here"
    );
    with_words_of_a_newer_knowledge_base(&mut release, &restricted);

    let after = release.rank(&machine, &asked);

    // The policy is read. The two rows that are not are said, each once, and nothing says the
    // policy is missing.
    let unread: Vec<&str> = after
        .problems
        .iter()
        .filter(|problem| problem.code == ReasonCode::PolicyUnreadable)
        .map(|problem| problem.detail.as_str())
        .collect();
    assert_eq!(unread.len(), 2, "{unread:?}");
    assert!(unread[0].contains("`revenue-capped`") && unread[0].contains("accept-twice"));
    assert!(unread[1].contains("`field-of-use`"));
    assert!(
        after
            .problems
            .iter()
            .all(|problem| problem.code != ReasonCode::LicencesPolicyMissing)
    );
    let others_said = |ranking: &Ranking| -> Vec<fire_types::Reason> {
        ranking
            .problems
            .iter()
            .filter(|problem| problem.code != ReasonCode::PolicyUnreadable)
            .cloned()
            .collect()
    };
    assert_eq!(others_said(&after), others_said(&before));

    // The model under the class that was left out is kept out, by the code that says its
    // class is not known, with why this Fire could not read it.
    assert!(
        after
            .ranked
            .iter()
            .all(|ranked| ranked.candidate.model != restricted)
    );
    let kept_out: Vec<_> = after
        .filtered
        .iter()
        .filter(|filtered| filtered.candidate.model == restricted)
        .collect();
    assert_ne!(kept_out.len(), 0);
    for filtered in kept_out {
        let reason = filtered
            .reasons
            .iter()
            .find(|reason| reason.code == ReasonCode::LicenceClassUnknown)
            .unwrap_or_else(|| panic!("{:?}", filtered.reasons));
        assert!(reason.detail.contains("accept-twice"), "{}", reason.detail);
    }

    // Every other candidate is where it was: the same order, the same memory, the same speed,
    // and the same reasons for the ones kept out.
    let ranked = |ranking: &Ranking| -> Vec<_> {
        ranking
            .ranked
            .iter()
            .filter(|ranked| ranked.candidate.model != restricted)
            .map(|ranked| {
                (
                    ranked.candidate.clone(),
                    ranked.memory.clone(),
                    ranked.speed.clone(),
                )
            })
            .collect()
    };
    assert_eq!(ranked(&after), ranked(&before));
    let filtered = |ranking: &Ranking| -> Vec<_> {
        ranking
            .filtered
            .iter()
            .filter(|filtered| filtered.candidate.model != restricted)
            .cloned()
            .collect()
    };
    assert_eq!(filtered(&after), filtered(&before));
}

/// Spec F03, D-F03-53: a model whose own entry states its restriction in a word of a newer
/// knowledge base is read, named in the ranking and kept out for that — never dropped without
/// a word — and every other candidate is where it was.
#[test]
fn a_model_under_a_restriction_this_fire_has_no_word_for_is_kept_out_by_name() {
    let mut release = Release::real();
    let machine = probed(THIS_MACHINE, 20.0);
    let asked = request(&release, Intent::Balanced, Backend::Cpu);
    let before = release.rank(&machine, &asked);
    let restricted = before.ranked[0].candidate.model.clone();

    let mut models: Value = serde_json::to_value(&release.models).unwrap();
    for model in models["models"].as_array_mut().unwrap() {
        if model["id"] == restricted.as_str() {
            model["licence"]["restricted"] = Value::from("field-of-use");
        }
    }
    release.models = serde_json::from_value(models).unwrap();
    assert_eq!(release.catalog().problems, [], "the entry is read");

    let after = release.rank(&machine, &asked);
    assert_eq!(after.problems, before.problems);
    let named: Vec<_> = after
        .filtered
        .iter()
        .filter(|filtered| filtered.candidate.model == restricted)
        .collect();
    assert_ne!(named.len(), 0, "the model is in the ranking, kept out");
    for filtered in named {
        let reason = filtered
            .reasons
            .iter()
            .find(|reason| reason.code == ReasonCode::LicenceClassUnknown)
            .unwrap_or_else(|| panic!("{:?}", filtered.reasons));
        assert!(
            reason.detail.contains("has no word for"),
            "{}",
            reason.detail
        );
    }
    let others = |ranking: &Ranking| -> Vec<fire_types::Candidate> {
        ranking
            .ranked
            .iter()
            .filter(|ranked| ranked.candidate.model != restricted)
            .map(|ranked| ranked.candidate.clone())
            .collect()
    };
    assert_eq!(others(&after), others(&before));
    assert!(
        after
            .ranked
            .iter()
            .all(|ranked| ranked.candidate.model != restricted)
    );
}

/// Spec F03, D-F03-60: the published intents policy with an intent, a size class and a slot in
/// words of a newer knowledge base. Each is left out and said, and every candidate of every
/// intent this Fire knows is where it was.
#[test]
fn words_of_a_newer_knowledge_base_in_the_intents_policy_move_no_candidate() {
    let mut release = Release::real();
    let machine = probed(THIS_MACHINE, 20.0);
    let rank_all = |release: &Release| -> Vec<Ranking> {
        INTENTS
            .iter()
            .map(|intent| release.rank(&machine, &request(release, *intent, Backend::Cpu)))
            .collect()
    };
    let before = rank_all(&release);
    assert!(before.iter().any(|ranking| !ranking.ranked.is_empty()));

    let intents = release
        .policy
        .intents
        .as_mut()
        .unwrap()
        .get_mut("intents")
        .unwrap()
        .as_array_mut()
        .unwrap();
    intents[0]["quant_floors"]["gigantic"] = Value::from("Q8_0");
    intents[0]["slots"] = serde_json::json!({ "smell": { "speed_floor": 1.0 } });
    intents.push(serde_json::json!({ "id": "quickest", "preference": 0.0 }));

    let after = rank_all(&release);
    for (after, before) in after.iter().zip(&before) {
        let unread: Vec<&str> = after
            .problems
            .iter()
            .filter(|problem| problem.code == ReasonCode::PolicyUnreadable)
            .map(|problem| problem.detail.as_str())
            .collect();
        assert_eq!(unread.len(), 3, "{unread:?}");
        assert!(unread[0].contains("gigantic") && unread[1].contains("smell"));
        assert!(unread[2].contains("`quickest`"));
        let others: Vec<_> = after
            .problems
            .iter()
            .filter(|problem| problem.code != ReasonCode::PolicyUnreadable)
            .cloned()
            .collect();
        assert_eq!(others, before.problems);
        assert_eq!(after.ranked, before.ranked, "{:?}", after.intent);
        assert_eq!(after.filtered, before.filtered, "{:?}", after.intent);
    }
}

#[test]
fn without_the_intents_policy_nothing_is_ranked_and_every_candidate_says_so() {
    let mut release = Release::real();
    release.policy.intents = None;
    let machine = probed(THIS_MACHINE, 20.0);
    let ranking = release.rank(&machine, &request(&release, Intent::Balanced, Backend::Cpu));
    assert_eq!(ranking.ranked.len(), 0);
    assert_eq!(ranking.filtered.len(), candidates(&release.catalog()));
    assert_eq!(
        codes(&ranking),
        BTreeSet::from([ReasonCode::IntentsPolicyMissing])
    );
    assert!(
        ranking
            .problems
            .iter()
            .any(|problem| problem.code == ReasonCode::IntentsPolicyMissing)
    );
}

#[test]
fn a_slot_the_catalog_has_nothing_for_has_no_candidates() {
    let release = Release::real();
    let machine = probed(THIS_MACHINE, 20.0);
    let ranking = release.rank(&machine, &RankRequest::new(Intent::Balanced, Slot::Stt));
    assert_eq!(ranking.ranked.len() + ranking.filtered.len(), 0);
    assert!(
        ranking
            .problems
            .iter()
            .any(|problem| problem.code == ReasonCode::NoCandidates)
    );
}

/// `index/policy.json` of the first release whose thresholds state the processor's own margin.
/// It is the one index of that release that differs from the release above in anything read here
/// (see the note beside the file), so the two releases are told apart by this file alone.
const POLICY_WITH_THE_PROCESSORS_MARGIN: &str =
    include_str!("../../fire-types/tests/kb/edge-45/index/policy.json");

/// Who a ranked or kept-out candidate is.
fn who(candidate: &fire_types::Candidate) -> (KbRef, KbRef, KbRef) {
    (
        candidate.model.clone(),
        candidate.artifact.clone(),
        candidate.engine.clone(),
    )
}

#[test]
fn a_release_that_states_the_processors_margin_plans_with_the_class_rules_whole_answer() {
    let before = Release::real();
    let mut after = Release::real();
    after.policy = serde_json::from_str(POLICY_WITH_THE_PROCESSORS_MARGIN).unwrap();

    let machine = probed(THIS_MACHINE, 20.0);
    let usable = fire_kb::summarise(
        after.classes.rules.as_ref().unwrap(),
        &profile_facts(&machine),
    )
    .usable_model_memory_bytes
    .expect("the class rules answer for this machine");

    for intent in INTENTS {
        let asked = request(&before, intent, Backend::Cpu);
        let was = before.rank(&machine, &asked);
        let is = after.rank(&machine, &asked);

        // The budget is the class rules' answer under both, and under the newer release all of it
        // is the planner's: nothing is kept a second time, and nothing is planned beyond it.
        for ranked in &was.ranked {
            let [memory] = ranked.memory.devices.as_slice() else {
                panic!("a machine with no usable card plans in one place");
            };
            assert_eq!(memory.budget_bytes, usable);
            assert_ne!(
                memory.headroom_bytes, 0,
                "the older release means its margin"
            );
        }
        for ranked in &is.ranked {
            let [memory] = ranked.memory.devices.as_slice() else {
                panic!("a machine with no usable card plans in one place");
            };
            assert_eq!(memory.budget_bytes, usable);
            assert_eq!(memory.headroom_bytes, 0);
            assert!(memory.planned_bytes <= usable, "{intent:?}");
            assert_eq!(memory.spare_bytes, usable - memory.planned_bytes);
            // With no margin in the plan there is no allowance in it for what the release does
            // not size, and the plan says so with the figure rather than promising a margin.
            let buffers = ranked
                .memory
                .notes
                .iter()
                .find(|note| note.code == ReasonCode::BuffersNotStated)
                .expect("every plan says the buffers are not sized");
            assert!(
                buffers.detail.contains("0.00 GiB for main memory"),
                "{}",
                buffers.detail
            );
        }

        // Nothing that ranked is lost, and what is gained was kept out for memory before.
        let ranked_before: BTreeSet<_> = was.ranked.iter().map(|r| who(&r.candidate)).collect();
        let ranked_now: BTreeSet<_> = is.ranked.iter().map(|r| who(&r.candidate)).collect();
        assert!(ranked_before.is_subset(&ranked_now), "{intent:?}");
        for gained in ranked_now.difference(&ranked_before) {
            let kept_out = was
                .filtered
                .iter()
                .find(|filtered| &who(&filtered.candidate) == gained)
                .expect("every candidate had a verdict");
            assert!(
                kept_out
                    .reasons
                    .iter()
                    .any(|reason| reason.code == ReasonCode::DoesNotFit),
                "{intent:?}: {gained:?}"
            );
        }
    }

    // On this machine the second margin was the difference between holding a file and not: under
    // an intent with no speed floor, something the older release refused for memory now ranks.
    let asked = request(&before, Intent::Balanced, Backend::Cpu);
    let (was, is) = (before.rank(&machine, &asked), after.rank(&machine, &asked));
    assert!(
        is.ranked.len() > was.ranked.len(),
        "{} ranked before and {} now",
        was.ranked.len(),
        is.ranked.len()
    );
}

/// Whether a model's entry states a score for a task.
fn scored_for(article: &fire_types::kb::ArticleMeta, task: &str) -> bool {
    article
        .extra
        .get("quality")
        .and_then(Value::as_array)
        .is_some_and(|rows| {
            rows.iter()
                .any(|row| row["task"] == task && row["score"].is_number())
        })
}

#[test]
fn what_the_entries_suggest_stops_leading_the_moment_quality_is_compared_for_every_candidate() {
    // The published release scores two of its ten models for one task. Leaving only the scored
    // ones in the release — taken out in memory, nothing added — gives a ranking in which every
    // candidate that passes has a score: the state the catalog is growing towards.
    let mut release = Release::real();
    let task = release
        .catalog()
        .entries
        .iter()
        .flat_map(|entry| entry.model.quality.clone())
        .find_map(|row| row.score.and(row.task))
        .expect("the release scores some model for some task");
    release
        .models
        .models
        .retain(|article| scored_for(article, &task));
    assert!(release.models.models.len() >= 2, "two models to order");

    let machine = probed(NVIDIA_SERVER, 40.0);
    let mut asked = request(&release, Intent::Balanced, Backend::Cuda13);
    asked.task = Some(task.clone());
    let order = |ranking: &Ranking| -> Vec<(KbRef, KbRef, KbRef)> {
        ranking.ranked.iter().map(|r| who(&r.candidate)).collect()
    };
    let not_compared = |ranking: &Ranking| {
        ranking
            .problems
            .iter()
            .find(|problem| problem.code == ReasonCode::TermNotCompared)
            .cloned()
    };

    let compared = release.rank(&machine, &asked);
    assert_eq!(not_compared(&compared), None, "{:?}", compared.problems);
    let models: BTreeSet<&KbRef> = compared.ranked.iter().map(|r| &r.candidate.model).collect();
    assert!(models.len() >= 2, "both scored models pass on this machine");
    for ranked in &compared.ranked {
        assert!(ranked.utility.quality.unwrap().compared);
    }
    // The score leads: no candidate stands above one with a higher score.
    for pair in compared.ranked.windows(2) {
        assert!(pair[0].utility.score >= pair[1].utility.score);
    }

    // Take away, in memory, everything the leading model's entry suggests. If the suggestion
    // still led, that model would fall behind every candidate whose entry suggests something.
    let leader = compared.ranked[0].candidate.model.clone();
    for article in &mut release.models.models {
        if article.id == leader.as_str() {
            article.extra.remove("intents_hint");
        }
    }
    let unsuggested = release.rank(&machine, &asked);
    assert_eq!(order(&unsuggested), order(&compared), "the score decided");
    assert_eq!(unsuggested.ranked[0].intent_distance, None);
    assert!(
        unsuggested
            .ranked
            .iter()
            .any(|ranked| ranked.intent_distance.is_some()),
        "another entry does suggest something, and stands lower all the same"
    );

    // Now take the score away from another model, in memory: quality is no longer compared for
    // every candidate, the ranking says so, and the suggestion leads again — the model nobody
    // suggests for anything goes behind every candidate whose entry suggests something.
    for article in &mut release.models.models {
        if article.id != leader.as_str() {
            article.extra.remove("quality");
        }
    }
    let partly = release.rank(&machine, &asked);
    let said = not_compared(&partly).expect("the ranking says quality was not compared");
    assert!(said.detail.contains("leads the order"), "{}", said.detail);
    assert!(partly.ranked[0].intent_distance.is_some());
    assert_ne!(partly.ranked[0].candidate.model, leader);
    let last_suggested = partly
        .ranked
        .iter()
        .filter(|ranked| ranked.intent_distance.is_some())
        .map(|ranked| ranked.rank)
        .max()
        .unwrap();
    let first_unsuggested = partly
        .ranked
        .iter()
        .filter(|ranked| ranked.intent_distance.is_none())
        .map(|ranked| ranked.rank)
        .min()
        .expect("the model without a suggestion still ranks");
    assert!(last_suggested < first_unsuggested);
}

const APPLE_LAPTOP: &str =
    include_str!("../../fire-probe/tests/profiles/apple-silicon-laptop.json");
const SMALL_LAPTOP: &str = include_str!("../../fire-probe/tests/profiles/cpu-only-8gb-laptop.json");

/// `index/policy.json` of a release whose thresholds state a margin for every place a
/// model can sit, memory a card shares with the system included. Like the one above, it is the
/// one index that tells its release from the one before in anything read here.
const POLICY_WITH_EVERY_MARGIN: &str =
    include_str!("../../fire-types/tests/kb/edge-53/index/policy.json");

/// Every candidate that got a memory plan, ranked or kept out, with that plan.
fn planned(ranking: &Ranking) -> Vec<((KbRef, KbRef, KbRef), fire_types::MemoryPlan)> {
    let ranked = ranking
        .ranked
        .iter()
        .map(|ranked| (who(&ranked.candidate), ranked.memory.clone()));
    let kept_out = ranking.filtered.iter().filter_map(|filtered| {
        filtered
            .memory
            .clone()
            .map(|memory| (who(&filtered.candidate), memory))
    });
    ranked.chain(kept_out).collect()
}

#[test]
fn a_release_that_states_the_shared_memory_margin_moves_that_machines_plans_and_no_others() {
    let mut before = Release::real();
    before.policy = serde_json::from_str(POLICY_WITH_THE_PROCESSORS_MARGIN).unwrap();
    let mut after = Release::real();
    after.policy = serde_json::from_str(POLICY_WITH_EVERY_MARGIN).unwrap();

    // The recorded machines that do not plan in shared memory get the same ranking, byte for
    // byte, under every intent: the processor's path, a card's own memory and a split.
    for (recorded, backend) in [
        (THIS_MACHINE, Backend::Cpu),
        (SMALL_LAPTOP, Backend::Cpu),
        (NVIDIA_SERVER, Backend::Cuda13),
    ] {
        let machine = probed(recorded, 20.0);
        for intent in INTENTS {
            let asked = request(&before, intent, backend);
            assert_eq!(
                serde_json::to_string(&before.rank(&machine, &asked)).unwrap(),
                serde_json::to_string(&after.rank(&machine, &asked)).unwrap(),
                "{intent:?}"
            );
        }
    }

    // The recorded machine that does: its card shares the system's memory.
    let machine: MachineProfile = serde_json::from_str(APPLE_LAPTOP).unwrap();
    let usable = fire_kb::summarise(
        after.classes.rules.as_ref().unwrap(),
        &profile_facts(&machine),
    )
    .usable_model_memory_bytes
    .expect("the class rules answer for this machine");

    let mut gained_a_plan = 0;
    for intent in INTENTS {
        let asked = request(&before, intent, Backend::Metal);
        let was = planned(&before.rank(&machine, &asked));
        let is = planned(&after.rank(&machine, &asked));
        assert_ne!(is.len(), 0, "{intent:?}: something fits this machine");

        for (_, plan) in &was {
            let [memory] = plan.devices.as_slice() else {
                panic!("a shared pool is planned in one place");
            };
            assert_eq!(memory.pool, MemoryPool::Unified);
            assert_eq!(memory.budget_bytes, usable);
            assert_ne!(
                memory.headroom_bytes, 0,
                "the older release means its margin"
            );
        }
        for (_, plan) in &is {
            let [memory] = plan.devices.as_slice() else {
                panic!("a shared pool is planned in one place");
            };
            assert_eq!(memory.pool, MemoryPool::Unified);
            // The class and the plan describe one machine: the budget is the class rules'
            // answer, nothing is kept a second time, and nothing is planned beyond it.
            assert_eq!(memory.budget_bytes, usable);
            assert_eq!(memory.headroom_bytes, 0);
            assert!(memory.planned_bytes <= usable, "{intent:?}");
        }

        // Nothing that had a plan loses it, and no plan serves a shorter context than before.
        for (candidate, old) in &was {
            let (_, new) = is
                .iter()
                .find(|(found, _)| found == candidate)
                .unwrap_or_else(|| panic!("{intent:?}: {candidate:?} lost its plan"));
            assert!(
                new.context.unwrap() >= old.context.unwrap(),
                "{intent:?}: {candidate:?}"
            );
        }
        gained_a_plan += is.len() - was.len();
    }
    // On this machine the second margin was the difference between holding a file and not.
    assert_ne!(gained_a_plan, 0, "a file that did not fit before fits now");
}

/// `index/articles.json` of a release whose engine article states its buffers: what the
/// engine holds beyond a model's weights, cache and state. It is the one index that tells that
/// release from the one before in anything read here (see the note beside the file).
const ARTICLES_WITH_BUFFERS: &str =
    include_str!("../../fire-types/tests/kb/edge-53/index/articles.json");

/// The release that states the engine's buffers, and the one just before it.
fn before_and_after_the_buffers() -> (Release, Release) {
    let mut before = Release::real();
    before.policy = serde_json::from_str(POLICY_WITH_EVERY_MARGIN).unwrap();
    let mut after = Release::real();
    after.policy = serde_json::from_str(POLICY_WITH_EVERY_MARGIN).unwrap();
    after.articles = serde_json::from_str(ARTICLES_WITH_BUFFERS).unwrap();
    (before, after)
}

#[test]
fn a_release_whose_engine_states_its_buffers_sets_them_aside_in_every_plan() {
    let (before, after) = before_and_after_the_buffers();

    for (recorded, backend) in [
        (THIS_MACHINE, Backend::Cpu),
        (SMALL_LAPTOP, Backend::Cpu),
        (NVIDIA_SERVER, Backend::Cuda13),
        (APPLE_LAPTOP, Backend::Metal),
    ] {
        let machine = probed(recorded, 20.0);
        for intent in INTENTS {
            let asked = request(&before, intent, backend);
            let (was, is) = (before.rank(&machine, &asked), after.rank(&machine, &asked));
            let (had, has) = (planned(&was), planned(&is));

            for (candidate, plan) in &has {
                let best = &plan.devices[0];
                // The sum the plan sets aside is the sum of the terms it names, and it is part
                // of what is planned, inside the budget less the margin.
                let stated: u64 = plan.buffers.iter().map(|term| term.bytes).sum();
                assert_ne!(plan.buffers.len(), 0, "{candidate:?}");
                assert_eq!(best.buffers_bytes, Some(stated));
                assert_eq!(
                    best.planned_bytes,
                    best.weights_bytes + best.kv_bytes + best.state_bytes + stated
                );
                for device in &plan.devices {
                    assert!(device.planned_bytes + device.headroom_bytes <= device.budget_bytes);
                    assert!(device.buffers_bytes.is_some());
                }
                // Every term names the candidate's own engine.
                for term in &plan.buffers {
                    assert_eq!(term.engine, candidate.2);
                }
                // The plan no longer says the release states none, and says a part is proposed.
                let codes: BTreeSet<ReasonCode> = plan.notes.iter().map(|n| n.code).collect();
                assert!(!codes.contains(&ReasonCode::BuffersNotStated));
                assert!(codes.contains(&ReasonCode::BuffersAreAProposal));

                // It had a plan before, with no buffers, and with no fewer layers on the best
                // device. Where the model sits whole on one device both times, the buffers can
                // only have cost it context. In a split they can cost the card a layer instead,
                // and the context is then whatever the new split holds, which may be more.
                let (_, old) = had
                    .iter()
                    .find(|(found, _)| found == candidate)
                    .unwrap_or_else(|| panic!("{intent:?}: {candidate:?} gained a plan"));
                assert_eq!(old.devices[0].buffers_bytes, None);
                assert_eq!(old.buffers.len(), 0);
                assert!(plan.layers_on_best_device.unwrap() <= old.layers_on_best_device.unwrap());
                if plan.placement == PlacementKind::Full && old.placement == PlacementKind::Full {
                    assert!(
                        plan.context.unwrap() <= old.context.unwrap(),
                        "{intent:?}: {candidate:?}"
                    );
                }
            }
            // Setting memory aside ranks nothing new.
            let ranked_before: BTreeSet<_> = was.ranked.iter().map(|r| who(&r.candidate)).collect();
            let ranked_now: BTreeSet<_> = is.ranked.iter().map(|r| who(&r.candidate)).collect();
            assert!(ranked_now.is_subset(&ranked_before), "{intent:?}");
        }
    }
}

#[test]
fn the_buffers_take_the_room_a_plan_had_filled_with_context() {
    // On this machine the planner fills exactly what the class rules allow. Before the engine
    // stated its buffers a plan could therefore sit a step of context under its budget with
    // nothing set aside; with them every plan leaves that room, and something that fitted by
    // less than the buffers is kept out for memory and says so.
    let (before, after) = before_and_after_the_buffers();
    let machine = probed(THIS_MACHINE, 20.0);
    let asked = request(&before, Intent::Balanced, Backend::Cpu);
    let (was, is) = (before.rank(&machine, &asked), after.rank(&machine, &asked));
    assert_ne!(is.ranked.len(), 0, "something still ranks on this machine");

    let (mut shorter, mut lost) = (0, 0);
    for old in &was.ranked {
        let candidate = who(&old.candidate);
        if let Some(new) = is.ranked.iter().find(|r| who(&r.candidate) == candidate) {
            shorter += usize::from(new.memory.context.unwrap() < old.memory.context.unwrap());
        } else {
            lost += 1;
            let kept_out = is
                .filtered
                .iter()
                .find(|filtered| who(&filtered.candidate) == candidate)
                .expect("every candidate has a verdict");
            let reason = kept_out
                .reasons
                .iter()
                .find(|reason| reason.code == ReasonCode::DoesNotFit)
                .expect("it is kept out for memory");
            assert!(
                reason.detail.contains("the engine's buffers"),
                "{}",
                reason.detail
            );
        }
    }
    assert_ne!(
        shorter + lost,
        0,
        "the buffers cost at least one plan some context, or its place"
    );
}

#[test]
fn an_engine_that_states_no_buffers_plans_as_every_release_before_it() {
    // The newer release with the buffers taken out of its engine articles, in memory: a release
    // from before the field. Its ranking is the older release's, byte for byte, and every plan
    // says that none is stated. The two releases also differ in a guide's wording, which nothing
    // here reads.
    let (before, mut after) = before_and_after_the_buffers();
    let mut taken = 0;
    for article in &mut after.articles.items {
        taken += usize::from(article.meta.extra.remove("buffers").is_some());
    }
    assert_ne!(taken, 0, "the release states buffers for some engine");
    let machine = probed(THIS_MACHINE, 20.0);
    for intent in INTENTS {
        let asked = request(&before, intent, Backend::Cpu);
        let (was, is) = (before.rank(&machine, &asked), after.rank(&machine, &asked));
        assert_eq!(
            serde_json::to_string(&was).unwrap(),
            serde_json::to_string(&is).unwrap(),
            "{intent:?}"
        );
        for (_, plan) in planned(&is) {
            assert!(
                plan.notes
                    .iter()
                    .any(|note| note.code == ReasonCode::BuffersNotStated)
            );
            assert_eq!(plan.buffers.len(), 0);
        }
    }
}

/// The release with one model's entry changed by `change`, given that entry as JSON.
fn with_entry_changed(release: &mut Release, model: &KbRef, change: impl Fn(&mut Value)) {
    let mut models: Value = serde_json::to_value(&release.models).unwrap();
    for entry in models["models"].as_array_mut().unwrap() {
        if entry["id"] == model.as_str() {
            change(entry);
        }
    }
    release.models = serde_json::from_value(models).unwrap();
}

/// Every candidate of the ranking but those of `model`: ranked with their memory and speed, and
/// kept out with their reasons.
fn all_but(ranking: &Ranking, model: &KbRef) -> (Vec<String>, Vec<String>) {
    let ranked = ranking
        .ranked
        .iter()
        .filter(|ranked| &ranked.candidate.model != model)
        .map(|ranked| {
            serde_json::to_string(&(&ranked.candidate, &ranked.memory, &ranked.speed)).unwrap()
        })
        .collect();
    let filtered = ranking
        .filtered
        .iter()
        .filter(|filtered| &filtered.candidate.model != model)
        .map(|filtered| serde_json::to_string(filtered).unwrap())
        .collect();
    (ranked, filtered)
}

/// What the tests of D-F03-63 start from: release 43 ranked on this machine, and a ranked
/// model of it with more than one build, with those builds.
struct OneModel {
    machine: MachineProfile,
    asked: RankRequest,
    before: Ranking,
    model: KbRef,
    builds: Vec<String>,
}

impl OneModel {
    fn new() -> Self {
        let release = Release::real();
        let machine = probed(THIS_MACHINE, 20.0);
        let asked = request(&release, Intent::Balanced, Backend::Cpu);
        let before = release.rank(&machine, &asked);
        let catalogue = release.catalog();
        let builds_of = |model: &KbRef| -> Vec<String> {
            catalogue
                .entries
                .iter()
                .find(|entry| entry.model.id == model.as_str())
                .map(|entry| {
                    entry
                        .artifacts
                        .iter()
                        .map(|file| file.artifact.as_str().to_owned())
                        .collect()
                })
                .unwrap_or_default()
        };
        let model = before
            .ranked
            .iter()
            .map(|ranked| ranked.candidate.model.clone())
            .find(|model| builds_of(model).len() > 1)
            .expect("the release ranks a model with more than one build here");
        let builds = builds_of(&model);
        Self {
            machine,
            asked,
            before,
            model,
            builds,
        }
    }

    /// The catalogue and the ranking of release 43 with the model's entry changed by `change`.
    fn rank_changed(&self, change: impl Fn(&mut Value)) -> (Catalog, Ranking) {
        let mut changed = Release::real();
        with_entry_changed(&mut changed, &self.model, change);
        (changed.catalog(), changed.rank(&self.machine, &self.asked))
    }

    /// The model's candidates, ranked or kept out, by their file.
    fn candidates(&self, ranking: &Ranking) -> BTreeSet<String> {
        ranking
            .ranked
            .iter()
            .map(|ranked| &ranked.candidate)
            .chain(ranking.filtered.iter().map(|filtered| &filtered.candidate))
            .filter(|candidate| candidate.model == self.model)
            .map(|candidate| candidate.artifact.as_str().to_owned())
            .collect()
    }
}

/// What a ranking says with `code`, as a whole.
fn said(ranking: &Ranking, code: ReasonCode) -> Vec<String> {
    ranking
        .problems
        .iter()
        .filter(|problem| problem.code == code)
        .map(|problem| problem.detail.clone())
        .collect()
}

/// Spec F03, D-F03-63 (A-F03-42): a build in a format of a newer schema, a quality row whose
/// basis is a new word and a hint for an intent of a newer schema each cost themselves. The
/// model keeps its other builds, the build is said in the ranking of its slot, the row and the
/// hint are named by the catalogue, and every other candidate is where it was.
#[test]
fn a_build_a_quality_row_or_a_hint_in_a_new_word_costs_itself_and_no_more() {
    let one = OneModel::new();
    // A quality row of the release, as its entries write one, to give the model in a new word.
    let row = Release::real()
        .catalog()
        .entries
        .iter()
        .find_map(|entry| entry.model.quality.first())
        .map(|row| serde_json::to_value(row).unwrap())
        .expect("the release states a quality row");
    let gone = one.builds.last().unwrap().clone();
    let (catalogue, after) = one.rank_changed(|entry| {
        let artifacts = entry["artifacts"].as_array_mut().unwrap();
        artifacts.last_mut().unwrap()["format"] = Value::from("a-format-of-a-newer-schema");
        let mut row = row.clone();
        row["basis"] = Value::from("a-basis-of-a-newer-schema");
        let object = entry.as_object_mut().unwrap();
        for (list, item) in [("quality", row), ("intents_hint", Value::from("quickest"))] {
            object
                .entry(list)
                .or_insert_with(|| serde_json::json!([]))
                .as_array_mut()
                .unwrap()
                .push(item);
        }
    });

    let builds_left: Vec<_> = catalogue
        .problems
        .iter()
        .filter(|problem| problem.code == fire_types::CatalogProblemCode::BuildUnreadable)
        .collect();
    assert_eq!(builds_left.len(), 1, "{:?}", catalogue.problems);
    assert_eq!(builds_left[0].slot, Some(Slot::Text));
    let parts: Vec<&str> = catalogue
        .problems
        .iter()
        .filter(|problem| problem.code == fire_types::CatalogProblemCode::PartUnreadable)
        .map(|problem| problem.detail.as_str())
        .collect();
    assert_eq!(parts.len(), 2, "{parts:?}");
    assert!(
        parts
            .iter()
            .any(|detail| detail.contains("a-basis-of-a-newer-schema")),
        "{parts:?}"
    );
    assert!(
        parts.iter().any(|detail| detail.contains("quickest")),
        "{parts:?}"
    );

    let builds_said = said(&after, ReasonCode::BuildUnreadable);
    assert_eq!(builds_said.len(), 1, "{builds_said:?}");
    assert!(builds_said[0].contains(&gone), "{}", builds_said[0]);
    let mut kept: BTreeSet<String> = one.builds.iter().cloned().collect();
    kept.remove(&gone);
    assert_eq!(one.candidates(&after), kept);
    assert_eq!(
        all_but(&after, &one.model),
        all_but(&one.before, &one.model)
    );
    assert_eq!(
        said(&after, ReasonCode::EntryUnreadable),
        Vec::<String>::new()
    );
}

/// Spec F03, D-F03-63 (A-F03-42): with every build in a format of a newer schema the model is
/// offered with none, each build said; every other candidate is where it was.
#[test]
fn a_model_whose_every_build_is_in_a_new_word_is_offered_with_none_and_says_each() {
    let one = OneModel::new();
    let (_, after) = one.rank_changed(|entry| {
        for file in entry["artifacts"].as_array_mut().unwrap() {
            file["format"] = Value::from("a-format-of-a-newer-schema");
        }
    });
    assert_eq!(
        said(&after, ReasonCode::BuildUnreadable).len(),
        one.builds.len()
    );
    assert_eq!(one.candidates(&after), BTreeSet::new());
    assert_eq!(
        all_but(&after, &one.model),
        all_but(&one.before, &one.model)
    );
}

/// Spec F03, D-F03-63 (A-F03-42): an entry whose own slot is a word of a newer schema is left out
/// whole, and said in the ranking as `ENTRY_UNREADABLE` with the model's id.
#[test]
fn an_entry_whose_own_slot_is_a_new_word_is_said_in_the_ranking() {
    let one = OneModel::new();
    let (catalogue, after) = one.rank_changed(|entry| {
        entry["slot"] = Value::from("a-slot-of-a-newer-schema");
    });
    let left: Vec<_> = catalogue
        .problems
        .iter()
        .filter(|problem| problem.code == fire_types::CatalogProblemCode::EntryUnreadable)
        .collect();
    assert_eq!(left.len(), 1, "{:?}", catalogue.problems);
    assert_eq!(left[0].slot, None, "a slot that does not read names none");
    let entries_said = said(&after, ReasonCode::EntryUnreadable);
    assert_eq!(entries_said.len(), 1, "{entries_said:?}");
    assert!(
        entries_said[0].contains(one.model.as_str()),
        "{}",
        entries_said[0]
    );
    assert_eq!(one.candidates(&after), BTreeSet::new());
}

// ── data that cannot mislead (spec F06, §18.1; F03, D-F03-49) ─────────────────────────────

/// The real release with what the knowledge base's K14 adds, in memory: a card table that holds
/// the recorded server's card, the prior of a card as a fraction of its rated bandwidth first in
/// the table, and the three fill labels. Every figure is a proposal of the test's: nothing here
/// was measured.
fn with_k14(release: &mut Release) {
    release.classes.cards = serde_json::from_value(serde_json::json!([
        { "pci": { "vendor_id": "10de", "device_ids": ["26b5", "26b9"] },
          "name": "A workstation card", "form": "workstation", "rated_bandwidth_gbps": 864,
          "basis": "published", "sources": [] }
    ]))
    .unwrap();
    let fraction = serde_json::from_value(serde_json::json!({
        "id": "prior.card.rated.fraction", "coefficient": "bandwidth_fraction", "pool": "vram",
        "of": "summary.best_device_rated_bandwidth_gbps",
        "when": { "all": [
            { "fact": "summary.best_device_rule", "eq": "discrete" },
            { "fact": "summary.best_device_rated_bandwidth_gbps", "exists": true },
            { "fact": "power.form_factor", "ne": "laptop" }
        ] },
        "value": 0.73, "low": 0.64, "high": 0.80, "spread": "p10-p90", "rows": 12,
        "basis": "derived", "derived": "2026-11-19",
        "source_refs": [{ "kind": "open-community-data", "ref": "prior.card.rated.fraction", "read": "2026-11-19" }]
    }))
    .unwrap();
    release.results.priors.insert(0, fraction);
    release.policy.thresholds.as_mut().unwrap().insert(
        "fill_labels".to_owned(),
        serde_json::json!([
            { "id": "room", "below": 0.70 },
            { "id": "snug", "below": 0.90 },
            { "id": "tight" }
        ]),
    );
}

/// A-F03-33 through the estimator: the card's row states its rated bandwidth, and the prior that
/// is a fraction of it is the one the speed rests on, named with what it rests on.
#[test]
fn a_card_the_table_holds_is_estimated_from_its_rated_bandwidth() {
    let mut release = Release::real();
    with_k14(&mut release);
    let machine = probed(NVIDIA_SERVER, 40.0);
    let ranking = release.rank(
        &machine,
        &request(&release, Intent::Balanced, Backend::Cuda13),
    );
    assert_ne!(ranking.ranked.len(), 0);
    let mut on_the_card = 0;
    for ranked in &ranking.ranked {
        let speed = ranked.speed.as_ref().unwrap();
        for basis in speed
            .basis
            .iter()
            .filter(|basis| basis.pool == MemoryPool::Vram)
        {
            on_the_card += 1;
            assert_eq!(basis.prior, "prior.card.rated.fraction");
            assert_eq!(
                basis.of.as_deref(),
                Some("summary.best_device_rated_bandwidth_gbps")
            );
            assert_eq!(basis.bandwidth_gbps, Some(864.0));
            assert_eq!(basis.rests_on.len(), 1);
            assert_eq!(basis.rests_on[0].kind, "open-community-data");
            assert_eq!(basis.rests_on[0].rows, 12);
        }
    }
    assert_ne!(on_the_card, 0);

    // Without the table the fact is not there, the row does not apply, and the groups by
    // memory size answer as they did.
    let mut without = Release::real();
    with_k14(&mut without);
    without.classes.cards.clear();
    let before = without.rank(
        &machine,
        &request(&without, Intent::Balanced, Backend::Cuda13),
    );
    let as_it_was = Release::real().rank(
        &machine,
        &request(&Release::real(), Intent::Balanced, Backend::Cuda13),
    );
    let priors = |ranking: &Ranking| -> Vec<String> {
        ranking
            .ranked
            .iter()
            .flat_map(|ranked| ranked.speed.iter().flat_map(|speed| speed.basis.iter()))
            .map(|basis| basis.prior.clone())
            .collect()
    };
    assert_eq!(priors(&before), priors(&as_it_was));
    assert!(
        priors(&before)
            .iter()
            .all(|prior| prior != "prior.card.rated.fraction")
    );
}

/// A-F06-55's second half (D-F06-94): every device of every plan carries its share, and the
/// label of a policy that states them; none with a policy that does not.
#[test]
fn every_device_of_a_plan_says_how_full_it_is_by_the_release_s_words() {
    let mut labelled = Release::real();
    with_k14(&mut labelled);
    let plain = Release::real();
    let thresholds =
        fire_types::kb::ThresholdsPolicy::from_open(labelled.policy.thresholds.as_ref().unwrap())
            .unwrap();
    let mut seen = BTreeSet::new();
    for (recorded, backend, gbps) in [
        (THIS_MACHINE, Backend::Cpu, 20.0),
        (NVIDIA_SERVER, Backend::Cuda13, 40.0),
    ] {
        let machine = probed(recorded, gbps);
        for intent in INTENTS {
            let with = labelled.rank(&machine, &request(&labelled, intent, backend));
            for (_, plan) in planned(&with) {
                for device in &plan.devices {
                    let fill = device.fill.as_ref().unwrap();
                    #[allow(clippy::cast_precision_loss)]
                    let share = device.held_bytes() as f64 / device.usable_bytes() as f64;
                    assert!((fill.share - share).abs() < 1e-12);
                    assert!((0.0..=1.0).contains(&fill.share), "{}", fill.share);
                    assert_eq!(fill.label.as_deref(), thresholds.fill_label(share));
                    seen.insert(fill.label.clone().unwrap());
                }
            }
            let without = plain.rank(&machine, &request(&plain, intent, backend));
            for (_, plan) in planned(&without) {
                for device in &plan.devices {
                    let fill = device.fill.as_ref().unwrap();
                    assert_eq!(
                        fill.label, None,
                        "a release with no labels gives a share alone"
                    );
                }
            }
        }
    }
    assert!(
        seen.len() >= 2,
        "the plans of a real catalog fill devices in more than one way: {seen:?}"
    );
}

/// A-F06-56 (D-F06-95): on a machine whose best device is a card, a candidate whose build runs
/// on the processor is placed in system memory with the processor's prior and margin, and says
/// so; one whose build is the card's is placed as before.
#[test]
fn a_build_that_runs_on_the_processor_is_planned_in_system_memory_beside_a_card() {
    let release = Release::real();
    let machine = probed(NVIDIA_SERVER, 40.0);

    let on_the_card = release.rank(
        &machine,
        &request(&release, Intent::Balanced, Backend::Cuda13),
    );
    let card_plans = planned(&on_the_card);
    assert!(
        card_plans
            .iter()
            .all(|(_, plan)| plan.devices[0].pool == MemoryPool::Vram),
        "the card's build is placed on the card first"
    );

    let on_the_processor =
        release.rank(&machine, &request(&release, Intent::Balanced, Backend::Cpu));
    assert_ne!(on_the_processor.ranked.len(), 0);
    let plans = planned(&on_the_processor);
    assert_ne!(plans.len(), 0);
    for (who, plan) in &plans {
        assert_eq!(plan.placement, PlacementKind::Full, "{who:?}");
        assert_eq!(plan.devices.len(), 1, "{who:?}");
        assert_eq!(plan.devices[0].device, fire_types::RAM_DEVICE, "{who:?}");
        assert_eq!(plan.devices[0].pool, MemoryPool::Ram, "{who:?}");
    }
    for ranked in &on_the_processor.ranked {
        let speed = ranked.speed.as_ref().unwrap();
        assert!(
            speed
                .basis
                .iter()
                .all(|basis| basis.pool == MemoryPool::Ram)
        );
        assert_eq!(speed.basis[0].prior, "prior.ram-cpu.fraction");
        assert_eq!(ranked.notes[0].code, ReasonCode::RunsOnProcessor);
        assert!(ranked.notes[0].detail.contains("runs on the processor"));
    }

    // The processor's margin, as the processor's own path plans it: the same plan a person
    // pinning the processor gets.
    let catalog = release.catalog();
    let facts = profile_facts(&machine);
    let pinned = Inputs::from_parts(
        &catalog,
        release.classes.rules.as_ref(),
        &release.policy,
        &release.results,
        &release.articles.items,
        &facts,
    )
    .with_device(Some("cpu".to_owned()));
    let pinned = rank(&pinned, &request(&release, Intent::Balanced, Backend::Cpu));
    assert_eq!(planned(&pinned), plans);
}
