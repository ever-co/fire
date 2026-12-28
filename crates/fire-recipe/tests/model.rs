// SPDX-License-Identifier: Apache-2.0
//! The model half over a made-up subject (spec F04, A-F04-3 … A-F04-10, A-F04-25, A-F04-29).
//!
//! Every recipe here is about `engine.example`, a subject that does not exist, written inside
//! the test in the shape the signed schema allows. Nothing of a real release's content is
//! written in this file; the real release is read in `first_path.rs`.

// A test reads top to bottom as one account of one rule; splitting it would hide the rule.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

mod common;

use common::example::{self, ARCHIVE, MODEL, MODEL_FILE};
use common::{serve_facts, sources};
use fire_kb::{FactValue, Facts, JsonFacts, MapFacts, Release};
use fire_recipe::{
    Capabilities, Finding, Limits, Refused, Resolved, alternatives, canonical, check, classify,
    digest, download_facts, plan_facts_applied, preview, read, resolve, retry_value, select,
    step_class, store_model, store_model_found, tried_value,
};
use fire_types::action::{
    ActionBody, DefaultAlternative, DownloadNote, Origin, ParamValue, UnresolvedWhy,
};
use fire_types::kb::{ConsentFlag, RecipeEntry, Restriction};
use fire_types::recipe::{AltWith, MultipartText, MultipartValue, Recipe, RecipeStep};
use fire_types::service::{JoinedValue, ResolvedValue, ServedWith, ServiceRef};
use fire_types::{ActionCode, KbRef, SafetyClass, ServiceId, StepKind, UndoKind};
use serde_json::{Value, json};

fn has(findings: &[Finding], code: ActionCode, field: &str) -> bool {
    findings
        .iter()
        .any(|finding| finding.code == code && finding.field == field)
}

fn set(recipe: &mut Value, pointer: &str, value: Value) {
    *recipe
        .pointer_mut(pointer)
        .unwrap_or_else(|| panic!("the made-up recipe has no {pointer}")) = value;
}

/// Selects and resolves `recipe` on `facts`, for the `text` slot and the made-up model.
fn plan(release: &Release, recipe: &Recipe, facts: &dyn Facts) -> Result<Resolved, Refused> {
    let serve = serve_facts();
    let selection = select(recipe, release, facts, &Capabilities::m3());
    let sources = sources(facts, &serve, MODEL, MODEL_FILE);
    resolve(recipe, &selection, &sources, release, 1)
}

/// The arguments the made-up service is registered with.
fn registered_args(resolved: &Resolved) -> Vec<ResolvedValue> {
    resolved
        .actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Service {
                spec: Some(spec), ..
            } => Some(spec.exec.args.clone()),
            _ => None,
        })
        .expect("the recipe registers a service")
}

// ── check (A-F04-3) ──────────────────────────────────────────────────────────

#[test]
fn the_made_up_recipes_pass_the_check() {
    let release = example::release(&[]);
    for recipe in [example::install(), example::serve()] {
        assert_eq!(check(&example::typed(&recipe), &release), Vec::new());
    }
}

#[test]
fn a_repeated_step_id_is_refused() {
    let release = example::release(&[]);
    let mut recipe = example::install();
    set(&mut recipe, "/variants/0/verify/0/id", json!("get"));
    let findings = check(&example::typed(&recipe), &release);
    assert!(
        has(
            &findings,
            ActionCode::RecipeInvalid,
            "variants.windows.verify.get.id"
        ),
        "{findings:?}"
    );
}

#[test]
fn an_undeclared_reference_is_refused() {
    let release = example::release(&[]);
    // In an argument, in a path, in a condition of an argument, and as a built-in the
    // subject's pin does not state.
    let cases: [(&str, Value, &str); 4] = [
        (
            "/variants/0/verify/0/args",
            json!(["--about", "{nobody}"]),
            "variants.windows.verify.about.args.1",
        ),
        (
            "/variants/0/verify/0/bin",
            json!("{nowhere}/example.exe"),
            "variants.windows.verify.about.bin",
        ),
        (
            "/variants/0/verify/0/args",
            json!([{ "if": "nobody", "then": "--chatty" }]),
            "variants.windows.verify.about.args.0",
        ),
        (
            "/params/engine_dir/default",
            json!("engines/example/{pin.version}"),
            "params.engine_dir.default",
        ),
    ];
    for (pointer, value, field) in cases {
        let mut recipe = example::install();
        set(&mut recipe, pointer, value);
        let findings = check(&example::typed(&recipe), &release);
        assert!(
            has(&findings, ActionCode::RecipeInvalid, field),
            "{pointer}: {findings:?}"
        );
    }
}

#[test]
fn an_artifact_that_is_no_pin_is_refused() {
    let release = example::release(&[]);
    let mut recipe = example::install();
    set(
        &mut recipe,
        "/variants/0/steps/0/artifact",
        json!("example.absent"),
    );
    let findings = check(&example::typed(&recipe), &release);
    assert!(
        has(
            &findings,
            ActionCode::RecipeInvalid,
            "variants.windows.steps.get.artifact"
        ),
        "{findings:?}"
    );

    // And an artifact named through a parameter: what a variant downloads is known before a
    // value is.
    let mut recipe = example::install();
    recipe["params"]["archive"] = json!({
        "type": "ref", "ref": "artifact", "from": "profile", "fact": "os.family"
    });
    set(
        &mut recipe,
        "/variants/0/steps/0/artifact",
        json!("{archive}"),
    );
    let findings = check(&example::typed(&recipe), &release);
    assert!(
        has(
            &findings,
            ActionCode::RecipeInvalid,
            "variants.windows.steps.get.artifact"
        ),
        "{findings:?}"
    );
}

#[test]
fn a_service_the_release_does_not_carry_is_refused() {
    let release = example::release(&[]);
    let mut recipe = example::serve();
    set(
        &mut recipe,
        "/variants/0/steps/0/service",
        json!("example-absent"),
    );
    let findings = check(&example::typed(&recipe), &release);
    assert!(
        has(
            &findings,
            ActionCode::RecipeInvalid,
            "variants.windows.steps.register.service"
        ),
        "{findings:?}"
    );

    // A definition has no parameters of its own: a placeholder that names none of the
    // registering recipe's is refused, with the place it stands in the definition.
    let mut recipe = example::serve();
    recipe["params"].as_object_mut().unwrap().remove("mode");
    let findings = check(&example::typed(&recipe), &release);
    assert!(
        has(
            &findings,
            ActionCode::RecipeInvalid,
            "variants.windows.steps.register.service.exec.args.13"
        ),
        "{findings:?}"
    );
}

#[test]
fn a_template_that_is_not_in_the_release_is_refused() {
    let release = example::release(&[]);
    let write = |template: &str| {
        json!({ "id": "write", "kind": "write_file", "template": template, "format": "json",
                "dest": "{engine_dir}/config.json" })
    };
    let mut recipe = example::install();
    recipe["variants"][0]["steps"]
        .as_array_mut()
        .unwrap()
        .push(write("files/engines/example/absent.tmpl"));
    let findings = check(&example::typed(&recipe), &release);
    assert!(
        has(
            &findings,
            ActionCode::RecipeInvalid,
            "variants.windows.steps.write.template"
        ),
        "{findings:?}"
    );

    // The template the release does carry names a parameter this recipe does not declare.
    let mut recipe = example::install();
    recipe["variants"][0]["steps"]
        .as_array_mut()
        .unwrap()
        .push(write("files/engines/example/config.tmpl"));
    let findings = check(&example::typed(&recipe), &release);
    assert!(
        has(
            &findings,
            ActionCode::RecipeInvalid,
            "variants.windows.steps.write.template"
        ),
        "{findings:?}"
    );

    // And a request's body.
    let mut recipe = example::serve();
    set(
        &mut recipe,
        "/variants/0/verify/0/request",
        json!({ "method": "POST", "path": "/turn", "body_ref": "files/engines/example/absent.json" }),
    );
    let findings = check(&example::typed(&recipe), &release);
    assert!(
        has(
            &findings,
            ActionCode::RecipeInvalid,
            "variants.windows.verify.applied.request.body_ref"
        ),
        "{findings:?}"
    );
}

/// Spec F04 A-F04-77 (D-F04-167): a form's part that is the text of a file of the release is
/// checked as a `body_ref` is, and must be text.
#[test]
fn a_forms_text_from_a_file_must_be_a_text_file_of_the_release() {
    let release = example::release(&[]);
    let form = |text_ref: &str| {
        json!({ "method": "POST", "path": "/edit",
                "multipart": { "prompt": { "text_ref": text_ref }, "size": "256x256" } })
    };
    let mut recipe = example::serve();
    set(
        &mut recipe,
        "/variants/0/verify/0/request",
        form(example::PROMPT_FILE),
    );
    // Braces in the file are its text, never a reference: nothing of it is a parameter.
    assert_eq!(check(&example::typed(&recipe), &release), Vec::new());
    let typed = example::typed(&recipe);
    let RecipeStep::HttpCheck(step) = &typed.variants[0].verify[0] else {
        panic!("the made-up recipe's check is an `http_check`");
    };
    let parts = step.request.multipart.as_ref().unwrap();
    assert_eq!(
        parts["prompt"],
        MultipartValue::Text(MultipartText {
            text_ref: example::PROMPT_FILE.to_owned()
        })
    );
    assert!(matches!(parts["size"], MultipartValue::Written(_)));

    for absent in [
        "files/engines/example/proof/absent.txt",
        example::NOT_TEXT_FILE,
    ] {
        set(&mut recipe, "/variants/0/verify/0/request", form(absent));
        let findings = check(&example::typed(&recipe), &release);
        assert!(
            has(
                &findings,
                ActionCode::RecipeInvalid,
                "variants.windows.verify.applied.request.multipart.prompt.text_ref"
            ),
            "{absent}: {findings:?}"
        );
    }

    // A part is one of the three shapes, never two at once.
    let mut both = form(example::PROMPT_FILE);
    both["multipart"]["prompt"]["artifact"] = json!(ARCHIVE);
    set(&mut recipe, "/variants/0/verify/0/request", both);
    let entry: RecipeEntry = serde_json::from_value(example::entry(&recipe, "S1")).unwrap();
    assert!(read(&entry).is_err());
}

#[test]
fn a_destination_that_is_a_root_alone_is_refused() {
    let release = example::release(&[]);
    // What a recipe makes is under one of Fire's roots and is never the root: the undo of a
    // root would remove what every run ever put there.
    for root in ["engines", "envs", "models"] {
        let mut recipe = example::install();
        set(&mut recipe, "/variants/0/steps/1/dest", json!(root));
        let findings = check(&example::typed(&recipe), &release);
        assert!(
            has(
                &findings,
                ActionCode::PathRefused,
                "variants.windows.steps.unpack.dest"
            ),
            "{root}: {findings:?}"
        );

        let mut recipe = example::install();
        set(&mut recipe, "/params/engine_dir/default", json!(root));
        let findings = check(&example::typed(&recipe), &release);
        assert!(
            has(
                &findings,
                ActionCode::PathRefused,
                "params.engine_dir.default"
            ),
            "{root}: {findings:?}"
        );
    }
}

