// SPDX-License-Identifier: Apache-2.0
//! Quality for the task, the workload's floor and the offload margin (spec F06 §13, A-F06-26 …
//! A-F06-32; spec F09 D-F09-81, A-F09-45).
//!
//! The release is `edge` 94, the first whose every model states a quality score per task. The
//! keys of the knowledge base's K05 — the workloads, the quality block, the three keys of an
//! intent, and a basis on each quality row — are added to it **in memory**, as K05 states them,
//! and every test says which it changed. Nothing below names a model, an engine or a
//! quantisation: what a test needs ("a model with a score", "a file kept in system memory") it
//! finds in the data, and it asserts that it found it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use fire_agent::Site;
use fire_agent::validate::Constraints;
use fire_kb::Release;
use fire_kb::test_support::BundleBuilder;
use fire_types::kb::{BundleManifest, Slot};
use fire_types::{Intent, MachineProfile, PlacementKind, Ranking, ReasonCode};
use serde_json::{Value, json};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// Every string under `value` that names a file of the bundle.
fn bundle_files(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) if text.starts_with("files/") => out.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| bundle_files(item, out)),
        Value::Object(fields) => fields.values().for_each(|item| bundle_files(item, out)),
        _ => {}
    }
}

type Files = BTreeMap<String, Vec<u8>>;

/// The indices of `edge` 94, with a stand-in for every file of the bundle they name.
fn edge_94() -> Files {
    let dir = root().join("crates/fire-types/tests/kb/edge-94/index");
    let mut files = BTreeMap::new();
    let mut named = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|kind| kind == "json") {
            let bytes = std::fs::read(&path).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            bundle_files(&serde_json::from_slice(&bytes).unwrap(), &mut named);
            files.insert(format!("index/{name}"), bytes);
        }
    }
    for path in named {
        files.insert(path, b"{}".to_vec());
    }
    files
}

fn release_of(files: &Files) -> Arc<Release> {
    let bundle = BundleBuilder::new().build();
    let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    Release::load(manifest, bundle.manifest_sha256, files).unwrap()
}

/// Changes one index of the release, as JSON.
fn edit(files: &mut Files, index: &str, change: impl FnOnce(&mut Value)) {
    let name = format!("index/{index}.json");
    let mut document: Value = serde_json::from_slice(&files[&name]).unwrap();
    change(&mut document);
    files.insert(name, serde_json::to_vec(&document).unwrap());
}

/// The intents policy's keys of K05, as it states them.
fn with_k05(files: &mut Files) {
    edit(files, "policy", |policy| {
        let intents = &mut policy["intents"];
        intents["workloads"] = json!([
            { "id": "chat", "task": "chat", "default": true },
            { "id": "coding", "task": "coding", "min_context": 65536, "sequences": 2,
              "requires_tools": true },
            { "id": "agent", "task": "chat", "min_context": 65536, "sequences": 2,
              "requires_tools": true },
        ]);
        intents["quality"] = json!({
            "metrics": { "chat": "gpqa_diamond", "coding": "livecodebench_v6" },
            "basis_factors": { "publisher": 1.0, "measured": 1.0, "third_party": 0.95 },
            "retention_metrics": ["published_score_retention"],
        });
        for intent in intents["intents"].as_array_mut().unwrap() {
            match intent["id"].as_str().unwrap() {
                "smartest" => {
                    intent["quality_by_task"] = Value::Bool(true);
                    intent["speed_cap_tps"] = json!(15);
                    intent["offload_margin"] = json!(3);
                }
                "fastest" => intent["offload_never_first"] = Value::Bool(true),
                _ => {}
            }
        }
    });
    // Every task row is the publisher's, as K05 marks all but a few.
    each_model(files, |model| {
        for row in model["quality"].as_array_mut().into_iter().flatten() {
            if row.get("task").is_some() {
                row["basis"] = Value::from("publisher");
            }
        }
    });
}

fn each_model(files: &mut Files, mut change: impl FnMut(&mut Value)) {
    edit(files, "models", |models| {
        for model in models["models"].as_array_mut().unwrap() {
            change(model);
        }
    });
}

