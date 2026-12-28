// SPDX-License-Identifier: Apache-2.0
//! The model half for the kinds M4 adds: `pkg`, `installer`, `os_setting`, `reboot` (spec F04,
//! D-F04-80 … D-F04-84, D-F04-94, D-F04-95; A-F04-37).
//!
//! Every recipe here is about the made-up `engine.example` and is only read, checked, selected
//! and resolved: nothing is carried out, and nothing here touches the machine the test runs on.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

mod common;

use common::example;
use fire_kb::JsonFacts;
use fire_recipe::{
    Capabilities, Sources, check, digest, resolve, resolve_step, select, step_class,
};
use fire_types::action::ActionBody;
use fire_types::kb::RecipeEntry;
use fire_types::recipe::{Recipe, RecipeStep};
use fire_types::{ActionCode, KbRef, SafetyClass, StepPhase, UndoKind};
use serde_json::{Value, json};

fn provenance() -> Value {
    json!({ "status": "derived",
            "derived_from": [{ "url": "https://example.org/readme", "read": "2026-11-14" }] })
}

/// A made-up recipe with one step of each kind M4 adds, for Windows.
fn elevated() -> Value {
    json!({
        "schema": "ever-fire/recipe@1",
        "id": "engine.example/configure", "subject": "engine.example", "verb": "configure",
        "summary": "Prepare the machine for the example engine.",
        "params": {
            "level": { "type": "int", "range": { "min": 1, "max": 3 }, "default": 2, "from": "user" }
        },
        "variants": [{
            "id": "windows", "when": { "fact": "os.family", "eq": "windows" },
            "priority": 50, "provenance": provenance(),
            "steps": [
                { "id": "runtime", "kind": "pkg", "manager": "winget",
                  "packages": [{ "name": "Example.Runtime", "version": "1.2.0" }] },
                { "id": "driver", "kind": "installer", "artifact": "example.setup",
                  "args": ["/quiet", "{level}"],
                  "exit_codes": { "ok": [0], "reboot_required": [3010] } },
                { "id": "fast", "kind": "os_setting", "setting": "power_plan", "key": "performance" },
                { "id": "machine", "kind": "os_setting", "setting": "registry_value",
                  "hive": "hklm", "key": "SOFTWARE\\Example:Mode", "value": 1 },
                { "id": "mine", "kind": "os_setting", "setting": "user_env",
                  "key": "EXAMPLE_HOME", "value": "here" },
                { "id": "restart", "kind": "reboot", "reason": "reason.example" }
            ],
            "rollback": "auto"
        }]
    })
}

fn typed(recipe: &Value) -> Recipe {
    let entry: RecipeEntry = serde_json::from_value(example::entry(recipe, "S4")).unwrap();
    fire_recipe::read(&entry).unwrap_or_else(|finding| panic!("{finding}"))
}

fn machine() -> JsonFacts {
    JsonFacts::new(json!({
        "os": { "family": "windows", "arch": "x86_64" },
        "network": { "metered": false }
    }))
}

#[test]
fn the_elevated_kinds_resolve_and_the_helper_makes_the_same_action_from_the_same_values() {
    let recipe = elevated();
    let release = example::release(&[(recipe.clone(), "S4")]);
    let typed = typed(&recipe);
    assert_eq!(check(&typed, &release), []);
    let facts = machine();
    let build = Capabilities::m4("windows", true).with_max_class(SafetyClass::S4);
    let selection = select(&typed, &release, &facts, &build);
    assert_eq!(
        selection.variant().map(|variant| variant.id.as_str()),
        Some("windows"),
        "{:?}",
        selection.reasons()
    );
    let sources = Sources::of(&facts);
    let resolved = resolve(&typed, &selection, &sources, &release, 4).unwrap();
    let classes: Vec<(SafetyClass, UndoKind)> = resolved
        .actions
        .iter()
        .map(|action| (action.safety(), action.undo()))
        .collect();
    assert_eq!(
        classes,
        [
            (SafetyClass::S3, UndoKind::Auto),
            (SafetyClass::S3, UndoKind::Irreversible),
            (SafetyClass::S3, UndoKind::Auto),
            (SafetyClass::S3, UndoKind::Auto),
            (SafetyClass::S2, UndoKind::Auto),
            (SafetyClass::S4, UndoKind::None),
        ]
    );
    // An installer is handed text only, its parameter rendered as the recipe resolved it.
    assert!(matches!(
        resolved.actions[1].body(),
        ActionBody::Installer { args, .. } if args == &["/quiet".to_owned(), "2".to_owned()]
    ));
    // The helper's own resolution of each step, from the same values, is the same action:
    // the digest it compares is the digest Fire took.
    for action in &resolved.actions {
        let step = action.step();
        let own = resolve_step(
            &typed,
            step.variant.as_deref().unwrap(),
            step.phase.unwrap(),
            step.id.as_deref().unwrap(),
            &resolved.bindings,
            &release,
            action.n(),
        )
        .unwrap();
        assert_eq!(
            digest(std::slice::from_ref(&own)),
            digest(std::slice::from_ref(action)),
            "{:?}",
            step.id
        );
    }
    // A step that does not exist is not made.
    assert!(
        resolve_step(
            &typed,
            "windows",
            StepPhase::Verify,
            "driver",
            &resolved.bindings,
            &release,
            1
        )
        .is_err()
    );
}

