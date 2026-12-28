// SPDX-License-Identifier: Apache-2.0
//! A compiled knowledge-base release, read through the types (specs F04, F05, F06 and F10).
//!
//! `index/models.json` and `index/policy.json` carry model entries and policy blocks as open
//! JSON, and the catalog, the planner and the ranking read them through
//! `ModelEntry::from_meta`, `FamilyEntry::from_meta`, `IntentsPolicy::from_open`,
//! `ThresholdsPolicy::from_open` and `LicencesPolicy::from_open`; `index/results.json` carries the
//! prior table typed. `index/recipes.json`, `index/services.json` and `index/adapters.json`
//! carry each recipe, service definition and adapter as an open object, and they are read
//! through `Recipe`, `ServiceDefinition` and `AdapterDefinition`, which are closed. A type that
//! drifted from what the knowledge base's compiler really writes would pass every unit test
//! written from the schema and fail on the first real release — which is how four of the six
//! defects of the first milestone were found.
//!
//! So these tests read a **real** release: the one whose indices are checked in under
//! `tests/kb/edge-66/`, copied byte for byte out of a synced release. Point
//! `FIRE_KB_INDEX_DIR` at the `index/` folder of another compiled bundle or synced release
//! (`<state root>/kb/releases/<n>/index`) to read that one instead; every entry in it must read.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::PathBuf;

use fire_types::StepKind;
use fire_types::kb::{
    AdaptersIndex, ArtifactsIndex, FamilyEntry, IntentsPolicy, LicencesPolicy, ModelEntry,
    ModelsIndex, PolicyIndex, RecipesIndex, ResultsIndex, ServicesIndex, ThresholdsPolicy,
};
use fire_types::recipe::{Recipe, RecipeStep, Rollback};
use fire_types::service::{AdapterDefinition, Lifecycle, ServiceDefinition};
use serde_json::Value;

const INDEX_DIR: &str = "FIRE_KB_INDEX_DIR";

/// The release this repository keeps a whole copy of.
fn checked_in() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/kb/edge-66/index")
}

/// The `index/` folder the tests read, and whether it is the checked-in one.
fn index_dir() -> (PathBuf, bool) {
    let named = std::env::var_os(INDEX_DIR).map(PathBuf::from);
    let checked_in_one = named.is_none();
    let dir = named.unwrap_or_else(checked_in);
    assert!(
        dir.is_dir(),
        "{} is not a folder (set {INDEX_DIR} to the `index/` folder of a release, or unset it)",
        dir.display()
    );
    (dir, checked_in_one)
}

fn read(dir: &std::path::Path, name: &str) -> String {
    fs::read_to_string(dir.join(name))
        .unwrap_or_else(|error| panic!("{name} cannot be read from {}: {error}", dir.display()))
}

/// The word an enumeration member is written as.
fn word<T: serde::Serialize>(member: &T) -> String {
    serde_json::to_value(member)
        .unwrap()
        .as_str()
        .expect("a member is written as a word")
        .to_owned()
}

/// Whether two documents say the same thing: equal member for member, with a number equal to
/// a number of the same value however it is written. A predicate holds its numbers as
/// floating point (spec F03), so a `2` a recipe compares a fact with is written back as `2.0`;
/// it is the same condition.
fn same(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len()
                && x.iter()
                    .all(|(key, value)| y.get(key).is_some_and(|other| same(value, other)))
        }
        (Value::Array(x), Value::Array(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(value, other)| same(value, other))
        }
        (Value::Number(x), Value::Number(y)) => x == y || x.as_f64() == y.as_f64(),
        _ => a == b,
    }
}

