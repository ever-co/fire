// SPDX-License-Identifier: Apache-2.0
//! A calibration of this machine (spec F06, D-F06-30, D-F06-31, D-F06-37), over the same real
//! release and recorded machines the ranking's own tests use.
//!
//! The first test is the promise that a calibration is an input and nothing else: without one,
//! every ranking of these fixtures is byte for byte what it was before calibration existed.
//! The figures it holds were taken from the estimator before this crate read a calibration at
//! all.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::unreadable_literal)]

use fire_estimate::{Inputs, rank};
use fire_kb::profile_facts;
use fire_store::catalog;
use fire_types::calibration::{
    BufferCalibration, BufferObservation, Calibration, SpeedCalibration, SpeedObservation,
};
use fire_types::kb::{
    ArticlesIndex, ArtifactsIndex, Backend, BufferBasis, ClassesIndex, ModelsIndex, PolicyIndex,
    ResultsIndex, Slot,
};
use fire_types::{
    Catalog, EvidenceLevel, Intent, KbRef, MachineProfile, RankRequest, Ranking, ReasonCode,
};

const MODELS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/models.json");
const ARTIFACTS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/artifacts.json");
const CLASSES: &str = include_str!("../../fire-types/tests/kb/edge-43/index/classes.json");
const POLICY: &str = include_str!("../../fire-types/tests/kb/edge-43/index/policy.json");
const RESULTS: &str = include_str!("../../fire-types/tests/kb/edge-43/index/results.json");
const ARTICLES: &str = include_str!("../../fire-types/tests/kb/edge-43/index/articles.json");
/// A release whose engine states its buffers, one of them a proposal.
const ARTICLES_WITH_BUFFERS: &str =
    include_str!("../../fire-types/tests/kb/edge-53/index/articles.json");

const THIS_MACHINE: &str = include_str!("../../fire-probe/tests/profiles/this-machine.json");
const NVIDIA_SERVER: &str =
    include_str!("../../fire-probe/tests/profiles/linux-nvidia-server.json");
const LAPTOP: &str = include_str!("../../fire-probe/tests/profiles/cpu-only-8gb-laptop.json");

const INTENTS: [Intent; 5] = [
    Intent::Fastest,
    Intent::Faster,
    Intent::Balanced,
    Intent::Smarter,
    Intent::Smartest,
];

struct Release {
    models: ModelsIndex,
    artifacts: ArtifactsIndex,
    classes: ClassesIndex,
    policy: PolicyIndex,
    results: ResultsIndex,
    articles: ArticlesIndex,
}

impl Release {
    fn real(articles: &str) -> Self {
        Self {
            models: serde_json::from_str(MODELS).unwrap(),
            artifacts: serde_json::from_str(ARTIFACTS).unwrap(),
            classes: serde_json::from_str(CLASSES).unwrap(),
            policy: serde_json::from_str(POLICY).unwrap(),
            results: serde_json::from_str(RESULTS).unwrap(),
            articles: serde_json::from_str(articles).unwrap(),
        }
    }

    fn catalog(&self) -> Catalog {
        catalog(&self.models, &self.artifacts.items)
    }
}

fn probed(text: &str, measured_gbps: f64) -> MachineProfile {
    let mut profile: MachineProfile = serde_json::from_str(text).unwrap();
    profile.memory.measured_bandwidth_gbps = Some(measured_gbps);
    profile
}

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

