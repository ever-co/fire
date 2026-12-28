// SPDX-License-Identifier: Apache-2.0
//! The model half over a **real** compiled release and a **recorded** machine (spec F04,
//! A-F04-2, A-F04-5, A-F04-11 as far as a plan goes).
//!
//! The release is the knowledge base's own output, checked in byte for byte beside the shared
//! types (`crates/fire-types/tests/kb/edge-75`), or the `index/` folder `FIRE_KB_INDEX_DIR`
//! names. The machine is the recorded profile of the first path's reference machine. Nothing
//! of the release's content is written in this file: recipes are found by their subject's
//! type and their verb, and what an engine is started with is compared with the plan's facts,
//! never with an option's name.
//!
//! `FIRE_RECIPE_REPORT=<file>` writes what `select`, `resolve` and `preview` give for every
//! recipe as one JSON document, for a person to read.

// A test reads top to bottom as one account of one rule; splitting it would hide the rule.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

mod common;

use common::{compiled, recorded_windows, serve_facts, sources};
use fire_kb::Release;
use fire_recipe::{
    Capabilities, canonical, check, digest, preview, read, resolve, select, store_model,
};
use fire_types::action::ActionBody;
use fire_types::kb::ArticleType;
use fire_types::recipe::{ArgvItem, ParamDefault, Recipe, Value as Written, Verb};
use fire_types::service::{ResolvedValue, ServedWith, ServiceDefinition, ServiceRef};
use fire_types::{KbRef, SafetyClass, StepKind};
use serde_json::{Value, json};

/// The context the test's plan states, in tokens: a value no recipe and no release holds.
const CONTEXT: u64 = 6144;

fn recipes(release: &Release) -> Vec<Recipe> {
    release
        .recipes()
        .iter()
        .map(|entry| read(entry).unwrap_or_else(|finding| panic!("{:?}: {finding}", entry.id())))
        .collect()
}

/// The recipes of the release's engines: the first path's.
fn of_an_engine<'a>(release: &Release, recipes: &'a [Recipe]) -> Vec<&'a Recipe> {
    recipes
        .iter()
        .filter(|recipe| {
            release
                .article(recipe.subject.as_str())
                .is_some_and(|article| article.article_type == ArticleType::Engine)
        })
        .collect()
}

/// A model of the catalog that `engine` runs, and its file: the one
/// `FIRE_RECIPE_MODEL_ARTIFACT` names, else the first the catalog lists.
fn a_model_for(release: &Release, engine: &KbRef) -> (String, String) {
    let wanted = std::env::var("FIRE_RECIPE_MODEL_ARTIFACT").ok();
    for model in &release.models().models {
        let Some(files) = model.field("artifacts").and_then(Value::as_array) else {
            continue;
        };
        for file in files {
            let runs = file["engines"]
                .as_array()
                .is_some_and(|engines| engines.iter().any(|found| found == engine.as_str()));
            let artifact = file["artifact"].as_str().unwrap_or_default();
            if runs && wanted.as_deref().is_none_or(|wanted| wanted == artifact) {
                return (model.id.clone(), artifact.to_owned());
            }
        }
    }
    panic!("the catalog lists no model for {engine}");
}

#[test]
fn every_recipe_of_a_compiled_release_reads() {
    let release = compiled();
    let recipes = recipes(&release);
    assert_ne!(recipes.len(), 0, "the release carries recipes");
    if std::env::var_os("FIRE_KB_INDEX_DIR").is_none() {
        // Release 75: the six of release 66 and the second engine's install.
        assert_eq!(recipes.len(), 7);
    }
    // The three of the first path's engine are among them.
    let verbs: Vec<Verb> = of_an_engine(&release, &recipes)
        .iter()
        .map(|recipe| recipe.verb)
        .collect();
    for verb in [Verb::Install, Verb::Serve, Verb::Verify] {
        assert!(verbs.contains(&verb), "{verb:?}");
    }
}

#[test]
fn every_recipe_of_a_compiled_release_passes_fires_own_check() {
    let release = compiled();
    for recipe in recipes(&release) {
        assert_eq!(check(&recipe, &release), Vec::new(), "{}", recipe.id);
    }
}

