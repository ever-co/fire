// SPDX-License-Identifier: Apache-2.0
//! A container instance through a recording runtime (spec F10, D-F10-101 … D-F10-106,
//! A-F10-36).
//!
//! No test starts a container runtime: the supervisor is handed a `ContainerCalls` that keeps
//! images and containers in memory, writes down every call, and — in the runtime's place —
//! starts the stand-in engine on the published port, so that readiness, the loopback check and
//! the proof are asked of a real server.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

mod support;

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use std::io;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use fire_engines::containers::{ROOT_LABEL, SERVICE_LABEL, name_of, root_label};
use fire_engines::{
    Capture, Child, Confine, ContainerCalls, ContainerStart, DeviceMemoryReader, Found, LaunchSpec,
    Limits, Mount, Purpose, ReleaseFiles, Supervisor, SupervisorError,
};
use fire_net::loopback::{self, LoopbackLimits, LoopbackMethod, LoopbackRequest};
use fire_standin_engine::{COMPLETE_ROUTE, KEY_ENV, READY_ROUTE, SETTINGS_KEY};
use fire_state::{RelPath, SecretValue};
use fire_types::confine::ConfineNote;
use fire_types::ids::RunId;
use fire_types::measure::SampleScope;
use fire_types::service::{
    EndedBy, ExitPhase, InspectedContainer, ServiceSpec, ServiceState, StartError,
};
use fire_types::{ContainerRuntime, ServiceId};
use serde_json::{Value, json};
use support::Fixture;

static NEVER: AtomicBool = AtomicBool::new(false);

const PROOF_BODY: &str = "files/standin/proof.json";
const DIGEST: &str = "sha256:9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";

fn reference() -> String {
    format!("registry.example/standin@{DIGEST}")
}

struct Release;

impl ReleaseFiles for Release {
    fn body(&self, _release: u64, path: &str) -> io::Result<Vec<u8>> {
        if path == PROOF_BODY {
            Ok(br#"{"prompt":"say something"}"#.to_vec())
        } else {
            Err(io::Error::new(io::ErrorKind::NotFound, path.to_owned()))
        }
    }
}

fn limits() -> Limits {
    Limits {
        load_window: Duration::from_millis(220),
        ready_ask: Duration::from_millis(500),
        restart_pause: Duration::from_millis(50),
        ..Limits::default()
    }
}

/// No card's memory can be read: a claim on one is unknown, and the start goes on.
struct CardsSayNothing;

impl DeviceMemoryReader for CardsSayNothing {
    fn free(&self) -> Result<BTreeMap<String, u64>, String> {
        Err("the test's cards say nothing".to_owned())
    }
}

/// One container the recording runtime holds: its labels, and the stand-in engine it runs.
struct Held {
    labels: BTreeMap<String, String>,
    digest: String,
    engine: Option<Child>,
}

/// `argument` as a process on this machine takes it: a path inside the container is the path of
/// the mount it lies in. The stand-in engine runs beside the test, not in a container.
fn outside(container: &ContainerStart, argument: &str) -> String {
    for mount in &container.mounts {
        let under = argument.strip_prefix(&mount.target);
        if let Some(under) = under.filter(|under| under.is_empty() || under.starts_with('/')) {
            return format!("{}{under}", mount.source);
        }
    }
    argument.to_owned()
}

/// A runtime kept in memory.
struct Runtime<'f> {
    fixture: &'f Fixture,
    images: RefCell<BTreeMap<String, String>>,
    containers: RefCell<BTreeMap<String, Held>>,
    calls: RefCell<Vec<String>>,
    started: RefCell<Vec<ContainerStart>>,
    /// Simulate an unconfirmed stop without relying on process scheduling.
    stop_pending: Cell<bool>,
    /// It starts nothing, and repeats everything it was given in its refusal.
    refuses: bool,
}

impl<'f> Runtime<'f> {
    fn new(fixture: &'f Fixture) -> Self {
        Self {
            fixture,
            images: RefCell::new([(reference(), DIGEST.to_owned())].into()),
            containers: RefCell::new(BTreeMap::new()),
            calls: RefCell::new(Vec::new()),
            started: RefCell::new(Vec::new()),
            stop_pending: Cell::new(false),
            refuses: false,
        }
    }

    fn said(&self, call: String) {
        self.calls.borrow_mut().push(call);
    }

    fn calls(&self) -> Vec<String> {
        self.calls.borrow().clone()
    }

    /// A container left behind, labelled as `labels` say, with nothing running in it.
    fn left(&self, name: &str, labels: &[(&str, &str)]) {
        self.containers.borrow_mut().insert(
            name.to_owned(),
            Held {
                labels: labels
                    .iter()
                    .map(|(key, value)| ((*key).to_owned(), (*value).to_owned()))
                    .collect(),
                digest: DIGEST.to_owned(),
                engine: None,
            },
        );
    }
}

