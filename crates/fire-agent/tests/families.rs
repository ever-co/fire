// SPDX-License-Identifier: Apache-2.0
//! Every family the knowledge base serves gets a whole plan (spec F09, D-F09-71, A-F09-41).
//!
//! The release is the knowledge base's own, compiled from a version that has the four M4 shapes
//! and copied into `crates/fire-types/tests/kb/` (never written by hand). The machines are the
//! profiles beside this file: written from the repository's recorded and written ones, each
//! change stated in its note. **None of them is evidence about hardware**: what this proves
//! is what Fire plans on such a machine, not that the plan runs there.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fire_agent::plan::{PlanIds, Planning};
use fire_agent::validate::Constraints;
use fire_agent::{
    Board, Checker, Knowledge, Progress, Rung, Serving, Site, SlotOutcome, Violation,
    ViolationCode, candidate_id,
};
use fire_kb::Release;
use fire_kb::test_support::BundleBuilder;
use fire_types::action::ActionBody;
use fire_types::kb::{ArtifactPin, Backend, BundleManifest, PinKind, Slot};
use fire_types::plan::Residency;
use fire_types::service::ResolvedValue;
use fire_types::{
    ChosenBy, FoundSource, Intent, KbRef, MachineId, MachineProfile, PlanId, RunId, StorageRole,
};
use serde_json::Value;

/// The release fixture this test plans on.
const RELEASE: &str = "edge-94";

fn root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn bundle_files(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::String(text) if text.starts_with("files/") => out.push(text.clone()),
        Value::Array(items) => items.iter().for_each(|item| bundle_files(item, out)),
        Value::Object(fields) => fields.values().for_each(|item| bundle_files(item, out)),
        _ => {}
    }
}

fn release() -> Arc<Release> {
    release_with(|_| {})
}

/// The release fixture, with its services index changed by `change` before it is loaded.
fn release_with(change: impl Fn(&mut Value)) -> Arc<Release> {
    release_edited("services.json", change)
}

/// The release fixture, with the index `edited` changed by `change` before it is loaded.
fn release_edited(edited: &str, change: impl Fn(&mut Value)) -> Arc<Release> {
    release_numbered(BundleBuilder::new(), edited, change)
}

fn release_numbered(
    builder: BundleBuilder,
    edited: &str,
    change: impl Fn(&mut Value),
) -> Arc<Release> {
    let dir = root()
        .join("crates/fire-types/tests/kb")
        .join(RELEASE)
        .join("index");
    let mut files = BTreeMap::new();
    let mut named = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|kind| kind == "json") {
            let mut bytes = std::fs::read(&path).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            if name == edited {
                let mut index: Value = serde_json::from_slice(&bytes).unwrap();
                change(&mut index);
                bytes = serde_json::to_vec(&index).unwrap();
            }
            bundle_files(&serde_json::from_slice(&bytes).unwrap(), &mut named);
            files.insert(format!("index/{name}"), bytes);
        }
    }
    for path in named {
        files.insert(path, b"{}".to_vec());
    }
    let bundle = builder.build();
    let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    Release::load(manifest, bundle.manifest_sha256, &files).unwrap()
}

fn profile(name: &str) -> MachineProfile {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/profiles")
        .join(format!("{name}.json"));
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

/// What one family's plan must hold.
struct Expected {
    profile: &'static str,
    variant: &'static str,
    backend: Backend,
    archives: &'static [&'static str],
    program: &'static str,
}

/// The plan of the first ranked candidate for `intent`: its install variant, the backend the
/// ranking was asked with, the archives it fetches, the program it registers, and the recipes it
/// lists.
fn planned(
    site: &Site<'_>,
    intent: Intent,
) -> (
    fire_agent::EngineSteps,
    Option<Backend>,
    fire_types::RankedCandidate,
) {
    let ranking = site.ranking(intent, Slot::Text, &Constraints::default());
    let first = ranking
        .ranked
        .first()
        .unwrap_or_else(|| panic!("nothing ranked: {:?}", ranking.filtered))
        .clone();
    let serving = Serving::of("text", &first);
    (site.steps(&serving), first.candidate.backend, first)
}