#[test]
fn every_recipe_selects_or_says_why_on_the_recorded_machine() {
    let release = compiled();
    let machine = recorded_windows(&release);
    for recipe in recipes(&release) {
        let selection = select(&recipe, &release, &machine, &Capabilities::m3());
        if selection.variant().is_some() {
            assert_eq!(selection.code(), None, "{}", recipe.id);
        } else {
            // Nothing is selected in silence: a code, and a reason for every variant.
            assert!(selection.code().is_some(), "{}", recipe.id);
            assert_eq!(
                selection.reasons().len(),
                recipe.variants.len(),
                "{}",
                recipe.id
            );
        }
        // The answer is the same whatever order the file lists the variants in.
        let mut reversed = recipe.clone();
        reversed.variants.reverse();
        let again = select(&reversed, &release, &machine, &Capabilities::m3());
        assert_eq!(
            again.variant().map(|variant| &variant.id),
            selection.variant().map(|variant| &variant.id),
            "{}",
            recipe.id
        );
        assert_eq!(again.unknown(), selection.unknown());
    }
}

/// The arguments of the definition a recipe registers, beside what they were resolved to.
fn registered(
    release: &Release,
    recipe: &Recipe,
    actions: &[fire_types::Action],
) -> Option<(ServiceDefinition, Vec<ResolvedValue>, ServedWith)> {
    actions.iter().find_map(|action| match action.body() {
        ActionBody::Service {
            spec: Some(spec),
            definition,
            ..
        } => {
            let entry = release.services().items.iter().find(|entry| {
                entry.engine == recipe.subject.as_str()
                    && entry.service["id"] == definition.as_str()
            })?;
            let read: ServiceDefinition =
                serde_json::from_value(serde_json::to_value(&entry.service).ok()?).ok()?;
            Some((read, spec.exec.args.clone(), spec.serve))
        }
        _ => None,
    })
}

