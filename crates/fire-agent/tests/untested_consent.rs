// SPDX-License-Identifier: Apache-2.0
//! The consent `untested_model` is raised for a build of a model nobody has run, and for no
//! other download (spec F05, D-F05-41; spec F01, D-F01-60).
//!
//! The consent of a download is computed by one function, `fire_recipe::download_facts`, which
//! the plan, the executor's check and the store all read. This holds what it answers for a pin
//! whose id is the one Fire gives a build of the knowledge base's candidates, beside a pin of the
//! curated set.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use fire_kb::test_support::{BundleBuilder, NOW};
use fire_kb::{Content, Limits, MapFacts, Release, Request, verify};
use fire_types::Channel;
use fire_types::kb::{ArtifactPin, ConsentFlag};
use serde_json::json;

fn release() -> std::sync::Arc<Release> {
    let bundle = BundleBuilder::new().build();
    let keys = bundle.keys.clone();
    let verified = verify(Request {
        manifest_bytes: &bundle.manifest_bytes,
        signature_text: Some(&bundle.signature_text),
        keys: &keys,
        channel: Channel::Edge,
        now: NOW,
        floor: None,
        fire_version: fire_kb::FIRE_VERSION,
        content: Content::Archive(&bundle.archive),
        limits: Limits::default(),
    })
    .unwrap();
    Release::load(verified.manifest, verified.manifest_sha256, &verified.files).unwrap()
}

fn pin(id: &str) -> ArtifactPin {
    serde_json::from_value(json!({
        "id": id,
        "kind": "model-file",
        "urls": ["https://example.org/owner/name/resolve/0123456789abcdef0123456789abcdef01234567/model-Q4_K_M.gguf"],
        "bytes": 1024,
        "sha256": "a".repeat(64),
        "licence": "Apache-2.0",
        "supply_chain": "hashed-archive",
        "restricted": "none",
        "requires_acceptance": false,
        "gated": false
    }))
    .unwrap()
}

#[test]
fn a_build_nobody_has_run_asks_for_its_own_consent_and_a_curated_one_does_not() {
    let release = release();
    let facts = MapFacts::new();
    let untested = fire_types::untested_pin_id(
        &"b".repeat(64).parse().unwrap(),
        &"a".repeat(64).parse().unwrap(),
    );

    let flags = fire_recipe::download_facts(&pin(&untested), &release, &facts).flags;
    assert!(flags.contains(&ConsentFlag::UntestedModel), "{flags:?}");
    // Last of the list, in the knowledge base's order of flags.
    assert_eq!(flags.last(), Some(&ConsentFlag::UntestedModel));

    let flags = fire_recipe::download_facts(&pin("example-9b.gguf.q4-k-m"), &release, &facts).flags;
    assert!(!flags.contains(&ConsentFlag::UntestedModel), "{flags:?}");

    // An id that only looks like Fire's is not one: the rest of it must be a digest.
    let flags = fire_recipe::download_facts(&pin("candidate.example"), &release, &facts).flags;
    assert!(!flags.contains(&ConsentFlag::UntestedModel), "{flags:?}");
}

#[test]
fn the_word_is_the_knowledge_bases_and_reads_back() {
    assert_eq!(ConsentFlag::UntestedModel.as_str(), "untested_model");
    assert_eq!(
        serde_json::to_value(ConsentFlag::UntestedModel).unwrap(),
        json!("untested_model")
    );
    assert_eq!(
        serde_json::from_value::<ConsentFlag>(json!("untested_model")).unwrap(),
        ConsentFlag::UntestedModel
    );
}