impl ContainerCalls for &Runtime<'_> {
    fn holds(&self, runtime: ContainerRuntime, reference: &str) -> Result<Option<String>, String> {
        self.said(format!("holds {runtime:?} {reference}"));
        Ok(self.images.borrow().get(reference).cloned())
    }

    fn start(
        &self,
        runtime: ContainerRuntime,
        container: &ContainerStart,
    ) -> Result<String, String> {
        self.said(format!("start {runtime:?} {}", container.name));
        self.started.borrow_mut().push(container.clone());
        if self.refuses {
            let mut given: Vec<String> = container
                .secrets
                .values()
                .map(|secret| secret.expose().to_owned())
                .collect();
            // The settings file in its own folder, too (D-F10-142).
            let in_its_folder = |argument: &&String| argument.starts_with("/fire/instance/");
            for argument in container.args.iter().filter(in_its_folder) {
                given.push(std::fs::read_to_string(outside(container, argument)).unwrap());
            }
            return Err(format!("it will not start with {}", given.join(" ")));
        }
        // In the runtime's place: the image's server, on the port published on this machine.
        let mut args = vec!["--port".to_owned(), container.publish.0.to_string()];
        args.extend(container.args.iter().map(|it| outside(container, it)));
        let folder = format!("runs/{}", container.name);
        let engine = self.fixture.launch(&LaunchSpec {
            args,
            // A runtime gives the container its `HOME`; the launcher sets the stand-in's own.
            env: container
                .env
                .iter()
                .filter(|(name, _)| *name != "HOME")
                .map(|(name, value)| (name.clone(), value.clone()))
                // A variable a runtime is given by its name has the value it was handed beside.
                .chain(
                    container
                        .secrets
                        .iter()
                        .map(|(name, secret)| (name.clone(), secret.expose().to_owned())),
                )
                .collect(),
            interpreter: BTreeMap::new(),
            folder: RelPath::new(&folder).unwrap(),
            log: RelPath::new(&format!("{folder}/logs/output.log")).unwrap(),
            capture: Capture::Bounded {
                keep_bytes: 1 << 20,
            },
            confine: Confine::Nothing,
            run_as: None,
        });
        self.containers.borrow_mut().insert(
            container.name.clone(),
            Held {
                labels: container.labels.clone(),
                digest: DIGEST.to_owned(),
                engine: Some(engine),
            },
        );
        Ok(format!("id-of-{}", container.name))
    }

    fn inspect(
        &self,
        runtime: ContainerRuntime,
        name: &str,
    ) -> Result<Option<InspectedContainer>, String> {
        self.said(format!("inspect {runtime:?} {name}"));
        let mut containers = self.containers.borrow_mut();
        Ok(containers.get_mut(name).map(|held| InspectedContainer {
            image_digest: Some(held.digest.clone()),
            started: Some("2026-11-17T10:00:00.123456789Z".to_owned()),
            running: held
                .engine
                .as_mut()
                .is_some_and(|engine| matches!(engine.poll(), Ok(None))),
            labels: held.labels.clone(),
        }))
    }

    fn stop(&self, runtime: ContainerRuntime, name: &str, grace: Duration) -> Result<(), String> {
        self.said(format!("stop {runtime:?} {name} {}", grace.as_secs()));
        if self.stop_pending.get() {
            return Err("stop not confirmed".to_owned());
        }
        if let Some(engine) = self
            .containers
            .borrow_mut()
            .get_mut(name)
            .and_then(|held| held.engine.as_mut())
        {
            engine.end().map_err(|error| error.to_string())?;
        }
        Ok(())
    }

    fn remove(&self, runtime: ContainerRuntime, name: &str) -> Result<(), String> {
        self.said(format!("rm {runtime:?} {name}"));
        self.containers.borrow_mut().remove(name);
        Ok(())
    }

    fn list(&self, runtime: ContainerRuntime, label: &str) -> Result<Vec<String>, String> {
        self.said(format!("list {runtime:?} {label}"));
        let (key, value) = label.split_once('=').unwrap();
        Ok(self
            .containers
            .borrow()
            .iter()
            .filter(|(_, held)| held.labels.get(key).map(String::as_str) == Some(value))
            .map(|(name, _)| name.clone())
            .collect())
    }
}

/// The stand-in engine as an image's server: what a recipe would have resolved on Linux.
fn spec(change: impl FnOnce(&mut Value)) -> ServiceSpec {
    let mut document = json!({
        "definition": "service.standin-box",
        "engine": "engine.standin",
        "slot": "text",
        "model": "model.standin",
        "artifact": "artifact.standin-model",
        "exec": {
            "container": {
                "runtime": "docker", "image": "artifact.standin-image",
                "reference": reference(), "port": 8080, "gpus": true
            },
            "args": ["--lifetime-s", "120", { "path": "engines/standin/notes.txt" },
                     { "prefix": "--notes=", "then": { "path": "engines/standin/notes.txt" } },
                     { "prefix": "--keep=", "then": { "late": "{state_dir}" } }],
            "env": { "EXAMPLE_LEVEL": "2" }
        },
        "ready": [{ "http": { "method": "GET", "path": READY_ROUTE },
                    "expect": { "status": 200, "json": { "path": "ready", "eq": true } },
                    "timeout_s": 20 }],
        "proof": [{ "http": { "method": "POST", "path": COMPLETE_ROUTE, "body_ref": PROOF_BODY },
                    "expect": { "status": 200, "json": { "path": "tokens", "non_empty": true } },
                    "timeout_s": 20 }],
        "stop": { "signal": "term", "grace_s": 2 },
        "restart": { "policy": "on-failure", "max_in_10_min": 2 },
        "serve": { "context": 4096, "sequences": 1 },
        "claim": [{ "device": "gpu:example", "pool": "vram", "bytes": 1000 }],
        "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "none" }
    });
    change(&mut document);
    serde_json::from_value(document).unwrap()
}