#[test]
fn a_path_that_leaves_its_root_for_a_value_is_refused() {
    let release = example::release(&[]);
    // One value of an `enum` is enough, wherever it stands among the others.
    for hostile in ["..", "con", "x.", "x ", "a:b", "a\\b", "", "/x"] {
        let mut recipe = example::install();
        recipe["params"]["flavour"] = json!({
            "type": "enum", "values": ["plain", hostile, "other"], "default": "plain", "from": "user"
        });
        set(
            &mut recipe,
            "/variants/0/steps/1/dest",
            json!("{engine_dir}/{flavour}"),
        );
        let findings = check(&example::typed(&recipe), &release);
        assert!(
            has(
                &findings,
                ActionCode::PathRefused,
                "variants.windows.steps.unpack.dest"
            ),
            "{hostile:?}: {findings:?}"
        );
    }

    // A whole number completes a name a system keeps for a device.
    let mut recipe = example::install();
    recipe["params"]["unit"] = json!({
        "type": "int", "range": { "min": 0, "max": 20 }, "default": 12, "from": "user"
    });
    set(
        &mut recipe,
        "/variants/0/steps/1/dest",
        json!("{engine_dir}/com{unit}"),
    );
    let findings = check(&example::typed(&recipe), &release);
    assert!(
        has(
            &findings,
            ActionCode::PathRefused,
            "variants.windows.steps.unpack.dest"
        ),
        "{findings:?}"
    );

    // A default outside Fire's roots: the journal's own folder.
    let mut recipe = example::install();
    set(
        &mut recipe,
        "/params/engine_dir/default",
        json!("runs/example"),
    );
    let findings = check(&example::typed(&recipe), &release);
    assert!(
        has(
            &findings,
            ActionCode::PathRefused,
            "params.engine_dir.default"
        ),
        "{findings:?}"
    );

    // A path with more combinations than are checked is refused, not checked in part.
    let mut recipe = example::install();
    recipe["params"]["flavour"] = json!({
        "type": "enum", "values": ["a", "b", "c"], "default": "a", "from": "user"
    });
    set(
        &mut recipe,
        "/variants/0/steps/1/dest",
        json!("{engine_dir}/{flavour}/{flavour}"),
    );
    let tight = Limits {
        path_combinations: 4,
        ..Limits::default()
    };
    let typed = example::typed(&recipe);
    assert_eq!(check(&typed, &release), Vec::new());
    let findings = fire_recipe::check_with(&typed, &release, &tight);
    assert!(
        has(
            &findings,
            ActionCode::RecipeInvalid,
            "variants.windows.steps.unpack.dest"
        ),
        "{findings:?}"
    );
}

#[test]
fn an_on_failure_key_that_names_no_step_is_refused() {
    let release = example::release(&[]);
    let mut recipe = example::install();
    recipe["variants"][0]["on_failure"]["nothing"] = json!([{ "alt": "stop", "do": "abort" }]);
    let findings = check(&example::typed(&recipe), &release);
    assert!(
        has(
            &findings,
            ActionCode::RecipeInvalid,
            "variants.windows.on_failure.nothing"
        ),
        "{findings:?}"
    );
}

#[test]
fn a_switch_to_no_variant_and_a_change_no_parameter_can_take_are_refused() {
    let release = example::release(&[]);
    let mut recipe = example::install();
    recipe["variants"][0]["on_failure"]["about"] =
        json!([{ "alt": "other", "do": "switch_variant", "to": "absent" }]);
    let findings = check(&example::typed(&recipe), &release);
    assert!(
        has(
            &findings,
            ActionCode::RecipeInvalid,
            "variants.windows.on_failure.about.other.to"
        ),
        "{findings:?}"
    );

    let mut recipe = example::serve();
    set(
        &mut recipe,
        "/variants/0/on_failure/start/0/with",
        json!({ "threads": "double" }),
    );
    let findings = check(&example::typed(&recipe), &release);
    assert!(
        has(
            &findings,
            ActionCode::RecipeInvalid,
            "variants.windows.on_failure.start.fewer.with.threads"
        ),
        "{findings:?}"
    );
}

#[test]
fn a_mixed_element_is_refused() {
    // The type cannot hold a mixture, so it is refused when the recipe is read, with the code
    // of D-F04-13 and the place it stands.
    let read_of = |recipe: &Value| {
        let entry: RecipeEntry = serde_json::from_value(example::entry(recipe, "S1")).unwrap();
        read(&entry)
    };
    let mut recipe = example::install();
    set(
        &mut recipe,
        "/variants/0/verify/0/args",
        json!(["--about={engine_dir}"]),
    );
    let refused = read_of(&recipe).unwrap_err();
    assert_eq!(refused.code, ActionCode::ArgMixedTemplate);
    assert_eq!(refused.field, "recipe.variants.0.verify.0.args.0");

    let mut recipe = example::install();
    recipe["variants"][0]["verify"][0]["env"] = json!({ "EXAMPLE_HOME": "{engine_dir}/home" });
    let refused = read_of(&recipe).unwrap_err();
    assert_eq!(refused.code, ActionCode::ArgMixedTemplate);
    assert_eq!(refused.field, "recipe.variants.0.verify.0.env.EXAMPLE_HOME");

    // Anything else the schema does not allow is the recipe's own refusal.
    let mut recipe = example::install();
    recipe["something_new"] = json!(1);
    assert_eq!(
        read_of(&recipe).unwrap_err().code,
        ActionCode::RecipeInvalid
    );
    let mut recipe = example::install();
    set(&mut recipe, "/variants/0/steps/0/kind", json!("shell"));
    assert_eq!(
        read_of(&recipe).unwrap_err().code,
        ActionCode::RecipeInvalid
    );
}

// ── class and consent (A-F04-4, A-F04-29) ────────────────────────────────────

#[test]
fn class_table_per_kind_and_field() {
    let release = example::release(&[]);
    let subject = KbRef::from("engine.example");
    let service =
        |name: &str| json!({ "id": "s", "kind": "service", "op": "start", "service": name });
    let setting = |more: Value| {
        let mut step = json!({ "id": "s", "kind": "os_setting", "key": "EXAMPLE" });
        for (key, value) in more.as_object().unwrap() {
            step[key] = value.clone();
        }
        step
    };
    let condition = json!({ "fact": "os.family", "eq": "windows" });
    let table: Vec<(Value, SafetyClass)> = vec![
        (
            json!({ "id": "s", "kind": "probe", "facet": "os", "expect": condition }),
            SafetyClass::S0,
        ),
        (
            json!({ "id": "s", "kind": "http_check", "service": "example-server",
                    "request": { "method": "GET", "path": "/ready" }, "expect": { "status": 200 } }),
            SafetyClass::S0,
        ),
        (
            json!({ "id": "s", "kind": "ask", "question": "question.example" }),
            SafetyClass::S0,
        ),
        (
            json!({ "id": "s", "kind": "wait", "until": condition, "timeout_s": 5 }),
            SafetyClass::S0,
        ),
        (
            json!({ "id": "s", "kind": "fetch", "artifact": ARCHIVE }),
            SafetyClass::S1,
        ),
        (
            json!({ "id": "s", "kind": "unpack", "artifact": ARCHIVE, "dest": "engines/x" }),
            SafetyClass::S1,
        ),
        (
            json!({ "id": "s", "kind": "run", "bin": "engines/x/tool" }),
            SafetyClass::S1,
        ),
        (
            json!({ "id": "s", "kind": "benchmark", "service": "example-server", "profile": "bench.example" }),
            SafetyClass::S1,
        ),
        (
            json!({ "id": "s", "kind": "py_env", "env": "main", "python": "3.12", "lock": "x.lock", "tool": "x.tool" }),
            SafetyClass::S1,
        ),
        (
            json!({ "id": "s", "kind": "container", "image": "example.image", "run": {} }),
            SafetyClass::S1,
        ),
        // A container that is kept, and an image pulled into a runtime's store, are outside
        // Fire's root (D-F04-87).
        (
            json!({ "id": "s", "kind": "container", "image": "example.image",
                    "run": { "remove": false } }),
            SafetyClass::S2,
        ),
        (
            json!({ "id": "s", "kind": "fetch", "artifact": "example.image" }),
            SafetyClass::S2,
        ),
        (
            json!({ "id": "s", "kind": "write_file", "template": "files/x.tmpl", "format": "json", "dest": "engines/x/c.json" }),
            SafetyClass::S1,
        ),
        (
            json!({ "id": "s", "kind": "write_file", "template": "files/x.tmpl", "format": "json", "dest": { "config": "main" } }),
            SafetyClass::S2,
        ),
        (service("example-server"), SafetyClass::S1),
        (service("example-external"), SafetyClass::S2),
        (service("example-system"), SafetyClass::S3),
        // An external service that does not say what controlling it touches is not taken for
        // the gentler of the two.
        (service("example-unscoped"), SafetyClass::S3),
        (
            json!({ "id": "s", "kind": "link", "source": "{file}", "into": "{store}" }),
            SafetyClass::S2,
        ),
        (setting(json!({ "setting": "user_env" })), SafetyClass::S2),
        (
            setting(json!({ "setting": "launchd_env" })),
            SafetyClass::S2,
        ),
        (
            setting(json!({ "setting": "registry_value", "hive": "hkcu" })),
            SafetyClass::S2,
        ),
        (
            setting(json!({ "setting": "registry_value", "hive": "hklm" })),
            SafetyClass::S3,
        ),
        (
            setting(json!({ "setting": "registry_value" })),
            SafetyClass::S3,
        ),
        (setting(json!({ "setting": "sysctl" })), SafetyClass::S3),
        (
            setting(json!({ "setting": "systemd_dropin" })),
            SafetyClass::S3,
        ),
        (
            setting(json!({ "setting": "kernel_module_option" })),
            SafetyClass::S3,
        ),
        (setting(json!({ "setting": "boot_param" })), SafetyClass::S3),
        (
            setting(json!({ "setting": "group_member" })),
            SafetyClass::S3,
        ),
        (setting(json!({ "setting": "power_plan" })), SafetyClass::S3),
        (
            json!({ "id": "s", "kind": "pkg", "manager": "apt", "packages": [{ "name": "x", "version": "1" }] }),
            SafetyClass::S3,
        ),
        (
            json!({ "id": "s", "kind": "installer", "artifact": "x.installer", "exit_codes": { "ok": [0] } }),
            SafetyClass::S3,
        ),
        (
            json!({ "id": "s", "kind": "reboot", "reason": "reason.example" }),
            SafetyClass::S4,
        ),
    ];
    let mut kinds = std::collections::BTreeSet::new();
    for (step, expected) in table {
        let step: RecipeStep =
            serde_json::from_value(step.clone()).unwrap_or_else(|error| panic!("{step}: {error}"));
        kinds.insert(format!("{:?}", step.kind()));
        assert_eq!(
            step_class(&step, &subject, &release).unwrap(),
            expected,
            "{step:?}"
        );
    }
    assert_eq!(
        kinds.len(),
        17,
        "every kind of the vocabulary is in the table"
    );

    // A variant's class is the highest among `steps`, `verify` and `rollback`.
    let mut recipe = example::install();
    set(
        &mut recipe,
        "/variants/0/rollback",
        json!([{ "id": "undo", "kind": "write_file", "template": "files/engines/example/proof.json",
                 "format": "json", "dest": { "config": "main" } }]),
    );
    let release = example::release(&[(recipe.clone(), "S2")]);
    let typed = example::typed(&recipe);
    let classified = classify(&typed, &typed.variants[0], &release, &example::machine()).unwrap();
    assert_eq!(classified.safety, SafetyClass::S2);
}

#[test]
fn understated_class_is_refused() {
    let recipe = example::install();
    let typed = example::typed(&recipe);
    let facts = example::machine();

    let release = example::release(&[(recipe.clone(), "S0")]);
    let refused = classify(&typed, &typed.variants[0], &release, &facts).unwrap_err();
    assert_eq!(refused.code, ActionCode::SafetyClassUnderstated);
    assert_eq!(refused.field, "variants.windows");
    // And so the variant is not selected, with that code.
    let selection = select(&typed, &release, &facts, &Capabilities::m3());
    assert!(selection.variant().is_none());
    assert_eq!(selection.code(), Some(ActionCode::VariantNone));
    assert_eq!(
        selection.reasons()[0].code,
        ActionCode::SafetyClassUnderstated
    );

    // The index may agree, or be stricter; the higher class is then the variant's.
    let release = example::release(&[(recipe.clone(), "S1")]);
    assert_eq!(
        classify(&typed, &typed.variants[0], &release, &facts)
            .unwrap()
            .safety,
        SafetyClass::S1
    );
    let release = example::release(&[(recipe.clone(), "S2")]);
    assert_eq!(
        classify(&typed, &typed.variants[0], &release, &facts)
            .unwrap()
            .safety,
        SafetyClass::S2
    );
    // Stricter than this run may reach: the variant is passed over, not quietly lowered.
    let release = example::release(&[(recipe, "S3")]);
    let selection = select(&typed, &release, &facts, &Capabilities::m3());
    assert!(selection.variant().is_none());
    assert_eq!(selection.reasons()[0].code, ActionCode::ClassNotAllowed);
}

