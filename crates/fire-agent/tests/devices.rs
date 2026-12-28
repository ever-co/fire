// SPDX-License-Identifier: Apache-2.0
//! A plan on a machine with several cards runs on the one it was made for, and the Linux CUDA build
//! installs from two archives (spec F04 §12a, F10 §10.2, F06 D-F06-43; the knowledge base's K03).
//!
//! The release is the knowledge base's own, compiled from a version that has the shapes this test
//! reads, and copied into `crates/fire-types/tests/kb/` (never written by hand). The machines are
//! the written profiles of the evaluation set and one derived beside this file, each change stated
//! in its note. **None of them is evidence about hardware**: what this proves is what Fire plans on
//! such a machine, not that the plan runs there.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use fire_agent::validate::Constraints;
use fire_agent::{Knowledge, Serving, Site};
use fire_kb::Release;
use fire_kb::test_support::BundleBuilder;
use fire_types::action::ActionBody;
use fire_types::kb::{Backend, BundleManifest, PinKind, Slot};
use fire_types::service::{DeviceIdentifier, ServiceSpec};
use fire_types::{Intent, MachineProfile};
use serde_json::Value;

/// The release fixture this test plans on.
const RELEASE: &str = "edge-103";
/// The first card of the written servers, which the class rules choose of two alike.
const BEST: &str = "gpu:pci:0000:41:00.0";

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
    let dir = root()
        .join("crates/fire-types/tests/kb")
        .join(RELEASE)
        .join("index");
    let mut files = BTreeMap::new();
    let mut named = Vec::new();
    for entry in std::fs::read_dir(&dir).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|kind| kind == "json") {
            let bytes = std::fs::read(&path).unwrap();
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            bundle_files(&serde_json::from_slice(&bytes).unwrap(), &mut named);
            files.insert(format!("index/{name}"), bytes);
        }
    }
    for path in named {
        files.insert(path, b"{}".to_vec());
    }
    let bundle = BundleBuilder::new().build();
    let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    Release::load(manifest, bundle.manifest_sha256, &files).unwrap()
}

fn profile(path: &Path) -> MachineProfile {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn written(name: &str) -> MachineProfile {
    profile(
        &root()
            .join("crates/fire-eval/fixtures/eval/profiles")
            .join(format!("{name}.json")),
    )
}

fn derived(name: &str) -> MachineProfile {
    profile(
        &Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/profiles")
            .join(format!("{name}.json")),
    )
}

/// The plan of the first ranked candidate: its install variant, its actions, and the instance
/// it registers.
fn planned(site: &Site<'_>) -> (fire_agent::EngineSteps, ServiceSpec) {
    let ranking = site.ranking(Intent::Fastest, Slot::Text, &Constraints::default());
    let first = ranking
        .ranked
        .first()
        .unwrap_or_else(|| panic!("nothing ranked: {:?}", ranking.filtered))
        .clone();
    let steps = site.steps(&Serving::of("text", &first));
    assert!(steps.blockers.is_empty(), "{:?}", steps.blockers);
    let spec = steps
        .actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Service {
                spec: Some(spec), ..
            } => Some((**spec).clone()),
            _ => None,
        })
        .expect("the plan registers the server");
    (steps, spec)
}

#[test]
fn on_two_nvidia_cards_the_plans_card_is_named_by_its_uuid() {
    let release = release();
    for name in [
        "linux-nvidia-server",
        "server-two-24gb-cards",
        "server-two-12gb-cards",
        "server-two-8gb-cards",
    ] {
        let profile = written(name);
        let site = Site::new(&release, &profile);
        let (steps, spec) = planned(&site);
        assert_eq!(steps.variant.as_deref(), Some("linux-x64-cuda12"), "{name}");
        let device = spec
            .device
            .unwrap_or_else(|| panic!("{name}: no device named"));
        // Two alike cards: the class rules rank them by free memory and keep the probe's order.
        let best = BEST;
        assert_eq!(device.device, best, "{name}");
        assert_eq!(device.backend, Backend::Cuda12, "{name}");
        assert_eq!(device.identifier, DeviceIdentifier::Uuid, "{name}");
        assert_eq!(device.env, "CUDA_VISIBLE_DEVICES", "{name}");
        let card = profile
            .gpus
            .iter()
            .find(|gpu| gpu.id.to_string() == best)
            .expect("the best card is a card of the profile");
        assert_eq!(Some(&device.key), card.uuid.as_ref(), "{name}");
    }
}

