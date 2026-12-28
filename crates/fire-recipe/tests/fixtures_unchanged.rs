// SPDX-License-Identifier: Apache-2.0
//! Every release fixture resolves as it did before the M4 shapes (spec F04, A-F04-47).
//!
//! For each compiled release this repository holds and each recorded or written machine
//! profile, every recipe of the release is selected and resolved for the `text` slot, and the
//! outcome — the variant and the SHA-256 of the canonical action list, or the code that stood in
//! the way — is compared with `tests/golden/fixture-actions.json`. That file was written by this
//! test over the code of `develop` before the shapes were added (`FIRE_RECORD_GOLDEN=1`), so a
//! change that moves one byte of one action of an existing release fails here.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use common::{compiled_files_in, release_of};
use fire_kb::{ChainedFacts, Facts, JsonFacts, profile_facts, summarise};
use fire_recipe::{Capabilities, ModelSource, Sources, digest, read, resolve, select};
use fire_types::{KbRef, MachineProfile, ServeFacts};
use serde_json::{Value, json};

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// The compiled releases this repository holds that carry recipes.
fn releases() -> Vec<(String, PathBuf)> {
    let dir = root().join("crates/fire-types/tests/kb");
    let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|entry| {
            let path = entry.unwrap().path();
            let index = path.join("index");
            let name = path.file_name()?.to_string_lossy().into_owned();
            (name.starts_with("edge-") && index.join("recipes.json").is_file())
                .then_some((name, index))
        })
        .collect();
    found.sort();
    found
}

/// Every recorded or written machine profile of the repository, by a name of its own.
fn profiles() -> Vec<(String, MachineProfile)> {
    let mut found = Vec::new();
    for (prefix, dir) in [
        ("probe", "crates/fire-probe/tests/profiles"),
        ("eval", "crates/fire-eval/fixtures/eval/profiles"),
    ] {
        let dir = root().join(dir);
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let json = path.extension().is_some_and(|kind| kind == "json");
            if !json || name.contains(".derived.") {
                continue;
            }
            let profile: MachineProfile = serde_json::from_slice(&std::fs::read(&path).unwrap())
                .unwrap_or_else(|error| panic!("{name}: {error}"));
            found.push((format!("{prefix}/{name}"), profile));
        }
    }
    found.sort_by(|a, b| a.0.cmp(&b.0));
    found
}

/// The first model file the release pins: what a serve recipe is resolved for.
fn a_model_file(release: &fire_kb::Release) -> Option<KbRef> {
    let artifacts: Value = serde_json::to_value(release.artifacts()).ok()?;
    artifacts
        .as_array()?
        .iter()
        .find(|item| item["pin"]["kind"] == "model-file")
        .and_then(|item| item["pin"]["id"].as_str())
        .map(KbRef::from)
}

fn outcomes() -> BTreeMap<String, Value> {
    let mut out = BTreeMap::new();
    for (release_name, index) in releases() {
        let release = release_of(&compiled_files_in(&index));
        let rules = release.class_rules().expect("the release has class rules");
        let model = a_model_file(&release);
        for (profile_name, profile) in profiles() {
            let probed = profile_facts(&profile);
            let summary = summarise(rules, &probed);
            let derived = summary.as_facts();
            let bound = summary
                .best_device_id
                .as_deref()
                .and_then(|device| probed.with_device(device));
            let machine: &dyn Facts = bound.as_deref().unwrap_or(&probed);
            let plan = JsonFacts::new(json!({ "plan": { "context": 8192, "sequences": 1 } }));
            let facts = ChainedFacts::new(vec![&derived as &dyn Facts, machine, &plan]);
            for entry in release.recipes() {
                let key = format!(
                    "{release_name} {profile_name} {}",
                    entry.id().unwrap_or("?")
                );
                let recipe = match read(entry) {
                    Ok(recipe) => recipe,
                    Err(finding) => {
                        out.insert(key, json!({ "read": format!("{:?}", finding.code) }));
                        continue;
                    }
                };
                let selection = select(&recipe, &release, &facts, &Capabilities::m3());
                let Some(variant) = selection.variant() else {
                    out.insert(key, json!({ "select": format!("{:?}", selection.code()) }));
                    continue;
                };
                let mut sources = Sources::of(&facts);
                sources.slot = Some("text");
                sources.model = model.as_ref().map(|artifact| ModelSource {
                    id: KbRef::from("model.fixture"),
                    artifact: artifact.clone(),
                    parts: std::collections::BTreeMap::new(),
                    folder: false,
                });
                sources.serve = Some(ServeFacts {
                    context: Some(8192),
                    sequences: Some(1),
                    ..ServeFacts::default()
                });
                let outcome = match resolve(&recipe, &selection, &sources, &release, 1) {
                    Ok(resolved) => json!({
                        "variant": variant.id,
                        "actions": resolved.actions.len(),
                        "sha256": digest(&resolved.actions).as_str(),
                    }),
                    Err(refused) => json!({
                        "variant": variant.id,
                        "refused": format!("{:?}", refused.code()),
                    }),
                };
                out.insert(key, outcome);
            }
        }
    }
    out
}

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/fixture-actions.json")
}

#[test]
fn every_release_fixture_resolves_byte_for_byte_as_before() {
    let now = outcomes();
    assert!(
        now.values().any(|outcome| outcome.get("sha256").is_some()),
        "no recipe resolved on any profile: the test would prove nothing"
    );
    if std::env::var_os("FIRE_RECORD_GOLDEN").is_some_and(|value| value == "1") {
        std::fs::create_dir_all(golden().parent().unwrap()).unwrap();
        let mut text = serde_json::to_string_pretty(&now).unwrap();
        text.push('\n');
        std::fs::write(golden(), text).unwrap();
        return;
    }
    let before: BTreeMap<String, Value> =
        serde_json::from_slice(&std::fs::read(golden()).expect("the golden file exists")).unwrap();
    // Every outcome recorded before is what it was. A release fixture added since (one that
    // uses the shapes) has no outcome recorded, and is not held to one.
    let changed: Vec<&String> = before
        .keys()
        .filter(|key| before.get(*key) != now.get(*key))
        .collect();
    assert!(changed.is_empty(), "changed: {changed:?}");
}