#[test]
fn a_flag_with_an_unknown_input_is_not_raised_and_says_so() {
    let release = example::release(&[]);
    let pin = |id: &str| &release.artifact(id).unwrap().pin;

    // Nothing is known: the pin states none of the three, the release states no size from
    // which a download is large, and the profile does not say whether the connection is metered.
    let mut files = example::files(Vec::new(), "slots");
    let path = fire_types::kb::IndexName::Policy.bundle_path();
    let mut policy: Value = serde_json::from_slice(&files[&path]).unwrap();
    policy["thresholds"]
        .as_object_mut()
        .unwrap()
        .remove("large_download_bytes");
    files.insert(path, serde_json::to_vec(&policy).unwrap());
    let silent = common::release_of(&files);
    let unknown = download_facts(
        &silent.artifact("example.unstated").unwrap().pin,
        &silent,
        &MapFacts::new(),
    );
    assert_eq!(unknown.flags, Vec::new());
    assert_eq!(
        unknown.notes,
        [
            DownloadNote::AcceptanceNotStated,
            DownloadNote::GatedNotStated,
            DownloadNote::RestrictionNotStated,
            DownloadNote::LargeDownloadSizeNotStated,
            DownloadNote::MeteredNotKnown,
        ]
    );
    assert_eq!(
        (
            unknown.requires_acceptance,
            unknown.gated,
            unknown.restricted
        ),
        (None, None, None)
    );

    // Everything is known and nothing applies: no flag and no note.
    let metered = |value: bool| MapFacts::new().with("network.metered", FactValue::Bool(value));
    let plain = download_facts(pin(ARCHIVE), &release, &metered(false));
    assert_eq!((plain.flags.len(), plain.notes.len()), (0, 0));
    assert_eq!(plain.requires_acceptance, Some(false));
    assert_eq!(plain.restricted, Some(Restriction::None));

    // Everything is known and everything applies. A download is large at the size, not only
    // above it.
    let model = download_facts(pin(MODEL_FILE), &release, &metered(true));
    assert_eq!(
        model.flags,
        [ConsentFlag::LargeDownload, ConsentFlag::MeteredNetwork]
    );
    let licensed = download_facts(pin("example.licensed"), &release, &metered(true));
    assert_eq!(
        licensed.flags,
        [
            ConsentFlag::Licence,
            ConsentFlag::MeteredNetwork,
            ConsentFlag::RestrictedLicence
        ]
    );
    assert_eq!(licensed.gated, Some(true));
    assert_eq!(licensed.restricted, Some(Restriction::NonCommercial));
    assert_eq!(licensed.notes, Vec::new());
}

#[test]
fn an_absent_pin_field_is_never_false() {
    let mut recipe = example::install();
    for step in [
        "/variants/0/steps/0/artifact",
        "/variants/0/steps/1/artifact",
    ] {
        set(&mut recipe, step, json!("example.unstated"));
    }
    let release = example::release(&[(recipe.clone(), "S1")]);
    let facts = MapFacts::new().with("os.family", FactValue::Text("windows".to_owned()));
    let resolved = plan(&release, &example::typed(&recipe), &facts).unwrap();

    // The action carries the pin as the release states it; the preview's row and the review's
    // row are the one reading of that pin.
    let rows = preview(&resolved.actions, &release, &facts);
    let pin = &release.artifact("example.unstated").unwrap().pin;
    let row = &rows[0].downloads[0];
    assert_eq!(row, &download_facts(pin, &release, &facts));
    assert_eq!(rows[0].consent, Vec::new());
    assert!(row.notes.contains(&DownloadNote::AcceptanceNotStated));
    assert!(row.notes.contains(&DownloadNote::GatedNotStated));
    assert!(row.notes.contains(&DownloadNote::RestrictionNotStated));
    assert!(row.notes.contains(&DownloadNote::MeteredNotKnown));

    // Absent everywhere it is written: in the row, in the action, in the digest's text.
    let written = [
        serde_json::to_string(&rows).unwrap(),
        serde_json::to_string(&resolved.actions).unwrap(),
        canonical(&resolved.actions),
    ];
    for text in written {
        for unknown in ["requires_acceptance", "gated", "restricted"] {
            assert!(!text.contains(unknown), "{unknown} was written: {text}");
        }
    }
}

// ── select (A-F04-5) ─────────────────────────────────────────────────────────

/// The made-up install recipe with three variants, of which one applies best.
fn three_variants() -> Value {
    let mut recipe = example::install();
    let base = recipe["variants"][0].clone();
    let variant = |id: &str, when: Value, priority: u32| {
        let mut variant = base.clone();
        variant["id"] = json!(id);
        variant["when"] = when;
        variant["priority"] = json!(priority);
        variant
    };
    recipe["variants"] = json!([
        variant(
            "windows",
            json!({ "fact": "os.family", "eq": "windows" }),
            50
        ),
        variant(
            "anywhere",
            json!({ "fact": "os.family", "in": ["windows", "linux"] }),
            40
        ),
        variant("linux", json!({ "fact": "os.family", "eq": "linux" }), 90),
    ]);
    recipe
}

#[test]
fn selection_does_not_depend_on_file_order() {
    let recipe = three_variants();
    let release = example::release(&[(recipe.clone(), "S1")]);
    let facts = example::machine();
    let orders: [[usize; 3]; 6] = [
        [0, 1, 2],
        [0, 2, 1],
        [1, 0, 2],
        [1, 2, 0],
        [2, 0, 1],
        [2, 1, 0],
    ];
    for order in orders {
        let mut shuffled = recipe.clone();
        let variants = recipe["variants"].as_array().unwrap();
        shuffled["variants"] = Value::Array(order.iter().map(|at| variants[*at].clone()).collect());
        let typed = example::typed(&shuffled);
        let selection = select(&typed, &release, &facts, &Capabilities::m3());
        assert_eq!(
            selection.variant().map(|variant| variant.id.as_str()),
            Some("windows"),
            "{order:?}"
        );
        assert_eq!(selection.code(), None);
        // The one that does not apply says why; the one that applies at a lower priority is
        // simply not the selection.
        let reasons: Vec<&str> = selection
            .reasons()
            .iter()
            .map(|reason| reason.variant.as_str())
            .collect();
        assert_eq!(reasons, ["linux"], "{order:?}");
        assert_eq!(selection.classified().unwrap().safety, SafetyClass::S1);
    }
}

#[test]
fn a_tie_selects_nothing() {
    let mut recipe = three_variants();
    set(&mut recipe, "/variants/1/priority", json!(50));
    let release = example::release(&[(recipe.clone(), "S1")]);
    let typed = example::typed(&recipe);
    let selection = select(&typed, &release, &example::machine(), &Capabilities::m3());
    assert!(selection.variant().is_none());
    assert_eq!(selection.code(), Some(ActionCode::VariantAmbiguous));
    let tied: Vec<&str> = selection
        .reasons()
        .iter()
        .filter(|reason| reason.code == ActionCode::VariantAmbiguous)
        .map(|reason| reason.variant.as_str())
        .collect();
    assert_eq!(tied, ["anywhere", "windows"]);

    // And nothing is resolved from a selection that selected nothing.
    let serve = serve_facts();
    let facts = example::machine();
    let refused = resolve(
        &typed,
        &selection,
        &sources(&facts, &serve, MODEL, MODEL_FILE),
        &release,
        1,
    )
    .unwrap_err();
    assert_eq!(refused.code(), ActionCode::VariantAmbiguous);
}

#[test]
fn an_unknown_fact_selects_nothing_and_is_named() {
    let facts = example::machine();

    // A precondition over a fact this machine does not report.
    let mut recipe = example::install();
    recipe["requires"] = json!([{ "fact": "installed.runtimes", "has": "runtime.example" }]);
    let release = example::release(&[(recipe.clone(), "S1")]);
    let typed = example::typed(&recipe);
    let selection = select(&typed, &release, &facts, &Capabilities::m3());
    assert!(selection.variant().is_none());
    assert_eq!(selection.code(), Some(ActionCode::VariantNone));
    assert_eq!(selection.unknown(), ["installed.runtimes"]);
    assert!(selection.reasons()[0].detail.contains("installed.runtimes"));

    // A variant's own condition over one.
    let mut recipe = example::install();
    set(
        &mut recipe,
        "/variants/0/when",
        json!({ "all": [{ "fact": "os.family", "eq": "windows" },
                        { "fact": "power.ac_online", "eq": true }] }),
    );
    let release = example::release(&[(recipe.clone(), "S1")]);
    let typed = example::typed(&recipe);
    let selection = select(&typed, &release, &facts, &Capabilities::m3());
    assert!(selection.variant().is_none());
    assert_eq!(selection.unknown(), ["power.ac_online"]);

    // A conflict that is unknown does not hold, as the spec says; the fact is still named.
    let mut recipe = example::install();
    recipe["conflicts"] = json!([{ "fact": "installed.engines", "has": "engine.other" }]);
    let release = example::release(&[(recipe.clone(), "S1")]);
    let typed = example::typed(&recipe);
    let selection = select(&typed, &release, &facts, &Capabilities::m3());
    assert!(selection.variant().is_some());
    assert_eq!(selection.unknown(), ["installed.engines"]);
}

/// A-F04-89 (D-F04-186; the knowledge base's `R-K15-11`): where no variant applies, the selection
/// names the one that came nearest — the fewest unmet conditions, the first in the recipe among
/// equals — and the first condition it misses, with the fact's value and what was asked.
#[test]
fn where_no_variant_applies_the_nearest_names_its_first_unmet_condition() {
    let machine = |vulkan: Option<&str>| {
        let mut driver = json!({});
        if let Some(version) = vulkan {
            driver["vulkan_api"] = json!(version);
        }
        JsonFacts::new(json!({
            "os": { "family": "windows", "arch": "x86_64" },
            "cpu": { "cores": { "performance": 4, "logical": 8 } },
            "network": { "metered": false },
            "plan": { "context": 8192, "sequences": 1 },
            "gpus": [{ "id": "gpu:1", "vendor": "other", "driver": driver }],
            "summary": { "best_device_id": "gpu:1" }
        }))
    };
    let base = example::install()["variants"][0].clone();
    let variant = |id: &str, when: Value, priority: u32| {
        let mut variant = base.clone();
        variant["id"] = json!(id);
        variant["when"] = when;
        variant["priority"] = json!(priority);
        variant
    };
    // Two conditions unmet; one, under the floor; one, later in the recipe.
    let far = variant(
        "far",
        json!({ "all": [{ "fact": "os.family", "eq": "linux" },
                        { "fact": "gpus[best].vendor", "eq": "nvidia" }] }),
        90,
    );
    let floor = variant(
        "floor",
        json!({ "all": [{ "fact": "os.family", "eq": "windows" },
                        { "fact": "gpus[best].driver.vulkan_api", "ver_gte": "1.2" }] }),
        60,
    );
    let later = variant("later", json!({ "fact": "os.arch", "eq": "aarch64" }), 50);
    let selected = |recipe: &Value, facts: &JsonFacts| {
        let release = example::release(&[(recipe.clone(), "S1")]);
        let typed = example::typed(recipe);
        let selection = select(&typed, &release, facts, &Capabilities::m3());
        assert!(selection.variant().is_none());
        assert_eq!(selection.code(), Some(ActionCode::VariantNone));
        selection.nearest().map(|nearest| {
            (
                nearest.variant.clone(),
                nearest.unmet,
                nearest.first.clone(),
            )
        })
    };

    let mut recipe = example::install();
    recipe["variants"] = json!([far.clone(), floor.clone(), later.clone()]);
    assert_eq!(
        selected(&recipe, &machine(Some("1.1.130"))),
        Some((
            "floor".to_owned(),
            1,
            "gpus[best].driver.vulkan_api 1.1.130 < 1.2".to_owned()
        ))
    );
    // A fact the machine does not report is said so.
    assert_eq!(
        selected(&recipe, &machine(None)),
        Some((
            "floor".to_owned(),
            1,
            "gpus[best].driver.vulkan_api not reported, asked >= 1.2".to_owned()
        ))
    );
    // Among equals, the first in the recipe.
    recipe["variants"] = json!([far.clone(), later.clone(), floor.clone()]);
    assert_eq!(
        selected(&recipe, &machine(Some("1.1.130"))),
        Some((
            "later".to_owned(),
            1,
            "os.arch x86_64 != aarch64".to_owned()
        ))
    );
    // A precondition of the recipe counts for every variant and comes first.
    recipe["variants"] = json!([far.clone(), floor.clone(), later.clone()]);
    recipe["requires"] = json!([{ "fact": "network.metered", "eq": true }]);
    assert_eq!(
        selected(&recipe, &machine(Some("1.1.130"))),
        Some((
            "floor".to_owned(),
            2,
            "network.metered false != true".to_owned()
        ))
    );
    // A conflict that holds is named as one.
    recipe["requires"] = json!([]);
    recipe["conflicts"] = json!([{ "fact": "os.family", "eq": "windows" }]);
    assert_eq!(
        selected(&recipe, &machine(Some("1.2.0"))),
        Some((
            "floor".to_owned(),
            1,
            "a conflict: os.family windows = windows".to_owned()
        ))
    );

    // Where a variant's conditions held and the build passed it over, that variant's reason
    // says why, and no other is named as the nearest.
    let mut passed = base.clone();
    passed["id"] = json!("passed");
    set(
        &mut passed,
        "/steps",
        json!([{ "id": "restart", "kind": "reboot", "reason": "reason.example" }]),
    );
    let mut recipe = example::install();
    recipe["variants"] = json!([far, passed]);
    assert_eq!(selected(&recipe, &machine(Some("1.1.130"))), None);

    // And a selection that selects names none.
    let recipe = example::install();
    let release = example::release(&[(recipe.clone(), "S1")]);
    let typed = example::typed(&recipe);
    let selection = select(&typed, &release, &machine(None), &Capabilities::m3());
    assert!(selection.variant().is_some());
    assert_eq!(selection.nearest(), None);
}

