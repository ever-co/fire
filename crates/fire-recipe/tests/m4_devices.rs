// SPDX-License-Identifier: Apache-2.0
//! M4 (spec F04 §12a): the one card a plan runs on, named to the engine (A-F04-55); a
//! word found in one of several members (A-F04-56, `check`); a further archive's one folder
//! placed in the destination (A-F04-58, `resolve`).
//!
//! Every recipe here is about `engine.example`, a subject that does not exist, written inside
//! the test in the shape the signed schema allows.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::sync::Arc;

use common::example::{self, MODEL, MODEL_FILE};
use common::{release_of, serve_facts, sources};
use fire_kb::{Facts, JsonFacts, Release};
use fire_recipe::{Capabilities, Refused, Resolved, check, preview, read, resolve, select};
use fire_types::ActionCode;
use fire_types::action::ActionBody;
use fire_types::kb::{Backend, IndexName, RecipeEntry};
use fire_types::recipe::Recipe;
use fire_types::service::{DeviceChoice, DeviceIdentifier, DeviceKeyKind, ServiceSpec};
use serde_json::{Value, json};

/// The plan's card and the other one, as the probe names them.
const BEST: &str = "gpu:pci:0000:41:00.0";
const OTHER: &str = "gpu:pci:0000:c1:00.0";
const BEST_UUID: &str = "GPU-0f0a2a0c-6a2a-4f1a-9d0b-11aa22bb33cc";
const BEST_VULKAN: &str = "0f0a2a0c-6a2a-4f1a-9d0b-11aa22bb33cd";

/// The made-up serve recipe, its one variant stating `backend`.
fn serve_on(backend: Option<&str>) -> Value {
    let mut recipe = example::serve();
    if let Some(backend) = backend {
        recipe["variants"][0]["backend"] = json!(backend);
    }
    recipe
}

/// The made-up server's definition, with `devices`.
fn selectors() -> Value {
    json!({
        "cuda13": { "order": "runtime", "identifier": "uuid", "env": "EXAMPLE_SELECT" },
        "vulkan": { "order": "loader", "identifier": "vulkan_index", "env": "EXAMPLE_VISIBLE" },
        "metal": { "order": "single" },
        "sycl": { "order": "platform", "identifier": "none" }
    })
}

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

/// The made-up machine with `cards` (their ids and identifiers), the class rules' answer
/// `best`.
fn machine(cards: &[Value], best: &str) -> JsonFacts {
    JsonFacts::new(json!({
        "os": { "family": "windows", "arch": "x86_64" },
        "cpu": { "cores": { "performance": 4, "logical": 8 } },
        "network": { "metered": false },
        "plan": { "context": 8192, "sequences": 1 },
        "gpus": cards,
        "summary": { "best_device_id": best }
    }))
}

fn two_cards() -> Vec<Value> {
    vec![
        json!({ "id": BEST, "uuid": BEST_UUID, "vulkan_uuid": BEST_VULKAN }),
        json!({ "id": OTHER, "uuid": "GPU-1b1b3b1c-7b3b-5a2b-8e1c-22bb33cc44dd" }),
    ]
}