fn open<'a>(fixture: &'a Fixture, runtime: Option<&'a Runtime<'a>>) -> Supervisor<'a> {
    let mut supervisor = Supervisor::open(
        &fixture.dir,
        &fixture.lock,
        &Release,
        Purpose::Serve,
        limits(),
    );
    supervisor.read_card_memory_with(CardsSayNothing);
    if let Some(runtime) = runtime {
        supervisor.run_containers_with(runtime);
    }
    supervisor
}

fn start_error(error: &SupervisorError) -> StartError {
    error
        .start_failure()
        .unwrap_or_else(|| panic!("not a start failure: {error:?}"))
        .code
}

/// F19's A-F19-32 (D-F19-70): at a system root, over a recording account, a container instance's
/// folder is given to the account as an engine's is, the runtime is asked to run its process with
/// the account's ids and its home in the account's own folder, and `container.json` and the
/// status say the account. A-F19-42 (D-F19-79): what the start hands the container to read — a
/// model's blob in the store, which its runtime mounts — is shared with the account, and
/// nothing above it is passed through: a mount hands over the file, not the way to it.
#[test]
fn at_system_scope_a_container_instance_runs_as_the_account_with_its_own_home() {
    use fire_engines::account::{Account, FolderAct, plan, reads_plan};
    use fire_engines::env::System;
    use fire_engines::{RecordingAccount, RunAs};

    let root = tempfile::tempdir().unwrap();
    fire_state::layout::init_guarded(
        root.path(),
        &fire_state::InitOptions {
            scope: fire_types::InstallScope::System,
            version: "0.0.0".to_owned(),
            channel: fire_types::Channel::Edge,
        },
        Some(&fire_state::FakeGuard::default()),
    )
    .unwrap();
    let fixture = Fixture::at(root.path());
    let runtime = Runtime::new(&fixture);
    let recording = RecordingAccount {
        account: Some(Account {
            name: "engines".to_owned(),
            uid: 4242,
            gid: 4343,
            sid: None,
        }),
        starts: Some(RunAs {
            uid: 4242,
            gid: 4343,
            name: "engines",
            groups: [Some(44), None],
        }),
        ..RecordingAccount::default()
    };
    let mut supervisor = open(&fixture, Some(&runtime));
    supervisor.run_engines_as(&recording);
    let with_a_model = spec(|document| {
        let model = json!({ "prefix": "--model=", "then": { "path": "store/blobs/aa11" } });
        document["exec"]["args"].as_array_mut().unwrap().push(model);
    });
    let id = supervisor
        .register(with_a_model, RunId::generate(), 7)
        .unwrap();
    supervisor.start(id, &NEVER).unwrap();

    let start = runtime.started.borrow()[0].clone();
    assert_eq!(start.user.as_deref(), Some("4242:4343"));
    assert!(
        start
            .mounts
            .iter()
            .any(|mount| mount.target == "/fire/store/blobs/aa11" && mount.read_only),
        "{:?}",
        start.mounts
    );
    // The account's device groups go with it, and no other (D-F19-74).
    assert_eq!(start.groups, [44]);
    assert_eq!(
        start.env.get("HOME").map(String::as_str),
        Some("/fire/instance/home")
    );
    // The folder its program may write is the account's own (spec F10, D-F10-122): the
    // definition names it.
    let instance = RelPath::new(&format!("services/{id}")).unwrap();
    let state = RelPath::new(&format!("services/{id}/state")).unwrap();
    let mut expected = plan(
        fixture.dir.root(),
        &instance,
        System::HOST,
        None,
        Some(&state),
    );
    // Then what the start hands it: the blob's share alone, of the five acts an engine that
    // opens it by its path is given. The engine's own notes are in a tree the plan shares whole.
    let handed = [
        RelPath::new("engines/standin/notes.txt").unwrap(),
        RelPath::new("store/blobs/aa11").unwrap(),
    ];
    let for_the_blob = reads_plan(fixture.dir.root(), &handed).unwrap();
    assert_eq!(for_the_blob.len(), 5, "{for_the_blob:?}");
    expected.push(FolderAct::Share {
        path: fixture.dir.root().join("store/blobs/aa11"),
    });
    assert_eq!(for_the_blob.last(), expected.last());
    assert_eq!(recording.acts(), expected);
    let record: Value = serde_json::from_str(
        &std::fs::read_to_string(fixture.dir.path(&instance).join("container.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(record["account"], "engines", "{record}");
    assert_eq!(
        supervisor.status(id).unwrap().account.as_deref(),
        Some("engines")
    );
    supervisor.stop(id).unwrap();
}

/// A-F10-59 (D-F10-141): a container's start keeps the claim's floor as a program's does, and
/// below it the runtime is asked for no container.
#[test]
fn a_container_below_its_claims_floor_is_not_started() {
    const GIB: u64 = 1 << 30;
    let (_root, fixture) = Fixture::new();
    let runtime = Runtime::new(&fixture);
    let available = std::cell::Cell::new(110 * GIB);
    let mut supervisor = open(&fixture, Some(&runtime));
    supervisor.read_memory_with(|| fire_probe::SystemMemory {
        total_bytes: Some(120 * GIB),
        available_bytes: Some(available.get()),
    });
    let claiming = spec(|document| {
        document["claim"] = json!([{
            "device": "gpu:example", "pool": "unified", "bytes": 100 * GIB,
            "floor": { "bytes": 8 * GIB, "share_per_10000": 1500 }
        }]);
    });
    let id = supervisor.register(claiming, RunId::generate(), 7).unwrap();

    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::MemoryNotAvailable);
    let failure = error.start_failure().unwrap();
    // 16.5 GiB of the 110 stay available.
    assert_eq!(failure.kept_bytes, Some(33 * GIB / 2));
    assert!(runtime.started.borrow().is_empty(), "a container was made");

    available.set(118 * GIB);
    supervisor.start(id, &NEVER).unwrap();
    supervisor.stop(id).unwrap();
}

/// A-F10-53 (D-F10-124): a definition's shared-memory size is in the runtime's call and in the
/// instance's record; a definition that states none names none in either.
#[test]
fn a_containers_shared_memory_is_in_the_call_and_the_record_when_stated() {
    let (_root, fixture) = Fixture::new();
    let runtime = Runtime::new(&fixture);
    let mut supervisor = open(&fixture, Some(&runtime));
    let sized = supervisor
        .register(
            spec(|document| document["exec"]["container"]["shm_mib"] = json!(2048)),
            RunId::generate(),
            7,
        )
        .unwrap();
    let plain = supervisor
        .register(spec(|_| {}), RunId::generate(), 7)
        .unwrap();
    supervisor.start(sized, &NEVER).unwrap();
    supervisor.stop(sized).unwrap();
    supervisor.start(plain, &NEVER).unwrap();
    supervisor.stop(plain).unwrap();
    let started = runtime.started.borrow().clone();
    assert_eq!(
        started
            .iter()
            .map(|start| start.shm_mib)
            .collect::<Vec<_>>(),
        [Some(2048), None]
    );
    let record = |id| -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(fixture.path(&format!("services/{id}/service.json"))).unwrap(),
        )
        .unwrap()
    };
    assert_eq!(record(sized)["exec"]["container"]["shm_mib"], json!(2048));
    assert!(record(plain)["exec"]["container"].get("shm_mib").is_none());
}