#[test]
fn a_step_this_build_lacks_passes_the_variant_over() {
    let facts = example::machine();
    // Each case adds a second variant, at a higher priority, that this build cannot carry out.
    let cases: Vec<(&str, Value, ActionCode, Option<&str>)> = vec![
        (
            "/steps",
            json!([{ "id": "restart", "kind": "reboot", "reason": "reason.example" }]),
            ActionCode::StepKindNotBuilt,
            Some("restart"),
        ),
        (
            "/steps",
            json!([{ "id": "path", "kind": "os_setting", "setting": "user_env", "key": "EXAMPLE" }]),
            ActionCode::StepKindNotBuilt,
            Some("path"),
        ),
        (
            "/verify",
            json!([{ "id": "sure", "kind": "ask", "question": "question.example" }]),
            ActionCode::StepKindNotBuilt,
            Some("sure"),
        ),
        (
            "/rollback",
            json!([{ "id": "stop", "kind": "service", "op": "stop", "service": "example-server" }]),
            ActionCode::StepKindNotBuilt,
            None,
        ),
        (
            "/steps",
            json!([{ "id": "get", "kind": "fetch", "artifact": "example.image" }]),
            ActionCode::StepKindNotBuilt,
            Some("get"),
        ),
        (
            "/steps",
            json!([{ "id": "unpack", "kind": "unpack", "artifact": "example.other-format", "dest": "{engine_dir}" }]),
            ActionCode::StepKindNotBuilt,
            Some("unpack"),
        ),
        (
            "/steps",
            json!([{ "id": "unpack", "kind": "unpack", "artifact": "example.no-format", "dest": "{engine_dir}" }]),
            ActionCode::FormatNotStated,
            Some("unpack"),
        ),
        (
            "/steps",
            json!([{ "id": "theirs", "kind": "service", "op": "start", "service": "example-external" }]),
            ActionCode::StepKindNotBuilt,
            Some("theirs"),
        ),
        (
            "/steps",
            json!([{ "id": "theirs", "kind": "service", "op": "start", "service": "example-system" }]),
            ActionCode::StepKindNotBuilt,
            Some("theirs"),
        ),
    ];
    for (list, steps, code, step) in cases {
        let mut recipe = example::install();
        let mut high = recipe["variants"][0].clone();
        high["id"] = json!("high");
        high["priority"] = json!(90);
        high["verify"] = json!([]);
        high["on_failure"] = json!({});
        set(&mut high, list, steps);
        recipe["variants"].as_array_mut().unwrap().push(high);
        let entry = example::entry_stating(&recipe, "S1", &[("high", "S4")]);
        let release = common::release_of(&example::files(vec![entry], "slots"));
        let typed = example::typed(&recipe);
        let selection = select(&typed, &release, &facts, &Capabilities::m3());
        assert_eq!(
            selection.variant().map(|variant| variant.id.as_str()),
            Some("windows"),
            "{list}: {:?}",
            selection.reasons()
        );
        let reason = &selection.reasons()[0];
        assert_eq!(
            (reason.variant.as_str(), reason.code, reason.step.as_deref()),
            ("high", code, step),
            "{}",
            reason.detail
        );
    }

    // A class above what the run may reach: nothing is left, and the step is named. The code
    // is the grant's, since a grant would select it (D-F04-146).
    let recipe = example::install();
    let release = example::release(&[(recipe.clone(), "S1")]);
    let typed = example::typed(&recipe);
    let reads_only = Capabilities::m3().with_max_class(SafetyClass::S0);
    let selection = select(&typed, &release, &facts, &reads_only);
    assert!(selection.variant().is_none());
    assert_eq!(selection.code(), Some(ActionCode::ClassNotAllowed));
    let reason = &selection.reasons()[0];
    assert_eq!(
        (reason.code, reason.step.as_deref()),
        (ActionCode::ClassNotAllowed, Some("get"))
    );
}

/// Spec F01, D-F01-57 and A-F01-33: a member the types read and the executor does not carry
/// out yet passes its variant over, by name, and a build that lists none does not.
#[test]
fn a_member_read_and_not_built_passes_the_variant_over() {
    use fire_recipe::Member;

    let facts = example::machine();
    let run = |more: Value| {
        let mut step = json!({ "id": "about", "kind": "run", "bin": "{engine_dir}/example.exe",
                               "args": ["--about"], "expect": { "exit": 0 } });
        for (key, value) in more.as_object().unwrap() {
            step[key] = value.clone();
        }
        json!([step])
    };
    let service = |name: &str| json!([{ "id": "theirs", "kind": "service", "op": "register", "service": name }]);
    // Each case adds a variant, at a higher priority, that states one member.
    let cases: Vec<(Member, &str, Value, Option<&str>)> = vec![
        (
            Member::Interpreter,
            "/steps",
            json!([{ "id": "env", "kind": "py_env", "env": "example", "python": "3.12",
                     "lock": "example.lock", "tool": "example.tool",
                     "interpreter": ARCHIVE, "interpreter_bin": "bin/python3" }]),
            Some("env"),
        ),
        (
            Member::SharedMemory,
            "/steps",
            service("example-shared-memory"),
            Some("theirs"),
        ),
        (
            Member::ModelFolder,
            "/verify",
            run(json!({ "args": ["--weights", "{model_dir}"] })),
            None,
        ),
    ];
    // A build that carries out none of the members: what each case proves is that the member
    // is found, whatever this build has built of them since.
    let mut none_built = Capabilities::m3();
    none_built.not_built = Member::ALL.to_vec();
    for (member, list, steps, step) in cases {
        let mut recipe = example::install();
        recipe["params"]["model_dir"] =
            json!({ "type": "ref", "ref": "model_folder", "from": "plan" });
        let mut high = recipe["variants"][0].clone();
        high["id"] = json!("high");
        high["priority"] = json!(90);
        high["verify"] = json!([]);
        high["on_failure"] = json!({});
        set(&mut high, list, steps);
        recipe["variants"].as_array_mut().unwrap().push(high);
        let entry = example::entry_stating(&recipe, "S1", &[("high", "S4")]);
        let release = common::release_of(&example::files(vec![entry], "slots"));
        let typed = example::typed(&recipe);

        // The variant that only declares the folder's parameter, and uses no member, is the one
        // selected: a recipe that reads a member is not refused for it.
        let selection = select(&typed, &release, &facts, &none_built);
        assert_eq!(
            selection.variant().map(|variant| variant.id.as_str()),
            Some("windows"),
            "{member:?}: {:?}",
            selection.reasons()
        );
        let reason = &selection.reasons()[0];
        assert_eq!(
            (reason.variant.as_str(), reason.code, reason.step.as_deref()),
            ("high", ActionCode::StepKindNotBuilt, step),
            "{member:?}: {}",
            reason.detail
        );
        assert!(
            reason.detail.contains(member.written()),
            "{member:?}: {}",
            reason.detail
        );

        // A build that carries the member out does not pass the variant over for it.
        let mut built = none_built.clone();
        built.not_built.retain(|listed| *listed != member);
        let selection = select(&typed, &release, &facts, &built);
        assert!(
            selection
                .reasons()
                .iter()
                .all(|reason| !reason.detail.contains(member.written())),
            "{member:?}: {:?}",
            selection.reasons()
        );
    }
    // What is built is off the list, and nothing else: an unpack laid over another and a
    // dropped top folder (spec F04, D-F04-170, D-F04-171), a value after a literal (D-F04-172),
    // the instance's own folder (spec F10, D-F10-122), the folder of a model's build
    // (D-F04-175), a `py_env`'s named program and pinned interpreter (D-F04-173,
    // D-F04-174), a container's shared memory (spec F10, D-F10-124), and a `run` step's kept
    // folder (D-F04-176).
    let built = [
        Member::UnpackOver,
        Member::DropTopFolder,
        Member::Prefixed,
        Member::ModelFolder,
        Member::Interpreter,
        Member::ToolProgram,
        Member::StateDir,
        Member::SharedMemory,
        Member::KeepAs,
    ];
    assert_eq!(
        Capabilities::m3().not_built,
        Member::ALL
            .into_iter()
            .filter(|member| !built.contains(member))
            .collect::<Vec<_>>()
    );

    // And a variant that states a built one is selected: in a step's arguments and
    // environment, and in the definition a step registers.
    for (list, steps) in [
        (
            "/verify",
            run(
                json!({ "args": [{ "prefix": "--dir=", "ref": "{engine_dir}" }],
                        "env": { "EXAMPLE_DIR": { "prefix": "dir:", "ref": "{engine_dir}" } } }),
            ),
        ),
        ("/steps", service("example-joined")),
        ("/steps", service("example-keeps-state")),
    ] {
        let mut recipe = example::install();
        let mut high = recipe["variants"][0].clone();
        high["id"] = json!("high");
        high["priority"] = json!(90);
        high["verify"] = json!([]);
        high["on_failure"] = json!({});
        set(&mut high, list, steps);
        recipe["variants"].as_array_mut().unwrap().push(high);
        let entry = example::entry_stating(&recipe, "S1", &[("high", "S4")]);
        let release = common::release_of(&example::files(vec![entry], "slots"));
        let typed = example::typed(&recipe);
        let selection = select(&typed, &release, &facts, &Capabilities::m3());
        assert!(
            selection
                .reasons()
                .iter()
                .all(|reason| reason.code != ActionCode::StepKindNotBuilt),
            "{list}: {:?}",
            selection.reasons()
        );
    }
}

