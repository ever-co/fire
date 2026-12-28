// SPDX-License-Identifier: Apache-2.0
//! A candidate's backend is the selected install variant's, and nothing else of a ranking moves
//! (spec F09, D-F09-70, A-F09-40).
//!
//! The first test ranks every compiled release this repository holds, for every recorded or
//! written machine profile and every intent, and compares the SHA-256 of each ranking's bytes —
//! every fractional figure written to ten significant digits, which every system computes alike —
//! with `tests/golden/rankings.json`. That file was written by this test over the code of `develop`
//! before the backend was taken from a variant (`FIRE_RECORD_GOLDEN=1`): none of those releases
//! states a variant's backend, so each ranking is the one the article's list gave. It was written
//! again when a speed's basis gained the prompt row that applies (`pp_prior`,
//! `pp_reference_params_b`; spec F18, D-F18-45), after this test, with those two fields left out
//! of the bytes, had passed against the file as it was: nothing else of a ranking moved. And again
//! when a plan's device gained how full it is and a speed's basis what its rows rest on and the
//! fixed cost per token (`fill`, `rests_on`, `overhead`; spec F06, D-F06-92 to D-F06-94), the same
//! way: with those three members left out of the bytes the test passed against the file as it was,
//! so no candidate's place, figure or note moved.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fire_agent::validate::Constraints;
use fire_agent::{Knowledge, Site};
use fire_kb::Release;
use fire_kb::test_support::BundleBuilder;
use fire_types::kb::{Backend, BundleManifest, Slot};
use fire_types::{Intent, KbRef, MachineProfile};
use serde_json::Value;
use sha2::{Digest, Sha256};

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