#[test]
fn every_family_gets_a_whole_plan_with_its_build_backend_and_archives() {
    let release = release();
    let engine = KbRef::from("engine.llama-cpp");
    let families = [
        Expected {
            profile: "linux-x64-cpu",
            variant: "linux-x64-cpu",
            backend: Backend::Cpu,
            archives: &["llama-server-sidecar.b12287.linux-x64.cpu"],
            program: "llama-b12287/llama-server",
        },
        Expected {
            profile: "linux-x64-vulkan",
            variant: "linux-x64-vulkan",
            backend: Backend::Vulkan,
            archives: &["llama-cpp.b12287.linux-x64.vulkan"],
            program: "llama-b12287/llama-server",
        },
        Expected {
            profile: "macos-arm64",
            variant: "macos-arm64-metal",
            backend: Backend::Metal,
            archives: &["llama-server-sidecar.b12287.macos-arm64.cpu"],
            program: "llama-b12287/llama-server",
        },
        Expected {
            profile: "windows-x64-nvidia-cuda",
            variant: "windows-x64-cuda13",
            backend: Backend::Cuda13,
            archives: &[
                "llama-cpp.b12287.win-x64.cuda13",
                "llama-cpp.b12287.win-x64.cudart13",
            ],
            program: "llama-server.exe",
        },
    ];
    for family in families {
        let profile = profile(family.profile);
        let site = Site::new(&release, &profile);
        assert_eq!(
            site.backend(&engine),
            Some(family.backend),
            "{}",
            family.profile
        );
        let (steps, backend, ranked) = planned(&site, Intent::Balanced);
        assert_eq!(ranked.candidate.engine, engine, "{}", family.profile);
        assert_eq!(backend, Some(family.backend), "{}", family.profile);
        assert!(
            steps.blockers.is_empty(),
            "{}: {:?}",
            family.profile,
            steps.blockers
        );
        assert_eq!(
            steps.variant.as_deref(),
            Some(family.variant),
            "{}",
            family.profile
        );
        let recipes: Vec<String> = steps
            .steps
            .iter()
            .map(|step| step.recipe.as_str().to_owned())
            .collect();
        for verb in ["install", "serve", "verify"] {
            assert!(
                recipes.contains(&format!("engine.llama-cpp/{verb}")),
                "{}: {recipes:?}",
                family.profile
            );
        }
        // The archives fetched, the folder they become, and the program registered.
        let fetched: Vec<&str> = steps
            .actions
            .iter()
            .filter_map(|action| match action.body() {
                ActionBody::Fetch { pin } if pin.kind != PinKind::ModelFile => {
                    Some(pin.id.as_str())
                }
                _ => None,
            })
            .collect();
        assert_eq!(fetched, family.archives, "{}", family.profile);
        let program = steps
            .actions
            .iter()
            .find_map(|action| match action.body() {
                ActionBody::Service {
                    spec: Some(spec), ..
                } => Some(spec.exec.bin.clone()),
                _ => None,
            })
            .expect("the plan registers the server");
        assert!(
            program.ends_with(family.program),
            "{}: {program}",
            family.profile
        );
    }
}

#[test]
fn a_split_on_a_card_hands_the_engine_the_plans_layer_count() {
    let release = release();
    let profile = profile("windows-x64-nvidia-cuda-8gb");
    let site = Site::new(&release, &profile);
    // The 8 GiB card: the larger candidates split between the card and system memory.
    let ranking = site.ranking(Intent::Balanced, Slot::Text, &Constraints::default());
    let split = ranking
        .ranked
        .iter()
        .find(|ranked| ranked.memory.layers_on_best_device.unwrap() < ranked.memory.layers.unwrap())
        .expect("a candidate that splits on this card");
    let steps = site.steps(&Serving::of("text", split));
    assert!(steps.blockers.is_empty(), "{:?}", steps.blockers);
    let args = steps
        .actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Service {
                spec: Some(spec), ..
            } => Some(spec.exec.args.clone()),
            _ => None,
        })
        .expect("the plan registers the server");
    let at = args
        .iter()
        .position(|arg| *arg == ResolvedValue::Text("--n-gpu-layers".to_owned()))
        .expect("the split is passed");
    assert_eq!(
        args[at + 1],
        ResolvedValue::Text(split.memory.layers_on_best_device.unwrap().to_string())
    );
}

