// SPDX-License-Identifier: Apache-2.0
//! Opt-in measurement only. The binary has no brain override or unsigned launch path.
#![allow(clippy::unwrap_used)]

use std::{env, fs, time::Instant};

use fire_agent::Site;
use fire_state::{StateDir, layout};
use fire_types::Intent;
use fire_types::kb::{PinKind, Slot, TrustLevel};
use serde_json::{Value, json};

use super::*;
use crate::{build_info, commands::plan};

fn planner(root: &Path, release: &fire_kb::Release, id: &str) -> Box<dyn Brain> {
    if id == "none" {
        return Box::new(NoBrain::new());
    }
    let media = media().unwrap().unwrap();
    let options = ProbeOptions::new(build_info::VERSION).with_folders(Some(root.to_owned()), None);
    let host = fire_probe::probe(&options).unwrap();
    let control = id == "control.qwen3-5-9b";
    let selection = BrainSelection::of(BrainKind::Local).with_brain_id(if control {
        "brain.qwen3-5-4b"
    } else {
        id
    });
    let mut plan = Plan::read(release, &media, &selection, &host).unwrap();
    plan.runtimes.retain(|r| r.variant.backend == Backend::Cpu);
    let ram = host.memory.available_bytes.unwrap();
    if control {
        // An experiment, never a catalogue choice. Use the same family, signed CPU
        // template, quantization and memory reserve. Only the weight pin differs.
        let pin = &release
            .signed_artifact("qwen3-5-9b.gguf.q4-k-m")
            .unwrap()
            .pin;
        assert_eq!(pin.kind, PinKind::ModelFile);
        assert_eq!(pin.gated, Some(false));
        assert_eq!(pin.requires_acceptance, Some(false));
        assert_eq!(pin.restricted.as_deref(), Some("none"));
        assert!(pin.bytes > 0 && ram.saturating_sub(plan.model.memory_reserve_bytes) >= pin.bytes);
        assert!(media.present(pin).unwrap());
        plan.runtimes.retain(|r| r.variant.models.is_none());
        assert!(!plan.runtimes.is_empty());
        plan.weights = pin.clone();
        id.clone_into(&mut plan.model.id);
        plan.model.model.clone_from(&pin.id);
    }
    Box::new(LiveBrain {
        media,
        plan,
        diagnostic: true,
        ram,
        gpus: Vec::new(),
        run: Mutex::new(Run::default()),
    })
}

#[test]
#[ignore = "requires an isolated development release, verified weights and a CPU inference window"]
fn compare_local_planner() {
    let root = PathBuf::from(env::var_os("FIRE_STATE_DIR").unwrap());
    let id = env::var("FIRE_COMPARE_BRAIN").unwrap();
    let target =
        plan::read_profile(Path::new(&env::var_os("FIRE_COMPARE_PROFILE").unwrap())).unwrap();
    let intent = env::var("FIRE_COMPARE_INTENT").map_or(Intent::Balanced, |value| {
        serde_json::from_value(Value::String(value)).unwrap()
    });
    let install = layout::check_writable(&root).unwrap();
    let kb = Kb::open(&root).unwrap();
    assert_eq!(kb.current().unwrap().trust, TrustLevel::Development);
    let release = kb.release().unwrap();
    let dir = StateDir::new(&root);
    let lock = crate::writer::acquire(&root, "compare", build_info::VERSION).unwrap();
    let site = Site::new(release, &target).granting(
        plan::granted(None),
        crate::system::helper_for_planning(true),
    );
    let brain = planner(&root, release, &id);
    let start = Instant::now();
    let made = plan::make(
        &dir,
        &lock,
        install.machine_id,
        &site,
        brain.as_ref(),
        intent,
        ((None, &[]), None, &[Slot::Text], (false, &[])),
        (None, None),
    )
    .unwrap();
    let elapsed = start.elapsed().as_millis();
    drop(brain);
    let review = made.document;
    let slot = &review["slots"][0];
    let candidates: Vec<_> = slot
        .get("chosen")
        .into_iter()
        .chain(slot["others"].as_array().into_iter().flatten())
        .filter_map(|row| row["id"].as_str())
        .collect();
    let journal = fs::read_to_string(root.join(made.run_folder).join("journal.jsonl")).unwrap();
    let calls: Vec<Value> = journal
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter_map(|row| row.get("brain").cloned())
        .collect();
    let report = json!({
        "requested": id, "elapsed_ms": elapsed, "run_id": review["run_id"],
        "kb_release": review["kb_release"], "profile_hash": review["profile_hash"],
        "intent": review["intent"], "outcome": review["outcome"], "stage": review["stage"],
        "candidates": candidates,
        "chosen": slot["chosen"]["id"], "rank": slot["chosen"]["rank"], "why": slot["why"],
        "chosen_by": slot["chosen_by"], "rung": slot["rung"], "brain": review["brain"],
        "actions_sha256": review["plan"]["actions_sha256"], "calls": calls,
    });
    let bytes = serde_json::to_string_pretty(&report).unwrap();
    fs::write(root.join("comparison.json"), &bytes).unwrap();
    println!("{bytes}");
    assert_eq!(review["intent"], intent.as_str());
    assert_eq!(review["outcome"], "planned");
    assert!(calls.iter().all(|call| call["leaves_machine"] == false));
    let expected = if id == "none" { "none" } else { "local" };
    for purpose in ["check", "plan"] {
        assert!(calls.iter().any(|call| call["purpose"] == purpose
            && call["kind"] == expected
            && call["outcome"] == "action"));
    }
}
