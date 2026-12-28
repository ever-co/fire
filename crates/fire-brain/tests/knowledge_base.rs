// SPDX-License-Identifier: Apache-2.0
//! The brains read real, recorded knowledge-base output (spec F07, A-F07-16).
//!
//! The fixture under `tests/fixtures/kb/` is the compiled form of what the published knowledge
//! base carries. Nothing in this crate's own sources holds any of it, which the last test here
//! checks by reading those sources and looking for the things that must not be in them.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

use fire_brain::BrainKind;
use fire_brain::capability::{CapabilitySource, CapabilityTable};
use fire_brain::catalogue::{BrainCatalogue, Facts};
use fire_brain::knowledge::{JsonSource, KnowledgeSource};
use fire_types::RunState;
use serde_json::json;

fn kb() -> JsonSource {
    JsonSource::new(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("kb"),
    )
}

#[test]
fn the_catalogue_is_read_from_the_knowledge_base() {
    let catalogue = BrainCatalogue::read(&kb()).unwrap();
    assert_eq!(catalogue.brains.len(), 2);

    let hosted = catalogue.get("brain.ever-api").expect("the hosted brain");
    assert_eq!(hosted.title, "Ever API brain");
    assert!(hosted.licence.allows_commercial());
    assert!(
        !hosted.is_evaluated(),
        "the knowledge base records no result yet, and Fire does not invent one"
    );

    let minimum = hosted.minimum.as_ref().expect("a minimum");
    assert_eq!(minimum.summary(), "network.online is true");
    assert_eq!(minimum.met_by(&Facts::new()), None, "no probe, no answer");
    assert_eq!(
        minimum.met_by(&Facts::new().with("network.online", json!(true))),
        Some(true)
    );
}

#[test]
fn the_capability_table_is_read_from_the_knowledge_base() {
    let table = CapabilityTable::from_json(&kb().providers().unwrap()).unwrap();

    // The one difference the knowledge base records, read as data.
    let strict_only = table.get("provider.anthropic", "claude-opus-5.5");
    assert_eq!(strict_only.source, CapabilitySource::Record);
    assert!(strict_only.supports_strict);
    assert!(!strict_only.supports_forced_tool);
    assert!(!strict_only.accepts_sampling_params);

    let forced = table.get("provider.openai", "gpt-5-mini");
    assert!(forced.supports_forced_tool);

    // A model the table does not list gets the safe combination.
    let unknown = table.get("provider.openai", "a-model-published-tomorrow");
    assert_eq!(unknown.source, CapabilitySource::SafeDefault);
    assert!(!unknown.supports_forced_tool);
    assert!(!unknown.accepts_sampling_params);
}

#[test]
fn the_prompt_is_read_from_the_knowledge_base_and_never_written_here() {
    let prompt = kb().prompt(RunState::Plan).unwrap();
    assert_eq!(prompt.id, "prompt.plan");
    assert_eq!(prompt.max_tokens, Some(3000));
    assert!(prompt.placeholders.contains(&"candidates".to_owned()));

    let filled = prompt.fill(&[("intent", "balanced"), ("slot", "text")]);
    assert!(filled.contains("intent balanced"));
    assert!(!filled.contains("{{intent}}"));
    assert!(
        filled.contains("Every identifier you may use is in that list"),
        "the knowledge base's words, not Fire's"
    );
}

/// No engine, model, provider or threshold knowledge in code (AGENTS.md rule 2, A-F07-16).
#[test]
fn the_crates_sources_hold_no_model_name_and_no_provider_address() {
    // Names and addresses that appear in the knowledge base and must not appear in the code.
    const FORBIDDEN: &[&str] = &[
        "gpt-5",
        "gpt-6",
        "claude-opus",
        "claude-sonnet",
        "gemini-3",
        "qwen",
        "minicpm",
        "api.openai.com",
        "api.anthropic.com",
        "generativelanguage.googleapis.com",
        "openrouter.ai",
    ];
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut checked = 0;
    let mut folders = vec![root];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            if path.extension().and_then(|it| it.to_str()) != Some("rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap().to_lowercase();
            checked += 1;
            for name in FORBIDDEN {
                assert!(
                    !text.contains(name),
                    "{} holds `{name}`, which belongs in the knowledge base",
                    path.display()
                );
            }
        }
    }
    assert!(checked >= 15, "the sweep read {checked} files");
}