#[test]
fn the_first_path_resolves_on_the_recorded_machine() {
    let release = compiled();
    let recipes = recipes(&release);
    let engine = of_an_engine(&release, &recipes);
    let subject = engine[0].subject.clone();
    let (model, artifact) = a_model_for(&release, &subject);
    let machine =
        recorded_windows(&release).with(json!({ "plan": { "context": CONTEXT, "sequences": 1 } }));
    let serve = serve_facts();
    let build = Capabilities::m3();

    // The plan's list, in the order F09 places it: install, the model, serve, verify.
    let mut actions: Vec<fire_types::Action> = Vec::new();
    let mut report = Vec::new();
    for verb in [Verb::Install, Verb::Serve, Verb::Verify] {
        let recipe = engine
            .iter()
            .find(|recipe| recipe.verb == verb)
            .unwrap_or_else(|| panic!("the engine has a {verb:?} recipe"));
        if verb == Verb::Serve {
            let n = u32::try_from(actions.len()).unwrap() + 1;
            actions.push(
                store_model(
                    "text",
                    &KbRef::from(artifact.as_str()),
                    &release,
                    &machine,
                    n,
                )
                .unwrap(),
            );
        }
        let selection = select(recipe, &release, &machine, &build);
        assert!(
            selection.variant().is_some(),
            "{}: {:?}",
            recipe.id,
            selection.reasons()
        );
        assert_eq!(selection.unknown(), [] as [&str; 0], "{}", recipe.id);
        let classified = selection.classified().unwrap().clone();
        // Nothing on this path needs elevation or leaves Fire's own folder.
        assert!(classified.safety <= SafetyClass::S1, "{}", recipe.id);
        let sources = sources(&machine, &serve, &model, &artifact);
        let first = u32::try_from(actions.len()).unwrap() + 1;
        let resolved = resolve(recipe, &selection, &sources, &release, first)
            .unwrap_or_else(|refused| panic!("{}: {refused:?}", recipe.id));
        assert_eq!(resolved.actions.len(), {
            let variant = selection.variant().unwrap();
            variant.steps.len() + variant.verify.len()
        });

        if let Some((definition, args, served)) = registered(&release, recipe, &resolved.actions) {
            // What the plan was computed for reaches the engine, each as an element of its own:
            // wherever the definition's argument is the parameter that reads the fact, the
            // resolved argument is the plan's number and nothing else.
            assert_eq!(
                served,
                ServedWith {
                    context: Some(CONTEXT),
                    sequences: 1
                }
            );
            let declared = &definition.exec.as_ref().unwrap().args;
            assert_eq!(args.len(), declared.len(), "no element was added or lost");
            let mut applied = Vec::new();
            let mut stated = 0;
            for (written, resolved) in declared.iter().zip(&args) {
                let ArgvItem::Value(Written::Ref(reference)) = written else {
                    assert_eq!(
                        serde_json::to_value(resolved).unwrap(),
                        serde_json::to_value(written).unwrap(),
                        "a literal is handed over as it is written"
                    );
                    continue;
                };
                if ServiceRef::of(reference) == Some(ServiceRef::Port) {
                    assert_eq!(
                        resolved,
                        &ResolvedValue::Late {
                            late: ServiceRef::Port
                        }
                    );
                    continue;
                }
                let param = &recipe.params[reference.name()];
                let fact = param.fact.as_ref().map(ToString::to_string);
                match (fact.as_deref(), &param.default) {
                    (Some("plan.context"), _) => {
                        assert_eq!(resolved, &ResolvedValue::Text(CONTEXT.to_string()));
                        applied.push("plan.context");
                    }
                    (Some("plan.sequences"), _) => {
                        assert_eq!(resolved, &ResolvedValue::Text("1".to_owned()));
                        applied.push("plan.sequences");
                    }
                    // A stated value: no fact, nobody answered, so the recipe's own default
                    // reaches the engine as it is written.
                    (None, Some(ParamDefault::Int(value))) => {
                        assert_eq!(resolved, &ResolvedValue::Text(value.to_string()));
                        stated += 1;
                    }
                    _ => {}
                }
            }
            assert_eq!(applied, ["plan.context", "plan.sequences"]);
            // From release 75 the engine is passed one number the recipe states, not a fact.
            if release.release() >= 75 {
                assert!(stated >= 1, "a stated value reaches the engine");
            }
            // The model file is named by its pin, and no element is a place on a machine.
            assert!(args.contains(&ResolvedValue::Stored {
                stored: KbRef::from(artifact.as_str())
            }));
            assert!(args.contains(&ResolvedValue::Text(model.clone())));
        }
        report.push(json!({
            "recipe": recipe.id,
            "variant": resolved.variant,
            "class": classified.safety,
            "consent": classified.consent,
            "downloads": classified.downloads,
            "bindings": resolved.bindings,
            "actions": resolved.actions,
            "digest": digest(&resolved.actions).as_str(),
        }));
        actions.extend(resolved.actions);
    }

    // The whole list: numbered from one without a gap, previewed row for row, with one digest.
    let numbers: Vec<u32> = actions.iter().map(fire_types::Action::n).collect();
    assert_eq!(
        numbers,
        (1..=u32::try_from(actions.len()).unwrap()).collect::<Vec<u32>>()
    );
    let rows = preview(&actions, &release, &machine);
    assert_eq!(rows.len(), actions.len());
    assert!(rows.iter().all(|row| row.safety <= SafetyClass::S1));
    let fetched: Vec<&str> = rows
        .iter()
        .filter(|row| row.kind == StepKind::Fetch)
        .flat_map(|row| &row.downloads)
        .map(|download| download.artifact.as_str())
        .collect();
    assert_eq!(fetched.len(), 2, "the engine's archive and the model");
    assert_eq!(fetched[1], artifact);
    // No path of a machine, and no port's number, is in what a person approves or in what
    // the digest is taken over.
    let text = canonical(&actions);
    assert!(!text.contains(":\\\\") && !text.contains("/home/") && !text.contains("/Users/"));
    assert_eq!(digest(&actions).as_str().len(), 64);

    if let Some(path) = common::report_to("FIRE_RECIPE_REPORT") {
        let document = json!({
            "release": release.release(),
            "model": model,
            "artifact": artifact,
            "plan": { "context": CONTEXT, "sequences": 1 },
            "recipes": report,
            "preview": rows,
            "actions_sha256": digest(&actions).as_str(),
        });
        std::fs::write(path, serde_json::to_vec_pretty(&document).unwrap()).unwrap();
    }
}

#[test]
fn a_recipe_whose_facts_are_not_known_is_refused_and_says_which() {
    // The other recipes of the release: on this machine, without a plan and without anything
    // installed, each is either resolved or refused with what it lacks — never resolved with
    // a value nobody stated.
    let release = compiled();
    let recipes = recipes(&release);
    let machine = recorded_windows(&release);
    let serve = serve_facts();
    let engine_ids: Vec<&KbRef> = of_an_engine(&release, &recipes)
        .iter()
        .map(|recipe| &recipe.id)
        .collect();
    for recipe in recipes
        .iter()
        .filter(|recipe| !engine_ids.contains(&&recipe.id))
    {
        let selection = select(recipe, &release, &machine, &Capabilities::m3());
        let mut sources = fire_recipe::Sources::of(&machine);
        sources.serve = Some(serve);
        match resolve(recipe, &selection, &sources, &release, 1) {
            Ok(resolved) => assert_ne!(resolved.actions.len(), 0, "{}", recipe.id),
            Err(refused) => {
                assert!(
                    !refused.unresolved.is_empty() || !refused.findings.is_empty(),
                    "{}",
                    recipe.id
                );
                if selection.variant().is_none() {
                    assert_eq!(Some(refused.code()), selection.code(), "{}", recipe.id);
                }
            }
        }
    }
}