/// D-F04-173's member is the runtime article's, not the recipe's: a build that does not carry it
/// out passes over the variant of a tool whose article names its program, and only that one.
#[test]
fn a_tool_whose_article_names_its_program_is_found_by_its_article() {
    use fire_recipe::Member;
    use fire_types::kb::IndexName;

    let facts = example::machine();
    let mut recipe = example::install();
    let mut high = recipe["variants"][0].clone();
    high["id"] = json!("high");
    high["priority"] = json!(90);
    high["verify"] = json!([]);
    high["on_failure"] = json!({});
    set(
        &mut high,
        "/steps",
        json!([{ "id": "env", "kind": "py_env", "env": "example", "python": "3.12",
                 "lock": "example.unstated", "tool": ARCHIVE }]),
    );
    recipe["variants"].as_array_mut().unwrap().push(high);
    let entry = example::entry_stating(&recipe, "S1", &[("high", "S4")]);
    let mut files = example::files(vec![entry], "slots");
    let runtime = |py_env: Value| {
        json!({
            "id": "runtime.example-tool", "type": "runtime", "path": "runtimes/example-tool/article.md",
            "meta": { "id": "runtime.example-tool", "type": "runtime", "title": "Example tool",
                      "status": "active", "pin": { "tool": ARCHIVE }, "py_env": py_env },
            "brief_tokens": 0, "sections": []
        })
    };
    for (py_env, named) in [
        (
            json!({ "args": ["{dest}", "{lock}"], "program": "bin/tool" }),
            true,
        ),
        (json!({ "args": ["{dest}", "{lock}"] }), false),
    ] {
        files.insert(
            IndexName::Articles.bundle_path(),
            serde_json::to_vec(&json!({
                "schema": "ever-fire/kb@1", "index": "articles", "token_estimator": "chars-div-4",
                "items": [example::article("slots"), runtime(py_env)]
            }))
            .unwrap(),
        );
        let release = common::release_of(&files);
        let typed = example::typed(&recipe);
        let mut not_yet = Capabilities::m3();
        not_yet.not_built.push(Member::ToolProgram);
        let selection = select(&typed, &release, &facts, &not_yet);
        let says_so = selection.reasons().iter().any(|reason| {
            reason.variant == "high" && reason.detail.contains(Member::ToolProgram.written())
        });
        assert_eq!(says_so, named, "{:?}", selection.reasons());
        // This build carries it out: the variant is not passed over for it.
        let selection = select(&typed, &release, &facts, &Capabilities::m3());
        assert!(
            selection
                .reasons()
                .iter()
                .all(|reason| !reason.detail.contains(Member::ToolProgram.written())),
            "{:?}",
            selection.reasons()
        );
    }
}

/// A-F04-82 (D-F04-175), the recipe's half: `ref: model_folder` is the folder of the model's
/// build, named by the build's main pin and never by a path; a build of one file has no
/// folder, which refuses only a variant that uses the parameter — with a sentence that says
/// so — and a recipe run for no model has none either.
#[test]
fn the_folder_of_a_models_build_is_named_by_its_main_pin_and_one_file_has_none() {
    let facts = example::machine();
    let serve = serve_facts();
    let with = |args: Value| {
        let mut recipe = example::install();
        recipe["params"]["model_dir"] =
            json!({ "type": "ref", "ref": "model_folder", "from": "plan" });
        set(&mut recipe, "/variants/0/verify/0/args", args);
        recipe["variants"][0]["verify"][0]["env"] = json!({ "EXAMPLE_MODEL": "{model_dir}" });
        recipe
    };
    let uses = with(json!([
        "--weights",
        "{model_dir}",
        { "prefix": "--weights-dir=", "ref": "{model_dir}" }
    ]));
    let release = example::release(&[(uses.clone(), "S1")]);
    let typed = example::typed(&uses);
    assert_eq!(check(&typed, &release), Vec::new());
    let selection = select(&typed, &release, &facts, &Capabilities::m3());
    assert_eq!(
        selection.variant().map(|variant| variant.id.as_str()),
        Some("windows"),
        "{:?}",
        selection.reasons()
    );
    let resolved_for = |folder: Option<bool>| {
        let mut sources = sources(&facts, &serve, MODEL, MODEL_FILE);
        match folder {
            Some(folder) => sources.model.as_mut().unwrap().folder = folder,
            None => sources.model = None,
        }
        resolve(&typed, &selection, &sources, &release, 1)
    };

    // A build that states a folder: the parameter is the build, by its main pin.
    let resolved = resolved_for(Some(true)).unwrap_or_else(|refused| panic!("{refused:?}"));
    let binding = resolved
        .bindings
        .iter()
        .find(|binding| binding.name == "model_dir")
        .unwrap();
    assert_eq!(
        (&binding.value, &binding.origin),
        (
            &ParamValue::ModelFolder(KbRef::from(MODEL_FILE)),
            &Origin::Store
        )
    );
    let run = resolved
        .actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Run { args, env, .. } if env.contains_key("EXAMPLE_MODEL") => {
                Some((args.clone(), env.clone()))
            }
            _ => None,
        })
        .expect("the variant's check runs the program");
    let folder = ResolvedValue::StoredFolder {
        stored_folder: KbRef::from(MODEL_FILE),
    };
    assert_eq!(
        run.0,
        [
            ResolvedValue::Text("--weights".to_owned()),
            folder.clone(),
            ResolvedValue::Prefixed {
                prefix: "--weights-dir=".to_owned(),
                then: JoinedValue::StoredFolder {
                    stored_folder: KbRef::from(MODEL_FILE)
                },
            },
        ]
    );
    assert_eq!(run.1["EXAMPLE_MODEL"], folder);
    // Where the store lays the folder out is in no action: the digest is the same on any root.
    let written = canonical(&resolved.actions);
    assert!(written.contains(r#"{"stored_folder":"#), "{written}");
    assert!(!written.contains("store/folders"), "{written}");

    // A build of one file has no folder to hand over, and says so by the parameter's name.
    let refused = resolved_for(Some(false)).unwrap_err();
    assert_eq!(refused.code(), ActionCode::ParamUnresolved);
    assert!(
        refused.findings.iter().any(|finding| {
            finding.code == ActionCode::ParamUnresolved
                && finding.field == "params.model_dir"
                && finding.detail.contains("build is one file")
        }),
        "{refused:?}"
    );
    // Run for no model, there is no build at all.
    let refused = resolved_for(None).unwrap_err();
    assert!(
        refused
            .findings
            .iter()
            .any(|finding| finding.field == "params.model_dir"),
        "{refused:?}"
    );

    // A variant that only declares the parameter serves a build of one file as before.
    let mut declares = example::install();
    declares["params"]["model_dir"] =
        json!({ "type": "ref", "ref": "model_folder", "from": "plan" });
    let release = example::release(&[(declares.clone(), "S1")]);
    let typed = example::typed(&declares);
    let resolved = plan(&release, &typed, &facts).unwrap_or_else(|refused| panic!("{refused:?}"));
    assert!(
        resolved
            .bindings
            .iter()
            .all(|binding| binding.name != "model_dir")
    );
}

/// D-F04-172, as far as it is read: a prefixed value's reference is held to the rules of an
/// argument — declared, never a `bool`, never the service — and in a definition it is never the
/// per-start secret.
#[test]
fn a_prefixed_value_is_held_to_the_rules_of_an_argument() {
    let with = |element: Value| {
        let mut recipe = example::install();
        recipe["params"]["chatty"] = json!({ "type": "bool", "default": false, "from": "user" });
        recipe["params"]["model_dir"] =
            json!({ "type": "ref", "ref": "model_folder", "from": "plan" });
        set(&mut recipe, "/variants/0/verify/0/args", json!([element]));
        check(&example::typed(&recipe), &example::release(&[]))
    };
    // A path and a model's folder may follow a prefix; a recipe that declares the folder's
    // parameter is not refused for it.
    assert_eq!(
        with(json!({ "prefix": "--dir=", "ref": "{engine_dir}" })),
        Vec::new()
    );
    assert_eq!(
        with(json!({ "prefix": "--weights=", "ref": "{model_dir}" })),
        Vec::new()
    );
    let field = "variants.windows.verify.about.args.0.ref";
    for refused in ["{nobody}", "{chatty}"] {
        let findings = with(json!({ "prefix": "--dir=", "ref": refused }));
        assert!(
            has(&findings, ActionCode::RecipeInvalid, field),
            "{refused}: {findings:?}"
        );
    }

    // In an environment, of a step.
    let mut recipe = example::install();
    recipe["variants"][0]["verify"][0]["env"] =
        json!({ "EXAMPLE_DIR": { "prefix": "dir:", "ref": "{nobody}" } });
    let findings = check(&example::typed(&recipe), &example::release(&[]));
    assert!(
        has(
            &findings,
            ActionCode::RecipeInvalid,
            "variants.windows.verify.about.env.EXAMPLE_DIR.ref"
        ),
        "{findings:?}"
    );

    // The members of a step that name a pin or a path are held to what a pin and a path are.
    let mut recipe = example::install();
    set(
        &mut recipe,
        "/variants/0/steps/1",
        json!({ "id": "unpack", "kind": "unpack", "artifact": ARCHIVE,
                "over": ["example.unstated", ARCHIVE, "example.nobody"], "dest": "{engine_dir}" }),
    );
    // A model in a kept folder stands as one whole component, wherever it is written (D-F04-176):
    // written inside a component, it is refused, even beside a whole one; written whole, it is not.
    let mut kept = example::install();
    kept["params"]["model_file"] = json!({ "type": "ref", "ref": "model", "from": "plan" });
    for (keep_as, refused) in [
        ("models/derived/import-{model_file}", true),
        ("models/derived/{model_file}/import-{model_file}", true),
        ("models/derived/{model_file}-import", true),
        ("models/derived/{model_file}/import", false),
    ] {
        kept["variants"][0]["verify"][0]["keep_as"] = json!(keep_as);
        let findings = check(&example::typed(&kept), &example::release(&[]));
        assert_eq!(
            has(
                &findings,
                ActionCode::PathRefused,
                "variants.windows.verify.about.keep_as"
            ),
            refused,
            "{keep_as}: {findings:?}"
        );
    }

    recipe["variants"][0]["verify"][0]["keep_as"] = json!("somewhere/else");
    let findings = check(&example::typed(&recipe), &example::release(&[]));
    for field in [
        "variants.windows.steps.unpack.over.1",
        "variants.windows.steps.unpack.over.2",
        "variants.windows.verify.about.keep_as",
    ] {
        assert!(
            has(&findings, ActionCode::RecipeInvalid, field)
                || has(&findings, ActionCode::PathRefused, field),
            "{field}: {findings:?}"
        );
    }
    assert!(
        !findings
            .iter()
            .any(|finding| finding.field == "variants.windows.steps.unpack.over.0"),
        "{findings:?}"
    );

    // In a definition: its own references may follow a prefix, and the secret may not.
    let joined = serving("example-joined");
    let release = example::release(&[(joined.clone(), "S1")]);
    assert_eq!(check(&example::typed(&joined), &release), Vec::new());
    // A container's shared memory outside the schema's bounds is refused by name.
    for (service, refused) in [
        ("example-shared-memory", false),
        ("example-no-shared-memory", true),
    ] {
        let recipe = serving(service);
        let release = example::release(&[(recipe.clone(), "S1")]);
        let findings = check(&example::typed(&recipe), &release);
        assert_eq!(
            findings.iter().any(|finding| {
                finding.code == ActionCode::RecipeInvalid
                    && finding.field.ends_with("exec.container.shm_mib")
            }),
            refused,
            "{service}: {findings:?}"
        );
    }
    // The form of the secret's file is read where the program is told that file, and refused by
    // name where it is not; a text of two lines refuses its own service and no other (D-F10-142).
    for (service, at, why) in [
        ("example-settings-file", "", ""),
        ("example-settings-unnamed", "exec.key_file", "no value is"),
        ("example-settings-of-two-lines", "service", "does not read"),
    ] {
        let recipe = serving(service);
        let release = example::release(&[(recipe.clone(), "S1")]);
        let findings = check(&example::typed(&recipe), &release);
        if why.is_empty() {
            assert_eq!(findings, Vec::new(), "{service}");
            continue;
        }
        assert!(
            findings.iter().any(|finding| {
                finding.code == ActionCode::RecipeInvalid
                    && finding.field.ends_with(at)
                    && finding.detail.contains(why)
            }),
            "{service}: {findings:?}"
        );
    }
    let leaky = serving("example-leaky");
    let release = example::release(&[(leaky.clone(), "S1")]);
    let findings = check(&example::typed(&leaky), &release);
    assert!(
        findings.iter().any(|finding| {
            finding.code == ActionCode::RecipeInvalid
                && finding.field.ends_with("exec.env.EXAMPLE_KEY")
                && finding.detail.contains("per-start secret")
        }),
        "{findings:?}"
    );
}

// ── parameters (A-F04-7, A-F04-10) ───────────────────────────────────────────

#[test]
fn no_fact_field_is_unresolved() {
    let mut recipe = example::serve();
    recipe["params"]["threads"]
        .as_object_mut()
        .unwrap()
        .remove("fact");
    let release = example::release(&[(recipe.clone(), "S1")]);
    let refused = plan(&release, &example::typed(&recipe), &example::machine()).unwrap_err();
    assert_eq!(refused.code(), ActionCode::ParamUnresolved);
    assert_eq!(refused.unresolved.len(), 1);
    let missing = &refused.unresolved[0];
    // Fire maps no name to a meaning: `threads` is not a number of cores because of its name.
    assert_eq!(
        (missing.name.as_str(), missing.why, missing.fact.as_ref()),
        ("threads", UnresolvedWhy::FactNotStated, None)
    );
}

#[test]
fn an_unreported_fact_is_unresolved() {
    let recipe = example::serve();
    let release = example::release(&[(recipe.clone(), "S1")]);
    let facts = JsonFacts::new(json!({
        "os": { "family": "windows" },
        "plan": { "context": 8192, "sequences": 1 }
    }));
    let refused = plan(&release, &example::typed(&recipe), &facts).unwrap_err();
    assert_eq!(refused.code(), ActionCode::ParamUnresolved);
    let missing = &refused.unresolved[0];
    assert_eq!(missing.name, "threads");
    assert_eq!(missing.why, UnresolvedWhy::FactNotReported);
    assert_eq!(
        missing.fact.as_ref().map(fire_types::kb::FactPath::as_str),
        Some("cpu.cores.performance")
    );
}

#[test]
fn no_value_is_ever_zero_for_want_of_a_source() {
    let facts = example::machine();
    let serve = serve_facts();

    // A `brain` parameter with no default and no answer.
    let mut recipe = example::serve();
    recipe["params"]["mode"]
        .as_object_mut()
        .unwrap()
        .remove("default");
    let release = example::release(&[(recipe.clone(), "S1")]);
    let typed = example::typed(&recipe);
    let refused = plan(&release, &typed, &facts).unwrap_err();
    assert_eq!(refused.code(), ActionCode::ParamUnresolved);
    assert_eq!(
        (
            refused.unresolved[0].name.as_str(),
            refused.unresolved[0].why
        ),
        ("mode", UnresolvedWhy::NoDefault)
    );
    // With an answer it resolves, and the binding says where the value came from.
    let selection = select(&typed, &release, &facts, &Capabilities::m3());
    let mut answered = sources(&facts, &serve, MODEL, MODEL_FILE);
    answered
        .brain
        .insert("mode".to_owned(), ParamValue::Enum("careful".to_owned()));
    let resolved = resolve(&typed, &selection, &answered, &release, 1).unwrap();
    let mode = resolved
        .bindings
        .iter()
        .find(|binding| binding.name == "mode")
        .unwrap();
    assert_eq!(mode.value, ParamValue::Enum("careful".to_owned()));
    assert_eq!(mode.origin.to_string(), "brain");
    // An answer that is not one of the values is refused, not passed on.
    answered
        .brain
        .insert("mode".to_owned(), ParamValue::Enum("reckless".to_owned()));
    let refused = resolve(&typed, &selection, &answered, &release, 1).unwrap_err();
    assert_eq!(refused.code(), ActionCode::ParamOutOfRange);

    // A recipe that is run for no model has no model file and no model name.
    let recipe = example::serve();
    let release = example::release(&[(recipe.clone(), "S1")]);
    let typed = example::typed(&recipe);
    let selection = select(&typed, &release, &facts, &Capabilities::m3());
    let mut nobody = sources(&facts, &serve, MODEL, MODEL_FILE);
    nobody.model = None;
    let refused = resolve(&typed, &selection, &nobody, &release, 1).unwrap_err();
    assert_eq!(refused.code(), ActionCode::ParamUnresolved);
    assert!(has(
        &refused.findings,
        ActionCode::ParamUnresolved,
        "params.model_path"
    ));
    assert!(has(
        &refused.findings,
        ActionCode::ParamUnresolved,
        "params.model_name"
    ));

    // A fact outside the range, and a fact that is not a whole number, are refusals too.
    for (cores, code) in [
        (json!(4096), ActionCode::ParamOutOfRange),
        (json!(2.5), ActionCode::RecipeInvalid),
    ] {
        let facts = JsonFacts::new(json!({
            "os": { "family": "windows" }, "cpu": { "cores": { "performance": cores } },
            "plan": { "context": 8192, "sequences": 1 }
        }));
        let refused = plan(&release, &typed, &facts).unwrap_err();
        assert!(
            has(&refused.findings, code, "params.threads"),
            "{refused:?}"
        );
    }

    // When everything resolves, every value came from somewhere it can name.
    let resolved = plan(&release, &typed, &facts).unwrap();
    let origins: Vec<(String, String)> = resolved
        .bindings
        .iter()
        .map(|binding| (binding.name.clone(), binding.origin.to_string()))
        .collect();
    let expected = [
        ("context", "fact:plan.context"),
        ("engine_dir", "default"),
        ("mode", "default"),
        ("model_name", "builtin"),
        ("model_path", "store"),
        ("sequences", "fact:plan.sequences"),
        ("threads", "fact:cpu.cores.performance"),
        ("verbose", "default"),
    ]
    .map(|(name, origin)| (name.to_owned(), origin.to_owned()));
    assert_eq!(origins, expected);
    let value = |name: &str| {
        &resolved
            .bindings
            .iter()
            .find(|binding| binding.name == name)
            .unwrap()
            .value
    };
    assert_eq!(value("context"), &ParamValue::Int(8192));
    assert_eq!(value("threads"), &ParamValue::Int(4));
    assert_eq!(
        value("engine_dir"),
        &ParamValue::FirePath("engines/example/b1".to_owned())
    );
    assert_eq!(
        value("model_path"),
        &ParamValue::ModelFile(KbRef::from(MODEL_FILE))
    );
    assert_eq!(
        value("model_name"),
        &ParamValue::ModelId(KbRef::from(MODEL))
    );
}

/// The made-up serve recipe, registering and starting `service` instead.
fn serving(service: &str) -> Value {
    let mut recipe = example::serve();
    for step in ["/variants/0/steps/0/service", "/variants/0/steps/1/service"] {
        set(&mut recipe, step, json!(service));
    }
    recipe
}

/// Spec F10, D-F10-142: the form of the secret's file is registered as the definition states it,
/// beside the argument that names the file, and a definition that states none records none.
#[test]
fn the_form_of_the_secrets_file_is_registered_with_the_service() {
    let recorded = |service: &str| {
        let recipe = serving(service);
        let release = example::release(&[(recipe.clone(), "S1")]);
        let resolved = plan(&release, &example::typed(&recipe), &example::machine()).unwrap();
        let spec = resolved
            .actions
            .iter()
            .find_map(|action| match action.body() {
                ActionBody::Service {
                    spec: Some(spec), ..
                } => Some(spec.clone()),
                _ => None,
            });
        serde_json::to_value(spec.unwrap().exec).unwrap()
    };
    let exec = recorded("example-settings-file");
    assert_eq!(
        exec["key_file"],
        json!({ "text_before": "api-key: ", "name_ends": ".yaml" })
    );
    assert_eq!(
        exec["args"].as_array().unwrap().last().unwrap(),
        &json!({ "late": "{upstream_key_file}" })
    );
    assert!(recorded("example-server").get("key_file").is_none());
}

#[test]
fn a_plan_fact_nobody_reads_is_refused() {
    let facts = example::machine();
    let serve = serve_facts();

    // The service is started without the number of sequences the plan was computed for.
    let recipe = serving("example-quiet");
    let release = example::release(&[(recipe.clone(), "S1")]);
    let typed = example::typed(&recipe);
    let findings = plan_facts_applied(&typed, &typed.variants[0], &release, &serve);
    assert_eq!(findings.len(), 1);
    assert_eq!(findings[0].code, ActionCode::PlanFactNotApplied);
    assert_eq!(findings[0].field, "plan.sequences");
    let refused = plan(&release, &typed, &facts).unwrap_err();
    assert_eq!(refused.code(), ActionCode::PlanFactNotApplied);

    // Without either: both are named.
    let recipe = serving("example-blind");
    let release = example::release(&[(recipe.clone(), "S1")]);
    let typed = example::typed(&recipe);
    let fields: Vec<String> = plan_facts_applied(&typed, &typed.variants[0], &release, &serve)
        .into_iter()
        .map(|finding| finding.field)
        .collect();
    assert_eq!(fields, ["plan.context", "plan.sequences"]);

    // A parameter that reads the fact and is not used by the service does not count.
    let recipe = example::serve();
    let release = example::release(&[(recipe.clone(), "S1")]);
    let typed = example::typed(&recipe);
    assert_eq!(
        plan_facts_applied(&typed, &typed.variants[0], &release, &serve),
        Vec::new()
    );
    // A recipe of another verb is not held to it.
    let install = example::typed(&example::install());
    assert_eq!(
        plan_facts_applied(&install, &install.variants[0], &release, &serve),
        Vec::new()
    );
}

#[test]
fn sequences_is_exempt_only_where_the_article_says_none() {
    let serve = serve_facts();
    let facts = example::machine();
    let quiet = serving("example-quiet");
    let blind = serving("example-blind");
    let release_stating = |recipe: &Value, batching: &str| {
        common::release_of(&example::files(
            vec![example::entry(recipe, "S1")],
            batching,
        ))
    };

    for batching in ["slots", "continuous"] {
        let release = release_stating(&quiet, batching);
        let typed = example::typed(&quiet);
        assert_eq!(
            plan_facts_applied(&typed, &typed.variants[0], &release, &serve).len(),
            1,
            "{batching}"
        );
    }

    // The engine serves one sequence at a time and says so: the recipe is accepted, and the
    // instance is registered for what the plan states.
    let release = release_stating(&quiet, "none");
    let typed = example::typed(&quiet);
    assert_eq!(
        plan_facts_applied(&typed, &typed.variants[0], &release, &serve),
        Vec::new()
    );
    let resolved = plan(&release, &typed, &facts).unwrap();
    let served = resolved
        .actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Service {
                spec: Some(spec), ..
            } => Some(spec.serve),
            _ => None,
        });
    assert_eq!(
        served,
        Some(ServedWith {
            context: Some(8192),
            sequences: 1
        })
    );

    // The context is never exempt.
    let release = release_stating(&blind, "none");
    let typed = example::typed(&blind);
    let fields: Vec<String> = plan_facts_applied(&typed, &typed.variants[0], &release, &serve)
        .into_iter()
        .map(|finding| finding.field)
        .collect();
    assert_eq!(fields, ["plan.context"]);
}