/// A-F10-30, F09's half (spec F10, D-F10-69, D-F10-75): on Windows, an engine whose definition
/// states `network: none` is kept off the network by a firewall rule the plan adds right before
/// the recipe that registers it — only with a grant of S3 and the helper — and the review says
/// which confinement each start will have.
#[test]
fn a_windows_plan_adds_the_firewall_rule_only_with_the_grant_and_the_helper() {
    use fire_types::SafetyClass;
    use fire_types::confine::{ConfineNote, Sandbox};

    let release = release_with(|services| {
        for item in services["items"].as_array_mut().unwrap() {
            item["service"]["hardening"]["network"] = serde_json::json!("none");
        }
    });
    let windows = profile("windows-x64-nvidia-cuda");

    // Granted S3, with the helper: the rule comes right before the serve recipe's actions, and
    // names the program the plan registers.
    let site = Site::new(&release, &windows).granting(SafetyClass::S3, true);
    let (steps, _, _) = planned(&site, Intent::Balanced);
    assert!(steps.blockers.is_empty(), "{:?}", steps.blockers);
    let at = steps
        .actions
        .iter()
        .position(|action| matches!(action.body(), ActionBody::Firewall { .. }))
        .expect("the plan adds the rule");
    let ActionBody::Firewall { program } = steps.actions[at].body() else {
        unreachable!()
    };
    assert!(program.ends_with("llama-server.exe"), "{program}");
    assert_eq!(steps.actions[at].safety(), SafetyClass::S3);
    assert_eq!(steps.actions[at].step().recipe.as_str(), "os/firewall");
    let registered = steps
        .actions
        .iter()
        .position(|action| matches!(action.body(), ActionBody::Service { spec: Some(_), .. }))
        .unwrap();
    assert!(
        at < registered,
        "the rule is there before the engine first starts"
    );
    // The numbers stay one sequence.
    for (index, action) in steps.actions.iter().enumerate() {
        assert_eq!(action.n() as usize, index + 1);
    }
    let started = steps
        .preview
        .iter()
        .filter_map(|preview| preview.launches.as_ref()?.confinement.clone())
        .find(|confinement| confinement.writes == Sandbox::None)
        .expect("the review says how the engine's start is confined");
    assert_eq!(started.network, Sandbox::Firewall);

    // Without the grant, or without the helper: no rule, and the review says so.
    for site in [
        Site::new(&release, &windows),
        Site::new(&release, &windows).granting(SafetyClass::S3, false),
    ] {
        let (steps, _, _) = planned(&site, Intent::Balanced);
        assert!(
            !steps
                .actions
                .iter()
                .any(|action| matches!(action.body(), ActionBody::Firewall { .. }))
        );
        let started = steps
            .preview
            .iter()
            .filter_map(|preview| preview.launches.as_ref()?.confinement.clone())
            .find(|confinement| confinement.writes == Sandbox::None)
            .unwrap();
        assert_eq!(started.network, Sandbox::None);
        assert!(started.notes.contains(&ConfineNote::FirewallRuleAbsent));
    }

    // On Linux there is no such rule: the kernel's rules need no administrator.
    let linux = profile("linux-x64-vulkan");
    let site = Site::new(&release, &linux).granting(SafetyClass::S3, true);
    let (steps, _, _) = planned(&site, Intent::Balanced);
    assert!(
        !steps
            .actions
            .iter()
            .any(|action| matches!(action.body(), ActionBody::Firewall { .. }))
    );
}