#[test]
fn a_build_passes_over_what_its_system_or_its_helper_cannot_carry_out() {
    let recipe = elevated();
    let release = example::release(&[(recipe.clone(), "S4")]);
    let typed = typed(&recipe);
    let facts = machine();
    let reason = |build: &Capabilities| {
        let selection = select(&typed, &release, &facts, build);
        assert!(selection.variant().is_none());
        let reason = selection.reasons()[0].clone();
        (reason.code, reason.step)
    };
    // M3's build carries none of these kinds out.
    assert_eq!(
        reason(&Capabilities::m3().with_max_class(SafetyClass::S4)),
        (ActionCode::StepKindNotBuilt, Some("runtime".to_owned()))
    );
    // Without a helper, a step that needs an administrator cannot be asked for.
    assert_eq!(
        reason(&Capabilities::m4("windows", false).with_max_class(SafetyClass::S4)),
        (ActionCode::ElevationUnavailable, Some("runtime".to_owned()))
    );
    // A package manager of another system is not carried out here.
    assert_eq!(
        reason(&Capabilities::m4("linux", true).with_max_class(SafetyClass::S4)),
        (ActionCode::StepKindNotBuilt, Some("runtime".to_owned()))
    );
    // And a run that may reach S2 only does not reach an administrator's change.
    assert_eq!(
        reason(&Capabilities::m4("windows", true)),
        (ActionCode::ClassNotAllowed, Some("runtime".to_owned()))
    );
}