/// The knowledge base's own compiled indices, taken from release 23 of `ever-co/fire-kb`.
///
/// Not a fixture this crate invented: the three files are copied verbatim out of a release the
/// publisher signed and the client verified. They are here because every mismatch between the two
/// repositories so far has been a place where one side guessed at the other's shape and was
/// believed by its own tests.
fn compiled_release() -> JsonSource {
    JsonSource::new(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("tests")
            .join("fixtures")
            .join("compiled"),
    )
}

#[test]
fn the_brains_read_what_the_knowledge_base_actually_compiles() {
    let kb = compiled_release();

    let catalogue = BrainCatalogue::read(&kb).unwrap();
    assert_eq!(catalogue.brains.len(), 4, "release 23 offers four brains");

    // A licence of three words, not a yes-or-no: `limited` is a real answer and has to survive.
    let hosted = catalogue.get("brain.ever-api").expect("the hosted brain");
    assert_eq!(hosted.licence.commercial(), fire_brain::Commercial::Yes);
    assert!(hosted.licence.allows_commercial());

    // A minimum of several terms at once, which is what both local brains really require.
    let local = catalogue.get("brain.qwen3-5-4b").expect("the local brain");
    let minimum = local.minimum.as_ref().expect("it states a minimum");
    let summary = minimum.summary();
    for fact in [
        "memory.total_bytes",
        "cpu.cores.logical",
        "storage[state_root].free_bytes",
    ] {
        assert!(summary.contains(fact), "{fact} is missing from `{summary}`");
    }

    // A machine that fails one term fails the minimum, even while another term is unknown.
    let small = Facts::new().with("memory.total_bytes", json!(2_147_483_648_u64));
    assert_eq!(minimum.met_by(&small), Some(false));
    // One that meets every term it can answer, with none contradicted, meets it.
    let ample = Facts::new()
        .with("memory.total_bytes", json!(34_359_738_368_u64))
        .with("cpu.cores.logical", json!(8))
        .with("storage[state_root].free_bytes", json!(17_179_869_184_u64));
    assert_eq!(minimum.met_by(&ample), Some(true));

    // The capability table and the prompts come out of the same flat indices.
    let table = CapabilityTable::from_json(&kb.providers().unwrap()).unwrap();
    let named = table.provider_names();
    assert_eq!(
        named.len(),
        4,
        "release 23 carries four providers' capabilities, found {named:?}"
    );
    let prompt = kb.prompt(RunState::Plan).expect("a prompt for planning");
    assert_eq!(prompt.state, "PLAN");
    assert_ne!(prompt.body, "");
    assert_ne!(prompt.placeholders, Vec::<String>::new());
}

/// Spec F07 A-F07-21 (D-F07-24): the four brains of a release from before `reach` are chosen as
/// D-F07-23 maps them, and the same catalogue with `reach` on every entry — as the knowledge base's
/// K08 states it — is chosen the same.
#[test]
fn a_release_before_reach_and_one_with_it_are_chosen_alike() {
    let expected = [
        ("brain.qwen3-5-4b", BrainKind::Local, "local"),
        ("brain.minicpm5-2b", BrainKind::Local, "local"),
        ("brain.ever-api", BrainKind::Ever, "ever"),
        ("brain.own-key", BrainKind::Byok, "byok"),
    ];
    let mut compiled = compiled_release().brains().unwrap();
    let before = BrainCatalogue::from_json(&compiled).unwrap();
    for (id, kind, _) in expected {
        let entry = before.get(id).unwrap_or_else(|| panic!("{id}"));
        assert_eq!(entry.reach, None, "release 23 states no reach");
        assert_eq!(entry.choice(), Some(kind), "{id}");
    }

    for item in compiled["brains"].as_array_mut().unwrap() {
        let reach = expected
            .iter()
            .find(|(id, _, _)| item["id"] == *id)
            .map(|(_, _, reach)| *reach)
            .unwrap();
        item["reach"] = json!(reach);
    }
    let with = BrainCatalogue::from_json(&compiled).unwrap();
    for (id, kind, reach) in expected {
        let entry = with.get(id).unwrap();
        assert_eq!(entry.reach.as_deref(), Some(reach));
        assert!(!entry.extra.contains_key("reach"), "{:?}", entry.extra);
        assert_eq!(entry.choice(), Some(kind), "{id}");
    }
}