/// Spec F04 D-F04-141: where every way of a recipe to this machine needs a package from a
/// repository, the recipe is refused, and the refusal says why in the variant's own sentence —
/// the knowledge base's withdrawal (`C02_PKG_REPO`) — not only that a step is not built.
#[test]
fn a_recipe_whose_way_needs_a_withdrawn_repository_is_refused_naming_the_withdrawal() {
    let release = release_edited("recipes.json", |recipes| {
        for item in recipes["items"].as_array_mut().unwrap() {
            if item["recipe"]["verb"] != "install" {
                continue;
            }
            for variant in item["recipe"]["variants"].as_array_mut().unwrap() {
                variant["steps"].as_array_mut().unwrap().insert(
                    0,
                    serde_json::json!({ "id": "runtime", "kind": "pkg", "manager": "apt",
                        "packages": [{ "name": "example-runtime", "version": "1.2-1" }],
                        "repo": "llama-server-sidecar.b12287.linux-x64.cpu" }),
                );
            }
        }
    });
    let linux = profile("linux-x64-cpu");
    let site = Site::new(&release, &linux).granting(fire_types::SafetyClass::S4, true);
    let (steps, _, _) = planned(&site, Intent::Balanced);
    let said = format!("{:?}", steps.blockers);
    assert!(!steps.blockers.is_empty(), "{said}");
    assert!(said.contains("C02_PKG_REPO"), "{said}");
    assert!(
        steps.actions.is_empty(),
        "nothing is planned for a refused recipe"
    );
}

/// Spec F04 D-F04-146, F09 D-F09-93 (A-F09-53): where every way a recipe has to this machine
/// needs an administrator — as the knowledge base's Linux loader variant does on a machine
/// without the loader — a plan at the default grant is refused with the grant's code, and says
/// which grant selects which variant; at that grant the plan holds the variant and its package.
#[test]
fn a_recipe_only_a_grant_would_select_names_the_grant_and_the_variant() {
    let release = release_edited("recipes.json", |recipes| {
        for item in recipes["items"].as_array_mut().unwrap() {
            if item["recipe"]["verb"] != "install" {
                continue;
            }
            for variant in item["recipe"]["variants"].as_array_mut().unwrap() {
                variant["steps"].as_array_mut().unwrap().insert(
                    0,
                    serde_json::json!({ "id": "loader", "kind": "pkg", "manager": "apt",
                        "packages": [{ "name": "example-loader", "version": "1.2-1" }] }),
                );
            }
            // The class the knowledge base's compiler would state for it.
            item["safety"] = serde_json::json!("S3");
            for variant in item["variants"].as_array_mut().unwrap() {
                variant["safety"] = serde_json::json!("S3");
            }
        }
    });
    let linux = profile("linux-x64-cpu");

    let site = Site::new(&release, &linux).granting(fire_types::SafetyClass::S2, true);
    let (steps, _, _) = planned(&site, Intent::Balanced);
    let said = format!("{:?}", steps.blockers);
    assert!(!steps.blockers.is_empty(), "{said}");
    assert!(said.contains("CLASS_NOT_ALLOWED"), "{said}");
    assert!(!said.contains("VARIANT_NONE"), "{said}");
    assert!(said.contains("A grant of S3 selects `"), "{said}");
    assert!(
        steps.actions.is_empty(),
        "nothing is planned for a refused recipe"
    );

    let site = Site::new(&release, &linux).granting(fire_types::SafetyClass::S3, true);
    let (steps, _, _) = planned(&site, Intent::Balanced);
    assert!(steps.blockers.is_empty(), "{:?}", steps.blockers);
    let installed: Vec<&str> = steps
        .actions
        .iter()
        .filter_map(|action| match action.body() {
            ActionBody::Pkg { packages, .. } => {
                Some(packages.iter().map(|package| package.name.as_str()))
            }
            _ => None,
        })
        .flatten()
        .collect();
    assert_eq!(installed, ["example-loader"]);
    // The step says what the variant needs, and the grant it was made at offers nothing more.
    let install = steps
        .steps
        .iter()
        .find(|step| step.recipe.as_str().ends_with("/install"))
        .unwrap();
    assert_eq!(install.safety, fire_types::SafetyClass::S3);
    assert!(install.elevated_because.is_some());
}