#[test]
fn a_setting_is_held_to_what_its_kind_takes() {
    let release = example::release(&[]);
    let subject = KbRef::from("engine.example");
    let refused: Vec<(Value, &str)> = vec![
        (
            json!({ "setting": "user_env", "key": "1BAD", "value": "x" }),
            "key",
        ),
        (json!({ "setting": "user_env", "key": "GOOD" }), "value"),
        (
            json!({ "setting": "user_env", "key": "GOOD", "value": "{level}" }),
            "value",
        ),
        (
            json!({ "setting": "user_env", "key": "GOOD", "value": "a\nb" }),
            "value",
        ),
        (
            json!({ "setting": "user_env", "key": "GOOD", "value": "a=b" }),
            "value",
        ),
        (
            json!({ "setting": "sysctl", "key": "single", "value": 1 }),
            "key",
        ),
        (
            json!({ "setting": "systemd_dropin", "key": "unit/Service", "value": 1 }),
            "key",
        ),
        (
            json!({ "setting": "kernel_module_option", "key": "module", "value": 1 }),
            "key",
        ),
        (
            json!({ "setting": "registry_value", "hive": "hklm", "key": "SOFTWARE\\Example", "value": 1 }),
            "key",
        ),
        (json!({ "setting": "power_plan", "key": "turbo" }), "key"),
        (
            json!({ "setting": "power_plan", "key": "balanced", "value": 1 }),
            "value",
        ),
        (
            json!({ "setting": "group_member", "key": "render", "value": true }),
            "value",
        ),
    ];
    for (setting, part) in refused {
        let mut step = json!({ "id": "s", "kind": "os_setting" });
        for (key, value) in setting.as_object().unwrap() {
            step[key] = value.clone();
        }
        let mut recipe = elevated();
        recipe["variants"][0]["steps"] = json!([step]);
        let typed = typed(&recipe);
        let findings = check(&typed, &release);
        assert!(
            findings
                .iter()
                .any(|finding| finding.code == ActionCode::RecipeInvalid
                    && finding.field == format!("variants.windows.steps.s.{part}")),
            "{setting}: {findings:?}"
        );
    }
    // What each kind does take is accepted.
    for setting in [
        json!({ "setting": "user_env", "key": "EXAMPLE_HOME", "value": "C:/Example dir" }),
        json!({ "setting": "sysctl", "key": "vm.max_map_count", "value": 262_144 }),
        json!({ "setting": "systemd_dropin", "key": "example.service/Service/LimitMEMLOCK", "value": "infinity" }),
        json!({ "setting": "kernel_module_option", "key": "amdgpu.gttsize", "value": 8192 }),
        json!({ "setting": "registry_value", "hive": "hkcu", "key": "Software\\Example:Mode", "value": true }),
        json!({ "setting": "power_plan", "key": "performance" }),
        json!({ "setting": "group_member", "key": "render" }),
    ] {
        let mut step = json!({ "id": "s", "kind": "os_setting" });
        for (key, value) in setting.as_object().unwrap() {
            step[key] = value.clone();
        }
        let mut recipe = elevated();
        recipe["variants"][0]["steps"] = json!([step]);
        assert_eq!(check(&typed(&recipe), &release), [], "{setting}");
        let step: RecipeStep =
            serde_json::from_value(recipe["variants"][0]["steps"][0].clone()).unwrap();
        assert!(step_class(&step, &subject, &release).is_ok());
    }
    // A kernel line with no restart after it is refused; with one, it is not.
    let mut recipe = elevated();
    recipe["variants"][0]["steps"] = json!([
        { "id": "line", "kind": "os_setting", "setting": "boot_param", "key": "iommu", "value": "pt" }
    ]);
    assert!(
        check(&typed(&recipe), &release)
            .iter()
            .any(|finding| finding.field == "variants.windows.steps.line"),
    );
    recipe["variants"][0]["steps"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": "restart", "kind": "reboot", "reason": "reason.example" }));
    assert_eq!(check(&typed(&recipe), &release), []);
}

#[test]
fn a_link_names_the_models_stored_file_and_a_place_under_fires_roots() {
    let release = example::release(&[]);
    let mut recipe = elevated();
    recipe["params"] = json!({
        "weights": { "type": "ref", "ref": "model", "from": "plan" },
        "into": { "type": "ref", "ref": "fire_path", "default": "engines/example/models", "from": "plan" },
        "level": { "type": "int", "range": { "min": 1, "max": 3 }, "default": 2, "from": "user" }
    });
    recipe["variants"][0]["steps"] =
        json!([{ "id": "link", "kind": "link", "source": "{weights}", "into": "{into}" }]);
    assert_eq!(check(&typed(&recipe), &release), []);
    recipe["variants"][0]["steps"] =
        json!([{ "id": "link", "kind": "link", "source": "{into}", "into": "{level}" }]);
    let findings = check(&typed(&recipe), &release);
    for part in ["source", "into"] {
        assert!(
            findings
                .iter()
                .any(|finding| finding.field == format!("variants.windows.steps.link.{part}")),
            "{part}: {findings:?}"
        );
    }
}

/// The elevated recipe with a second variant for the same machine, at `priority`, that keeps
/// everything in the person's own profile.
fn with_own_variant(priority: u64) -> RecipeEntry {
    let mut recipe = elevated();
    let mut own = recipe["variants"][0].clone();
    own["id"] = json!("own");
    own["priority"] = json!(priority);
    own["steps"] = json!([
        { "id": "mine", "kind": "os_setting", "setting": "user_env",
          "key": "EXAMPLE_HOME", "value": "here" }
    ]);
    recipe["variants"].as_array_mut().unwrap().push(own);
    let entry = json!({
        "path": "engines/example/recipes/x.yaml", "recipe": recipe, "safety": "S4",
        "consent": [],
        "variants": [
            { "id": "windows", "safety": "S4", "consent": [], "second_reviewer": false,
              "downloads": [], "download_bytes": 0 },
            { "id": "own", "safety": "S2", "consent": [], "second_reviewer": false,
              "downloads": [], "download_bytes": 0 }
        ]
    });
    serde_json::from_value(entry).unwrap()
}

#[test]
fn elevation_is_chosen_only_where_no_variant_without_it_gives_as_much() {
    let elevated_priority = elevated()["variants"][0]["priority"].as_u64().unwrap();
    let granted = Capabilities::m4("windows", true).with_max_class(SafetyClass::S4);
    let chosen = |entry: &RecipeEntry, build: &Capabilities| {
        let release = common::release_of(&example::files(
            vec![serde_json::to_value(entry).unwrap()],
            "slots",
        ));
        let typed = fire_recipe::read(entry).unwrap();
        let selection = select(&typed, &release, &machine(), build);
        (
            selection.variant().map(|variant| variant.id.clone()),
            selection.reasons().to_vec(),
            selection.elevated_because().map(str::to_owned),
        )
    };

    // At the same priority the variant that needs no administrator is chosen, where the two
    // were ambiguous before, and the other says why it was not.
    let (variant, reasons, because) = chosen(&with_own_variant(elevated_priority), &granted);
    assert_eq!(variant.as_deref(), Some("own"), "{reasons:?}");
    assert!(because.is_none());
    let passed = reasons
        .iter()
        .find(|reason| reason.variant == "windows")
        .unwrap();
    assert_eq!(passed.code, ActionCode::ClassNotAllowed);
    assert!(passed.detail.contains("own"), "{}", passed.detail);

    // A variant that gives less is not chosen over one that needs an administrator; the one
    // chosen says which variant would have needed none.
    let lower = with_own_variant(elevated_priority - 1);
    let (variant, _, because) = chosen(&lower, &granted);
    assert_eq!(variant.as_deref(), Some("windows"));
    let because = because.unwrap();
    assert!(
        because.contains(&format!("own (priority {})", elevated_priority - 1)),
        "{because}"
    );

    // Without a grant above S2 — the default — the variant that needs none is the one there is.
    let (variant, _, because) = chosen(&lower, &Capabilities::m4("windows", true));
    assert_eq!(variant.as_deref(), Some("own"));
    assert!(because.is_none());

    // A recipe with no such variant says so.
    let alone: RecipeEntry = serde_json::from_value(json!({
        "path": "engines/example/recipes/x.yaml", "recipe": elevated(), "safety": "S4",
        "consent": [],
        "variants": [{ "id": "windows", "safety": "S4", "consent": [], "second_reviewer": false,
                       "downloads": [], "download_bytes": 0 }]
    }))
    .unwrap();
    let (variant, _, because) = chosen(&alone, &granted);
    assert_eq!(variant.as_deref(), Some("windows"));
    assert!(because.unwrap().contains("no variant"));
}

#[test]
fn a_recipe_only_a_grant_would_select_says_so_and_not_that_no_variant_applies() {
    // A-F04-66 (D-F04-146). The recipe's one variant needs an administrator.
    let alone: RecipeEntry = serde_json::from_value(json!({
        "path": "engines/example/recipes/x.yaml", "recipe": elevated(), "safety": "S4",
        "consent": [],
        "variants": [{ "id": "windows", "safety": "S4", "consent": [], "second_reviewer": false,
                       "downloads": [], "download_bytes": 0 }]
    }))
    .unwrap();
    let selected = |entry: &RecipeEntry, build: &Capabilities, facts: &JsonFacts| {
        let release = common::release_of(&example::files(
            vec![serde_json::to_value(entry).unwrap()],
            "slots",
        ));
        let typed = fire_recipe::read(entry).unwrap();
        let selection = select(&typed, &release, facts, build);
        (
            selection.variant().map(|variant| variant.id.clone()),
            selection.code(),
            selection.reasons().to_vec(),
        )
    };
    let default = Capabilities::m4("windows", true);

    // At the default grant nothing is selected, and the code is the grant's, with the variant
    // and its class in the reason.
    let (variant, code, reasons) = selected(&alone, &default, &machine());
    assert_eq!(variant, None);
    assert_eq!(code, Some(ActionCode::ClassNotAllowed), "{reasons:?}");
    let reason = reasons
        .iter()
        .find(|reason| reason.code == ActionCode::ClassNotAllowed)
        .unwrap();
    assert_eq!(reason.variant, "windows");
    assert!(reason.detail.contains("S2"), "{}", reason.detail);

    // At a grant that reaches it, it is selected.
    let granted = default.clone().with_max_class(SafetyClass::S4);
    let (variant, code, _) = selected(&alone, &granted, &machine());
    assert_eq!(variant.as_deref(), Some("windows"));
    assert_eq!(code, None);

    // Where its condition does not hold, no variant applies, as before.
    let elsewhere = JsonFacts::new(json!({
        "os": { "family": "linux", "arch": "x86_64" },
        "network": { "metered": false }
    }));
    let (variant, code, _) = selected(&alone, &default, &elsewhere);
    assert_eq!(variant, None);
    assert_eq!(code, Some(ActionCode::VariantNone));

    // Where a lesser variant that needs none applies too, it is selected, as before
    // (D-F04-102).
    let lower = with_own_variant(elevated()["variants"][0]["priority"].as_u64().unwrap() - 1);
    let (variant, code, _) = selected(&lower, &default, &machine());
    assert_eq!(variant.as_deref(), Some("own"));
    assert_eq!(code, None);
}