/// Every ranking of the fixtures, as the bytes a plan would keep, with `prepare` applied to
/// the inputs first.
fn every_ranking(prepare: &dyn Fn(Inputs<'_>) -> Inputs<'_>) -> Vec<(String, Vec<u8>)> {
    let mut found = Vec::new();
    for (name, articles) in [("edge-43", ARTICLES), ("edge-53", ARTICLES_WITH_BUFFERS)] {
        let release = Release::real(articles);
        let catalog = release.catalog();
        for (machine, profile, backend) in [
            ("this-machine", probed(THIS_MACHINE, 20.0), Backend::Cpu),
            ("laptop", probed(LAPTOP, 30.0), Backend::Cpu),
            ("server", probed(NVIDIA_SERVER, 200.0), Backend::Cuda12),
        ] {
            let facts = profile_facts(&profile);
            for intent in INTENTS {
                let inputs = prepare(Inputs::from_parts(
                    &catalog,
                    release.classes.rules.as_ref(),
                    &release.policy,
                    &release.results,
                    &release.articles.items,
                    &facts,
                ));
                let ranking: Ranking = rank(&inputs, &request(&release, intent, backend));
                found.push((
                    format!("{name}/{machine}/{intent:?}"),
                    without_added(&serde_json::to_string(&ranking).unwrap()).into_bytes(),
                ));
            }
        }
    }
    found
}

/// `text` without the fields a speed's basis and a plan's device gained after the hashes below
/// were taken: the prompt row that applies, which a benchmark's row names (spec F18, D-F18-45),
/// and how full the device is (spec F06, D-F06-94). They state a lookup and a share of figures
/// already there, and change no figure, so a ranking is compared without them — cut out of the
/// text, so that everything else stays in the order it is written in.
fn without_added(text: &str) -> String {
    let mut out = text.to_owned();
    for (key, ends_after) in [
        (",\"pp_prior\":\"", Some('"')),
        (",\"pp_reference_params_b\":", None),
        // An object of figures and a word, with no object inside it.
        (",\"fill\":{", Some('}')),
    ] {
        while let Some(at) = out.find(key) {
            let rest = &out[at + key.len()..];
            let length = match ends_after {
                Some(end) => rest.find(end).map_or(rest.len(), |found| found + 1),
                None => rest.find([',', '}']).unwrap_or(rest.len()),
            };
            out.replace_range(at..at + key.len() + length, "");
        }
    }
    out
}

/// A 64-bit FNV-1a of `bytes`: enough to say two byte strings are the same, written here so
/// that the test needs nothing else.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3)
    })
}

/// What every ranking of the fixtures was before the estimator read a calibration: the
/// FNV-1a of its bytes.
const BEFORE: [(&str, u64); 30] = [
    ("edge-43/this-machine/Fastest", 0x5cee4690ce48aa34),
    ("edge-43/this-machine/Faster", 0xdc6220117d88190d),
    ("edge-43/this-machine/Balanced", 0x04b861a886b9367f),
    ("edge-43/this-machine/Smarter", 0xeb51f554faa78a17),
    ("edge-43/this-machine/Smartest", 0xeeec3b9340aec7a6),
    ("edge-43/laptop/Fastest", 0x85509db7c879f11e),
    ("edge-43/laptop/Faster", 0xc245fa647fe46d8f),
    ("edge-43/laptop/Balanced", 0x1b2bd3fa8e175a38),
    ("edge-43/laptop/Smarter", 0xe545fa5da560d771),
    ("edge-43/laptop/Smartest", 0xbcd3d9dc962dc42c),
    ("edge-43/server/Fastest", 0x3ee0c6368771b368),
    ("edge-43/server/Faster", 0xe565cf202f818018),
    ("edge-43/server/Balanced", 0x12c6dc1d5b28dc21),
    ("edge-43/server/Smarter", 0x33f99fd3e90cc37e),
    ("edge-43/server/Smartest", 0x766d1d7b17a51b35),
    ("edge-53/this-machine/Fastest", 0x117dc9247a2743a3),
    ("edge-53/this-machine/Faster", 0xfc86653fef26311e),
    ("edge-53/this-machine/Balanced", 0x417215ed20e4929b),
    ("edge-53/this-machine/Smarter", 0xae83d62d3ee4cda8),
    ("edge-53/this-machine/Smartest", 0x9aa53e4ee847387c),
    ("edge-53/laptop/Fastest", 0x5df05e397679d945),
    ("edge-53/laptop/Faster", 0x8e31aee6f76ab16b),
    ("edge-53/laptop/Balanced", 0x084d5f66a09ac5d3),
    ("edge-53/laptop/Smarter", 0xde398e1df8f77cca),
    ("edge-53/laptop/Smartest", 0x84cd86c262810981),
    ("edge-53/server/Fastest", 0x0cbfa53c6d7007c9),
    ("edge-53/server/Faster", 0x533b041a66b8e92e),
    ("edge-53/server/Balanced", 0x158ef2164d13ed52),
    ("edge-53/server/Smarter", 0x0199a55b4319fccb),
    ("edge-53/server/Smartest", 0x3183739f67130ea7),
];