// ── substitution (A-F04-8) ───────────────────────────────────────────────────

#[test]
fn every_enum_and_int_value_keeps_the_argument_count() {
    let hostile = [
        "--evil",
        "-x",
        "a b",
        "a \"b\" c",
        "it's",
        "a/b",
        "a\\b",
        "..",
        "../../x",
        "a;b",
        "a&&b",
        "$(x)",
        "`x`",
        "{port}",
        "{upstream_key}",
        "a\nb",
        "",
        " ",
    ];
    let mut recipe = example::serve();
    recipe["params"]["mode"]["values"] = Value::Array(
        std::iter::once("plain")
            .chain(hostile)
            .map(Value::from)
            .collect(),
    );
    // A whole number below nought begins with a dash.
    recipe["params"]["threads"]["range"] = json!({ "min": -512, "max": 512 });
    let release = example::release(&[(recipe.clone(), "S1")]);
    let typed = example::typed(&recipe);
    let serve = serve_facts();
    let plain = example::machine();
    let baseline = registered_args(&plan(&release, &typed, &plain).unwrap());
    // Fifteen elements are declared; one is a conditional whose condition is false.
    assert_eq!(baseline.len(), 14);

    for value in hostile {
        let selection = select(&typed, &release, &plain, &Capabilities::m3());
        let mut answered = sources(&plain, &serve, MODEL, MODEL_FILE);
        answered
            .brain
            .insert("mode".to_owned(), ParamValue::Enum(value.to_owned()));
        let resolved = resolve(&typed, &selection, &answered, &release, 1).unwrap();
        let args = registered_args(&resolved);
        assert_eq!(args.len(), baseline.len(), "{value:?}");
        // The value is one element, exactly as it is: text, and never one of the service's own
        // references, whatever it looks like.
        assert_eq!(args[13], ResolvedValue::Text(value.to_owned()), "{value:?}");
        for (position, (now, before)) in args.iter().zip(&baseline).enumerate() {
            if position != 13 {
                assert_eq!(now, before, "{value:?} changed element {position}");
            }
        }
    }

    for cores in [-512, -1, 1, 512] {
        let facts = JsonFacts::new(json!({
            "os": { "family": "windows" }, "cpu": { "cores": { "performance": cores } },
            "plan": { "context": 8192, "sequences": 1 }
        }));
        let args = registered_args(&plan(&release, &typed, &facts).unwrap());
        assert_eq!(args.len(), baseline.len(), "{cores}");
        assert_eq!(args[11], ResolvedValue::Text(cores.to_string()));
    }

    // A conditional element adds its literal, or nothing.
    let selection = select(&typed, &release, &plain, &Capabilities::m3());
    let mut chatty = sources(&plain, &serve, MODEL, MODEL_FILE);
    chatty
        .user
        .insert("verbose".to_owned(), ParamValue::Bool(true));
    let args = registered_args(&resolve(&typed, &selection, &chatty, &release, 1).unwrap());
    assert_eq!(args.len(), 15);
    assert_eq!(args[14], ResolvedValue::Text("--chatty".to_owned()));

    // Every path is under its root, or the action list is refused: an `enum` in a path.
    for (value, accepted) in [
        ("plain", true),
        ("..", false),
        ("a/../../b", false),
        ("nul", false),
    ] {
        let mut recipe = example::install();
        recipe["params"]["flavour"] = json!({
            "type": "enum", "values": [value], "default": value, "from": "user"
        });
        set(
            &mut recipe,
            "/variants/0/steps/1/dest",
            json!("{engine_dir}/{flavour}"),
        );
        let release = example::release(&[(recipe.clone(), "S1")]);
        match plan(&release, &example::typed(&recipe), &plain) {
            Ok(resolved) => {
                assert!(accepted, "{value:?} was accepted");
                let ActionBody::Unpack { dest, .. } = resolved.actions[1].body() else {
                    panic!("the second action unpacks");
                };
                assert_eq!(dest, "engines/example/b1/plain");
            }
            Err(refused) => {
                assert!(!accepted, "{value:?} was refused: {refused:?}");
                assert_eq!(refused.code(), ActionCode::PathRefused);
            }
        }
    }
}