/// D-F19-78, D-F19-83 (A-F19-41's lookup): an action of a variant the signed release states
/// `derived` is one a policy may not approve at S3 or S4; one of a `verified` variant is not; a
/// built-in, which has no variant, is not; a variant the release does not hold is.
#[test]
fn the_policy_reads_each_variants_provenance_from_the_release() {
    use fire_types::recipe::ProvenanceStatus;

    let release = release();
    let mut derived = 0;
    for entry in release.recipes() {
        let recipe = fire_recipe::read(entry).unwrap();
        for variant in &recipe.variants {
            let found = fire_agent::policy::unverified(
                &release,
                [(7, &recipe.id, Some(variant.id.as_str()))],
            );
            match variant.provenance.status {
                ProvenanceStatus::Verified => assert!(found.is_empty(), "{}", variant.id),
                ProvenanceStatus::Derived => {
                    derived += 1;
                    assert_eq!(found.len(), 1, "{}", variant.id);
                    assert_eq!(
                        (found[0].n, found[0].provenance, found[0].provenance_said()),
                        (7, Some(ProvenanceStatus::Derived), "derived")
                    );
                }
            }
        }
    }
    assert_ne!(derived, 0, "the fixture release holds a derived variant");
    let recipe = KbRef::from("engine.nobody/install");
    assert_eq!(
        fire_agent::policy::unverified(&release, [(1, &recipe, None)]),
        Vec::<fire_agent::policy::Unverified>::new(),
        "a built-in has no variant"
    );
    let nowhere = &fire_agent::policy::unverified(&release, [(1, &recipe, Some("nowhere"))])[0];
    assert_eq!(
        (nowhere.provenance, nowhere.provenance_said()),
        (None, "not stated by the release")
    );
}

/// D-F19-83: what a variant rests on is read from the release the plan was made with. A plan made
/// on a release where a variant is `verified`, approved while one where it is `derived` is in use,
/// is refused, and so is the reverse: the policy approves nothing of a plan that is not the
/// release's in use.
#[test]
fn the_policy_reads_provenance_from_the_plans_own_release() {
    use fire_agent::policy::unverified_as_planned;
    use fire_types::ActionCode;

    // The first variant of the first recipe, `derived` in the fixture and `verified` in the next.
    let derived = release();
    let first = fire_recipe::read(&derived.recipes()[0]).unwrap();
    let variant = first.variants[0].id.clone();
    let recipe = first.id.clone();
    let verified = release_numbered(
        BundleBuilder::new().release(derived.release() + 1),
        "recipes.json",
        |index| {
            index["items"][0]["recipe"]["variants"][0]["provenance"] = serde_json::json!({
                "status": "verified",
                "verified_on": [{ "class": "cpu.m", "os": "windows",
                                  "date": "2026-11-20", "evidence": "run:example-1" }]
            });
        },
    );
    let step = || [(3, &recipe, Some(variant.as_str()))];
    assert_eq!(
        unverified_as_planned(&derived, derived.release(), step())
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        unverified_as_planned(&verified, verified.release(), step()).unwrap(),
        Vec::<fire_agent::policy::Unverified>::new()
    );
    for (planned_on, in_use) in [(&verified, &derived), (&derived, &verified)] {
        let refused = unverified_as_planned(in_use, planned_on.release(), step()).unwrap_err();
        assert_eq!(refused.code, ActionCode::ActionsChanged);
        assert!(
            refused
                .detail
                .contains(&format!("release {}", planned_on.release())),
            "{}",
            refused.detail
        );
    }
}