#[test]
fn without_a_calibration_every_ranking_is_byte_for_byte_what_it_was() {
    let expect = |rankings: Vec<(String, Vec<u8>)>, what: &str| {
        assert_eq!(rankings.len(), BEFORE.len());
        for ((name, bytes), (was_name, was)) in rankings.iter().zip(BEFORE) {
            assert_eq!(name, was_name);
            assert_eq!(fnv(bytes), was, "{what}: {name} is not what it was");
        }
    };
    // No calibration.
    expect(every_ranking(&|inputs| inputs), "none");
    // A calibration with nothing in it.
    expect(
        every_ranking(&|inputs| inputs.with_calibration(Calibration::new("a-machine"))),
        "an empty calibration",
    );
    // A calibration of engines and devices nothing here is planned on.
    expect(
        every_ranking(&|inputs| inputs.with_calibration(elsewhere())),
        "a calibration of something else",
    );
    // And the rankings are not empty: there was something to keep the same.
    let ranked: usize = every_ranking(&|inputs| inputs)
        .iter()
        .map(|(_, bytes)| {
            serde_json::from_slice::<Ranking>(bytes)
                .unwrap()
                .ranked
                .len()
        })
        .sum();
    assert!(ranked > 30, "{ranked}");
}

/// A calibration whose entries name an engine and devices none of the fixtures plans on.
fn elsewhere() -> Calibration {
    let mut calibration = Calibration::new("a-machine");
    calibration.speeds.push(SpeedCalibration {
        engine: KbRef::from("engine.nowhere"),
        backend: Some(Backend::Cpu),
        devices: vec!["ram".to_owned()],
        ratio: 3.0,
        observations: vec![SpeedObservation {
            record_id: "rec_one".to_owned(),
            measured_tps: 7.5,
            prior_tps: 2.5,
        }],
        metric: None,
    });
    calibration.buffers.push(BufferCalibration {
        engine: KbRef::from("engine.nowhere"),
        backend: Some(Backend::Cpu),
        bytes: 1 << 30,
        observations: vec![BufferObservation {
            record_id: "rec_one".to_owned(),
            bytes: 1 << 30,
            source: "a counter".to_owned(),
        }],
    });
    calibration
}