/// A-F10-52 (D-F10-123): a container instance handed its model as a folder is given the folder
/// read-only, once, where its place under the state root says, and the value names its path
/// inside — whole, after a literal and as an environment value; the instance's own folder,
/// which holds the folder it may write, is the one mount it may write to.
#[test]
fn a_models_folder_is_mounted_read_only_in_a_container_and_named_by_its_path_inside() {
    let (_root, fixture) = Fixture::new();
    let runtime = Runtime::new(&fixture);
    let mut supervisor = open(&fixture, Some(&runtime));
    let folder = "store/folders/9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
    let id = supervisor
        .register(
            spec(|document| {
                document["exec"]["args"] = json!([
                    "--lifetime-s",
                    "120",
                    { "path": folder },
                    { "prefix": "--weights-dir=", "then": { "path": folder } },
                    { "prefix": "--keep=", "then": { "late": "{state_dir}" } }
                ]);
                document["exec"]["env"]["EXAMPLE_MODEL"] = json!({ "path": folder });
            }),
            RunId::generate(),
            7,
        )
        .unwrap();
    supervisor.start(id, &NEVER).unwrap();

    let start = runtime.started.borrow()[0].clone();
    let here = |relative: &str| {
        fixture
            .dir
            .path(&RelPath::new(relative).unwrap())
            .to_string_lossy()
            .into_owned()
    };
    let inside = format!("/fire/{folder}");
    assert_eq!(
        start.mounts,
        [
            Mount {
                source: here(&format!("services/{id}")),
                target: "/fire/instance".to_owned(),
                read_only: false,
            },
            Mount {
                source: here(folder),
                target: inside.clone(),
                read_only: true,
            },
        ]
    );
    assert_eq!(
        start.args,
        [
            "--lifetime-s".to_owned(),
            "120".to_owned(),
            inside.clone(),
            format!("--weights-dir={inside}"),
            "--keep=/fire/instance/state".to_owned(),
        ]
    );
    assert_eq!(start.env.get("EXAMPLE_MODEL"), Some(&inside));
    supervisor.stop(id).unwrap();
}

#[test]
fn a_tuning_restart_can_finish_a_stop_that_timed_out() {
    // A-F10-61. A failed trial must neither lose the old handle nor start a second engine.
    let (_root, fixture) = Fixture::new();
    let runtime = Runtime::new(&fixture);
    let mut supervisor = open(&fixture, Some(&runtime));
    let trial = spec(|_| {});
    let id = supervisor
        .register(trial.clone(), RunId::generate(), 7)
        .unwrap();
    supervisor.start(id, &NEVER).unwrap();
    runtime.stop_pending.set(true);
    assert!(matches!(
        supervisor.restart_as(id, &trial, &NEVER),
        Err(SupervisorError::Container(_))
    ));
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Stopping);
    assert!(supervisor.upstream(id).is_none());
    assert_eq!(supervisor.held().devices[0].held_bytes, 1000);
    assert_eq!(runtime.started.borrow().len(), 1);
    assert!(
        fixture
            .path(&format!("services/{id}/container.json"))
            .is_file()
    );

    runtime.stop_pending.set(false);
    supervisor.restart_as(id, &trial, &NEVER).unwrap();
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Ready);
    assert_eq!(runtime.started.borrow().len(), 2);
}

