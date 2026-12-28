// SPDX-License-Identifier: Apache-2.0
//! What an instance says of how its engine drafts tokens (spec F06, D-F06-114, A-F06-69).
//!
//! Every recipe here is about `engine.example`, a subject that does not exist.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeMap;
use std::sync::Arc;

use common::example::{self, MODEL, MODEL_FILE};
use common::{release_of, serve_facts, sources};
use fire_kb::Release;
use fire_recipe::{Capabilities, resolve, select};
use fire_types::KbRef;
use fire_types::action::{ActionBody, ParamValue};
use fire_types::kb::IndexName;
use fire_types::service::{Drafter, Drafting};
use serde_json::{Value, json};

/// The pin that stands for the file that drafts.
const DRAFTER: &str = "example.other-format";

/// The made-up serve recipe, with a switch for drafting and, when `declared`, the model's part of
/// role `draft` as a parameter.
fn recipe(declared: bool) -> Value {
    let mut recipe = example::serve();
    recipe["params"]["spec"] = json!({
        "type": "enum", "values": ["off", "own-head", "odd"], "default": "off", "from": "user"
    });
    if declared {
        recipe["params"]["draft_path"] = json!({
            "type": "ref", "ref": "model_part", "part": "draft", "from": "plan"
        });
    }
    recipe
}

/// A release with the made-up subject and `recipe`, its engine's article stating `drafting`, and
/// its service started with the parameter `draft_path` when `handed`.
fn release_with(recipe: &Value, drafting: Option<Value>, handed: bool) -> Arc<Release> {
    let mut article = example::article("slots");
    if let Some(drafting) = drafting {
        article["meta"]["drafting"] = drafting;
    }
    let mut files = example::files(vec![example::entry(recipe, "S1")], "slots");
    files.insert(
        IndexName::Articles.bundle_path(),
        serde_json::to_vec(&json!({
            "schema": "ever-fire/kb@1", "index": "articles",
            "token_estimator": "chars-div-4", "items": [article]
        }))
        .unwrap(),
    );
    if handed {
        let mut services = example::services();
        services[0]["service"]["exec"]["args"]
            .as_array_mut()
            .unwrap()
            .extend([json!("--drafter"), json!("{draft_path}")]);
        files.insert(
            IndexName::Services.bundle_path(),
            serde_json::to_vec(&json!({
                "schema": "ever-fire/kb@1", "index": "services", "items": services
            }))
            .unwrap(),
        );
    }
    release_of(&files)
}

/// The build has a part that drafts, the recipe declares it, and the engine is started with it.
#[derive(Clone, Copy, PartialEq)]
enum Part {
    /// The build has none, and nothing asks for it.
    Absent,
    /// The build has it and the engine is started without it.
    Unused,
    /// The engine is started with it.
    Handed,
}

/// What the registered instance says of drafting, with the switch at `spec` when one is chosen.
fn drafting(stated: Option<Value>, part: Part, spec: Option<&str>) -> Option<Drafting> {
    let recipe = recipe(part != Part::Absent);
    let release = release_with(&recipe, stated, part == Part::Handed);
    let typed = example::typed(&recipe);
    let facts = example::machine();
    let mut sources = sources(&facts, &serve_facts(), MODEL, MODEL_FILE);
    if part != Part::Absent {
        let model = sources.model.as_mut().unwrap();
        model.parts = BTreeMap::from([("draft".to_owned(), KbRef::from(DRAFTER))]);
    }
    if let Some(spec) = spec {
        sources
            .user
            .insert("spec".to_owned(), ParamValue::Enum(spec.to_owned()));
    }
    let selection = select(&typed, &release, &facts, &Capabilities::m3());
    let resolved = resolve(&typed, &selection, &sources, &release, 1).unwrap();
    resolved
        .actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Service {
                spec: Some(spec), ..
            } => Some(spec.drafting.clone()),
            _ => None,
        })
        .expect("the recipe registers a service")
}

fn method(name: &str) -> Drafting {
    Drafting {
        method: name.to_owned(),
        drafter: None,
    }
}

fn with_drafter(name: &str) -> Drafting {
    Drafting {
        method: name.to_owned(),
        drafter: Some(Drafter {
            artifact: KbRef::from(DRAFTER),
            sha256: example::SHA.to_owned(),
        }),
    }
}

#[test]
fn a_release_that_states_nothing_says_nothing_unless_a_drafter_is_handed_over() {
    assert_eq!(drafting(None, Part::Absent, None), None);
    assert_eq!(drafting(None, Part::Unused, None), None);
    assert_eq!(
        drafting(None, Part::Handed, None),
        Some(with_drafter(Drafting::DRAFT_MODEL))
    );
}

#[test]
fn a_method_that_is_always_on_is_said_with_the_file_that_drafts() {
    let own = || Some(json!({ "example-server": { "method": "own-head" } }));
    assert_eq!(
        drafting(own(), Part::Handed, None),
        Some(method("own-head"))
    );
    assert_eq!(
        drafting(own(), Part::Absent, None),
        Some(method("own-head"))
    );
    let with_part = || Some(json!({ "example-server": { "method": "head", "part": "draft" } }));
    assert_eq!(
        drafting(with_part(), Part::Handed, None),
        Some(with_drafter("head"))
    );
    // Started without the file, it drafts nothing.
    for part in [Part::Absent, Part::Unused] {
        assert_eq!(
            drafting(with_part(), part, None),
            Some(method(Drafting::NONE))
        );
    }
    // Another service's statement is none of this one's.
    let other = json!({ "example-quiet": { "method": "own-head" } });
    assert_eq!(drafting(Some(other), Part::Absent, None), None);
}

#[test]
fn a_method_a_parameter_chooses_follows_its_value() {
    let chosen = |spec: Option<&str>| {
        let stated = json!({ "example-server": {
            "param": "spec", "methods": { "off": "none", "own-head": "head" }
        } });
        drafting(Some(stated), Part::Absent, spec)
    };
    assert_eq!(chosen(None), Some(method(Drafting::NONE)));
    assert_eq!(chosen(Some("own-head")), Some(method("head")));
    // A value the article does not list is not known, and not "off".
    assert_eq!(chosen(Some("odd")), Some(method(Drafting::UNSTATED)));
}

#[test]
fn a_statement_this_fire_cannot_read_is_not_known_rather_than_off() {
    for odd in [
        json!({ "by": "moonlight" }),
        json!({ "method": "head", "param": "spec" }),
    ] {
        let stated = json!({ "example-server": odd });
        assert_eq!(
            drafting(Some(stated), Part::Absent, None),
            Some(method(Drafting::UNSTATED))
        );
    }
}