/// The ranking of one machine and intent, with `prepare` applied to the inputs.
fn one(
    articles: &str,
    profile: &MachineProfile,
    backend: Backend,
    prepare: &dyn Fn(Inputs<'_>) -> Inputs<'_>,
) -> Ranking {
    let release = Release::real(articles);
    let catalog = release.catalog();
    let facts = profile_facts(profile);
    let inputs = prepare(Inputs::from_parts(
        &catalog,
        release.classes.rules.as_ref(),
        &release.policy,
        &release.results,
        &release.articles.items,
        &facts,
    ));
    rank(&inputs, &request(&release, Intent::Fastest, backend))
}

#[test]
#[allow(clippy::too_many_lines)]
fn a_calibrated_speed_is_the_measured_figure_at_the_calibrated_level() {
    let machine = probed(THIS_MACHINE, 20.0);
    let before = one(ARTICLES, &machine, Backend::Cpu, &|inputs| inputs);
    let first = &before.ranked[0];
    assert_eq!(first.speed.as_ref().unwrap().level, EvidenceLevel::Prior);
    // As on the machine the first path was run on: the plan said about 2.5 tokens a second,
    // and the benchmark measured about 8.8. Here the plan's own figure stands for the 2.5.
    let prior = first.speed.as_ref().unwrap().tg_tps.mid;
    let measured = prior * 8.8 / 2.5;
    let devices: Vec<String> = first
        .speed
        .as_ref()
        .unwrap()
        .basis
        .iter()
        .map(|b| b.device.clone())
        .collect();
    let mut calibration = Calibration::new("a-machine");
    calibration.speeds.push(SpeedCalibration {
        engine: first.candidate.engine.clone(),
        backend: first.candidate.backend,
        devices,
        ratio: measured / prior,
        observations: vec![SpeedObservation {
            record_id: "rec_first".to_owned(),
            measured_tps: measured,
            prior_tps: prior,
        }],
        metric: None,
    });

    let after = one(ARTICLES, &machine, Backend::Cpu, &|inputs| {
        inputs.with_calibration(calibration.clone())
    });
    let same = after
        .ranked
        .iter()
        .find(|ranked| ranked.candidate == first.candidate)
        .expect("still ranked");
    assert_eq!(
        same.speed.as_ref().unwrap().level,
        EvidenceLevel::Calibrated
    );
    assert!(
        (same.speed.as_ref().unwrap().tg_tps.mid - measured).abs() < 1e-9,
        "{}",
        same.speed.as_ref().unwrap().tg_tps.mid
    );
    // Each end of the range is moved by the same ratio.
    let ratio = measured / prior;
    assert!(
        (same.speed.as_ref().unwrap().tg_tps.low
            - first.speed.as_ref().unwrap().tg_tps.low * ratio)
            .abs()
            < 1e-9
    );
    assert!(
        (same.speed.as_ref().unwrap().tg_tps.high
            - first.speed.as_ref().unwrap().tg_tps.high * ratio)
            .abs()
            < 1e-9
    );
    let note = same
        .notes
        .iter()
        .find(|note| note.code == ReasonCode::SpeedCalibrated)
        .expect("the estimate says it was calibrated");
    assert!(
        note.detail.contains("over 1 recorded benchmark(s)"),
        "{}",
        note.detail
    );
    // The basis it rests on is still stated: the prior row is not hidden by the ratio.
    assert_eq!(
        same.speed.as_ref().unwrap().basis,
        first.speed.as_ref().unwrap().basis
    );

    // Every candidate on that engine and those devices moves with it, and only those.
    for ranked in &after.ranked {
        let was = before
            .ranked
            .iter()
            .find(|old| old.candidate == ranked.candidate);
        let Some(was) = was else { continue };
        let calibrated = ranked.speed.as_ref().unwrap().level == EvidenceLevel::Calibrated;
        assert_eq!(
            calibrated,
            ranked.candidate.engine == first.candidate.engine
                && ranked.candidate.backend == first.candidate.backend
                && ranked
                    .speed
                    .as_ref()
                    .unwrap()
                    .basis
                    .iter()
                    .map(|b| &b.device)
                    .eq(first
                        .speed
                        .as_ref()
                        .unwrap()
                        .basis
                        .iter()
                        .map(|b| &b.device)),
            "{:?}",
            ranked.candidate
        );
        if !calibrated {
            assert_eq!(ranked.speed, was.speed);
        }
    }
}

#[test]
fn observed_buffers_replace_the_proposal_and_the_plan_says_so() {
    let machine = probed(THIS_MACHINE, 20.0);
    let before = one(ARTICLES_WITH_BUFFERS, &machine, Backend::Cpu, &|inputs| {
        inputs
    });
    let first = &before.ranked[0];
    let proposed: u64 = first
        .memory
        .buffers
        .iter()
        .filter(|term| term.basis == BufferBasis::Proposal)
        .map(|term| term.bytes)
        .sum();
    assert!(
        proposed > 0,
        "the fixture's engine proposes part of its buffers"
    );
    let noted = |ranked: &fire_types::RankedCandidate, code| {
        ranked.memory.notes.iter().any(|note| note.code == code)
    };
    assert!(noted(first, ReasonCode::BuffersAreAProposal));

    // Observed on this machine: less than the proposal.
    let observed = proposed / 4;
    let mut calibration = Calibration::new("a-machine");
    calibration.buffers.push(BufferCalibration {
        engine: first.candidate.engine.clone(),
        backend: first.candidate.backend,
        bytes: observed,
        observations: vec![BufferObservation {
            record_id: "rec_first".to_owned(),
            bytes: observed,
            source: "a counter".to_owned(),
        }],
    });
    let after = one(ARTICLES_WITH_BUFFERS, &machine, Backend::Cpu, &|inputs| {
        inputs.with_calibration(calibration.clone())
    });
    let same = after
        .ranked
        .iter()
        .find(|ranked| ranked.candidate == first.candidate)
        .expect("still ranked");
    // The proposal is gone, the observed figure is in its place as a measured term, and what
    // the knowledge base published stays as it was.
    assert!(
        same.memory
            .buffers
            .iter()
            .all(|term| term.basis != BufferBasis::Proposal)
    );
    let term = same
        .memory
        .buffers
        .iter()
        .find(|term| term.term == "observed")
        .expect("the observed term");
    assert_eq!((term.bytes, term.basis), (observed, BufferBasis::Measured));
    let published: Vec<_> = first
        .memory
        .buffers
        .iter()
        .filter(|term| term.basis != BufferBasis::Proposal)
        .collect();
    for kept in &published {
        assert!(same.memory.buffers.contains(kept), "{kept:?}");
    }
    assert!(!noted(same, ReasonCode::BuffersAreAProposal));
    // Less set aside: never less context for it.
    assert!(same.memory.context.unwrap() >= first.memory.context.unwrap());
    assert_eq!(
        same.memory.devices[0].buffers_bytes,
        Some(observed + published.iter().map(|term| term.bytes).sum::<u64>())
    );
}