#[test]
fn a_late_exit_after_a_stop_is_not_a_crash() {
    // A-F10-61. The runtime confirms the end after the initial stop already returned.
    let (_root, fixture) = Fixture::new();
    let runtime = Runtime::new(&fixture);
    let mut supervisor = open(&fixture, Some(&runtime));
    let id = supervisor
        .register(spec(|_| {}), RunId::generate(), 7)
        .unwrap();
    supervisor.start(id, &NEVER).unwrap();
    runtime.stop_pending.set(true);
    assert!(supervisor.stop(id).is_err());
    runtime.stop_pending.set(false);
    (&runtime)
        .stop(ContainerRuntime::Docker, &name_of(id), Duration::ZERO)
        .unwrap();
    supervisor.tend();
    let status = supervisor.status(id).unwrap();
    assert_eq!(status.state, ServiceState::Stopped);
    let exit = status.last_exit.unwrap();
    assert_eq!((exit.phase, exit.by), (ExitPhase::Stopping, EndedBy::Fire));
    assert_eq!(status.restarts, 0);
    assert!(!supervisor.restart_pending(id));
    assert_eq!(supervisor.held().devices.len(), 0);
    assert!(
        !fixture
            .path(&format!("services/{id}/container.json"))
            .exists()
    );
    assert_eq!(runtime.started.borrow().len(), 1);
    supervisor.start(id, &NEVER).unwrap();
    assert_eq!(runtime.started.borrow().len(), 2);
}

/// A-F10-36: a container instance is run with its name, its two labels, the image by its digest,
/// its one port and its mounts; it is ready and proven against the published port; it holds no
/// process of Fire's; it is stopped with its grace and removed, and its release is not claimed
/// as seen.
#[test]
fn a_container_instance_is_run_proven_stopped_and_removed() {
    let (_root, fixture) = Fixture::new();
    let runtime = Runtime::new(&fixture);
    let mut supervisor = open(&fixture, Some(&runtime));
    let id = supervisor
        .register(spec(|_| {}), RunId::generate(), 7)
        .unwrap();

    let started = supervisor.start(id, &NEVER).unwrap();
    assert!(started.proven);
    assert_eq!(started.port_attempts, 1);
    assert_eq!(started.load.process.scope, SampleScope::Container);
    assert_eq!(started.load.process.cpu_ms, None);

    // What the runtime was asked, typed: never a word of its command line.
    let start = runtime.started.borrow()[0].clone();
    let name = name_of(id);
    assert_eq!(start.name, name);
    assert_eq!(
        start.labels,
        BTreeMap::from([
            (ROOT_LABEL.to_owned(), root_label(fixture.dir.root())),
            (SERVICE_LABEL.to_owned(), id.to_string()),
        ])
    );
    assert_eq!(start.reference, reference());
    assert_eq!(start.publish, (started.port, 8080));
    assert!(start.gpus);
    assert_eq!(
        start.env.get("EXAMPLE_LEVEL").map(String::as_str),
        Some("2")
    );
    let here = |relative: &str| {
        fixture
            .dir
            .path(&RelPath::new(relative).unwrap())
            .to_string_lossy()
            .into_owned()
    };
    assert_eq!(
        start.mounts,
        [
            Mount {
                source: here(&format!("services/{id}")),
                target: "/fire/instance".to_owned(),
                read_only: false,
            },
            Mount {
                source: here("engines/standin/notes.txt"),
                target: "/fire/engines/standin/notes.txt".to_owned(),
                read_only: true,
            },
        ]
    );
    // A path is handed as the container sees it, after a literal as much as whole and
    // mounted once; and the folder the instance may write is inside its own, which is
    // mounted read-write and was made before the start (spec F04, D-F04-172; D-F10-122).
    assert_eq!(
        start.args,
        [
            "--lifetime-s",
            "120",
            "/fire/engines/standin/notes.txt",
            "--notes=/fire/engines/standin/notes.txt",
            "--keep=/fire/instance/state"
        ]
    );
    assert!(fixture.path(&format!("services/{id}/state")).is_dir());
    assert!(
        fixture
            .path(&format!("services/{id}/container.json"))
            .is_file()
    );
    assert!(!fixture.path(&format!("services/{id}/pid.json")).exists());

    // Its status: no process of Fire's, and its network said to be the runtime's.
    let status = supervisor.status(id).unwrap();
    assert_eq!(status.pid, None);
    assert_eq!(
        status.confinement.unwrap().notes,
        [ConfineNote::NotAsked, ConfineNote::ContainerNetwork]
    );
    assert_eq!(supervisor.sample(id).unwrap().scope, SampleScope::Container);

    // Unloaded: stopped with its grace, removed, and its card's release not claimed as seen.
    let released = supervisor.unload(id).unwrap();
    assert!(!released.observed);
    let calls = runtime.calls();
    let stop = calls
        .iter()
        .position(|call| call == &format!("stop Docker {name} 2"));
    let remove = calls
        .iter()
        .rposition(|call| call == &format!("rm Docker {name}"));
    assert!(stop.is_some() && remove > stop, "{calls:?}");
    assert!(runtime.containers.borrow().is_empty());
    assert!(
        !fixture
            .path(&format!("services/{id}/container.json"))
            .exists()
    );
}