/// The release with the first candidate's build of `profile` made a folder: the build's own
/// file, the two smallest other model files of the release, and one of those under two paths.
/// Answers the release, the model, the build's own pin and the two others.
fn with_a_folder_build(profile: &MachineProfile) -> (Arc<Release>, KbRef, KbRef, String, String) {
    // The first candidate of the release as it is, and its two smallest other model files.
    let plain = release();
    let (_, _, first) = planned(&Site::new(&plain, profile), Intent::Balanced);
    let (model, own) = (
        first.candidate.model.clone(),
        first.candidate.artifact.clone(),
    );
    let mut others: Vec<(u64, String)> = plain
        .artifacts()
        .iter()
        .filter(|entry| entry.pin.kind == PinKind::ModelFile && entry.pin.id != own.as_str())
        .map(|entry| (entry.pin.bytes, entry.pin.id.clone()))
        .collect();
    others.sort();
    let (settings, words) = (others[0].1.clone(), others[1].1.clone());

    let release = release_edited("models.json", |index| {
        let entry = index["models"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|entry| entry["id"] == model.as_str())
            .unwrap();
        let build = entry["artifacts"]
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .find(|file| file["artifact"] == own.as_str())
            .unwrap();
        build.as_object_mut().unwrap().remove("parts");
        // One pin under two paths is one download.
        build["folder"] = serde_json::json!([
            { "path": "weights.bin", "artifact": own.as_str() },
            { "path": "settings.json", "artifact": settings },
            { "path": "words/list.txt", "artifact": words },
            { "path": "words/again.txt", "artifact": words }
        ]);
    });
    (release, model, own, settings, words)
}

/// A-F04-82, the plan's half (D-F04-175; spec F09, D-F09-98): a build that is a folder is
/// fetched file by file — each pin once, by the built-in that stores a model — and then laid
/// out by one built-in of its own, which downloads nothing and whose undo removes the folder
/// and no file; a recipe's `ref: model` is still the build's own file.
#[test]
fn a_build_that_is_a_folder_is_planned_as_each_file_once_and_then_the_folder() {
    let profile = profile("windows-x64-nvidia-cuda");
    let (release, model, own, settings, words) = with_a_folder_build(&profile);
    let site = Site::new(&release, &profile);
    let ranking = site.ranking(Intent::Balanced, Slot::Text, &Constraints::default());
    let ranked = ranking
        .ranked
        .iter()
        .find(|ranked| ranked.candidate.model == model && ranked.candidate.artifact == own)
        .unwrap_or_else(|| panic!("the build is not ranked: {:?}", ranking.filtered));
    let steps = site.steps(&Serving::of("text", ranked));
    assert!(steps.blockers.is_empty(), "{:?}", steps.blockers);

    // Each file once, in the folder's order, then the folder.
    let stored: Vec<(&str, Vec<&str>)> = steps
        .steps
        .iter()
        .filter(|step| step.recipe.as_str().starts_with("store/"))
        .map(|step| {
            (
                step.recipe.as_str(),
                step.downloads
                    .iter()
                    .map(|download| download.artifact.as_str())
                    .collect(),
            )
        })
        .collect();
    assert_eq!(
        stored,
        [
            ("store/model", vec![own.as_str()]),
            ("store/model", vec![settings.as_str()]),
            ("store/model", vec![words.as_str()]),
            ("store/model_folder", vec![]),
        ]
    );
    let laid = steps
        .steps
        .iter()
        .find(|step| step.recipe.as_str() == "store/model_folder")
        .unwrap();
    assert_eq!(
        (laid.safety, laid.undo, laid.consent.len()),
        (fire_types::SafetyClass::S1, fire_types::UndoKind::Auto, 0)
    );
    let paths = steps
        .actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::StoreModelFolder {
                slot,
                model: named,
                artifact,
                files,
            } => {
                assert_eq!((slot.as_str(), named, artifact), ("text", &model, &own));
                Some(
                    files
                        .iter()
                        .map(|file| (file.path.clone(), file.artifact.to_string()))
                        .collect::<Vec<_>>(),
                )
            }
            _ => None,
        })
        .expect("the plan lays the folder out");
    assert_eq!(
        paths,
        [
            ("settings.json".to_owned(), settings.clone()),
            ("weights.bin".to_owned(), own.to_string()),
            ("words/again.txt".to_owned(), words.clone()),
            ("words/list.txt".to_owned(), words.clone()),
        ]
    );
    // The lay-out comes after every fetch of the build and before the engine is registered.
    let at = |wanted: &dyn Fn(&ActionBody) -> bool| {
        steps
            .actions
            .iter()
            .position(|action| wanted(action.body()))
            .unwrap()
    };
    let folder = at(&|body| matches!(body, ActionBody::StoreModelFolder { .. }));
    let last_fetch = steps
        .actions
        .iter()
        .rposition(|action| matches!(action.body(), ActionBody::StoreModel { .. }))
        .unwrap();
    let registered = at(&|body| matches!(body, ActionBody::Service { spec: Some(_), .. }));
    assert!(last_fetch < folder && folder < registered);

    // A recipe that asks for the model's file is handed the build's own file, as before.
    let args = registered_args(&steps);
    assert!(
        args.contains(&ResolvedValue::Stored {
            stored: own.clone()
        }),
        "{args:?}"
    );
}