#[test]
fn on_two_vulkan_cards_the_plans_card_is_named_by_its_vulkan_uuid() {
    let release = release();
    let profile = derived("linux-x64-two-vulkan-cards");
    let site = Site::new(&release, &profile);
    let (steps, spec) = planned(&site);
    assert_eq!(steps.variant.as_deref(), Some("linux-x64-vulkan"));
    let device = spec.device.expect("a device is named");
    assert_eq!(device.identifier, DeviceIdentifier::VulkanIndex);
    assert_eq!(device.env, "GGML_VK_VISIBLE_DEVICES");
    assert_eq!(device.key, "5a1c0d2e-3f40-4b51-8c62-7d93e4f5a6b7");
}

#[test]
fn the_linux_cuda_build_unpacks_its_runtime_folder_beside_the_program() {
    let release = release();
    let profile = written("linux-nvidia-server");
    let site = Site::new(&release, &profile);
    let (steps, _) = planned(&site);
    let fetched: Vec<&str> = steps
        .actions
        .iter()
        .filter_map(|action| match action.body() {
            ActionBody::Fetch { pin } if pin.kind != PinKind::ModelFile => Some(pin.id.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        fetched,
        [
            "llama-cpp.b12287.linux-x64.cuda12",
            "llama-cpp.b12287.linux-x64.cudart12"
        ]
    );
    let (also, into) = steps
        .actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Unpack {
                also, also_into, ..
            } => Some((also.clone(), also_into.clone())),
            _ => None,
        })
        .expect("the plan unpacks");
    assert_eq!(also.len(), 1);
    assert_eq!(also[0].licence, "custom:NVIDIA CUDA Toolkit EULA");
    assert_eq!(into.as_deref(), Some("llama-b12287"));
    // The verification asks a question and finds the word in the answer or the reasoning.
    let words = steps.actions.iter().any(|action| {
        serde_json::to_value(action.body())
            .ok()
            .and_then(|body| body.pointer("/expect/or_paths").cloned())
            .is_some()
    });
    assert!(words, "the verification reads the reasoning too");
}

#[test]
fn one_card_names_no_device() {
    let release = release();
    let profile = derived("linux-x64-vulkan");
    let site = Site::new(&release, &profile);
    let (_, spec) = planned(&site);
    assert_eq!(spec.device, None);
}

// ── a plan pinned to a card the person chose (spec F09, D-F09-110) ──────────────

/// The second card of the written servers: the one the class rules do not choose.
const OTHER: &str = "gpu:pci:0000:c1:00.0";

/// D-F09-110 on the recorded two-card servers: pinned to the card the rules do not choose,
/// the plan places the model on it, selects the same build and names that card's own UUID to
/// the engine.
#[test]
fn a_plan_pinned_to_the_other_card_runs_on_that_card() {
    let release = release();
    for name in ["server-two-24gb-cards", "linux-nvidia-server"] {
        let profile = written(name);
        let site = Site::new(&release, &profile)
            .on_device(Some(OTHER))
            .unwrap_or_else(|refused| panic!("{name}: {refused}"));
        assert_eq!(site.device(), Some(OTHER));
        assert_eq!(
            site.summary()
                .and_then(|summary| summary.best_device_id.as_deref()),
            Some(OTHER),
            "{name}"
        );
        let ranking = site.ranking(Intent::Fastest, Slot::Text, &Constraints::default());
        let first = ranking.ranked.first().expect("something is ranked");
        assert!(
            first
                .memory
                .devices
                .iter()
                .any(|device| device.device == OTHER),
            "{name}: {:?}",
            first.memory.devices
        );
        assert!(
            first
                .memory
                .devices
                .iter()
                .all(|device| device.device != BEST),
            "{name}: nothing is placed on the card the rules chose"
        );
        let (steps, spec) = planned(&site);
        assert_eq!(steps.variant.as_deref(), Some("linux-x64-cuda12"), "{name}");
        let device = spec.device.expect("a device is named");
        assert_eq!(device.device, OTHER, "{name}");
        let card = profile
            .gpus
            .iter()
            .find(|gpu| gpu.id.to_string() == OTHER)
            .unwrap();
        assert_eq!(Some(&device.key), card.uuid.as_ref(), "{name}");
    }
}