// ── resolve, preview, digest ─────────────────────────────────────────────────

/// The whole made-up plan: install, the built-in model fetch, serve.
fn whole_plan(release: &Release, facts: &dyn Facts) -> Vec<fire_types::Action> {
    let mut actions = plan(release, &example::typed(&example::install()), facts)
        .unwrap()
        .actions;
    let next = u32::try_from(actions.len()).unwrap() + 1;
    actions.push(store_model("text", &KbRef::from(MODEL_FILE), release, facts, next).unwrap());
    let serve = serve_facts();
    let typed = example::typed(&example::serve());
    let selection = select(&typed, release, facts, &Capabilities::m3());
    let sources = sources(facts, &serve, MODEL, MODEL_FILE);
    actions.extend(
        resolve(&typed, &selection, &sources, release, next + 1)
            .unwrap()
            .actions,
    );
    actions
}

fn both() -> Vec<(Value, &'static str)> {
    vec![(example::install(), "S1"), (example::serve(), "S1")]
}

#[test]
fn the_built_in_fetches_a_model_file_and_nothing_else() {
    let release = example::release(&[]);
    let facts = example::machine();
    let fetch = |artifact: &str| store_model("text", &KbRef::from(artifact), &release, &facts, 4);

    let action = fetch(MODEL_FILE).unwrap();
    assert_eq!(action.step().recipe.as_str(), "store/model");
    assert_eq!((action.n(), action.safety()), (4, SafetyClass::S1));
    // A verified model is kept by a default undo. That is true of a model and of nothing
    // else, so nothing else is fetched through here: an engine's archive would be kept by an
    // undo that is meant to remove it.
    assert_eq!(action.undo(), UndoKind::Kept);
    for refused in [ARCHIVE, "example.image", "example.absent"] {
        let finding = fetch(refused).unwrap_err();
        assert_eq!(finding.code, ActionCode::RecipeInvalid, "{refused}");
        assert_eq!(finding.field, "store/model");
    }
}

/// A-F05-26 (spec F05, D-F05-46): a model a found file is offered from is adopted in place of
/// its download — the action asks neither `large_download` nor `metered_network`, keeps every
/// other flag the download asks, says the file's store, and its review row says `found`. The
/// list's digest covers it, so a plan approved as an adoption is carried out as one.
#[test]
fn a_model_found_on_the_machine_is_adopted_without_a_downloads_consent() {
    let release = example::release(&[]);
    let facts = example::machine();
    let downloaded = store_model("text", &KbRef::from(MODEL_FILE), &release, &facts, 4).unwrap();
    assert!(
        downloaded.consent().contains(&ConsentFlag::LargeDownload),
        "the example's model is a large download"
    );
    let found = fire_types::FoundSource {
        store: KbRef::from("scan.example-models"),
        link: true,
    };
    let adopted = store_model_found(
        "text",
        &KbRef::from(MODEL_FILE),
        &release,
        &facts,
        4,
        Some(found.clone()),
    )
    .unwrap();
    let kept: Vec<ConsentFlag> = downloaded
        .consent()
        .iter()
        .copied()
        .filter(|flag| {
            !matches!(
                flag,
                ConsentFlag::LargeDownload | ConsentFlag::MeteredNetwork
            )
        })
        .collect();
    assert_eq!(adopted.consent(), kept.as_slice());
    assert!(matches!(
        adopted.body(),
        ActionBody::StoreModel { found: Some(named), .. } if *named == found
    ));
    let rows = preview(std::slice::from_ref(&adopted), &release, &facts);
    assert_eq!(rows[0].downloads[0].found.as_ref(), Some(&found));
    assert!(
        !rows[0].downloads[0]
            .flags
            .contains(&ConsentFlag::LargeDownload)
    );
    assert_ne!(digest(&[downloaded]), digest(&[adopted]));
}

#[test]
fn the_preview_is_derived_from_the_actions() {
    let release = example::release(&both());
    let facts = example::machine();
    let actions = whole_plan(&release, &facts);
    let rows = preview(&actions, &release, &facts);
    assert_eq!(rows.len(), actions.len());
    assert_eq!(rows.len(), 7);

    for (position, (row, action)) in rows.iter().zip(&actions).enumerate() {
        assert_eq!(row.n, u32::try_from(position).unwrap() + 1);
        assert_eq!(row.n, action.n());
        assert_eq!(&row.step, action.step());
        assert_eq!(row.kind, action.body().kind());
        assert_eq!(row.safety, action.safety());
        assert_eq!(row.consent, action.consent());
        assert_eq!(row.undo, action.undo());
        assert_eq!(row.note.as_deref(), action.note());
        // A download's flags are the consent its action needs: one reading of one pin.
        for download in &row.downloads {
            assert_eq!(download.flags, action.consent());
        }
    }

    let kinds: Vec<StepKind> = rows.iter().map(|row| row.kind).collect();
    assert_eq!(
        kinds,
        [
            StepKind::Fetch,
            StepKind::Unpack,
            StepKind::Run,
            StepKind::Fetch,
            StepKind::Service,
            StepKind::Service,
            StepKind::HttpCheck
        ]
    );
    let undo: Vec<UndoKind> = rows.iter().map(|row| row.undo).collect();
    assert_eq!(
        undo,
        [
            UndoKind::Auto,
            UndoKind::Auto,
            UndoKind::None,
            // A verified model is kept by a default undo, and the review says so.
            UndoKind::Kept,
            UndoKind::Auto,
            UndoKind::Auto,
            UndoKind::None
        ]
    );
    assert_eq!(rows[0].downloads[0].artifact.as_str(), ARCHIVE);
    assert_eq!(rows[1].writes, ["engines/example/b1"]);
    assert_eq!(
        rows[1].note.as_deref(),
        Some("Everything goes into one folder.")
    );
    assert_eq!(
        rows[2].launches.as_ref().unwrap().bin,
        "engines/example/b1/example.exe"
    );
    assert_eq!(rows[3].step.recipe.as_str(), "store/model");
    assert_eq!(rows[3].step.variant, None);
    assert_eq!(rows[3].consent, [ConsentFlag::LargeDownload]);
    assert_eq!(rows[3].downloads[0].artifact.as_str(), MODEL_FILE);
    // What a start launches is what the list registered: the program, its arguments, and the
    // names of its environment values — names only.
    let launched = rows[5].launches.as_ref().unwrap();
    assert_eq!(launched.bin, "engines/example/b1/example-server.exe");
    assert_eq!(
        launched.args,
        registered_args(&Resolved {
            variant: String::new(),
            bindings: Vec::new(),
            actions: actions.clone(),
        })
    );
    assert_eq!(launched.env, ["EXAMPLE_DIR", "EXAMPLE_KEY"]);
    assert!(rows[4].launches.is_none(), "registering starts nothing");
    for row in &rows[4..] {
        assert_eq!(
            row.service.as_ref().map(KbRef::as_str),
            Some("example-server")
        );
    }
    // The step a row names is the step of the recipe, by its id and its list.
    assert_eq!(rows[6].step.id.as_deref(), Some("applied"));
    assert_eq!(rows[6].step.phase, Some(fire_types::StepPhase::Verify));
    assert_eq!(rows[6].step.n, 1);
}

#[test]
fn the_engine_is_registered_with_what_the_plan_was_computed_for() {
    let release = example::release(&both());
    let facts = example::machine();
    let actions = whole_plan(&release, &facts);
    let ActionBody::Service {
        spec: Some(spec),
        slot,
        definition,
        ..
    } = actions[4].body()
    else {
        panic!("the fifth action registers the service");
    };
    assert_eq!(
        (slot.as_str(), definition.as_str()),
        ("text", "example-server")
    );
    assert_eq!(
        (spec.model.as_str(), spec.artifact.as_str()),
        (MODEL, MODEL_FILE)
    );
    assert_eq!(spec.engine.as_str(), "engine.example");
    assert_eq!(
        spec.serve,
        ServedWith {
            context: Some(8192),
            sequences: 1
        }
    );
    // The plan stated no memory, so nothing is claimed; it is not a claim of nought.
    assert_eq!(spec.claim, None);
    let text = |value: &str| ResolvedValue::Text(value.to_owned());
    assert_eq!(
        spec.exec.args,
        [
            text("--listen-on"),
            ResolvedValue::Late {
                late: ServiceRef::Port
            },
            text("--weights"),
            // The stored file is named by its pin: where the store keeps it is not in a plan.
            ResolvedValue::Stored {
                stored: KbRef::from(MODEL_FILE)
            },
            text("--name"),
            text(MODEL),
            text("--window"),
            text("8192"),
            text("--lanes"),
            text("1"),
            text("--workers"),
            text("4"),
            text("--manner"),
            text("plain"),
        ]
    );
    assert_eq!(
        spec.exec.env["EXAMPLE_KEY"],
        ResolvedValue::Late {
            late: ServiceRef::UpstreamKey
        }
    );
    // A folder under the state root is a path, never text: nobody's state root is in a plan.
    assert_eq!(
        spec.exec.env["EXAMPLE_DIR"],
        ResolvedValue::Path {
            path: "engines/example/b1".to_owned()
        }
    );
    // What the check of the answer compares with is the plan's own number.
    let ActionBody::HttpCheck { expect, .. } = actions[6].body() else {
        panic!("the last action asks the service");
    };
    assert_eq!(
        serde_json::to_value(expect).unwrap(),
        json!({ "status": 200, "path": "window", "test": { "gte": 8192 } })
    );
}

