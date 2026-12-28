// SPDX-License-Identifier: Apache-2.0
//! What a row is checked against, read from a real release's indices (spec F18, D-F18-11,
//! D-F18-12 step 3, `AR-F03-41`): the engine's pinned build, the artifact's digest and the
//! parameters the engine's recipes declare.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use fire_kb::release::Release;
use fire_kb::test_support::{BundleBuilder, canonical, sample_files};
use fire_telemetry::share::{Declared, ReleaseFacts};
use fire_types::kb::{BundleManifest, IndexName};
use serde_json::{Value, json};

/// The sample corpus, with the engine's pin and its recipe's parameters stated.
fn release() -> std::sync::Arc<Release> {
    let mut files = sample_files();
    let mut edit = |name: IndexName, change: &dyn Fn(&mut Value)| {
        let path = name.bundle_path();
        let mut index: Value = serde_json::from_slice(&files[&path]).unwrap();
        change(&mut index);
        files.insert(path, canonical(&index).into_bytes());
    };
    edit(IndexName::Articles, &|index| {
        for item in index["items"].as_array_mut().unwrap() {
            if item["id"] == json!("engine.example") {
                item["meta"]["pin"] = json!({ "build": "b100" });
            }
        }
    });
    edit(IndexName::Recipes, &|index| {
        let recipe = &mut index["items"][0]["recipe"];
        recipe["subject"] = json!("engine.example");
        recipe["params"] = json!({
            "flash_attn": { "type": "enum", "values": ["on", "off"], "from": "plan" },
            "threads": { "type": "int", "from": "plan" },
            "model": { "type": "ref", "ref": "model", "from": "plan" }
        });
    });
    let bundle = BundleBuilder::new().build();
    let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    Release::load(manifest, bundle.manifest_sha256.clone(), &files).unwrap()
}

#[test]
fn a_release_answers_the_four_questions_a_row_is_checked_with() {
    let release = release();
    let facts: &dyn ReleaseFacts = release.as_ref();
    assert_eq!(facts.kb().release, release.release());
    assert_eq!(
        facts.engine_build("engine.example").as_deref(),
        Some("b100")
    );
    assert_eq!(facts.engine_build("engine.other"), None);
    assert_eq!(
        facts.artifact_sha256("example.linux-x64").as_deref(),
        Some("1234567890abcdef1234567890abcdef1234567890abcdef1234567890abcdef")
    );
    assert_eq!(facts.artifact_sha256("example.other"), None);
    assert_eq!(
        facts.declared("engine.example", "flash_attn"),
        Some(Declared::Values(vec!["on".to_owned(), "off".to_owned()]))
    );
    assert_eq!(
        facts.declared("engine.example", "threads"),
        Some(Declared::Number)
    );
    // A reference is never a flag's value, and an undeclared name is not declared.
    assert_eq!(facts.declared("engine.example", "model"), None);
    assert_eq!(facts.declared("engine.example", "model_path"), None);
    assert_eq!(facts.declared("engine.other", "threads"), None);
}