/// D-F09-110 on the derived two-card Vulkan machine: the pinned card is found by its own
/// Vulkan UUID.
#[test]
fn a_plan_pinned_to_the_other_vulkan_card_names_its_vulkan_uuid() {
    let release = release();
    let profile = derived("linux-x64-two-vulkan-cards");
    let site = Site::new(&release, &profile)
        .on_device(Some(OTHER))
        .unwrap();
    let (steps, spec) = planned(&site);
    assert_eq!(steps.variant.as_deref(), Some("linux-x64-vulkan"));
    let device = spec.device.expect("a device is named");
    assert_eq!(device.device, OTHER);
    assert_eq!(device.key, "6b2d1e3f-4051-4c62-9d73-8ea4f506b7c8");
}

/// D-F09-110: pinned to the processor on a machine with two cards, the plan places the model
/// in main memory and names no card to the engine; where the processor's speed cannot be
/// estimated, the plan says so for the processor instead of falling back to a card.
#[test]
fn a_plan_pinned_to_the_processor_names_no_card() {
    let release = release();
    // A written server carries no measured bandwidth, so nothing is ranked on its processor,
    // and every candidate says why.
    let server = written("server-two-24gb-cards");
    let site = Site::new(&release, &server).on_device(Some("cpu")).unwrap();
    let ranking = site.ranking(Intent::Fastest, Slot::Text, &Constraints::default());
    assert_eq!(ranking.ranked.len(), 0);
    assert_ne!(ranking.filtered.len(), 0);
    assert!(ranking.filtered.iter().all(|kept| {
        kept.reasons
            .iter()
            .any(|reason| reason.code == fire_types::ReasonCode::BandwidthUnknown)
    }));

    // A desktop with a card and a measured processor: on the processor when pinned there.
    let profile = derived("windows-x64-nvidia-cuda");
    let site = Site::new(&release, &profile)
        .on_device(Some("cpu"))
        .unwrap();
    let ranking = site.ranking(Intent::Fastest, Slot::Text, &Constraints::default());
    let first = ranking.ranked.first().unwrap_or_else(|| {
        panic!(
            "nothing ranked: {:?}",
            ranking
                .filtered
                .iter()
                .map(|kept| format!("{:?}", kept.reasons))
                .collect::<Vec<_>>()
        )
    });
    assert!(
        first
            .memory
            .devices
            .iter()
            .all(|device| !device.device.starts_with("gpu:")),
        "{:?}",
        first.memory.devices
    );
    let (steps, spec) = planned(&site);
    assert_eq!(spec.device, None);
    let variant = steps.variant.unwrap_or_default();
    assert!(
        !variant.contains("cuda") && !variant.contains("vulkan"),
        "{variant}"
    );
}

/// D-F09-110: an id the machine does not have is refused with the ids it has; a card the
/// class rules count as no device a model runs on — the built-in graphics beside a discrete
/// card — is refused too; nothing pinned keeps the rules' choice.
#[test]
fn a_device_the_machine_does_not_have_or_the_rules_do_not_count_is_refused() {
    let release = release();
    let profile = written("server-two-24gb-cards");
    let unknown = Site::new(&release, &profile)
        .on_device(Some("gpu:pci:0000:99:00.0"))
        .err()
        .expect("refused");
    assert_eq!(unknown.code(), "DEVICE_UNKNOWN");
    let said = unknown.to_string();
    assert!(
        said.contains(BEST) && said.contains(OTHER) && said.contains("cpu"),
        "{said}"
    );

    let windows = derived("windows-x64-nvidia-cuda");
    let built_in = Site::new(&release, &windows)
        .on_device(Some("gpu:pci:0000:00:02.0"))
        .err()
        .expect("refused");
    assert_eq!(built_in.code(), "DEVICE_NOT_CLAIMED");

    let site = Site::new(&release, &profile).on_device(None).unwrap();
    assert_eq!(site.device(), None);
    assert_eq!(
        site.summary()
            .and_then(|summary| summary.best_device_id.as_deref()),
        Some(BEST)
    );
    assert_eq!(
        site.devices(),
        [BEST, OTHER, "cpu"].map(str::to_owned).to_vec()
    );
}