/// A-F10-36: an image the runtime does not hold by the pin's digest is `MANIFEST_MISMATCH`,
/// and nothing is started: a start never pulls.
#[test]
fn an_image_not_held_by_its_digest_starts_nothing() {
    let (_root, fixture) = Fixture::new();
    let runtime = Runtime::new(&fixture);
    runtime
        .images
        .borrow_mut()
        .insert(reference(), "sha256:another".to_owned());
    let mut supervisor = open(&fixture, Some(&runtime));
    let id = supervisor
        .register(spec(|_| {}), RunId::generate(), 7)
        .unwrap();
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::ManifestMismatch);
    runtime.images.borrow_mut().clear();
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::ManifestMismatch);
    assert!(runtime.started.borrow().is_empty());
}

/// D-F10-106: a supervisor handed no way to a runtime refuses a container instance's start.
#[test]
fn without_a_runtime_a_container_instance_is_not_started() {
    let (_root, fixture) = Fixture::new();
    let mut supervisor = open(&fixture, None);
    let id = supervisor
        .register(spec(|_| {}), RunId::generate(), 7)
        .unwrap();
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::LifecycleNotBuilt);
}

/// D-F10-102: a record runs one of a program and a container.
#[test]
fn a_container_instance_is_registered_only_as_one() {
    let (_root, fixture) = Fixture::new();
    let mut supervisor = open(&fixture, None);
    let both = spec(|document| {
        document["exec"]["bin"] = json!("engines/standin/notes.txt");
    });
    let error = supervisor.register(both, RunId::generate(), 7).unwrap_err();
    assert!(
        matches!(error, SupervisorError::NotRegistrable(_)),
        "{error:?}"
    );
}

/// A-F10-36, D-F10-105: a supervisor that is handed its runtime stops and removes the container
/// of its own root a Fire left behind, and leaves another root's alone.
#[test]
fn a_supervisor_removes_its_roots_leftover_container_and_no_other() {
    let (_root, fixture) = Fixture::new();
    let id: ServiceId = {
        let mut supervisor = open(&fixture, None);
        supervisor
            .register(spec(|_| {}), RunId::generate(), 7)
            .unwrap()
    };
    let ours = root_label(fixture.dir.root());
    let runtime = Runtime::new(&fixture);
    let name = name_of(id);
    runtime.left(
        &name,
        &[
            (ROOT_LABEL, ours.as_str()),
            (SERVICE_LABEL, &id.to_string()),
        ],
    );
    runtime.left(
        "ever-fire-elsewhere",
        &[(ROOT_LABEL, "another-root"), (SERVICE_LABEL, "svc_other")],
    );
    let supervisor = open(&fixture, Some(&runtime));
    let found: Vec<_> = supervisor
        .reconciled()
        .iter()
        .map(|reconciliation| (reconciliation.service_id, reconciliation.found))
        .collect();
    assert_eq!(found, [(id, Found::ContainerRemoved)]);
    let calls = runtime.calls();
    assert!(calls.contains(&format!("list Docker {ROOT_LABEL}={ours}")));
    assert!(calls.contains(&format!("rm Docker {name}")));
    assert!(
        !calls
            .iter()
            .any(|call| call.contains("ever-fire-elsewhere")),
        "{calls:?}"
    );
    assert_eq!(
        runtime.containers.borrow().keys().collect::<Vec<_>>(),
        ["ever-fire-elsewhere"]
    );
}

// ── a container's secret in its environment (D-F10-132) ──────────────────────

/// What a server that reads its key from its environment only asks for. The stand-in engine is
/// one, and it then refuses every request that does not present the key.
fn keyed(document: &mut Value) {
    document["exec"]["env"][KEY_ENV] = json!({ "late": "{upstream_key}" });
    document["api"]["auth"] = json!("bearer");
}

/// The status the engine on `port` answers, asked with `bearer` or with no credential.
fn asked(port: u16, bearer: Option<&str>) -> u16 {
    let request = LoopbackRequest {
        method: LoopbackMethod::Get,
        path: READY_ROUTE,
        bearer,
        content_type: None,
        accept: None,
        body: b"",
    };
    let limits = LoopbackLimits {
        connect: Duration::from_secs(3),
        total: Duration::from_secs(5),
        body_bytes: 4096,
    };
    loopback::ask(port, &request, &limits).unwrap().status
}

/// Every file under the state root that holds `text`.
fn files_holding(fixture: &Fixture, text: &str) -> Vec<PathBuf> {
    let mut holding = Vec::new();
    let mut folders = vec![fixture.dir.root().to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                folders.push(path);
                continue;
            }
            // The lock's own file cannot be read while it is held, on some systems.
            let bytes = std::fs::read(&path).unwrap_or_default();
            if String::from_utf8_lossy(&bytes).contains(text) {
                holding.push(path);
            }
        }
    }
    holding
}

