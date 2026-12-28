// SPDX-License-Identifier: Apache-2.0
//! The shapes the knowledge base asked for in M4 (spec F04 §12): a program per system
//! (A-F04-43) and a conditional argument that adds a reference (A-F04-45).
//!
//! Every recipe here is about `engine.example`, a subject that does not exist, written inside
//! the test in the shape the signed schema allows.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use common::example::{self, MODEL, MODEL_FILE};
use common::{release_of, serve_facts, sources};
use fire_kb::{Facts, JsonFacts, Release};
use fire_recipe::{Capabilities, Refused, Resolved, check, read, resolve, select};
use fire_types::ActionCode;
use fire_types::action::ActionBody;
use fire_types::kb::{IndexName, RecipeEntry};
use fire_types::recipe::Recipe;
use fire_types::service::{ResolvedValue, ServiceSpec};
use serde_json::{Value, json};

/// The made-up serve recipe with one variant per system, each the Windows one under another
/// condition: what changes between them is only where the definition's program is.
fn serve_on_every_system() -> Value {
    let mut recipe = example::serve();
    let windows = recipe["variants"][0].clone();
    let variants: Vec<Value> = ["windows", "linux", "macos"]
        .into_iter()
        .map(|family| {
            let mut variant = windows.clone();
            variant["id"] = json!(family);
            variant["when"] = json!({ "fact": "os.family", "eq": family });
            variant
        })
        .collect();
    recipe["variants"] = json!(variants);
    recipe
}

/// A release with the made-up subject, `recipe`, and the made-up server's definition changed by
/// `change`.
fn release_with(recipe: &Value, change: impl Fn(&mut Value)) -> Arc<Release> {
    let mut services = example::services();
    change(&mut services[0]["service"]);
    let mut files = example::files(vec![example::entry(recipe, "S1")], "slots");
    files.insert(
        IndexName::Services.bundle_path(),
        serde_json::to_vec(&json!({
            "schema": "ever-fire/kb@1", "index": "services", "items": services
        }))
        .unwrap(),
    );
    release_of(&files)
}

fn typed(recipe: &Value) -> Recipe {
    let entry: RecipeEntry = serde_json::from_value(example::entry(recipe, "S1")).unwrap();
    read(&entry).unwrap()
}

/// The made-up machine, on `family`.
fn machine_on(family: &str) -> JsonFacts {
    JsonFacts::new(json!({
        "os": { "family": family, "arch": "x86_64" },
        "cpu": { "cores": { "performance": 4, "logical": 8 } },
        "network": { "metered": false },
        "plan": { "context": 8192, "sequences": 1 }
    }))
}

fn plan(release: &Release, recipe: &Recipe, facts: &dyn Facts) -> Result<Resolved, Refused> {
    let serve = serve_facts();
    let selection = select(recipe, release, facts, &Capabilities::m3());
    let sources = sources(facts, &serve, MODEL, MODEL_FILE);
    resolve(recipe, &selection, &sources, release, 1)
}

fn registered(resolved: &Resolved) -> ServiceSpec {
    resolved
        .actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Service {
                spec: Some(spec), ..
            } => Some((**spec).clone()),
            _ => None,
        })
        .expect("the recipe registers a service")
}

// ── a program per system (A-F04-43) ──────────────────────────────────────────

#[test]
fn a_program_per_system_resolves_to_the_path_for_the_machines_family() {
    let recipe = serve_on_every_system();
    let release = release_with(&recipe, |service| {
        service["exec"]["bin"] = json!({
            "windows": "{engine_dir}/example-server.exe",
            "linux": "{engine_dir}/example-{pin.build}/example-server"
        });
    });
    let typed = typed(&recipe);
    assert_eq!(check(&typed, &release), Vec::new());

    let windows = registered(&plan(&release, &typed, &machine_on("windows")).unwrap());
    assert_eq!(windows.exec.bin, "engines/example/b1/example-server.exe");
    let linux = registered(&plan(&release, &typed, &machine_on("linux")).unwrap());
    assert_eq!(
        linux.exec.bin,
        "engines/example/b1/example-b1/example-server"
    );
    // Everything else the instance is registered with is the same on both.
    assert_eq!(windows.exec.args, linux.exec.args);
    assert_eq!(windows.ready, linux.ready);

    // A family the definition names no program for: the release contradicts itself, at plan
    // time, and the field and the family are named.
    let refused = plan(&release, &typed, &machine_on("macos")).unwrap_err();
    let finding = refused.findings.first().expect("one finding");
    assert_eq!(finding.code, ActionCode::RecipeInvalid);
    assert!(finding.field.ends_with("exec.bin"), "{finding:?}");
    assert!(finding.detail.contains("`macos`"), "{finding:?}");
}