// ── the re-estimate of a slot, held to the band its review showed (spec F09, §23) ──────────

/// A calibration of `profile` that takes the speed of `ranked`'s engine on its devices `ratio`
/// times.
fn calibration_of(
    profile: &MachineProfile,
    ranked: &fire_types::RankedCandidate,
    ratio: f64,
) -> fire_types::calibration::Calibration {
    let speed = ranked
        .speed
        .as_ref()
        .expect("a text candidate states a speed");
    let mut calibration = fire_types::calibration::Calibration::new(&profile.profile_hash);
    calibration
        .speeds
        .push(fire_types::calibration::SpeedCalibration {
            engine: ranked.candidate.engine.clone(),
            backend: ranked.candidate.backend,
            devices: speed
                .basis
                .iter()
                .map(|basis| basis.device.clone())
                .collect(),
            metric: None,
            ratio,
            observations: vec![fire_types::calibration::SpeedObservation {
                record_id: "made-up".to_owned(),
                measured_tps: speed.tg_tps.mid * ratio,
                prior_tps: speed.tg_tps.mid,
            }],
        });
    calibration
}

/// A-F09-85 (D-F09-160, D-F09-161): the first choice of a card machine, ranked again as planned,
/// with the machine's calibration changed, and with the card's room limited.
#[test]
// One story: as planned, two calibrations, another machine's, and two rooms on the card.
#[allow(clippy::too_many_lines)]
fn a_slot_estimated_again_is_held_to_the_band_its_review_showed() {
    use fire_agent::reestimate::{Moved, Planned, Room, reestimate};
    let release = release();
    let profile = written("server-two-8gb-cards");
    let site = Site::new(&release, &profile);
    let constraints = Constraints::default();
    let ranking = site.ranking(Intent::Fastest, Slot::Text, &constraints);
    let first = ranking
        .ranked
        .first()
        .unwrap_or_else(|| panic!("nothing ranked: {:?}", ranking.filtered))
        .clone();
    let choices = vec![(
        "text".to_owned(),
        fire_agent::Ranked {
            id: fire_agent::candidate_id(&first.candidate),
            ranked: first.clone(),
            untested: None,
        },
    )];
    let residency = fire_types::Residency::default();
    let planned = Planned {
        intent: Intent::Fastest,
        choices: &choices,
        residency: &residency,
        constraints: &constraints,
    };

    // As it was planned: within the band, and nothing moved.
    let same = reestimate(&site, &site, &planned, "text", None).unwrap();
    assert!(same.within() && !same.changed(), "{same:?}");

    // A calibration that takes a quarter of the engine's speed on these devices: below the low end.
    let shown = first.speed.as_ref().unwrap().tg_tps;
    let halved = site.recalibrated(Some(calibration_of(&profile, &first, 0.25)));
    let slower = reestimate(&halved, &site, &planned, "text", None).unwrap();
    assert_eq!(slower.moved, [Moved::FigureWorse], "{slower:?}");
    let after = slower.after.as_ref().unwrap();
    assert!(
        (after.mid.unwrap() - shown.mid * 0.25).abs() < 1e-9,
        "{after:?}"
    );
    assert!((slower.before.low.unwrap() - shown.low).abs() < 1e-12);
    let note = slower.outputs("reestimate");
    assert_eq!(note["within"], false);
    assert_eq!(note["moved"], serde_json::json!(["FIGURE_WORSE"]));
    assert!(
        slower.sentence().contains("was shown"),
        "{}",
        slower.sentence()
    );
    // One of another machine is not read: nothing moves.
    let mut elsewhere = calibration_of(&profile, &first, 0.5);
    elsewhere.fingerprint = "another machine".to_owned();
    let unread = reestimate(
        &site.recalibrated(Some(elsewhere)),
        &site,
        &planned,
        "text",
        None,
    );
    assert!(!unread.unwrap().changed());

    // Twice as fast is good news: within, and moved.
    let doubled = site.recalibrated(Some(calibration_of(&profile, &first, 2.0)));
    let faster = reestimate(&doubled, &site, &planned, "text", None).unwrap();
    assert!(faster.within() && faster.changed(), "{faster:?}");

    // Half the card's claim free on the card: the same model holding no more than that there —
    // a shorter context (which leaves the band) or fewer layers on the card — or kept out where it
    // fits nowhere; never the placement that was refused.
    let card = first
        .memory
        .devices
        .iter()
        .find(|device| device.pool == fire_types::kb::MemoryPool::Vram)
        .expect("the first choice of a card machine holds memory on the card");
    let room = Room {
        device: card.device.clone(),
        available_bytes: card.planned_bytes / 2,
    };
    let placed = reestimate(&site, &site, &planned, "text", Some(&room)).unwrap();
    match &placed.after {
        Some(after) => {
            let shorter = after.context < placed.before.context;
            let fewer = after.layers_on_device < placed.before.layers_on_device;
            assert!(shorter || fewer, "{placed:?}");
            assert_eq!(
                placed.moved.contains(&Moved::ContextShorter),
                shorter,
                "{placed:?}"
            );
            let on_card: u64 = after
                .claim
                .iter()
                .filter(|held| held.device == card.device)
                .map(|held| held.bytes)
                .sum();
            assert!(on_card <= room.available_bytes, "{placed:?}");
        }
        None => assert_eq!(placed.moved, [Moved::KeptOut], "{placed:?}"),
    }
    // Nothing free on the card: never the placement that was refused.
    let none_free = Room {
        device: card.device.clone(),
        available_bytes: 0,
    };
    let nowhere = reestimate(&site, &site, &planned, "text", Some(&none_free)).unwrap();
    assert!(
        nowhere.after.as_ref().is_none_or(|after| {
            after.layers_on_device < nowhere.before.layers_on_device
                || after.context < nowhere.before.context
        }),
        "{nowhere:?}"
    );
    if nowhere.after.is_none() {
        assert!(!nowhere.kept_out.is_empty(), "{nowhere:?}");
    }
}