/// Every recorded or written machine profile of the repository, by a name of its own.
fn profiles() -> Vec<(String, MachineProfile)> {
    let mut found = Vec::new();
    for (prefix, dir) in [
        ("probe", "crates/fire-probe/tests/profiles"),
        ("eval", "crates/fire-eval/fixtures/eval/profiles"),
    ] {
        for entry in std::fs::read_dir(root().join(dir)).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let json = path.extension().is_some_and(|kind| kind == "json");
            if !json || name.contains(".derived.") {
                continue;
            }
            let profile: MachineProfile =
                serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
            found.push((format!("{prefix}/{name}"), profile));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

fn ranking(
    release: &Release,
    profile: &MachineProfile,
    intent: Intent,
    workload: Option<&str>,
) -> Ranking {
    let constraints = Constraints {
        workload: workload.map(str::to_owned),
        ..Constraints::default()
    };
    Site::new(release, profile).ranking(intent, Slot::Text, &constraints)
}

fn has_note(ranking: &Ranking, at: usize, code: ReasonCode) -> bool {
    ranking.ranked[at]
        .notes
        .iter()
        .any(|note| note.code == code)
}

/// A-F06-26, A-F06-27: under `smartest` the candidates with a score for the task come first, by
/// the score, and the value is the score taken at its basis.
#[test]
fn smartest_ranks_by_the_quality_for_the_workloads_task() {
    let mut files = edge_94();
    with_k05(&mut files);
    let release = release_of(&files);

    let mut judged = 0;
    for (name, profile) in profiles() {
        let ranking = ranking(&release, &profile, Intent::Smartest, None);
        assert_eq!(ranking.workload.as_deref(), Some("chat"), "{name}");
        assert_eq!(ranking.task.as_deref(), Some("chat"), "{name}");
        assert!(
            ranking
                .problems
                .iter()
                .all(|problem| problem.code != ReasonCode::TermNotCompared),
            "{name}: the term is compared, so the stand-in is not in force"
        );
        // Every model has a chat score on the policy's metric, so every candidate is scored, and
        // the order is the score's, highest first — except where the offload margin moved one.
        for (at, ranked) in ranking.ranked.iter().enumerate() {
            let reading = ranked.quality.as_ref().unwrap();
            assert_eq!(reading.metric.as_deref(), Some("gpqa_diamond"), "{name}");
            let expected = reading.score.unwrap()
                * reading.factor.unwrap_or(1.0)
                * reading.retention.unwrap_or(1.0);
            assert!((reading.value.unwrap() - expected).abs() < 1e-9, "{name}");
            assert_eq!(
                ranked.utility.quality.unwrap().value,
                reading.value.unwrap()
            );
            assert!(ranked.why.contains("quality for `chat`"), "{name}");
            if at > 0 && !has_note(&ranking, at - 1, ReasonCode::OffloadDeferred) {
                let before = ranking.ranked[at - 1].utility.score.unwrap();
                let here = ranked.utility.score.unwrap();
                assert!(
                    before >= here || has_note(&ranking, at, ReasonCode::OffloadDeferred),
                    "{name}: rank {} scores {here} above rank {} at {before}",
                    at + 1,
                    at
                );
            }
        }
        judged += usize::from(ranking.ranked.len() >= 2);
    }
    assert!(
        judged >= 3,
        "only {judged} profiles rank two or more under smartest"
    );
}

/// A-F06-26: a third party's score is taken at the policy's factor, and ranks where that puts it.
#[test]
fn a_third_partys_score_is_taken_at_its_factor() {
    let mut files = edge_94();
    with_k05(&mut files);
    let mut marked = 0;
    each_model(&mut files, |model| {
        if marked == 0 {
            for row in model["quality"].as_array_mut().into_iter().flatten() {
                if row["task"] == "chat" && row["metric"] == "gpqa_diamond" {
                    row["basis"] = Value::from("third_party");
                    marked += 1;
                }
            }
        }
    });
    assert_eq!(marked, 1);
    let release = release_of(&files);
    let mut seen = 0;
    for (name, profile) in profiles() {
        let ranking = ranking(&release, &profile, Intent::Smartest, None);
        for ranked in &ranking.ranked {
            let reading = ranked.quality.as_ref().unwrap();
            if reading.basis == Some(fire_types::kb::QualityBasis::ThirdParty) {
                assert_eq!(reading.factor, Some(0.95), "{name}");
                let value = reading.value.unwrap();
                assert!(
                    (value - reading.score.unwrap() * 0.95 * reading.retention.unwrap_or(1.0))
                        .abs()
                        < 1e-9
                );
                assert!(
                    ranked.why.contains("`third_party` score taken at 0.95"),
                    "{}",
                    ranked.why
                );
                seen += 1;
            }
        }
    }
    assert!(seen > 0, "the marked model is ranked somewhere");
}

/// A-F06-27: a model with no score for the task ranks after every one with one, and says so.
#[test]
fn a_model_without_a_score_for_the_task_ranks_last_and_says_so() {
    let mut files = edge_94();
    with_k05(&mut files);
    let mut dropped = String::new();
    each_model(&mut files, |model| {
        if dropped.is_empty() && model["size_class"] == "tiny" {
            dropped = model["id"].as_str().unwrap().to_owned();
            model["quality"]
                .as_array_mut()
                .unwrap()
                .retain(|row| row["task"] != "chat");
        }
    });
    assert!(!dropped.is_empty(), "the catalogue has a tiny model");
    let release = release_of(&files);
    let mut seen = 0;
    for (name, profile) in profiles() {
        let ranking = ranking(&release, &profile, Intent::Smartest, None);
        // Where the tiny model is the only one that passes, no candidate has a score, and the
        // ranking is D-F06-46a's: that case has a test of its own.
        if ranking.ranked.iter().all(|ranked| ranked.quality.is_none()) {
            continue;
        }
        let unscored: Vec<usize> = ranking
            .ranked
            .iter()
            .enumerate()
            .filter(|(_, ranked)| ranked.quality.as_ref().unwrap().value.is_none())
            .map(|(at, _)| at)
            .collect();
        for at in &unscored {
            assert_eq!(ranking.ranked[*at].candidate.model.as_str(), dropped);
            assert!(has_note(
                &ranking,
                *at,
                ReasonCode::QualityUnknownRankedLast
            ));
            assert!(
                ranking.ranked[*at..].iter().all(|ranked| ranked
                    .quality
                    .as_ref()
                    .unwrap()
                    .value
                    .is_none()),
                "{name}: nothing scored after an unscored candidate"
            );
            seen += 1;
        }
    }
    assert!(seen > 0, "the tiny model is ranked on some machine");
}

/// A-F06-28: a build's retention multiplies the score; `null` leaves it.
#[test]
fn a_builds_retention_multiplies_the_score_and_null_leaves_it() {
    let mut files = edge_94();
    with_k05(&mut files);
    let release = release_of(&files);
    let (mut stated, mut unknown) = (0, 0);
    for (_, profile) in profiles() {
        for ranked in ranking(&release, &profile, Intent::Smartest, None).ranked {
            let reading = ranked.quality.unwrap();
            if let Some(retention) = reading.retention {
                stated += 1;
                assert!(
                    ranked
                        .why
                        .contains(&format!("its build keeping {retention} of it"))
                );
            } else {
                unknown += 1;
                assert!(ranked.why.contains("its build's retention not known"));
            }
        }
    }
    assert!(
        stated > 0 && unknown > 0,
        "{stated} stated, {unknown} not known"
    );

    // A build row of 0.5 on every label halves every value.
    let mut halved = edge_94();
    with_k05(&mut halved);
    each_model(&mut halved, |model| {
        let labels: Vec<Value> = model["artifacts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|file| file["quant"].clone())
            .collect();
        let rows = model["quality"].as_array_mut().unwrap();
        rows.retain(|row| row.get("quant").is_none());
        for label in labels {
            rows.push(
                json!({ "quant": label, "metric": "published_score_retention",
                              "value": 0.5, "source": "ours", "basis": "measured" }),
            );
        }
    });
    let release = release_of(&halved);
    let mut seen = 0;
    for (_, profile) in profiles() {
        for ranked in ranking(&release, &profile, Intent::Smartest, None).ranked {
            let reading = ranked.quality.unwrap();
            assert_eq!(reading.retention, Some(0.5));
            assert!((reading.value.unwrap() - reading.score.unwrap() * 0.5).abs() < 1e-9);
            seen += 1;
        }
    }
    assert!(seen > 0);
}

/// A-F06-29: the workload's floors: context, tools, sequences.
#[test]
fn a_workload_is_a_hard_floor_for_every_intent() {
    let mut files = edge_94();
    with_k05(&mut files);
    let (mut short, mut toolless) = (String::new(), String::new());
    each_model(&mut files, |model| {
        if short.is_empty() {
            short = model["id"].as_str().unwrap().to_owned();
            model["context"]["native"] = json!(32768);
        } else if toolless.is_empty() {
            toolless = model["id"].as_str().unwrap().to_owned();
            model["capabilities"]["tools"] = Value::Bool(false);
        }
    });
    let release = release_of(&files);
    let (mut sequences_seen, mut short_seen) = (0, 0);
    for (name, profile) in profiles() {
        for intent in [Intent::Fastest, Intent::Balanced, Intent::Smartest] {
            let coding = ranking(&release, &profile, intent, Some("coding"));
            assert_eq!(coding.workload.as_deref(), Some("coding"));
            for filtered in &coding.filtered {
                let codes: Vec<ReasonCode> =
                    filtered.reasons.iter().map(|reason| reason.code).collect();
                if filtered.candidate.model.as_str() == short
                    && codes.contains(&ReasonCode::NativeContextBelowWorkloadMinimum)
                {
                    short_seen += 1;
                }
                assert!(
                    filtered.candidate.model.as_str() == short
                        || !codes.contains(&ReasonCode::NativeContextBelowWorkloadMinimum),
                    "{name}: only the shortened model is below the workload's context"
                );
                if filtered.candidate.model.as_str() == toolless {
                    assert!(
                        codes.contains(&ReasonCode::ToolsRequired),
                        "{name}: {codes:?}"
                    );
                }
            }
            for ranked in &coding.ranked {
                assert_ne!(ranked.candidate.model.as_str(), short);
                assert_ne!(ranked.candidate.model.as_str(), toolless);
                assert_eq!(ranked.memory.sequences, Some(2), "{name}");
                assert!(ranked.memory.context.unwrap() >= 65536, "{name}");
                sequences_seen += 1;
            }
            // The default workload states no floor: the same candidates pass as with none.
            let chat = ranking(&release, &profile, intent, None);
            for ranked in &chat.ranked {
                assert_eq!(ranked.memory.sequences, Some(1));
            }
        }
    }
    assert!(
        sequences_seen > 0,
        "some machine plans two sequences at 64 Ki"
    );
    assert!(
        short_seen > 0,
        "the shortened model is kept out for the workload's context"
    );
}

/// A-F06-29: two sequences on one cache cost two states and two windows, and one shared cache.
#[test]
fn two_sequences_on_one_cache_cost_no_less_than_one() {
    let mut files = edge_94();
    with_k05(&mut files);
    // The same floor for both, so that only the sequences differ.
    edit(&mut files, "policy", |policy| {
        let workloads = policy["intents"]["workloads"].as_array_mut().unwrap();
        workloads.push(json!({ "id": "single", "task": "chat", "min_context": 65536 }));
    });
    let release = release_of(&files);
    let mut compared = 0;
    for (name, profile) in profiles() {
        let one = ranking(&release, &profile, Intent::Smartest, Some("single"));
        let two = ranking(&release, &profile, Intent::Smartest, Some("agent"));
        for ranked in &two.ranked {
            let Some(single) = one.ranked.iter().find(|other| {
                other.candidate.artifact == ranked.candidate.artifact
                    && other.memory.context.unwrap() == ranked.memory.context.unwrap()
                    && other.memory.placement == ranked.memory.placement
            }) else {
                continue;
            };
            let (a, b) = (single.memory.total_bytes, ranked.memory.total_bytes);
            assert!(b >= a, "{name}: two sequences cost no less than one");
            compared += 1;
        }
    }
    assert!(compared > 0);
}

/// A-F06-39 (spec F06 D-F06-61, D-F06-62): a plan for two sequences holds an output row for
/// each; and with the engine's article given the term in cells beyond the sliding caches'
/// windows — as the knowledge base states it after this Fire, written here in memory — a plan of
/// a model with sliding layers holds those cells, stated with their basis, and one without
/// holds nought.
#[test]
fn every_sequence_has_its_output_row_and_a_sliding_cache_its_batch() {
    let mut files = edge_94();
    with_k05(&mut files);
    edit(&mut files, "policy", |policy| {
        let workloads = policy["intents"]["workloads"].as_array_mut().unwrap();
        workloads.push(json!({ "id": "single", "task": "chat", "min_context": 65536 }));
    });
    let release = release_of(&files);
    let logits = |ranked: &fire_types::RankedCandidate| {
        ranked
            .memory
            .buffers
            .iter()
            .find(|term| term.term == "logits")
            .map(|term| term.bytes)
    };
    let mut rows = 0;
    for (name, profile) in profiles() {
        let one = ranking(&release, &profile, Intent::Smartest, Some("single"));
        let two = ranking(&release, &profile, Intent::Smartest, Some("agent"));
        for ranked in &two.ranked {
            let Some(single) = one
                .ranked
                .iter()
                .find(|other| other.candidate.artifact == ranked.candidate.artifact)
            else {
                continue;
            };
            let (Some(a), Some(b)) = (logits(single), logits(ranked)) else {
                continue;
            };
            assert_ne!(a, 0);
            assert_eq!(b, 2 * a, "{name}: {}", ranked.candidate.artifact);
            rows += 1;
        }
    }
    assert!(rows > 0, "some machine plans one sequence and two");

    // The sliding term, in the article of every engine that states buffers.
    edit(&mut files, "articles", |articles| {
        for item in articles["items"].as_array_mut().unwrap() {
            if let Some(buffers) = item["meta"]["buffers"].as_array_mut() {
                buffers.push(json!({
                    "id": "sliding_batch", "tokens_per_sliding_cache": 512,
                    "sliding_cache_multiple": 256, "basis": "published"
                }));
            }
        }
    });
    let with = release_of(&files);
    let (mut sliding, mut none) = (0, 0);
    for (name, profile) in profiles() {
        for workload in ["single", "agent"] {
            let before = ranking(&release, &profile, Intent::Smartest, Some(workload));
            let after = ranking(&with, &profile, Intent::Smartest, Some(workload));
            for ranked in &after.ranked {
                // An engine whose article states no buffers plans none of them.
                let Some(term) = ranked
                    .memory
                    .buffers
                    .iter()
                    .find(|term| term.term == "sliding_batch")
                else {
                    continue;
                };
                assert_eq!(term.basis, fire_types::kb::BufferBasis::Published);
                let model = ranked.candidate.model.as_str();
                let windowed =
                    model.starts_with("model.gemma-4") || model.starts_with("model.gpt-oss");
                if !windowed {
                    assert_eq!(term.bytes, 0, "{name}: {model}");
                    none += 1;
                    continue;
                }
                assert_ne!(term.bytes, 0, "{name}: {model}");
                if model == "model.gemma-4-12b" {
                    // Forty sliding layers of eight heads by 256: 512 cells, 160 MiB.
                    assert_eq!(term.bytes, 160 * 1_048_576, "{name}");
                }
                if let Some(earlier) = before.ranked.iter().find(|other| {
                    other.candidate.artifact == ranked.candidate.artifact
                        && other.memory.context.unwrap() == ranked.memory.context.unwrap()
                        && other.memory.placement == ranked.memory.placement
                }) {
                    assert_eq!(
                        ranked.memory.total_bytes,
                        earlier.memory.total_bytes + term.bytes,
                        "{name}: {model}"
                    );
                }
                sliding += 1;
            }
        }
    }
    assert!(sliding > 0, "a model with sliding layers was planned");
    assert!(none > 0, "a model without them was planned");
}

/// A-F06-30: an offloaded candidate never stands before the best whole-on-device one under
/// `fastest`, and under `smartest` only with the margin.
#[test]
fn an_offloaded_plan_clears_the_margin_or_stands_after_the_best_whole_one() {
    let mut files = edge_94();
    with_k05(&mut files);
    let release = release_of(&files);
    let mut deferred = 0;
    for (name, profile) in profiles() {
        for intent in [Intent::Fastest, Intent::Smartest] {
            let ranking = ranking(&release, &profile, intent, None);
            let Some(best) = ranking
                .ranked
                .iter()
                .position(|ranked| ranked.memory.placement == PlacementKind::Full)
            else {
                continue;
            };
            for before in &ranking.ranked[..best] {
                assert_eq!(
                    intent,
                    Intent::Smartest,
                    "{name}: nothing offloaded before under fastest"
                );
                let value = before.quality.as_ref().unwrap().value.unwrap();
                let best_value = ranking.ranked[best]
                    .quality
                    .as_ref()
                    .unwrap()
                    .value
                    .unwrap();
                assert!(
                    value >= best_value + 3.0,
                    "{name}: {value} against {best_value}"
                );
            }
            deferred += ranking
                .ranked
                .iter()
                .filter(|ranked| {
                    ranked
                        .notes
                        .iter()
                        .any(|note| note.code == ReasonCode::OffloadDeferred)
                })
                .count();
        }
    }
    // Whether a profile of this repository has an offloaded candidate first is the data's to
    // say; the invariants above hold either way. Say how many moved, for the record.
    println!("{deferred} offloaded candidates were deferred");
}

/// A-F06-32: a workload the release does not define ranks nothing.
#[test]
fn an_unknown_workload_ranks_nothing_and_says_why() {
    let mut files = edge_94();
    with_k05(&mut files);
    let release = release_of(&files);
    let (name, profile) = profiles().into_iter().next().unwrap();
    let ranking = ranking(&release, &profile, Intent::Balanced, Some("nonsense"));
    assert!(ranking.ranked.is_empty(), "{name}");
    assert!(
        ranking
            .problems
            .iter()
            .any(|problem| problem.code == ReasonCode::WorkloadNotInPolicy
                && problem.detail.contains("`chat`"))
    );
    assert!(ranking.filtered.iter().all(|filtered| {
        filtered
            .reasons
            .iter()
            .any(|reason| reason.code == ReasonCode::WorkloadNotInPolicy)
    }));

    // A release from before workloads: any name is unknown, and none named is no workload.
    let release = release_of(&edge_94());
    let none = ranking_of(&release, &profile, None);
    assert_eq!(none.workload, None);
    assert_eq!(none.task, None);
    let named = ranking_of(&release, &profile, Some("chat"));
    assert_eq!(named.ranked.len(), 0);
}

fn ranking_of(release: &Release, profile: &MachineProfile, workload: Option<&str>) -> Ranking {
    ranking(release, profile, Intent::Smartest, workload)
}

/// D-F06-49, A-F06-31: the keys move `smartest` (and `fastest` where an offloaded candidate stood
/// first) and nothing else.
#[test]
fn the_other_intents_rank_as_without_the_keys() {
    let before = release_of(&edge_94());
    let mut files = edge_94();
    with_k05(&mut files);
    let after = release_of(&files);
    let strip = |mut ranking: Ranking| {
        ranking.workload = None;
        ranking.task = None;
        serde_json::to_value(ranking).unwrap()
    };
    for (name, profile) in profiles() {
        for intent in [Intent::Faster, Intent::Balanced, Intent::Smarter] {
            assert_eq!(
                strip(ranking(&before, &profile, intent, None)),
                strip(ranking(&after, &profile, intent, None)),
                "{name} {intent:?}"
            );
        }
        let fastest_before = ranking(&before, &profile, Intent::Fastest, None);
        let offloaded_first = fastest_before
            .ranked
            .first()
            .is_some_and(|first| first.memory.placement == PlacementKind::PartialOffload);
        if !offloaded_first {
            assert_eq!(
                strip(fastest_before),
                strip(ranking(&after, &profile, Intent::Fastest, None)),
                "{name} fastest"
            );
        }
    }
}

/// A-F06-30, over a candidate made to lead: a model that some machine plans split across a card
/// and system memory is given a chat score that puts it first. With a lead of at least the
/// margin it stays first; with less it stands after the best whole-on-device candidate, and says
/// so; under a rule that never puts one first it stands there whatever its score.
#[test]
#[allow(clippy::too_many_lines)]
fn the_margin_decides_whether_a_split_plan_that_scores_higher_stays_first() {
    let mut files = edge_94();
    with_k05(&mut files);
    let release = release_of(&files);
    // A machine and a model it plans split, with a whole-on-device candidate beside it. The
    // written card machines measure no bandwidth for system memory, so a split plan has no speed
    // there; a full probe would measure it, and a figure stands for that measurement here.
    let found = profiles().into_iter().find_map(|(name, mut profile)| {
        profile.memory.measured_bandwidth_gbps.get_or_insert(60.0);
        let ranking = ranking(&release, &profile, Intent::Smartest, None);
        let best = ranking
            .ranked
            .iter()
            .find(|ranked| ranked.memory.placement == PlacementKind::Full)?;
        let split = ranking
            .ranked
            .iter()
            .find(|ranked| ranked.memory.placement == PlacementKind::PartialOffload)?;
        Some((
            name,
            profile,
            split.candidate.model.as_str().to_owned(),
            best.quality.as_ref().unwrap().value.unwrap(),
        ))
    });
    let (name, profile, model, best_value) =
        found.expect("some machine ranks a split plan beside a whole one under smartest");

    let scored = |score: f64, never: bool| {
        let mut files = edge_94();
        with_k05(&mut files);
        each_model(&mut files, |entry| {
            if entry["id"] == model.as_str() {
                for row in entry["quality"].as_array_mut().unwrap() {
                    if row["task"] == "chat" && row["metric"] == "gpqa_diamond" {
                        row["score"] = json!(score);
                    }
                    // So that the value is the score, whatever its build keeps.
                    if row.get("quant").is_some() {
                        row["value"] = Value::Null;
                    }
                }
            }
        });
        if never {
            edit(&mut files, "policy", |policy| {
                for intent in policy["intents"]["intents"].as_array_mut().unwrap() {
                    if intent["id"] == "smartest" {
                        intent["offload_never_first"] = Value::Bool(true);
                    }
                }
            });
        }
        let release = release_of(&files);
        ranking(&release, &profile, Intent::Smartest, None)
    };
    let first_model = |ranking: &Ranking| ranking.ranked[0].candidate.model.as_str().to_owned();

    // Far ahead, and as near as the margin allows: it stays first.
    for score in [99.0, best_value + 3.0] {
        let ranking = scored(score, false);
        if ranking.ranked[0].memory.placement == PlacementKind::PartialOffload {
            assert_eq!(first_model(&ranking), model, "{name}");
            assert!(!has_note(&ranking, 0, ReasonCode::OffloadDeferred));
        }
    }
    // A point short of the margin: it stands right after the best whole one.
    let ranking = scored(best_value + 2.0, false);
    let at = ranking
        .ranked
        .iter()
        .position(|ranked| {
            ranked.candidate.model.as_str() == model
                && ranked.memory.placement == PlacementKind::PartialOffload
        })
        .unwrap();
    let best = ranking
        .ranked
        .iter()
        .position(|ranked| ranked.memory.placement == PlacementKind::Full)
        .unwrap();
    assert!(
        at > best,
        "{name}: the split plan stands after the best whole one"
    );
    assert!(
        has_note(&ranking, at, ReasonCode::OffloadDeferred),
        "{name}"
    );
    assert!(
        ranking.ranked[at]
            .notes
            .iter()
            .any(|note| note.detail.contains("margin of 3 points")),
        "{name}"
    );
    // Never first: however far ahead.
    let ranking = scored(99.0, true);
    assert_eq!(
        ranking.ranked[0].memory.placement,
        PlacementKind::Full,
        "{name}"
    );
    let at = ranking
        .ranked
        .iter()
        .position(|ranked| ranked.candidate.model.as_str() == model)
        .unwrap();
    assert!(
        has_note(&ranking, at, ReasonCode::OffloadDeferred),
        "{name}"
    );
}

/// The release as published (`edge` 117, the knowledge base's K05): `smartest` ranks by the
/// `chat` score with the keys the release states, every other intent states no task, and a
/// workload the release defines floors every intent.
#[test]
fn the_published_release_ranks_smartest_by_quality_for_the_task() {
    let dir = root().join("crates/fire-types/tests/kb/edge-117/index");
    let mut files = BTreeMap::new();
    let mut named = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        let bytes = std::fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        bundle_files(&serde_json::from_slice(&bytes).unwrap(), &mut named);
        files.insert(format!("index/{name}"), bytes);
    }
    for path in named {
        files.insert(path, b"{}".to_vec());
    }
    let release = release_of(&files);
    let mut judged = 0;
    for (name, profile) in profiles() {
        let smartest = ranking(&release, &profile, Intent::Smartest, None);
        assert_eq!(smartest.workload.as_deref(), Some("chat"), "{name}");
        assert_eq!(smartest.task.as_deref(), Some("chat"), "{name}");
        if let Some(first) = smartest.ranked.first() {
            let reading = first.quality.as_ref().unwrap();
            assert_eq!(reading.metric.as_deref(), Some("gpqa_diamond"), "{name}");
            assert!(
                reading.basis.is_some(),
                "{name}: the release states every basis"
            );
            judged += 1;
        }
        for intent in [
            Intent::Fastest,
            Intent::Faster,
            Intent::Balanced,
            Intent::Smarter,
        ] {
            let other = ranking(&release, &profile, intent, None);
            assert_eq!(other.task, None, "{name} {intent:?}");
            assert!(other.ranked.iter().all(|ranked| ranked.quality.is_none()));
        }
        for ranked in ranking(&release, &profile, Intent::Balanced, Some("coding")).ranked {
            assert_eq!(ranked.memory.sequences, Some(2), "{name}");
            assert!(ranked.memory.context.unwrap() >= 65536, "{name}");
        }
    }
    assert!(
        judged >= 5,
        "{judged} profiles rank something under smartest"
    );
}

/// A-F06-34, D-F06-46a: when no candidate has a score for the task, there is nothing to rank by
/// quality: the entries' suggestions lead, as D-F06-24 orders a ranking without the term, and the
/// ranking says that none has a score — no candidate is "ranked last" for it.
#[test]
fn with_no_score_for_the_task_the_suggestion_leads_and_the_ranking_says_why() {
    let mut files = edge_94();
    with_k05(&mut files);
    each_model(&mut files, |model| {
        model["quality"]
            .as_array_mut()
            .unwrap()
            .retain(|row| row["task"] != "chat");
    });
    let release = release_of(&files);
    let mut seen = 0;
    for (name, profile) in profiles() {
        let ranking = ranking(&release, &profile, Intent::Smartest, None);
        if ranking.ranked.is_empty() {
            continue;
        }
        seen += 1;
        assert_eq!(ranking.task.as_deref(), Some("chat"), "{name}");
        assert!(
            ranking.problems.iter().any(|problem| {
                problem.code == ReasonCode::TermNotCompared
                    && problem.detail.contains("none of the")
                    && problem.detail.contains("`gpqa_diamond`")
            }),
            "{name}: {:?}",
            ranking.problems
        );
        for ranked in &ranking.ranked {
            assert_eq!(ranked.quality, None, "{name}");
            assert!(
                ranked
                    .notes
                    .iter()
                    .any(|note| note.code == ReasonCode::QualityUnknown)
            );
            assert!(
                ranked
                    .notes
                    .iter()
                    .all(|note| note.code != ReasonCode::QualityUnknownRankedLast)
            );
        }
        // The suggestion leads: distances never fall along the order.
        let distances: Vec<f64> = ranking
            .ranked
            .iter()
            .map(|ranked| ranked.intent_distance.unwrap_or(f64::INFINITY))
            .collect();
        assert!(
            distances.windows(2).all(|pair| pair[0] <= pair[1])
                || ranking.ranked.iter().any(|ranked| ranked
                    .notes
                    .iter()
                    .any(|n| n.code == ReasonCode::OffloadDeferred)),
            "{name}: {distances:?}"
        );
    }
    assert!(seen >= 3, "{seen}");
}