#[test]
fn every_entry_of_a_compiled_release_reads_through_the_types() {
    let (dir, _) = index_dir();
    let read = |name: &str| read(&dir, name);

    let mut problems = Vec::new();

    let models: ModelsIndex = serde_json::from_str(&read("models.json")).expect("models.json");
    for meta in &models.models {
        match ModelEntry::from_meta(meta) {
            Ok(entry) => {
                // What the schema asks of a text model, which the type itself keeps optional.
                if entry.slot == fire_types::kb::Slot::Text
                    && (entry.context.is_none() || entry.architecture.is_none())
                {
                    problems.push(format!(
                        "{}: a text model without `context` or `architecture`",
                        meta.id
                    ));
                }
            }
            Err(error) => problems.push(format!("{}: {error}", meta.id)),
        }
    }
    for meta in &models.families {
        if let Err(error) = FamilyEntry::from_meta(meta) {
            problems.push(format!("{}: {error}", meta.id));
        }
    }

    let policy: PolicyIndex = serde_json::from_str(&read("policy.json")).expect("policy.json");
    let mut ladder = 0;
    if let Some(block) = &policy.intents {
        match IntentsPolicy::from_open(block) {
            Ok(intents) => ladder = intents.quant_ladder.len(),
            Err(error) => problems.push(format!("policy.intents: {error}")),
        }
    }
    if let Some(block) = &policy.thresholds
        && let Err(error) = ThresholdsPolicy::from_open(block)
    {
        problems.push(format!("policy.thresholds: {error}"));
    }
    if let Some(block) = &policy.licences
        && let Err(error) = LicencesPolicy::from_open(block)
    {
        problems.push(format!("policy.licences: {error}"));
    }

    // The prior table is typed in the index itself, so a row that does not fit fails here with
    // the reader's own message naming it.
    let results: ResultsIndex = match serde_json::from_str(&read("results.json")) {
        Ok(results) => results,
        Err(error) => panic!("results.json of {} does not read: {error}", dir.display()),
    };
    for prior in &results.priors {
        if !prior.range().is_usable() {
            problems.push(format!(
                "{}: its low end, value and high end are not positive and in order",
                prior.id
            ));
        }
    }

    assert!(
        problems.is_empty(),
        "the release in {} carries entries this Fire cannot read:\n  {}",
        dir.display(),
        problems.join("\n  ")
    );
    println!(
        "{} model entries, {} families, {} prior rows and a ladder of {} labels read from {}",
        models.models.len(),
        models.families.len(),
        results.priors.len(),
        ladder,
        dir.display()
    );
}

/// Every recipe of a real compiled release reads through the closed type, and what it reads is
/// what the index carries (spec F04, D-F04-5 and A-F04-2).
#[test]
fn every_recipe_of_a_compiled_release_reads() {
    let (dir, checked_in_one) = index_dir();
    let index: RecipesIndex =
        serde_json::from_str(&read(&dir, "recipes.json")).expect("recipes.json");

    let mut problems = Vec::new();
    let mut kinds = HashSet::new();
    let mut verbs = BTreeSet::new();
    for entry in &index.items {
        let open = serde_json::to_value(&entry.recipe).unwrap();
        let recipe: Recipe = match serde_json::from_value(open.clone()) {
            Ok(recipe) => recipe,
            Err(error) => {
                problems.push(format!("{}: {error}", entry.path));
                continue;
            }
        };
        // Nothing was dropped and nothing was added on the way through the type: written back,
        // the recipe is the object the index carries, member for member.
        if !same(&serde_json::to_value(&recipe).unwrap(), &open) {
            problems.push(format!(
                "{}: the recipe does not come back out of the type as it went in",
                entry.path
            ));
        }
        // The index's computed facts are about this recipe's own variants.
        let ours: BTreeSet<&str> = recipe.variants.iter().map(|it| it.id.as_str()).collect();
        let theirs: BTreeSet<&str> = entry.variants.iter().map(|it| it.id.as_str()).collect();
        if ours != theirs {
            problems.push(format!(
                "{}: the recipe's variants are {ours:?} and the index's facts are about {theirs:?}",
                entry.path
            ));
        }
        verbs.insert(word(&recipe.verb));
        for variant in &recipe.variants {
            let declared: &[RecipeStep] = match &variant.rollback {
                Rollback::Auto => &[],
                Rollback::Steps(steps) => steps,
            };
            for step in variant.steps.iter().chain(&variant.verify).chain(declared) {
                kinds.insert(step.kind());
            }
        }
    }
    assert!(
        problems.is_empty(),
        "the release in {} carries recipes this Fire cannot read:\n  {}",
        dir.display(),
        problems.join("\n  ")
    );
    assert_ne!(index.items.len(), 0, "the release carries recipes");
    if checked_in_one {
        // The first path's three verbs on an engine, and the step kinds they use.
        for verb in ["install", "serve", "verify"] {
            assert!(verbs.contains(verb), "no `{verb}` recipe");
        }
        for kind in [
            StepKind::Fetch,
            StepKind::Unpack,
            StepKind::Run,
            StepKind::Service,
            StepKind::HttpCheck,
        ] {
            assert!(kinds.contains(&kind), "no step of kind {kind:?}");
        }
    }
    println!(
        "{} recipes with steps of {} kinds read from {}",
        index.items.len(),
        kinds.len(),
        dir.display()
    );
}