/// D-F09-161: a fresh ranking may spend newly free memory. An approval checkpoint
/// must only size the text context the person actually reviewed.
#[test]
fn more_room_does_not_inflate_a_reviewed_cache() {
    use fire_agent::reestimate::{Moved, Planned, Room, reestimate};
    let release = release();
    let profile = written("server-two-8gb-cards");
    let site = Site::new(&release, &profile);
    let constraints = Constraints::default();
    let intent = Intent::Fastest;
    let ranking = site.ranking(intent, Slot::Text, &constraints);
    let first = &ranking.ranked[0];
    let card = &first.memory.devices[0];
    let room = Room {
        device: card.device.clone(),
        available_bytes: card.planned_bytes - card.planned_bytes / 8,
    };
    let check = |candidate: &fire_types::RankedCandidate, limit: Option<&Room>| {
        let choices = [(
            "text".to_owned(),
            fire_agent::Ranked {
                id: fire_agent::candidate_id(&candidate.candidate),
                ranked: candidate.clone(),
                untested: None,
            },
        )];
        let planned = Planned {
            intent,
            choices: &choices,
            residency: &fire_types::Residency::default(),
            constraints: &constraints,
        };
        reestimate(&site, &site, &planned, "text", limit).unwrap()
    };
    let reduced = check(first, Some(&room));
    assert!(reduced.moved.contains(&Moved::ContextShorter));
    let reviewed = reduced.now.unwrap();
    assert!(reviewed.memory.total_bytes < first.memory.total_bytes);
    let restored = check(&reviewed, None);
    assert!(restored.within(), "{restored:?}");
    let memory = restored.now.unwrap().memory;
    assert_eq!(memory.context, reviewed.memory.context);
    assert_eq!(memory.context_native, first.memory.context_native);
    assert_eq!(memory.claim(), reviewed.memory.claim());
    assert!(memory.devices[0].spare_bytes > reviewed.memory.devices[0].spare_bytes);
}