fn plan(release: &Release, recipe: &Recipe, facts: &JsonFacts) -> Result<Resolved, Refused> {
    // The run's facts are bound to the best device, as the agent binds them.
    let best = facts
        .fact(&"summary.best_device_id".parse().unwrap())
        .and_then(|value| value.text().map(str::to_owned));
    let bound = best.as_deref().and_then(|best| facts.with_device(best));
    let facts: &dyn Facts = bound.as_deref().unwrap_or(facts);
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

fn refused_with(result: Result<Resolved, Refused>, code: ActionCode) -> String {
    let refused = result.expect_err("the recipe is refused");
    let finding = refused
        .findings
        .iter()
        .find(|finding| finding.code == code)
        .unwrap_or_else(|| panic!("{code:?} among {:?}", refused.findings));
    format!("{} {}", finding.field, finding.detail)
}

// ── the one card (A-F04-55) ──────────────────────────────────────────────────

#[test]
fn on_two_cards_the_plans_card_is_named_by_the_identifier_its_backend_takes() {
    let recipe = serve_on(Some("cuda13"));
    let release = release_with(&recipe, |service| service["devices"] = selectors());
    let typed = typed(&recipe);
    assert_eq!(check(&typed, &release), Vec::new());
    let resolved = plan(&release, &typed, &machine(&two_cards(), BEST)).unwrap();
    let choice = DeviceChoice {
        device: BEST.to_owned(),
        backend: Backend::Cuda13,
        identifier: DeviceIdentifier::Uuid,
        key: BEST_UUID.to_owned(),
        key_kind: None,
        env: "EXAMPLE_SELECT".to_owned(),
    };
    assert_eq!(registered(&resolved).device.as_ref(), Some(&choice));
    // The start's preview names the card and how it is handed.
    let shown = preview(&resolved.actions, &release, &machine(&two_cards(), BEST));
    assert!(
        shown.iter().any(|row| row
            .launches
            .as_ref()
            .and_then(|launch| launch.device.as_ref())
            == Some(&choice)),
        "{shown:?}"
    );

    // Vulkan: the card's Vulkan UUID, which the start turns into a position.
    let recipe = serve_on(Some("vulkan"));
    let release = release_with(&recipe, |service| service["devices"] = selectors());
    let resolved = plan(
        &release,
        &self::typed(&recipe),
        &machine(&two_cards(), BEST),
    )
    .unwrap();
    let device = registered(&resolved).device.unwrap();
    assert_eq!(device.identifier, DeviceIdentifier::VulkanIndex);
    assert_eq!(device.key, BEST_VULKAN);
    assert_eq!(device.env, "EXAMPLE_VISIBLE");
}

#[test]
fn a_card_the_engine_cannot_be_told_is_refused_and_never_started_on_every_card() {
    // No selector for the backend.
    let recipe = serve_on(Some("rocm"));
    let release = release_with(&recipe, |service| service["devices"] = selectors());
    let why = refused_with(
        plan(&release, &typed(&recipe), &machine(&two_cards(), BEST)),
        ActionCode::DeviceNotSelectable,
    );
    assert!(
        why.contains("devices.rocm") && why.contains("every card"),
        "{why}"
    );
    // No `devices` at all.
    let recipe = serve_on(Some("cuda13"));
    let release = release_with(&recipe, |_| {});
    refused_with(
        plan(&release, &typed(&recipe), &machine(&two_cards(), BEST)),
        ActionCode::DeviceNotSelectable,
    );
    // Nothing to select by.
    let recipe = serve_on(Some("sycl"));
    let release = release_with(&recipe, |service| service["devices"] = selectors());
    refused_with(
        plan(&release, &typed(&recipe), &machine(&two_cards(), BEST)),
        ActionCode::DeviceNotSelectable,
    );
    // A card whose UUID the profile does not state.
    let recipe = serve_on(Some("cuda13"));
    let release = release_with(&recipe, |service| service["devices"] = selectors());
    let cards = vec![json!({ "id": BEST }), json!({ "id": OTHER })];
    let why = refused_with(
        plan(&release, &typed(&recipe), &machine(&cards, BEST)),
        ActionCode::DeviceNotSelectable,
    );
    assert!(why.contains("gpus[best].uuid"), "{why}");
}

/// The made-up machine of `machine`, with the Vulkan loader as the probe says it is. The
/// made-up recipe's one variant is for Windows; the rule reads the facts, not the system.
fn machine_with_loader(cards: &[Value], best: &str, loader: &str) -> JsonFacts {
    JsonFacts::new(json!({
        "os": {
            "family": "windows", "arch": "x86_64",
            "runtimes": { "vulkan_loader": { "status": loader, "version": null } }
        },
        "cpu": { "cores": { "performance": 4, "logical": 8 } },
        "network": { "metered": false },
        "plan": { "context": 8192, "sequences": 1 },
        "gpus": cards,
        "summary": { "best_device_id": best }
    }))
}

/// Two cards with their bus addresses and no Vulkan UUID: what the probe reports where the
/// loader is not installed.
fn two_cards_before_the_loader() -> Vec<Value> {
    vec![
        json!({ "id": BEST, "uuid": BEST_UUID, "pci": { "address": "0000:41:00.0" } }),
        json!({ "id": OTHER, "pci": { "address": "0000:c1:00.0" } }),
    ]
}

// ── a card before its Vulkan loader (A-F04-65) ───────────────────────────────

#[test]
fn before_the_vulkan_loader_a_card_is_named_by_its_bus_address() {
    let recipe = serve_on(Some("vulkan"));
    let release = release_with(&recipe, |service| service["devices"] = selectors());
    let typed = typed(&recipe);
    let cards = two_cards_before_the_loader();

    // The loader is missing: the card is named by its bus address, which each start looks up
    // in the loader's list (F10 D-F10-85).
    let missing = machine_with_loader(&cards, BEST, "missing");
    let resolved = plan(&release, &typed, &missing).unwrap();
    let choice = DeviceChoice {
        device: BEST.to_owned(),
        backend: Backend::Vulkan,
        identifier: DeviceIdentifier::VulkanIndex,
        key: "0000:41:00.0".to_owned(),
        key_kind: Some(DeviceKeyKind::BusAddress),
        env: "EXAMPLE_VISIBLE".to_owned(),
    };
    assert_eq!(registered(&resolved).device.as_ref(), Some(&choice));
    let written = serde_json::to_value(registered(&resolved).device.unwrap()).unwrap();
    assert_eq!(written["key_kind"], "bus_address");
    // The preview carries it, for the review to say so.
    let shown = preview(&resolved.actions, &release, &missing);
    assert!(
        shown.iter().any(|row| row
            .launches
            .as_ref()
            .and_then(|launch| launch.device.as_ref())
            == Some(&choice)),
        "{shown:?}"
    );

    // A loader that is there and gave no Vulkan UUID is not guessed past.
    let why = refused_with(
        plan(
            &release,
            &typed,
            &machine_with_loader(&cards, BEST, "present"),
        ),
        ActionCode::DeviceNotSelectable,
    );
    assert!(why.contains("gpus[best].vulkan_uuid"), "{why}");
    // Nor is a profile that does not say, or a card with no address.
    refused_with(
        plan(&release, &typed, &machine(&cards, BEST)),
        ActionCode::DeviceNotSelectable,
    );
    let unaddressed = vec![json!({ "id": BEST }), json!({ "id": OTHER })];
    let why = refused_with(
        plan(
            &release,
            &typed,
            &machine_with_loader(&unaddressed, BEST, "missing"),
        ),
        ActionCode::DeviceNotSelectable,
    );
    assert!(why.contains("gpus[best].pci.address"), "{why}");
    // A selector that takes the vendor's id has no use for an address.
    let recipe = serve_on(Some("cuda13"));
    let release = release_with(&recipe, |service| service["devices"] = selectors());
    let no_uuid = vec![
        json!({ "id": BEST, "pci": { "address": "0000:41:00.0" } }),
        json!({ "id": OTHER }),
    ];
    let why = refused_with(
        plan(
            &release,
            &self::typed(&recipe),
            &machine_with_loader(&no_uuid, BEST, "missing"),
        ),
        ActionCode::DeviceNotSelectable,
    );
    assert!(why.contains("gpus[best].uuid"), "{why}");

    // With the Vulkan UUID stated the key is the UUID, as before, and the record says nothing
    // of a kind: an action of today keeps its bytes.
    let recipe = serve_on(Some("vulkan"));
    let release = release_with(&recipe, |service| service["devices"] = selectors());
    let resolved = plan(
        &release,
        &self::typed(&recipe),
        &machine_with_loader(&two_cards(), BEST, "missing"),
    )
    .unwrap();
    let device = registered(&resolved).device.unwrap();
    assert_eq!(device.key, BEST_VULKAN);
    assert_eq!(device.key_kind, None);
    assert!(
        serde_json::to_value(&device)
            .unwrap()
            .get("key_kind")
            .is_none()
    );
}

#[test]
fn one_card_the_processor_one_device_and_no_backend_name_nothing() {
    let recipe = serve_on(Some("cuda13"));
    let release = release_with(&recipe, |service| service["devices"] = selectors());
    let one = vec![json!({ "id": BEST, "uuid": BEST_UUID })];
    let resolved = plan(&release, &typed(&recipe), &machine(&one, BEST)).unwrap();
    assert_eq!(registered(&resolved).device, None);
    // The processor, with two cards in the machine.
    let resolved = plan(&release, &typed(&recipe), &machine(&two_cards(), "cpu")).unwrap();
    assert_eq!(registered(&resolved).device, None);
    // A backend of one device.
    let recipe = serve_on(Some("metal"));
    let release = release_with(&recipe, |service| service["devices"] = selectors());
    let resolved = plan(&release, &typed(&recipe), &machine(&two_cards(), BEST)).unwrap();
    assert_eq!(registered(&resolved).device, None);
    // A variant that states no backend: a release of today, resolved as it was.
    let recipe = serve_on(None);
    let release = release_with(&recipe, |_| {});
    let resolved = plan(&release, &typed(&recipe), &machine(&two_cards(), BEST)).unwrap();
    let spec = registered(&resolved);
    assert_eq!(spec.device, None);
    assert!(serde_json::to_value(&spec).unwrap().get("device").is_none());
}

#[test]
fn a_selector_the_definition_also_states_or_a_selector_of_the_wrong_shape_is_refused() {
    let recipe = serve_on(Some("cuda13"));
    let release = release_with(&recipe, |service| {
        service["devices"] = selectors();
        service["exec"]["env"]["example_select"] = json!("0");
    });
    let findings = check(&typed(&recipe), &release);
    assert!(
        findings
            .iter()
            .any(|finding| finding.code == ActionCode::RecipeInvalid
                && finding.field.ends_with("devices.cuda13.env")),
        "{findings:?}"
    );
    for wrong in [
        json!({ "order": "runtime", "identifier": "uuid" }),
        json!({ "order": "single", "identifier": "none" }),
        json!({ "order": "loader", "identifier": "none", "env": "X" }),
    ] {
        let release = release_with(&recipe, |service| {
            service["devices"] = json!({ "cuda13": wrong.clone() });
        });
        let findings = check(&typed(&recipe), &release);
        assert!(
            findings
                .iter()
                .any(|finding| finding.field.ends_with("devices.cuda13")),
            "{wrong}: {findings:?}"
        );
    }
}

// ── a word in one of several members (A-F04-56) ──────────────────────────────

/// The made-up serve recipe whose last check expects `json`.
fn checking(json: &Value) -> Value {
    let mut recipe = example::serve();
    let verify = recipe["variants"][0]["verify"].as_array_mut().unwrap();
    let last = verify.len() - 1;
    verify[last]["expect"] = json!({ "status": 200, "json": json });
    recipe
}

#[test]
fn a_word_check_is_held_to_its_rules() {
    let good = json!({
        "path": "choices[0].message.content",
        "or_paths": ["choices[0].message.reasoning_content"],
        "contains_any": ["kestrel"]
    });
    let recipe = checking(&good);
    let release = release_with(&recipe, |_| {});
    assert_eq!(check(&typed(&recipe), &release), Vec::new());
    let resolved = plan(&release, &typed(&recipe), &machine(&[], "cpu")).unwrap();
    let written = resolved
        .actions
        .iter()
        .filter_map(|action| serde_json::to_value(action.body()).ok())
        .find(|body| body.pointer("/expect/test/contains_any").is_some())
        .expect("a check finds a word");
    assert_eq!(
        written.pointer("/expect/or_paths"),
        Some(&json!(["choices[0].message.reasoning_content"]))
    );

    for wrong in [
        json!({ "path": "a", "or_paths": ["b"], "non_empty": true }),
        json!({ "path": "a", "contains_any": ["kestrel"], "non_empty": true }),
        json!({ "path": "a", "contains_any": [""] }),
        json!({ "path": "a", "contains_any": ["{context}"] }),
        json!({ "path": "a", "contains_any": ["1", "2", "3", "4", "5", "6", "7", "8", "9"] }),
        json!({ "path": "a", "contains_any": ["x"], "or_paths": ["b", "c", "d", "e", "f"] }),
    ] {
        let recipe = checking(&wrong);
        let release = release_with(&recipe, |_| {});
        let findings = check(&typed(&recipe), &release);
        assert!(
            findings
                .iter()
                .any(|finding| finding.code == ActionCode::RecipeInvalid),
            "{wrong}: {findings:?}"
        );
    }
}

// ── a further archive's one folder (A-F04-58) ────────────────────────────────

#[test]
fn a_further_archives_folder_is_placed_inside_the_destination_or_refused() {
    let mut recipe = example::install();
    recipe["variants"][0]["steps"][1]["also"] = json!(["example.unstated"]);
    recipe["variants"][0]["steps"][1]["also_into"] = json!("{engine_dir}/build-{pin.build}");
    let release = release_with(&recipe, |_| {});
    let typed = typed(&recipe);
    assert_eq!(check(&typed, &release), Vec::new());
    let resolved = plan(&release, &typed, &example::machine()).unwrap();
    let into = resolved
        .actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Unpack { also_into, .. } => Some(also_into.clone()),
            _ => None,
        })
        .expect("the recipe unpacks");
    assert_eq!(into.as_deref(), Some("build-b1"));

    // Beside the destination, not in it.
    recipe["variants"][0]["steps"][1]["also_into"] = json!("engines/elsewhere");
    let release = release_with(&recipe, |_| {});
    refused_with(
        plan(&release, &self::typed(&recipe), &example::machine()),
        ActionCode::PathRefused,
    );
    // With no further archive.
    recipe["variants"][0]["steps"][1]
        .as_object_mut()
        .unwrap()
        .remove("also");
    recipe["variants"][0]["steps"][1]["also_into"] = json!("{engine_dir}/x");
    let release = release_with(&recipe, |_| {});
    let findings = check(&self::typed(&recipe), &release);
    assert!(
        findings
            .iter()
            .any(|finding| finding.field.ends_with("also_into")),
        "{findings:?}"
    );
}