#[test]
fn one_program_for_every_system_resolves_as_before() {
    let recipe = serve_on_every_system();
    let untouched = release_with(&recipe, |_| {});
    let typed = typed(&recipe);
    for family in ["windows", "linux", "macos"] {
        let resolved = plan(&untouched, &typed, &machine_on(family)).unwrap();
        assert_eq!(
            registered(&resolved).exec.bin,
            "engines/example/b1/example-server.exe",
            "{family}"
        );
    }
}

#[test]
fn every_program_of_a_definition_is_checked() {
    let recipe = serve_on_every_system();
    let release = release_with(&recipe, |service| {
        service["exec"]["bin"] = json!({
            "windows": "{engine_dir}/example-server.exe",
            "linux": "{nowhere}/example-server"
        });
    });
    let findings = check(&typed(&recipe), &release);
    assert!(
        findings
            .iter()
            .any(|finding| finding.code == ActionCode::RecipeInvalid
                && finding.field.ends_with("exec.bin.linux")),
        "{findings:?}"
    );
    // The family that is right is not named.
    assert!(
        findings
            .iter()
            .all(|finding| !finding.field.ends_with("exec.bin.windows")),
        "{findings:?}"
    );
}

// ── a conditional argument that adds a reference (A-F04-45) ──────────────────

/// The made-up serve recipe whose server is handed `--workers` and the thread count only when
/// `verbose` is on.
fn with_conditional_reference(then: &str) -> (Value, Arc<Release>) {
    let recipe = example::serve();
    let release = release_with(&recipe, |service| {
        let args = service["exec"]["args"].as_array_mut().unwrap();
        // The made-up definition passes `--workers {threads}` unconditionally; here it is
        // passed under the condition instead.
        let at = args.iter().position(|arg| arg == "--workers").unwrap();
        args.drain(at..at + 2);
        args.push(json!({ "if": "verbose", "then": "--workers" }));
        args.push(json!({ "if": "verbose", "then": then }));
    });
    (recipe, release)
}

#[test]
fn a_conditional_reference_adds_the_parameters_value_only_when_its_condition_holds() {
    let (recipe, release) = with_conditional_reference("{threads}");
    let typed = typed(&recipe);
    assert_eq!(check(&typed, &release), Vec::new());

    let quiet = registered(&plan(&release, &typed, &example::machine()).unwrap());
    assert!(
        !quiet
            .exec
            .args
            .contains(&ResolvedValue::Text("--workers".to_owned())),
        "{:?}",
        quiet.exec.args
    );

    let facts = example::machine();
    let serve = serve_facts();
    let mut sources_user = sources(&facts, &serve, MODEL, MODEL_FILE);
    sources_user.user.insert(
        "verbose".to_owned(),
        fire_types::action::ParamValue::Bool(true),
    );
    let selection = select(&typed, &release, &facts, &Capabilities::m3());
    let chatty = registered(&resolve(&typed, &selection, &sources_user, &release, 1).unwrap());
    let args = &chatty.exec.args;
    let at = args
        .iter()
        .position(|arg| *arg == ResolvedValue::Text("--workers".to_owned()))
        .expect("the option is added");
    // The parameter's value, whole, right after it: the machine's performance cores.
    assert_eq!(args[at + 1], ResolvedValue::Text("4".to_owned()));
}

#[test]
fn a_conditional_reference_is_held_to_the_rules_of_any_argument() {
    // A name the recipe does not declare.
    let (recipe, release) = with_conditional_reference("{nobody}");
    let findings = check(&typed(&recipe), &release);
    assert!(
        findings
            .iter()
            .any(|finding| finding.code == ActionCode::RecipeInvalid
                && finding.detail.contains("names no parameter")),
        "{findings:?}"
    );
    // A `bool`, which is only ever a condition.
    let (recipe, release) = with_conditional_reference("{verbose}");
    let findings = check(&typed(&recipe), &release);
    assert!(
        findings
            .iter()
            .any(|finding| finding.code == ActionCode::RecipeInvalid
                && finding.detail.contains("only ever a condition")),
        "{findings:?}"
    );
}

