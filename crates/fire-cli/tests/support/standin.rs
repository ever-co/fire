// SPDX-License-Identifier: Apache-2.0
//! A state root with the stand-in engine set up in it, for the tests of `fire serve`'s
//! engines: the program in an unpacked folder that accounts for itself, one registered
//! instance of it, and an `active.json` that names the instance.
//!
//! Nothing writes `active.json` yet — that is the run's publish step — so this writes one
//! with the types. The instance is registered by the supervisor itself, as a run would.

use std::io;
use std::path::Path;

use fire_engines::{Limits, Purpose, ReleaseFiles, Supervisor};
use fire_kb::verify::sha256_hex;
use fire_standin_engine::{COMPLETE_ROUTE, KEY_ENV, READY_ROUTE, REPORT_ENV};
use fire_state::{RelPath, StateDir, StateLock};
use fire_types::endpoint::{ActiveConfig, ActiveSlot};
use fire_types::ids::KbRef;
use fire_types::{MachineId, RunId, SCHEMA_VERSION, Timestamp, UnpackManifest, UnpackedFile};
use serde_json::json;

/// The model a client names.
pub(crate) const MODEL: &str = "model.standin";
/// The engine, as the release's adapter names it.
pub(crate) const ENGINE: &str = "engine.standin";
/// The body of the proof, a file of the release.
pub(crate) const PROOF_BODY: &str = "files/standin/proof.json";

/// A registration reads no release.
struct NoRelease;

impl ReleaseFiles for NoRelease {
    fn body(&self, _release: u64, path: &str) -> io::Result<Vec<u8>> {
        Err(io::Error::new(io::ErrorKind::NotFound, path.to_owned()))
    }
}

/// Sets the stand-in engine up under `root` and returns the configuration that names it,
/// which is also written to `active.json`.
///
/// `more` are further arguments of the engine. `proof`: the instance is proven with a
/// completion whose body is [`PROOF_BODY`] of release `release`, so a start reads the release.
/// `report`: where the engine writes down the arguments and the environment it was started
/// with, which is how a test learns the secret and the port nothing else may show.
// Not every test that includes this file calls both.
#[allow(dead_code)]
pub(crate) fn configure(
    root: &Path,
    lock: &StateLock,
    release: u64,
    more: &[&str],
    resident: bool,
    proof: bool,
    report: Option<&Path>,
) -> ActiveConfig {
    configure_claiming(root, lock, release, more, (resident, proof), report, None)
}

/// [`configure`], with the instance's claim stated: `None` claims nothing, as every instance
/// before M6 (spec F11, D-F11-52).
pub(crate) fn configure_claiming(
    root: &Path,
    lock: &StateLock,
    release: u64,
    more: &[&str],
    (resident, proof): (bool, bool),
    report: Option<&Path>,
    claim: Option<serde_json::Value>,
) -> ActiveConfig {
    let dir = StateDir::new(root);
    let folder = RelPath::new("engines/standin").unwrap();
    let program = format!("bin/standin{}", std::env::consts::EXE_SUFFIX);
    dir.ensure_dir(lock, &folder.join("bin").unwrap()).unwrap();
    let installed = dir.path(&folder.join(&program).unwrap());
    std::fs::copy(fire_standin_engine::binary(), &installed).unwrap();
    let bytes = std::fs::read(&installed).unwrap();
    let manifest = UnpackManifest::of_one(
        KbRef::from("artifact.standin"),
        sha256_hex(b"the archive").parse().unwrap(),
        vec![UnpackedFile {
            path: program.clone(),
            bytes: bytes.len() as u64,
            sha256: sha256_hex(&bytes).parse().unwrap(),
            executable: true,
        }],
    );
    std::fs::write(
        dir.path(&folder.join(".fire-manifest.json").unwrap()),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();

    let mut args = vec![
        json!("--port"),
        json!({ "late": "{port}" }),
        json!("--lifetime-s"),
        json!("120"),
    ];
    args.extend(more.iter().map(|argument| json!(argument)));
    let proof = if proof {
        json!([{ "http": { "method": "POST", "path": COMPLETE_ROUTE, "body_ref": PROOF_BODY },
                 "expect": { "status": 200, "json": { "path": "tokens", "non_empty": true } },
                 "timeout_s": 20 }])
    } else {
        json!([])
    };
    let mut env = json!({ KEY_ENV: { "late": "{upstream_key}" } });
    if let Some(report) = report {
        env[REPORT_ENV] = json!(report.to_string_lossy());
    }
    let (slot, api) = slot_and_api(more);
    let spec = serde_json::from_value(json!({
        "definition": "service.standin",
        "engine": ENGINE,
        "slot": slot,
        "model": MODEL,
        "artifact": "artifact.standin-model",
        "exec": {
            "bin": format!("{}/{program}", folder.as_str()),
            "args": args,
            "env": env
        },
        "ready": [{ "http": { "method": "GET", "path": READY_ROUTE },
                    "expect": { "status": 200, "json": { "path": "ready", "eq": true } },
                    "timeout_s": 20 }],
        "proof": proof,
        "stop": { "signal": "term", "grace_s": 2 },
        "restart": { "policy": "on-failure", "max_in_10_min": 2 },
        "serve": { "context": 4096, "sequences": 1 },
        "api": api,
        // A stand-in told to hold a connection to the test reaches it on the loopback address,
        // as its definition would say (spec F10, D-F10-65); otherwise it is kept off the network.
        "network": if more.contains(&"--hold") { json!("loopback") } else { json!(null) }
    }))
    .unwrap();
    let mut spec: fire_types::service::ServiceSpec = spec;
    if let Some(claim) = claim {
        spec.claim = Some(serde_json::from_value(claim).unwrap());
    }
    let run_id = RunId::generate();
    let service_id = {
        let mut supervisor =
            Supervisor::open(&dir, lock, &NoRelease, Purpose::Run, Limits::default());
        supervisor.register(spec, run_id, release).unwrap()
    };

    let active = ActiveConfig {
        schema_version: SCHEMA_VERSION,
        machine_id: MachineId::generate(),
        run_id,
        kb_release: release,
        at: Timestamp::now(),
        slots: vec![ActiveSlot {
            slot: slot.to_owned(),
            engine: KbRef::from(ENGINE),
            model: KbRef::from(MODEL),
            artifact: KbRef::from("artifact.standin-model"),
            service_id,
            context: Some(4096),
            sequences: 1,
            resident,
            knobs: fire_types::tuning::Configuration::new(),
        }],
        devices: Vec::new(),
        residency: None,
    };
    std::fs::write(
        root.join("active.json"),
        serde_json::to_vec(&active).unwrap(),
    )
    .unwrap();
    active
}

fn slot_and_api(more: &[&str]) -> (&'static str, serde_json::Value) {
    // The stand-in's job-body assertion is used by the video fixture.
    if more.contains(&"--expect-job-body") {
        (
            "video",
            json!({ "adapter": "submit_poll_fetch", "routes": ["videos"], "auth": "bearer" }),
        )
    } else {
        (
            "text",
            json!({ "adapter": "passthrough", "routes": ["chat", "completions"], "auth": "bearer" }),
        )
    }
}