/// Every service definition and adapter of a real compiled release reads through its closed
/// type (spec F10, D-F10-9 and A-F10-1; spec F11, D-F11-13).
#[test]
fn every_service_and_adapter_of_a_compiled_release_reads() {
    let (dir, checked_in_one) = index_dir();
    let services: ServicesIndex =
        serde_json::from_str(&read(&dir, "services.json")).expect("services.json");
    let adapters: AdaptersIndex =
        serde_json::from_str(&read(&dir, "adapters.json")).expect("adapters.json");

    let mut problems = Vec::new();
    let mut managed = 0;
    for entry in &services.items {
        let open = serde_json::to_value(&entry.service).unwrap();
        match serde_json::from_value::<ServiceDefinition>(open.clone()) {
            Ok(definition) => {
                if !same(&serde_json::to_value(&definition).unwrap(), &open) {
                    problems.push(format!(
                        "{}: its service does not come back out of the type as it went in",
                        entry.engine
                    ));
                }
                if definition.lifecycle == Lifecycle::Managed {
                    managed += 1;
                    // What the schema requires of a service Fire starts itself.
                    if definition.exec.is_none()
                        || definition.stop.is_none()
                        || definition.restart.is_none()
                        || definition.hardening.is_none()
                        || definition.api.is_none()
                    {
                        problems.push(format!(
                            "{}: a managed service that leaves out what the schema requires of one",
                            entry.engine
                        ));
                    }
                }
            }
            Err(error) => problems.push(format!("{}: {error}", entry.engine)),
        }
    }
    for entry in &adapters.items {
        let open = serde_json::to_value(&entry.adapter).unwrap();
        match serde_json::from_value::<AdapterDefinition>(open.clone()) {
            Ok(adapter) => {
                if !same(&serde_json::to_value(&adapter).unwrap(), &open) {
                    problems.push(format!(
                        "{}: its adapter does not come back out of the type as it went in",
                        entry.engine
                    ));
                }
            }
            Err(error) => problems.push(format!("{}: {error}", entry.engine)),
        }
    }
    assert!(
        problems.is_empty(),
        "the release in {} carries services or adapters this Fire cannot read:\n  {}",
        dir.display(),
        problems.join("\n  ")
    );
    if checked_in_one {
        assert_ne!(
            managed, 0,
            "the release carries a service Fire starts itself"
        );
        assert_ne!(adapters.items.len(), 0, "the release carries an adapter");
    }
    println!(
        "{} service definitions and {} adapters read from {}",
        services.items.len(),
        adapters.items.len(),
        dir.display()
    );
}

/// A pin's archive facts are read by name, and one that states none states none (spec F04,
/// D-F04-32 and D-F04-39).
#[test]
fn a_pin_states_its_format_and_what_it_unpacks_to_or_states_neither() {
    let (dir, checked_in_one) = index_dir();
    let index: ArtifactsIndex =
        serde_json::from_str(&read(&dir, "artifacts.json")).expect("artifacts.json");
    let mut sized = 0;
    for entry in &index.items {
        let pin = &entry.pin;
        // Typed fields are not left behind among the ones another spec owns.
        for name in ["format", "unpacked_bytes", "entries"] {
            assert!(!pin.extra.contains_key(name), "{}: `{name}`", pin.id);
        }
        // Only an archive has an unpacked size and a number of entries, and it then states
        // its format: the unpack is never guessed.
        if pin.unpacked_bytes.is_some() || pin.entries.is_some() {
            assert!(pin.format.is_some(), "{}", pin.id);
            sized += 1;
        }
        // Not stated is absent: no nought stands in for an unknown size.
        assert_ne!(pin.unpacked_bytes, Some(0), "{}", pin.id);
        assert_ne!(pin.entries, Some(0), "{}", pin.id);
    }
    if checked_in_one {
        assert_ne!(sized, 0, "the release states what one archive unpacks to");
        assert!(
            index
                .items
                .iter()
                .any(|entry| entry.pin.unpacked_bytes.is_none()),
            "the release has a pin that does not state it"
        );
    }
    println!(
        "{} pins, {sized} of which state what they unpack to, read from {}",
        index.items.len(),
        dir.display()
    );
}