#[test]
fn a_conditional_that_mixes_text_and_a_reference_is_refused_when_read() {
    let mut recipe = example::install();
    recipe["variants"][0]["verify"][0]["args"] =
        json!(["--about", { "if": "verbose", "then": "--home={engine_dir}" }]);
    let entry: RecipeEntry = serde_json::from_value(example::entry(&recipe, "S1")).unwrap();
    let finding = read(&entry).unwrap_err();
    assert_eq!(finding.code, ActionCode::ArgMixedTemplate);
    assert!(
        finding.field.rsplit('.').next() == Some("then"),
        "{finding:?}"
    );

    // One whole reference reads.
    recipe["variants"][0]["verify"][0]["args"] =
        json!(["--about", { "if": "verbose", "then": "{engine_dir}" }]);
    let entry: RecipeEntry = serde_json::from_value(example::entry(&recipe, "S1")).unwrap();
    assert!(read(&entry).is_ok());
}

// ── the other two shapes, read and not yet carried out ───────────────────────

#[test]
fn a_variants_backend_reads_and_changes_nothing_the_recipe_does() {
    let mut recipe = example::install();
    let release = release_with(&recipe, |_| {});
    let before = plan(&release, &typed(&recipe), &example::machine()).unwrap();
    recipe["variants"][0]["backend"] = json!("vulkan");
    let typed = typed(&recipe);
    assert_eq!(
        typed.variants[0].backend,
        Some(fire_types::kb::priors::Backend::Vulkan)
    );
    let after = plan(&release, &typed, &example::machine()).unwrap();
    assert_eq!(before.actions, after.actions);
    // A word that is no backend does not read.
    recipe["variants"][0]["backend"] = json!("abacus");
    let entry: RecipeEntry = serde_json::from_value(example::entry(&recipe, "S1")).unwrap();
    assert!(read(&entry).is_err());
}

/// An archive laid over the others, and a top folder dropped (spec F04, D-F04-170, D-F04-171):
/// the one action carries both, an action that states neither keeps its bytes, and a build
/// carries them out, so the variant is selected.
#[test]
fn an_unpack_laid_over_and_one_that_drops_its_top_folder_are_one_action() {
    let mut recipe = example::install();
    recipe["variants"][0]["steps"][1]["over"] = json!(["example.unstated"]);
    recipe["variants"][0]["steps"][1]["drop_top_folder"] = json!(true);
    let release = release_with(&recipe, |_| {});
    let typed = typed(&recipe);
    assert_eq!(check(&typed, &release), Vec::new());
    let resolved = plan(&release, &typed, &example::machine()).unwrap();
    let (over, dropped) = resolved
        .actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Unpack {
                over,
                drop_top_folder,
                ..
            } => Some((over.clone(), *drop_top_folder)),
            _ => None,
        })
        .expect("the recipe unpacks");
    assert_eq!(
        over.iter().map(|pin| pin.id.as_str()).collect::<Vec<_>>(),
        ["example.unstated"]
    );
    assert!(dropped);
    // An action that states neither is written as it was before either could be.
    let one = plan(
        &release,
        &self::typed(&example::install()),
        &example::machine(),
    )
    .unwrap();
    let written = serde_json::to_value(one.actions[1].body()).unwrap();
    assert!(written.get("over").is_none(), "{written}");
    assert!(written.get("drop_top_folder").is_none(), "{written}");

    // An archive laid over whose format this build does not read passes the variant over, as
    // the first's would.
    recipe["variants"][0]["steps"][1]["over"] = json!(["example.other-format"]);
    let release = release_with(&recipe, |_| {});
    let typed = self::typed(&recipe);
    let selection = select(&typed, &release, &example::machine(), &Capabilities::m3());
    assert!(selection.variant().is_none());
    assert!(
        selection
            .reasons()
            .iter()
            .any(|reason| reason.code == ActionCode::StepKindNotBuilt
                && reason.step.as_deref() == Some("unpack")
                && reason.detail.contains("format")),
        "{:?}",
        selection.reasons()
    );
}

