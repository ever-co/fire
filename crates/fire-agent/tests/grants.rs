// SPDX-License-Identifier: Apache-2.0
//! What an approval grants (spec F09, D-F09-76; A-F09-44's first clause): a list whose highest
//! class is above the grant is refused before its first effect with `CLASS_NOT_ALLOWED` and the
//! flag that grants it; a grant that reaches it is the grant the executor is handed.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use fire_agent::execute::grants;
use fire_kb::JsonFacts;
use fire_kb::test_support::{BundleBuilder, sample_files};
use fire_recipe::{Capabilities, Sources, resolve, select};
use fire_types::kb::{BundleManifest, IndexName, RecipeEntry};
use fire_types::{ActionCode, Approval, SafetyClass};
use serde_json::{Value, json};

fn recipe() -> Value {
    json!({
        "schema": "ever-fire/recipe@1",
        "id": "driver.example/install", "subject": "driver.example", "verb": "install",
        "summary": "Install the made-up runtime, then restart.",
        "variants": [{
            "id": "linux", "when": { "fact": "os.family", "eq": "linux" },
            "priority": 50,
            "provenance": { "status": "derived",
                            "derived_from": [{ "url": "https://example.org/readme",
                                               "read": "2026-11-14" }] },
            "steps": [
                { "id": "packages", "kind": "pkg", "manager": "apt",
                  "packages": [{ "name": "example-runtime", "version": "1.2-1" }] },
                { "id": "restart", "kind": "reboot", "reason": "reason.example" }
            ],
            "rollback": "auto"
        }]
    })
}

fn entry() -> Value {
    json!({
        "path": "drivers/example/recipes/install.yaml", "recipe": recipe(), "safety": "S4",
        "consent": [],
        "variants": [{ "id": "linux", "safety": "S4", "consent": [], "second_reviewer": false,
                       "downloads": [], "download_bytes": 0 }]
    })
}

fn approval(max_class: Option<&str>) -> Approval {
    let mut document = json!({ "by": "user", "at": "2026-11-15T10:00:00.000Z" });
    if let Some(class) = max_class {
        document["max_class"] = json!(class);
    }
    serde_json::from_value(document).unwrap()
}

#[test]
fn a_list_above_the_grant_is_refused_and_one_within_it_is_granted() {
    let mut files = sample_files();
    files.insert(
        IndexName::Recipes.bundle_path(),
        serde_json::to_vec(&json!({ "schema": "ever-fire/kb@1", "index": "recipes",
                                     "items": [entry()] }))
        .unwrap(),
    );
    let mut builder = BundleBuilder::new();
    builder.files = files.clone();
    let bundle = builder.build();
    let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    let release = fire_kb::Release::load(manifest, bundle.manifest_sha256.clone(), &files).unwrap();
    let typed =
        fire_recipe::read(&serde_json::from_value::<RecipeEntry>(entry()).unwrap()).unwrap();
    let facts = JsonFacts::new(json!({ "os": { "family": "linux", "arch": "x86_64" } }));
    let build = Capabilities::m4("linux", true).with_max_class(SafetyClass::S4);
    let selection = select(&typed, &release, &facts, &build);
    let actions = resolve(&typed, &selection, &Sources::of(&facts), &release, 1)
        .unwrap()
        .actions;
    assert_eq!(
        actions.iter().map(fire_types::action::Action::safety).max(),
        Some(SafetyClass::S4)
    );

    // An approval written before M4 grants S2, and so does one that states nothing.
    assert_eq!(approval(None).granted(), SafetyClass::S2);
    for granted in [SafetyClass::S2, SafetyClass::S3] {
        let refused = grants(&actions, Some(&approval(None)), &[], granted).unwrap_err();
        assert_eq!(refused.code, ActionCode::ClassNotAllowed);
        assert!(
            refused.detail.contains("--max-class S4"),
            "{}",
            refused.detail
        );
        assert!(refused.detail.contains("restart"), "{}", refused.detail);
    }
    let granted = grants(
        &actions,
        Some(&approval(Some("S4"))),
        &[],
        approval(Some("S4")).granted(),
    )
    .unwrap();
    assert_eq!(granted.max_class, SafetyClass::S4);

    // A list of nothing above S1 is granted S2 — the executor's floor — whatever is asked.
    let none = grants(&[], Some(&approval(None)), &[], SafetyClass::S2).unwrap();
    assert_eq!(none.max_class, SafetyClass::S2);
    // No approval, nothing granted.
    assert_eq!(
        grants(&actions, None, &[], SafetyClass::S4)
            .unwrap_err()
            .code,
        ActionCode::ConsentMissing
    );
}