/// A-F10-58 (D-F10-132): a container whose server reads its key from a variable is registered,
/// started and proven with it; the key is apart from all that becomes the runtime's command, and
/// in no file of Fire's; and a start Fire makes again has a key of its own.
#[test]
fn a_container_is_handed_its_key_by_the_name_of_its_variable() {
    let (_root, fixture) = Fixture::new();
    let runtime = Runtime::new(&fixture);
    let mut supervisor = open(&fixture, Some(&runtime));
    let id = supervisor
        .register(spec(keyed), RunId::generate(), 7)
        .unwrap();
    let started = supervisor.start(id, &NEVER).unwrap();
    assert!(started.proven);

    let key_now = |supervisor: &Supervisor<'_>| {
        let secret = supervisor.upstream(id).unwrap().secret.unwrap();
        secret.expose().to_owned()
    };
    let first = key_now(&supervisor);
    assert_eq!(first.len(), 64, "256 bits, written as hexadecimal");
    // The engine was given it: it answers whoever presents it, and nobody else.
    assert_eq!(asked(started.port, Some(&first)), 200);
    assert_eq!(asked(started.port, None), 401);

    let start = runtime.started.borrow()[0].clone();
    assert_eq!(
        start.secrets,
        BTreeMap::from([(KEY_ENV.to_owned(), SecretValue::new(&first))])
    );
    assert!(!start.env.contains_key(KEY_ENV));
    // Neither the other values, the arguments, the labels nor the mounts hold it, and a start
    // that is written out does not show it.
    let written = format!("{start:?}");
    assert!(!written.contains(&first), "{written}");
    assert!(runtime.calls().iter().all(|call| !call.contains(&first)));

    // The record names the reference, and no file of the state root holds the value: the
    // record, `container.json`, the logs, and no file made for the secret.
    let record = std::fs::read(fixture.path(&format!("services/{id}/service.json"))).unwrap();
    let record: Value = serde_json::from_slice(&record).unwrap();
    assert_eq!(
        record["exec"]["env"][KEY_ENV],
        json!({ "late": "{upstream_key}" })
    );
    assert_eq!(files_holding(&fixture, &first), Vec::<PathBuf>::new());
    let key_file = fixture.path(&format!("services/{id}/upstream.key"));
    assert!(!key_file.exists());

    // The container ends by itself, and Fire starts it again: another container, another key.
    let name = name_of(id);
    let calls: &dyn ContainerCalls = &&runtime;
    calls
        .stop(ContainerRuntime::Docker, &name, Duration::ZERO)
        .unwrap();
    let deadline = Instant::now() + support::SOON;
    while runtime.started.borrow().len() < 2 || supervisor.upstream(id).is_none() {
        assert!(Instant::now() < deadline, "it was not started again");
        supervisor.tend();
        std::thread::sleep(Duration::from_millis(20));
    }
    let second = key_now(&supervisor);
    assert_ne!(second, first);
    let again = runtime.started.borrow()[1].clone();
    assert_eq!(again.secrets[KEY_ENV].expose(), second);
    let port = supervisor.upstream(id).unwrap().port;
    assert_eq!(asked(port, Some(&second)), 200);
    assert_eq!(asked(port, Some(&first)), 401);

    supervisor.stop(id).unwrap();
    assert!(runtime.containers.borrow().is_empty());
    assert_eq!(files_holding(&fixture, &second), Vec::<PathBuf>::new());
}

/// D-F10-132: a runtime that refuses and repeats what it was given does not bring the key into
/// the supervisor's log.
#[test]
fn a_runtimes_refusal_does_not_write_the_key_into_a_log() {
    let (_root, fixture) = Fixture::new();
    let runtime = Runtime {
        refuses: true,
        ..Runtime::new(&fixture)
    };
    let mut supervisor = open(&fixture, Some(&runtime));
    let id = supervisor
        .register(spec(keyed), RunId::generate(), 7)
        .unwrap();
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::SpawnRefused);

    let key = runtime.started.borrow()[0].secrets[KEY_ENV].clone();
    let log = fixture.path(&format!("services/{id}/logs/supervisor.log"));
    let log = std::fs::read_to_string(log).unwrap();
    assert!(log.contains("the runtime did not start it"), "{log}");
    assert_eq!(files_holding(&fixture, key.expose()), Vec::<PathBuf>::new());
}