/// A-F09-88 (D-F09-164): the list of a placement taken to fit what is free differs from the
/// approved one only in how the slot's engine is started and checked, and passes the digest rule
/// for it alone;
/// the note that takes it gives the same choice back.
#[test]
fn a_placement_changes_how_the_engine_is_started_and_nothing_else() {
    use fire_agent::execute::amended_with;
    use fire_agent::reestimate::{PLACEMENT, Planned, Room, placed, reestimate};
    let release = release();
    let profile = written("server-two-8gb-cards");
    let site = Site::new(&release, &profile);
    let constraints = Constraints::default();
    let ranking = site.ranking(Intent::Fastest, Slot::Text, &constraints);
    let first = ranking.ranked.first().unwrap().clone();
    let card = first
        .memory
        .devices
        .iter()
        .find(|device| device.pool == fire_types::kb::MemoryPool::Vram)
        .unwrap()
        .clone();
    let choices = vec![(
        "text".to_owned(),
        fire_agent::Ranked {
            id: fire_agent::candidate_id(&first.candidate),
            ranked: first.clone(),
            untested: None,
        },
    )];
    let residency = fire_types::Residency::default();
    let planned = Planned {
        intent: Intent::Fastest,
        choices: &choices,
        residency: &residency,
        constraints: &constraints,
    };
    // A little less free than the card's claim: the same model, held in less there (here with a
    // shorter context, which the estimator gives up before a layer).
    let room = Room {
        device: card.device.clone(),
        available_bytes: card.planned_bytes - card.planned_bytes / 8,
    };
    let found = reestimate(&site, &site, &planned, "text", Some(&room)).unwrap();
    let Some(now) = found.now.clone() else {
        panic!("the model no longer fits a little less room: {found:?}");
    };
    let approved = site.steps(&Serving::of("text", &first)).actions;
    let amended = site.steps(&Serving::of("text", &now)).actions;
    let numbers: Vec<u32> = approved.iter().map(fire_types::action::Action::n).collect();
    let retried = fire_agent::Retried::new();
    let differ = amended_with(&approved, &amended, &retried, &numbers)
        .unwrap_or_else(|refused| panic!("{refused:?}"));
    assert!(!differ.is_empty(), "the placement changed nothing");
    for n in &differ {
        let action = approved.iter().find(|action| action.n() == *n).unwrap();
        // How the engine is started, and what its checks expect of it (the context it was
        // started with): nothing that is fetched, unpacked or changed on the system.
        assert!(
            matches!(
                action.body(),
                ActionBody::Service { .. } | ActionBody::HttpCheck { .. }
            ),
            "{n}: {:?}",
            action.body()
        );
    }
    // Without the placement's allowance the same list is not the approved one.
    let refused = amended_with(&approved, &amended, &retried, &[]).unwrap_err();
    assert_eq!(refused.code, fire_types::ActionCode::ActionsChanged);

    // The note that takes it gives the same choice back, the later standing over the earlier.
    let mut outputs = found.outputs(PLACEMENT);
    outputs.insert("within".to_owned(), Value::Bool(true));
    outputs.insert("taken".to_owned(), serde_json::to_value(&now).unwrap());
    let mut line = fire_types::JournalRecord::new(
        fire_types::RunId::generate(),
        fire_types::RunState::Execute,
        fire_types::JournalKind::Note,
    );
    line.outputs = outputs;
    let mut refused_note = line.clone();
    refused_note
        .outputs
        .insert("within".to_owned(), Value::Bool(false));
    let read = placed(&[line, refused_note]);
    assert_eq!(read.get("text"), Some(&now));
}