#[test]
fn the_digest_ignores_the_port_and_the_secret() {
    let release = example::release(&both());
    let facts = example::machine();
    let actions = whole_plan(&release, &facts);
    let text = canonical(&actions);

    // Both are written as what they are — values only a start has — and never as a value.
    assert!(text.contains(r#"{"late":"{port}"}"#));
    assert!(text.contains(r#"{"late":"{upstream_key}"}"#));
    // The text is canonical: keys sorted, no space between tokens.
    assert!(
        text.starts_with(r#"[{"consent":[],"kind":"fetch","n":1,"pin":{"#),
        "{text}"
    );
    assert!(!text.contains(": ") && !text.contains(", \""));

    // An instance's id is new on every run, and the list does not depend on it.
    let serve = serve_facts();
    let typed = example::typed(&example::serve());
    let selection = select(&typed, &release, &facts, &Capabilities::m3());
    let mut first = sources(&facts, &serve, MODEL, MODEL_FILE);
    first.service = Some(ServiceId::generate());
    let mut second = sources(&facts, &serve, MODEL, MODEL_FILE);
    second.service = Some(ServiceId::generate());
    let one = resolve(&typed, &selection, &first, &release, 5).unwrap();
    let two = resolve(&typed, &selection, &second, &release, 5).unwrap();
    assert_eq!(digest(&one.actions), digest(&two.actions));
    assert_eq!(one.actions, actions[4..]);

    // Resolved again, the same list has the same digest: that is what a resume compares.
    assert_eq!(digest(&whole_plan(&release, &facts)), digest(&actions));
    assert_eq!(digest(&actions).as_str().len(), 64);
}

#[test]
fn the_digest_changes_with_any_other_field() {
    let release = example::release(&both());
    let serve = serve_facts();
    let typed = example::typed(&example::serve());
    let with = |edit: &dyn Fn(&mut Value)| {
        let mut document = json!({
            "os": { "family": "windows", "arch": "x86_64" },
            "cpu": { "cores": { "performance": 4, "logical": 8 } },
            "network": { "metered": false },
            "plan": { "context": 8192, "sequences": 1 }
        });
        edit(&mut document);
        JsonFacts::new(document)
    };
    let plain = with(&|_| {});
    let resolve_with =
        |facts: &JsonFacts, edit: &dyn Fn(&mut fire_recipe::Sources<'_>), first: u32| {
            let selection = select(&typed, &release, facts, &Capabilities::m3());
            let mut sources = sources(facts, &serve, MODEL, MODEL_FILE);
            edit(&mut sources);
            digest(
                &resolve(&typed, &selection, &sources, &release, first)
                    .unwrap()
                    .actions,
            )
        };
    let baseline = resolve_with(&plain, &|_| {}, 1);

    let mut digests = vec![
        resolve_with(
            &with(&|facts| facts["plan"]["context"] = json!(4096)),
            &|_| {},
            1,
        ),
        resolve_with(
            &with(&|facts| facts["plan"]["sequences"] = json!(2)),
            &|_| {},
            1,
        ),
        resolve_with(
            &with(&|facts| facts["cpu"]["cores"]["performance"] = json!(2)),
            &|_| {},
            1,
        ),
        resolve_with(&plain, &|sources| sources.slot = Some("embed"), 1),
        resolve_with(
            &plain,
            &|sources| sources.model.as_mut().unwrap().id = KbRef::from("model.other"),
            1,
        ),
        resolve_with(
            &plain,
            &|sources| sources.model.as_mut().unwrap().artifact = KbRef::from("example.licensed"),
            1,
        ),
        resolve_with(
            &plain,
            &|sources| {
                sources
                    .user
                    .insert("verbose".to_owned(), ParamValue::Bool(true));
            },
            1,
        ),
        resolve_with(
            &plain,
            &|sources| {
                sources
                    .brain
                    .insert("mode".to_owned(), ParamValue::Enum("careful".to_owned()));
            },
            1,
        ),
        resolve_with(&plain, &|_| {}, 2),
    ];
    // The release moved: the same pin, one byte larger.
    let mut files = example::files(
        both()
            .iter()
            .map(|(recipe, class)| example::entry(recipe, class))
            .collect(),
        "slots",
    );
    let path = fire_types::kb::IndexName::Artifacts.bundle_path();
    let mut pins: Value = serde_json::from_slice(&files[&path]).unwrap();
    pins["items"][0]["pin"]["bytes"] = json!(11);
    files.insert(path, serde_json::to_vec(&pins).unwrap());
    let moved = common::release_of(&files);
    let facts = example::machine();
    assert_ne!(
        digest(&whole_plan(&moved, &facts)),
        digest(&whole_plan(&release, &facts))
    );

    assert!(
        !digests.contains(&baseline),
        "a change left the digest as it was"
    );
    let changes = digests.len();
    digests.sort();
    digests.dedup();
    assert_eq!(digests.len(), changes, "two changes gave one digest");
}

// ── alternatives (A-F04-25) ──────────────────────────────────────────────────

/// The made-up serve recipe resolved, with `threads` set to `threads`.
fn serve_bindings(release: &Release, threads: i64) -> (Recipe, Vec<fire_types::Binding>) {
    let typed = example::typed(&example::serve());
    let mut bindings = plan(release, &typed, &example::machine()).unwrap().bindings;
    for binding in &mut bindings {
        if binding.name == "threads" {
            binding.value = ParamValue::Int(threads);
        }
    }
    (typed, bindings)
}

fn eligible(found: &fire_types::Alternatives) -> Vec<&str> {
    found
        .eligible
        .iter()
        .map(|alternative| alternative.alt.as_str())
        .collect()
}

#[test]
fn half_and_minus_stop_at_the_range() {
    let release = example::release(&both());
    let half = AltWith::Word("half".to_owned());
    let minus = AltWith::Word("minus_1".to_owned());
    for (threads, halved, less) in [
        (8, Some(4), Some(7)),
        (5, Some(2), Some(4)),
        (2, Some(1), Some(1)),
        (1, None, None),
    ] {
        let (typed, bindings) = serve_bindings(&release, threads);
        assert_eq!(
            retry_value(&typed, &bindings, "threads", &half),
            halved.map(ParamValue::Int),
            "half of {threads}"
        );
        assert_eq!(
            retry_value(&typed, &bindings, "threads", &minus),
            less.map(ParamValue::Int),
            "{threads} minus one"
        );
    }
    // Exactly that parameter, and only a change it can take.
    let (typed, bindings) = serve_bindings(&release, 8);
    assert_eq!(retry_value(&typed, &bindings, "nobody", &half), None);
    assert_eq!(retry_value(&typed, &bindings, "mode", &half), None);
    assert_eq!(
        retry_value(
            &typed,
            &bindings,
            "mode",
            &AltWith::Word("careful".to_owned())
        ),
        Some(ParamValue::Enum("careful".to_owned()))
    );
    assert_eq!(
        retry_value(
            &typed,
            &bindings,
            "mode",
            &AltWith::Word("plain".to_owned())
        ),
        None
    );
    assert_eq!(
        retry_value(&typed, &bindings, "verbose", &AltWith::Bool(true)),
        Some(ParamValue::Bool(true))
    );
    assert_eq!(
        retry_value(&typed, &bindings, "verbose", &AltWith::Bool(false)),
        None
    );
    assert_eq!(
        retry_value(
            &typed,
            &bindings,
            "threads",
            &AltWith::Word("minus_x".to_owned())
        ),
        None
    );

    // At the end of the range the retries are no longer offered, and stopping is what is left.
    let facts = example::machine();
    let limits = Limits::default();
    let (typed, bindings) = serve_bindings(&release, 1);
    let found = alternatives(
        &typed,
        &typed.variants[0],
        "start",
        &facts,
        &bindings,
        0,
        &limits,
    );
    assert_eq!(eligible(&found), ["stop"]);
    assert_eq!(
        found.default,
        DefaultAlternative::Declared("stop".to_owned())
    );
}

#[test]
fn a_third_retry_is_not_offered() {
    let release = example::release(&both());
    let facts = example::machine();
    let limits = Limits::default();
    let (typed, bindings) = serve_bindings(&release, 8);
    for retries in [0, 1] {
        let found = alternatives(
            &typed,
            &typed.variants[0],
            "start",
            &facts,
            &bindings,
            retries,
            &limits,
        );
        assert_eq!(eligible(&found), ["fewer", "one-less", "stop"], "{retries}");
        assert_eq!(
            found.default,
            DefaultAlternative::Declared("fewer".to_owned())
        );
        assert_eq!(found.step, "start");
    }
    let found = alternatives(
        &typed,
        &typed.variants[0],
        "start",
        &facts,
        &bindings,
        2,
        &limits,
    );
    assert_eq!(eligible(&found), ["stop"]);
    // The number of retries is the limit's, not a number written beside the rule.
    let once = Limits {
        retries_per_step: 1,
        ..Limits::default()
    };
    let found = alternatives(
        &typed,
        &typed.variants[0],
        "start",
        &facts,
        &bindings,
        1,
        &once,
    );
    assert_eq!(eligible(&found), ["stop"]);
}

#[test]
fn no_entry_means_abort() {
    let release = example::release(&both());
    let facts = example::machine();
    let (typed, bindings) = serve_bindings(&release, 8);
    for step in ["register", "nobody"] {
        let found = alternatives(
            &typed,
            &typed.variants[0],
            step,
            &facts,
            &bindings,
            0,
            &Limits::default(),
        );
        assert_eq!(found.eligible, Vec::new());
        assert_eq!(found.default, DefaultAlternative::Abort);
    }
    // A step of `verify` may be skipped when the recipe says so; a step of `steps` may not.
    let found = alternatives(
        &typed,
        &typed.variants[0],
        "applied",
        &facts,
        &bindings,
        0,
        &Limits::default(),
    );
    assert_eq!(eligible(&found), ["pass"]);
    let mut recipe = example::serve();
    recipe["variants"][0]["on_failure"]["start"] = json!([{ "alt": "pass", "do": "skip" }]);
    let typed = example::typed(&recipe);
    let found = alternatives(
        &typed,
        &typed.variants[0],
        "start",
        &facts,
        &bindings,
        0,
        &Limits::default(),
    );
    assert_eq!(found.default, DefaultAlternative::Abort);
}

#[test]
fn an_unknown_when_is_not_eligible() {
    let release = example::release(&both());
    let (typed, bindings) = serve_bindings(&release, 8);
    // The machine does not report how many logical processors it has.
    let facts = JsonFacts::new(json!({ "os": { "family": "windows" } }));
    let found = alternatives(
        &typed,
        &typed.variants[0],
        "start",
        &facts,
        &bindings,
        0,
        &Limits::default(),
    );
    assert_eq!(eligible(&found), ["fewer", "stop"]);
    // It reports two: the condition is false, which is not eligible either.
    let facts = JsonFacts::new(json!({ "cpu": { "cores": { "logical": 2 } } }));
    let found = alternatives(
        &typed,
        &typed.variants[0],
        "start",
        &facts,
        &bindings,
        0,
        &Limits::default(),
    );
    assert_eq!(eligible(&found), ["fewer", "stop"]);
    let facts = JsonFacts::new(json!({ "cpu": { "cores": { "logical": 8 } } }));
    let found = alternatives(
        &typed,
        &typed.variants[0],
        "start",
        &facts,
        &bindings,
        0,
        &Limits::default(),
    );
    assert_eq!(eligible(&found), ["fewer", "one-less", "stop"]);
}

// ── a tuning's values (spec F06, D-F06-41) ───────────────────────────────────

/// A value a tuning article writes for a knob is tried only as a value the recipe's
/// parameter of that name takes: of its type, one of its values, inside its range.
#[test]
fn a_knob_is_tried_only_with_a_value_its_parameter_takes() {
    let typed = example::typed(&example::serve());
    assert_eq!(
        tried_value(&typed, "threads", &json!(2)),
        Some(ParamValue::Int(2))
    );
    assert_eq!(
        tried_value(&typed, "mode", &json!("careful")),
        Some(ParamValue::Enum("careful".to_owned()))
    );
    assert_eq!(
        tried_value(&typed, "verbose", &json!(true)),
        Some(ParamValue::Bool(true))
    );
    // Outside the range, not one of the values, not of the type, or no such parameter.
    for (name, written) in [
        ("threads", json!(0)),
        ("threads", json!(513)),
        ("threads", json!(1.5)),
        ("threads", json!("2")),
        ("mode", json!("fast")),
        ("verbose", json!("on")),
        ("nobody", json!(1)),
    ] {
        assert_eq!(
            tried_value(&typed, name, &written),
            None,
            "{name} {written}"
        );
    }
}