/// A literal followed by one reference is one value (spec F04, D-F04-172, A-F04-81). A
/// prefixed text is text. A prefixed path, a prefixed stored file and a prefixed value of the
/// start keep their two parts, so the action holds neither a port nor a path of this machine;
/// and `{state_dir}` is a value of the start like the port (spec F10, D-F10-122).
#[test]
fn a_value_after_a_literal_is_one_value_and_keeps_its_two_parts() {
    use fire_types::service::{JoinedValue, ServiceRef};

    let recipe = example::serve();
    let release = release_with(&recipe, |service| {
        let args = service["exec"]["args"].as_array_mut().unwrap();
        args.push(json!({ "prefix": "--listen=127.0.0.1:", "ref": "{port}" }));
        args.push(json!({ "prefix": "--workers=", "ref": "{threads}" }));
        args.push(json!({ "prefix": "--folder=", "ref": "{engine_dir}" }));
        args.push(json!({ "prefix": "--weights=", "ref": "{model_path}" }));
        args.push(json!({ "prefix": "--state=", "ref": "{state_dir}" }));
        args.push(json!("{state_dir}"));
        service["exec"]["env"]["EXAMPLE_ADDRESS"] =
            json!({ "prefix": "127.0.0.1:", "ref": "{port}" });
        service["exec"]["env"]["EXAMPLE_HOME"] = json!("{state_dir}");
    });
    let typed = typed(&recipe);
    assert_eq!(check(&typed, &release), Vec::new());
    let spec = registered(&plan(&release, &typed, &example::machine()).unwrap());
    let joined = |prefix: &str, then: JoinedValue| ResolvedValue::Prefixed {
        prefix: prefix.to_owned(),
        then,
    };
    let late = |late: ServiceRef| JoinedValue::Late { late };
    let args = &spec.exec.args;
    let tail = &args[args.len() - 6..];
    assert_eq!(
        tail[0],
        joined("--listen=127.0.0.1:", late(ServiceRef::Port))
    );
    // Text is joined when the recipe is resolved: the machine's performance cores.
    assert_eq!(tail[1], ResolvedValue::Text("--workers=4".to_owned()));
    assert!(
        matches!(&tail[2], ResolvedValue::Prefixed { prefix, then: JoinedValue::Path { path } }
            if prefix == "--folder=" && path.starts_with("engines/example/")),
        "{:?}",
        tail[2]
    );
    assert_eq!(
        tail[3],
        joined(
            "--weights=",
            JoinedValue::Stored {
                stored: MODEL_FILE.into()
            }
        )
    );
    assert_eq!(tail[4], joined("--state=", late(ServiceRef::StateDir)));
    assert_eq!(
        tail[5],
        ResolvedValue::Late {
            late: ServiceRef::StateDir
        }
    );
    assert_eq!(
        spec.exec.env["EXAMPLE_ADDRESS"],
        joined("127.0.0.1:", late(ServiceRef::Port))
    );
    assert_eq!(
        spec.exec.env["EXAMPLE_HOME"],
        ResolvedValue::Late {
            late: ServiceRef::StateDir
        }
    );
    // As the action is written: a literal and what follows it, nothing joined.
    let written = serde_json::to_value(&spec.exec.args[args.len() - 6]).unwrap();
    assert_eq!(
        written,
        json!({ "prefix": "--listen=127.0.0.1:", "then": { "late": "{port}" } })
    );

    // What may not follow a literal is refused when the recipe is checked, and a caller that
    // resolves without checking is refused too: the secret, and a `bool`.
    for reference in ["{upstream_key}", "{verbose}"] {
        let release = release_with(&recipe, |service| {
            service["exec"]["env"]["EXAMPLE_JOINED"] = json!({ "prefix": "a=", "ref": reference });
        });
        let here = |finding: &fire_recipe::Finding| {
            finding.code == ActionCode::RecipeInvalid
                && finding.field.contains("exec.env.EXAMPLE_JOINED")
        };
        let findings = check(&typed, &release);
        assert!(findings.iter().any(here), "{reference}: {findings:?}");
        let refused = plan(&release, &typed, &example::machine()).unwrap_err();
        assert!(
            refused.findings.iter().any(here),
            "{reference}: {:?}",
            refused.findings
        );
    }
}