/// D-F10-13, D-F10-132: a container's secret is one whole environment value or a file. As an
/// argument, whole or after a literal, or as a part of a longer value it would stand in the
/// runtime's command; and a name the runtime reads as more than one variable is no name.
#[test]
fn a_containers_key_is_refused_anywhere_but_in_a_variable_of_its_own() {
    let (_root, fixture) = Fixture::new();
    let mut supervisor = open(&fixture, None);
    let whole = || json!({ "late": "{upstream_key}" });
    let joined = || json!({ "prefix": "key=", "then": { "late": "{upstream_key}" } });
    let argument = |value: Value| {
        spec(|document| {
            let args = document["exec"]["args"].as_array_mut().unwrap();
            args.push(value);
        })
    };
    let variable = |name: &str, value: Value| {
        spec(|document| {
            document["exec"]["env"][name] = value;
        })
    };
    for refused in [
        argument(whole()),
        argument(joined()),
        variable("EXAMPLE_KEY", joined()),
        variable("EXAMPLE_*", whole()),
        variable("EXAMPLE KEY", whole()),
    ] {
        let written = format!("{:?}", refused.exec);
        let error = supervisor
            .register(refused, RunId::generate(), 7)
            .unwrap_err();
        assert!(
            matches!(error, SupervisorError::NotRegistrable(_)),
            "{written}: {error:?}"
        );
    }
    // The same name with a value that is no secret is as it was: nothing is taken by name.
    supervisor
        .register(variable("EXAMPLE_*", json!("2")), RunId::generate(), 7)
        .unwrap();
}

// ── a container's secret in a settings file (D-F10-142) ──────────────────────

/// What a server that reads its key from a settings file only asks for. The stand-in engine is
/// one, and it then refuses every request that does not present the key.
fn with_settings(document: &mut Value) {
    let args = document["exec"]["args"].as_array_mut().unwrap();
    args.push(json!("--settings"));
    args.push(json!({ "late": "{upstream_key_file}" }));
    document["exec"]["key_file"] = json!({ "text_before": SETTINGS_KEY, "name_ends": ".yaml" });
    document["api"]["auth"] = json!("bearer");
}

/// A-F10-60 (D-F10-142): a container whose server reads its key from a settings file is started
/// and proven with it. The runtime's command names the file and never the key; the file is in
/// the form the definition states, its owner's alone, and the one file that holds the key; a
/// start Fire makes again writes another key; and the file goes with the container.
#[test]
fn a_container_is_handed_its_key_in_a_settings_file() {
    let (_root, fixture) = Fixture::new();
    let runtime = Runtime::new(&fixture);
    let mut supervisor = open(&fixture, Some(&runtime));
    let id = supervisor
        .register(spec(with_settings), RunId::generate(), 7)
        .unwrap();
    let started = supervisor.start(id, &NEVER).unwrap();
    assert!(started.proven);

    let key_now = |supervisor: &Supervisor<'_>| {
        let secret = supervisor.upstream(id).unwrap().secret.unwrap();
        secret.expose().to_owned()
    };
    let first = key_now(&supervisor);
    assert_eq!(asked(started.port, Some(&first)), 200);
    assert_eq!(asked(started.port, None), 401);

    let file = fixture.path(&format!("services/{id}/upstream.key.yaml"));
    assert_eq!(
        std::fs::read_to_string(&file).unwrap(),
        format!("api-key: {first}")
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&file).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }
    assert_eq!(files_holding(&fixture, &first), std::slice::from_ref(&file));

    let start = runtime.started.borrow()[0].clone();
    assert!(
        start
            .args
            .contains(&"/fire/instance/upstream.key.yaml".to_owned()),
        "{:?}",
        start.args
    );
    assert!(start.secrets.is_empty());
    let written = format!("{start:?}");
    assert!(!written.contains(&first), "{written}");

    // The container ends by itself, and Fire starts it again: another key in the same file.
    let calls: &dyn ContainerCalls = &&runtime;
    calls
        .stop(ContainerRuntime::Docker, &name_of(id), Duration::ZERO)
        .unwrap();
    let deadline = Instant::now() + support::SOON;
    while runtime.started.borrow().len() < 2 || supervisor.upstream(id).is_none() {
        assert!(Instant::now() < deadline, "it was not started again");
        supervisor.tend();
        std::thread::sleep(Duration::from_millis(20));
    }
    let second = key_now(&supervisor);
    assert_ne!(second, first);
    assert_eq!(files_holding(&fixture, &first), Vec::<PathBuf>::new());
    assert_eq!(files_holding(&fixture, &second), [file]);

    supervisor.stop(id).unwrap();
    assert_eq!(files_holding(&fixture, &second), Vec::<PathBuf>::new());
}

/// D-F10-142: a runtime that refuses and quotes the settings file does not bring the key into
/// the supervisor's log, and the file does not outlive the refusal.
#[test]
fn a_runtime_that_quotes_the_settings_file_does_not_write_the_key_into_a_log() {
    let (_root, fixture) = Fixture::new();
    let runtime = Runtime {
        refuses: true,
        ..Runtime::new(&fixture)
    };
    let mut supervisor = open(&fixture, Some(&runtime));
    let id = supervisor
        .register(spec(with_settings), RunId::generate(), 7)
        .unwrap();
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::SpawnRefused);

    let log = fixture.path(&format!("services/{id}/logs/supervisor.log"));
    let log = std::fs::read_to_string(log).unwrap();
    let quoted = log
        .lines()
        .find_map(|line| line.split_once("it will not start with "));
    let (_, quoted) = quoted.unwrap_or_else(|| panic!("{log}"));
    assert!(quoted.contains("api-key"), "{log}");
    let longest = quoted
        .split(|found: char| !found.is_ascii_hexdigit())
        .map(str::len)
        .max();
    assert!(longest < Some(64), "a key is in the log: {log}");
    assert!(
        !fixture
            .path(&format!("services/{id}/upstream.key.yaml"))
            .exists()
    );
}