/// The indices of the compiled release in `dir`, with a stand-in for every file of the bundle
/// they name (a ranking reads none of them).
fn files_in(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut files = BTreeMap::new();
    let mut named = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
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

fn release_of(files: &BTreeMap<String, Vec<u8>>) -> Arc<Release> {
    try_release(files).unwrap()
}

/// A release over `files`, or why this build does not read it as one.
fn try_release(files: &BTreeMap<String, Vec<u8>>) -> Result<Arc<Release>, fire_kb::KbError> {
    let bundle = BundleBuilder::new().build();
    let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    Release::load(manifest, bundle.manifest_sha256, files)
}

/// Every compiled release this repository holds, by its folder's name.
fn releases() -> Vec<(String, PathBuf)> {
    let dir = root().join("crates/fire-types/tests/kb");
    let mut found: Vec<(String, PathBuf)> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|entry| {
            let path = entry.unwrap().path();
            let name = path.file_name()?.to_string_lossy().into_owned();
            (name.starts_with("edge-") && path.join("index").is_dir())
                .then(|| (name, path.join("index")))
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

/// The ranking with every fractional number written to ten significant digits. The systems'
/// mathematics libraries differ in the last bits of a power or a logarithm, so the same code ranks
/// to bytes that differ in the sixteenth digit from one system to another; ten digits are the
/// same everywhere, and still tell any change of a figure apart.
fn steady(value: Value) -> Value {
    match value {
        Value::Number(number) if number.is_f64() => {
            Value::String(format!("{:.9e}", number.as_f64().unwrap_or_default()))
        }
        Value::Array(items) => Value::Array(items.into_iter().map(steady).collect()),
        Value::Object(fields) => Value::Object(
            fields
                .into_iter()
                .map(|(name, value)| (name, steady(value)))
                .collect(),
        ),
        other => other,
    }
}

const INTENTS: [Intent; 5] = [
    Intent::Fastest,
    Intent::Faster,
    Intent::Balanced,
    Intent::Smarter,
    Intent::Smartest,
];

fn golden() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/golden/rankings.json")
}

#[test]
fn every_ranking_of_every_release_fixture_is_byte_for_byte_what_it_was() {
    let mut now = BTreeMap::new();
    let mut read = 0;
    for (release_name, index) in releases() {
        // The earliest folders hold fewer than the fourteen indices a release has now, and this
        // build reads none of them as a release: there is no ranking of them to keep.
        let Ok(release) = try_release(&files_in(&index)) else {
            continue;
        };
        read += 1;
        for (profile_name, profile) in profiles() {
            let site = Site::new(&release, &profile);
            for intent in INTENTS {
                let ranking = site.ranking(intent, Slot::Text, &Constraints::default());
                let bytes =
                    serde_json::to_vec(&steady(serde_json::to_value(&ranking).unwrap())).unwrap();
                let digest = Sha256::digest(&bytes).iter().fold(
                    String::with_capacity(64),
                    |mut hex, byte| {
                        use std::fmt::Write as _;
                        let _ = write!(hex, "{byte:02x}");
                        hex
                    },
                );
                now.insert(
                    format!(
                        "{release_name} {profile_name} {}",
                        serde_json::to_value(intent).unwrap().as_str().unwrap()
                    ),
                    digest,
                );
            }
        }
    }
    assert!(
        read >= 2,
        "fewer than two release fixtures read: the test would prove little"
    );
    if std::env::var_os("FIRE_RECORD_GOLDEN").is_some_and(|value| value == "1") {
        std::fs::create_dir_all(golden().parent().unwrap()).unwrap();
        let mut text = serde_json::to_string_pretty(&now).unwrap();
        text.push('\n');
        std::fs::write(golden(), text).unwrap();
        return;
    }
    let before: BTreeMap<String, String> =
        serde_json::from_slice(&std::fs::read(golden()).expect("the golden file exists")).unwrap();
    // Every outcome recorded before is what it was. A release fixture added since (one that
    // uses the shapes) has no outcome recorded, and is not held to one.
    let changed: Vec<&String> = before
        .keys()
        .filter(|key| before.get(*key) != now.get(*key))
        .collect();
    assert!(changed.is_empty(), "changed: {changed:?}");
}

/// The recorded machine of the first path: Windows on x86-64, the processor alone.
fn this_machine() -> MachineProfile {
    serde_json::from_slice(
        &std::fs::read(root().join("crates/fire-probe/tests/profiles/this-machine.json")).unwrap(),
    )
    .unwrap()
}

#[test]
fn the_variant_the_machine_selects_states_the_backend_over_the_articles_list() {
    let index = root().join("crates/fire-types/tests/kb/edge-75/index");
    let mut files = files_in(&index);
    let engine = KbRef::from("engine.llama-cpp");
    let profile = this_machine();

    // As compiled: no variant states a backend, and the processor build's backend is the
    // article's.
    let release = release_of(&files);
    assert_eq!(
        Site::new(&release, &profile).backend(&engine),
        Some(Backend::Cpu)
    );

    // The Windows processor variant states another one (a test's statement, not a fact): that is
    // the backend, though the article lists the processor for this machine's device.
    let mut recipes: Value = serde_json::from_slice(&files["index/recipes.json"]).unwrap();
    let mut stated = 0;
    for item in recipes["items"].as_array_mut().unwrap() {
        if item["recipe"]["id"] == "engine.llama-cpp/install" {
            for variant in item["recipe"]["variants"].as_array_mut().unwrap() {
                if variant["id"] == "windows-x64-cpu" {
                    variant["backend"] = Value::from("vulkan");
                    stated += 1;
                }
            }
        }
    }
    assert_eq!(
        stated, 1,
        "the compiled release has the first path's variant"
    );
    files.insert(
        "index/recipes.json".to_owned(),
        serde_json::to_vec(&recipes).unwrap(),
    );
    let release = release_of(&files);
    let site = Site::new(&release, &profile);
    assert_eq!(site.backend(&engine), Some(Backend::Vulkan));
    // The ranking is asked with it, and every candidate of the engine carries it.
    let ranking = site.ranking(Intent::Balanced, Slot::Text, &Constraints::default());
    let candidates: Vec<_> = ranking
        .ranked
        .iter()
        .map(|ranked| &ranked.candidate)
        .chain(ranking.filtered.iter().map(|filtered| &filtered.candidate))
        .filter(|candidate| candidate.engine == engine)
        .collect();
    assert_ne!(candidates.len(), 0, "the engine has candidates");
    assert!(
        candidates
            .iter()
            .all(|candidate| candidate.backend == Some(Backend::Vulkan))
    );
}