#[test]
fn an_unpack_of_several_archives_is_one_action_naming_each_archive() {
    // A second archive into the same folder (D-F04-106): the action carries it, in order.
    let mut recipe = example::install();
    recipe["variants"][0]["steps"][1]["also"] = json!(["example.unstated"]);
    let release = release_with(&recipe, |_| {});
    let typed = typed(&recipe);
    assert_eq!(check(&typed, &release), Vec::new());
    let resolved = plan(&release, &typed, &example::machine()).unwrap();
    let (first, also) = resolved
        .actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Unpack { pin, also, .. } => Some((pin.id.clone(), also.clone())),
            _ => None,
        })
        .expect("the recipe unpacks");
    assert_eq!(first, example::ARCHIVE);
    assert_eq!(
        also.iter().map(|pin| pin.id.as_str()).collect::<Vec<_>>(),
        ["example.unstated"]
    );
    // An action of one archive is written as it was before there could be more.
    let one = plan(
        &release,
        &self::typed(&example::install()),
        &example::machine(),
    )
    .unwrap();
    let written = serde_json::to_value(one.actions[1].body()).unwrap();
    assert!(written.get("also").is_none(), "{written}");

    // A further archive whose format this build does not read passes the variant over, as the
    // first's would.
    recipe["variants"][0]["steps"][1]["also"] = json!(["example.other-format"]);
    let release = release_with(&recipe, |_| {});
    let typed = self::typed(&recipe);
    let selection = select(&typed, &release, &example::machine(), &Capabilities::m3());
    assert!(selection.variant().is_none());
    assert!(
        selection
            .reasons()
            .iter()
            .any(|reason| reason.code == ActionCode::StepKindNotBuilt
                && reason.step.as_deref() == Some("unpack")),
        "{:?}",
        selection.reasons()
    );
}

// ── the plan's placement reaches the engine (A-F04-44) ───────────────────────

/// The made-up serve recipe reading where the plan put the layers, and a release whose server is
/// handed `--on-card` and the count only in a split — or, with `passes` false, never.
fn placing(passes: bool) -> (Value, Arc<Release>) {
    let mut recipe = example::serve();
    recipe["params"]["layers"] = json!({ "type": "int", "range": { "min": 0, "max": 4096 },
                                         "from": "plan", "fact": "plan.layers_on_device" });
    recipe["params"]["split"] = json!({ "type": "bool", "from": "plan", "fact": "plan.split" });
    let release = release_with(&recipe, |service| {
        if passes {
            let args = service["exec"]["args"].as_array_mut().unwrap();
            args.push(json!({ "if": "split", "then": "--on-card" }));
            args.push(json!({ "if": "split", "then": "{layers}" }));
        }
    });
    (recipe, release)
}

/// The made-up machine with a plan that places `on_device` layers on the best device, and the
/// rest in system memory when `split`.
fn machine_with_plan(on_device: u32, split: bool) -> JsonFacts {
    JsonFacts::new(json!({
        "os": { "family": "windows", "arch": "x86_64" },
        "cpu": { "cores": { "performance": 4, "logical": 8 } },
        "network": { "metered": false },
        "plan": { "context": 8192, "sequences": 1, "layers_on_device": on_device, "split": split }
    }))
}

#[test]
fn a_split_is_passed_to_the_engine_and_a_whole_model_is_not() {
    let (recipe, release) = placing(true);
    let typed = typed(&recipe);
    assert_eq!(check(&typed, &release), Vec::new());

    let split = registered(&plan(&release, &typed, &machine_with_plan(20, true)).unwrap());
    let args = &split.exec.args;
    let at = args
        .iter()
        .position(|arg| *arg == ResolvedValue::Text("--on-card".to_owned()))
        .expect("the split is passed");
    assert_eq!(args[at + 1], ResolvedValue::Text("20".to_owned()));

    // The whole model on its device: the arguments are those of a recipe that never mentions
    // the placement.
    let whole = registered(&plan(&release, &typed, &machine_with_plan(32, false)).unwrap());
    let plain_recipe = example::serve();
    let untouched = release_with(&plain_recipe, |_| {});
    let plain = registered(
        &plan(
            &untouched,
            &self::typed(&plain_recipe),
            &machine_with_plan(32, false),
        )
        .unwrap(),
    );
    assert_eq!(whole.exec.args, plain.exec.args);
}