/// A reading of `profile` with the board it ranks and one of its ranked builds.
struct Chosen<'a> {
    site: Site<'a>,
    profile: &'a MachineProfile,
    board: Board,
    ranked: fire_types::RankedCandidate,
}

impl<'a> Chosen<'a> {
    fn of(site: Site<'a>, profile: &'a MachineProfile, artifact: &KbRef) -> Self {
        let ranking = site.ranking(Intent::Balanced, Slot::Text, &Constraints::default());
        let ranked = ranking
            .ranked
            .iter()
            .find(|ranked| &ranked.candidate.artifact == artifact)
            .unwrap_or_else(|| panic!("the build is not ranked: {:?}", ranking.filtered))
            .clone();
        Self {
            site,
            profile,
            board: Board::new(vec![ranking]),
            ranked,
        }
    }

    /// The plan with this build chosen for text.
    fn plan(&self) -> fire_types::Plan {
        let mut progress = Progress::new();
        let mut text = progress.slot("text");
        text.outcome = Some(SlotOutcome::Chosen {
            candidate: candidate_id(&self.ranked.candidate),
            by: ChosenBy::Default,
            rung: Rung::Default,
            why: "It is the build this test is about.".to_owned(),
        });
        progress.slots.insert("text".to_owned(), text);
        Planning {
            board: &self.board,
            progress: &progress,
            knowledge: &self.site,
            planner: &self.site,
            slot_order: &["text".to_owned()],
            nearest: &BTreeMap::new(),
            residency: &Residency::default(),
            residency_fallback: false,
        }
        .plan(PlanIds {
            plan_id: PlanId::generate(),
            run_id: RunId::generate(),
            machine_id: MachineId::generate(),
            kb_release: 1,
            profile_hash: self.profile.profile_hash.clone(),
            intent: Intent::Balanced,
        })
    }

    /// What the plan brings besides the files of `build`: the engine's own archives.
    fn besides(&self, build: &[&str]) -> u64 {
        self.site
            .steps(&Serving::of("text", &self.ranked))
            .steps
            .iter()
            .flat_map(|step| &step.downloads)
            .filter(|download| !build.contains(&download.artifact.as_str()))
            .map(|download| download.bytes)
            .sum()
    }

    /// What a run that may download `budget` bytes says against this build.
    fn refused_within(&self, budget: Option<u64>) -> Option<Violation> {
        let constraints = Constraints {
            disk_budget_bytes: budget,
            ..Constraints::default()
        };
        Checker {
            board: &self.board,
            knowledge: &self.site,
            planner: &self.site,
            constraints: &constraints,
            slot_order: &["text".to_owned()],
            residency: &Residency::default(),
        }
        .check(
            &BTreeMap::new(),
            "text",
            &candidate_id(&self.ranked.candidate),
        )
    }

    /// The run's limit is held against exactly `bytes`: enough for that, and not for one less.
    fn is_held_to(&self, bytes: u64) {
        assert_eq!(self.refused_within(Some(bytes)), None);
        let refused = self.refused_within(Some(bytes - 1)).unwrap();
        assert_eq!(refused.code, ViolationCode::Constraint);
        assert!(
            refused.detail.contains(&format!("downloads {bytes} bytes")),
            "{}",
            refused.detail
        );
    }
}

/// The pins of `found` are files found on this machine, each brought in as `link` says.
fn finding(found: &[&str], link: bool) -> impl Fn(&ArtifactPin) -> Option<FoundSource> + use<> {
    let found: Vec<String> = found.iter().map(|pin| (*pin).to_owned()).collect();
    move |pin| {
        found.contains(&pin.id).then(|| FoundSource {
            store: KbRef::from("scan.example-models"),
            link,
        })
    }
}