/// A parameter named only as what a conditional argument adds is used only when the condition
/// holds (spec F04, D-F04-184; the knowledge base's R-K13-9): a plan that places the model
/// whole states no number of layers, and its serve is not refused for the number it never
/// hands over. Where the condition holds, the number is needed as before.
#[test]
fn a_parameter_only_an_untaken_conditional_names_needs_no_value() {
    let (recipe, release) = placing(true);
    let typed = typed(&recipe);
    assert_eq!(check(&typed, &release), Vec::new());
    let machine = |plan: Value| {
        JsonFacts::new(json!({
            "os": { "family": "windows", "arch": "x86_64" },
            "cpu": { "cores": { "performance": 4, "logical": 8 } },
            "network": { "metered": false },
            "plan": plan
        }))
    };

    // Whole, and no number of layers stated: served, with the arguments of a recipe that never
    // mentions the placement.
    let whole = machine(json!({ "context": 8192, "sequences": 1, "split": false }));
    let spec = registered(&plan(&release, &typed, &whole).unwrap());
    let plain_recipe = example::serve();
    let plain = registered(
        &plan(
            &release_with(&plain_recipe, |_| {}),
            &self::typed(&plain_recipe),
            &whole,
        )
        .unwrap(),
    );
    assert_eq!(spec.exec.args, plain.exec.args);

    // Split, and no number of layers: the conditional is taken, so the number is needed, and
    // the refusal names the parameter and the fact it reads.
    let split = machine(json!({ "context": 8192, "sequences": 1, "split": true }));
    let refused = plan(&release, &typed, &split).unwrap_err();
    assert_eq!(refused.code(), ActionCode::ParamUnresolved);
    assert_eq!(
        refused
            .unresolved
            .iter()
            .map(|unresolved| unresolved.name.as_str())
            .collect::<Vec<_>>(),
        ["layers"]
    );

    // The condition itself without a value: it is always read, so it is refused, and what it
    // would add is still needed — nothing says the conditional is not taken.
    let unknown = machine(json!({ "context": 8192, "sequences": 1 }));
    let refused = plan(&release, &typed, &unknown).unwrap_err();
    assert_eq!(
        refused
            .unresolved
            .iter()
            .map(|unresolved| unresolved.name.as_str())
            .collect::<Vec<_>>(),
        ["layers", "split"]
    );

    // A parameter named elsewhere too is needed whatever the condition says: here as one
    // whole argument of its own.
    let named_twice = release_with(&recipe, |service| {
        let args = service["exec"]["args"].as_array_mut().unwrap();
        args.push(json!({ "if": "split", "then": "--on-card" }));
        args.push(json!({ "if": "split", "then": "{layers}" }));
        args.push(json!("{layers}"));
    });
    let refused = plan(&named_twice, &typed, &whole).unwrap_err();
    assert_eq!(refused.code(), ActionCode::ParamUnresolved);
}

#[test]
fn a_split_the_service_cannot_pass_is_refused_at_plan_time() {
    let (recipe, release) = placing(false);
    let typed = typed(&recipe);
    // A plan that splits: the service never reads the layer count, so it would put every layer
    // on the card and fail to allocate. It is refused before anything is fetched.
    let refused = plan(&release, &typed, &machine_with_plan(20, true)).unwrap_err();
    assert!(
        refused
            .findings
            .iter()
            .any(|finding| finding.code == ActionCode::PlanFactNotApplied
                && finding.field == "plan.layers_on_device"),
        "{refused:?}"
    );
    // The same recipe for a whole model is resolved: nothing more has to reach the engine.
    assert!(plan(&release, &typed, &machine_with_plan(32, false)).is_ok());
}

// ── the network a definition states (spec F10, A-F10-25) ─────────────────────

#[test]
fn the_network_a_definition_states_reaches_the_record() {
    use fire_types::service::NetworkUse;

    let recipe = serve_on_every_system();
    let typed = typed(&recipe);
    let machine = machine_on("linux");
    // Not stated: the record states nothing, and is written as it was before there could be.
    let untouched = registered(&plan(&release_with(&recipe, |_| {}), &typed, &machine).unwrap());
    assert_eq!(untouched.network, None);
    assert!(
        !serde_json::to_string(&untouched)
            .unwrap()
            .contains("network")
    );
    for (word, network) in [
        ("none", NetworkUse::None),
        ("loopback", NetworkUse::Loopback),
        ("any", NetworkUse::Any),
    ] {
        let release = release_with(&recipe, |service| {
            service["hardening"]["network"] = json!(word);
        });
        let spec = registered(&plan(&release, &typed, &machine).unwrap());
        assert_eq!(spec.network, Some(network), "{word}");
    }
}