/// A-F09-89, the plan's half (D-F09-169): the totals of a build that is a folder hold each file
/// of it once, its main file included, and a file of it found on this machine as no download.
#[test]
fn a_folder_build_is_downloaded_as_the_sum_of_its_files() {
    let profile = profile("windows-x64-nvidia-cuda");
    let (release, _, own, settings, words) = with_a_folder_build(&profile);
    let bytes_of = |pin: &&str| release.artifact(pin).unwrap().pin.bytes;
    let build = [own.as_str(), settings.as_str(), words.as_str()];
    let files: u64 = build.iter().map(bytes_of).sum();

    for found in [&[][..], &build[1..2], &build[..1], &build] {
        for link in [true, false] {
            let lookup = finding(found, link);
            let site = Site::new(&release, &profile).finding(&lookup);
            let chosen = Chosen::of(site, &profile, &own);
            let besides = chosen.besides(&build);
            assert_ne!(besides, 0);
            let bytes: u64 = found.iter().map(bytes_of).sum();
            let totals = chosen.plan().totals;
            assert_eq!(totals.download_bytes, besides + files - bytes, "{found:?}");
            // A link takes no room, and a copy its bytes once.
            let linked = if link { bytes } else { 0 };
            assert_eq!(
                totals.disk_bytes,
                besides + files - linked,
                "{found:?}, linked: {link}"
            );
        }
    }
}

/// A-F09-89, the limits' half (D-F09-169): what a run may download is held against the plan's own
/// sum, so a file found on this machine counts for nothing in it — a part of a folder, its main
/// file, or a build of one file — and a link asks for no room on a volume with none to spare.
#[test]
fn a_found_file_counts_for_nothing_in_the_limits_of_a_run() {
    let profile = profile("windows-x64-nvidia-cuda");
    let (release, _, own, settings, words) = with_a_folder_build(&profile);
    let bytes_of = |pin: &&str| release.artifact(pin).unwrap().pin.bytes;
    let build = [own.as_str(), settings.as_str(), words.as_str()];
    let files: u64 = build.iter().map(bytes_of).sum();
    for found in [&[][..], &build[1..2], &build[..1], &build] {
        let lookup = finding(found, true);
        let site = Site::new(&release, &profile).finding(&lookup);
        let chosen = Chosen::of(site, &profile, &own);
        let bytes: u64 = found.iter().map(bytes_of).sum();
        chosen.is_held_to(chosen.besides(&build) + files - bytes);
        assert_eq!(
            chosen.plan().totals.download_bytes,
            chosen.besides(&build) + files - bytes
        );
    }

    // A build of one file, found, on a volume with room for the engine's archives alone.
    let plain = self::release();
    let (_, _, first) = planned(&Site::new(&plain, &profile), Intent::Balanced);
    let one = first.candidate.artifact;
    let lookup = finding(&[one.as_str()], true);
    let chosen = Chosen::of(Site::new(&plain, &profile).finding(&lookup), &profile, &one);
    let besides = chosen.besides(&[one.as_str()]);
    chosen.is_held_to(besides);
    let mut full = profile.clone();
    for volume in &mut full.storage {
        volume.free_bytes = Some(besides);
        volume.holds = vec![StorageRole::ModelStore];
    }
    let chosen = Chosen::of(Site::new(&plain, &full).finding(&lookup), &full, &one);
    assert_eq!(chosen.refused_within(None), None);
    let chosen = Chosen::of(Site::new(&plain, &full), &full, &one);
    assert_eq!(
        chosen.refused_within(None).unwrap().code,
        ViolationCode::DiskSpace
    );
}

/// The arguments the plan registers its engine's instance with.
fn registered_args(steps: &fire_agent::EngineSteps) -> Vec<ResolvedValue> {
    steps
        .actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Service {
                spec: Some(spec), ..
            } => Some(spec.exec.args.clone()),
            _ => None,
        })
        .expect("the plan registers the engine")
}
