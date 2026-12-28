// SPDX-License-Identifier: Apache-2.0
//! `container` and the `fetch` of an image, through a recording runtime (spec F04, D-F04-87,
//! D-F04-131, A-F04-62).
//!
//! No test starts a container runtime: the executor is handed a `Containers` that keeps images
//! and containers in memory and writes down every call it was asked, so the argument array a
//! runtime would be started with is compared word for word.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::too_many_lines)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use fire_kb::test_support::{BundleBuilder, sample_files};
use fire_kb::{JsonFacts, Release};
use fire_net::NetError;
use fire_net::download::{Opened, Request, Transport};
use fire_recipe::exec::{
    Approved, Executor, History, Inverse, Models, RunEnd, Setup, StateRecorder,
};
use fire_recipe::{
    Cancel, Capabilities, ContainerEnd, Containers, FactsNow, InspectedContainer, Limits, Silent,
    Sources, check, digest, resolve, select,
};
use fire_state::{RunHandle, RunStore, SecretValue, StateDir, StateLock, replay, standing};
use fire_store::{FetchOptions, Via};
use fire_types::action::{ActionBody, Grants};
use fire_types::kb::{BundleManifest, IndexName, RecipeEntry};
use fire_types::{
    ActionCode, ContainerRuntime, MachineId, RunKind, RunRecord, RunState, SafetyClass, UndoAction,
};
use serde_json::{Value, json};

/// The image's pin: its digest is the one a runtime must hold.
const DIGEST: &str = "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
const IMAGE: &str = "registry.example/box";

fn reference() -> String {
    format!("{IMAGE}@sha256:{DIGEST}")
}

fn provenance() -> Value {
    json!({ "status": "derived",
            "derived_from": [{ "url": "https://example.org/readme", "read": "2026-11-16" }] })
}

/// A made-up recipe that fetches an image and runs it once, removed when it ends.
fn once() -> Value {
    json!({
        "schema": "ever-fire/recipe@1",
        "id": "engine.box/install", "subject": "engine.box", "verb": "install",
        "summary": "Fetch the made-up image and run it once.",
        "variants": [{
            "id": "linux", "when": { "fact": "os.family", "eq": "linux" },
            "priority": 50, "provenance": provenance(),
            "steps": [
                { "id": "image", "kind": "fetch", "artifact": "example.box" },
                { "id": "once", "kind": "container", "image": "example.box",
                  "run": { "args": ["--example", "4"], "env": { "EXAMPLE_LEVEL": "2" },
                           "devices": ["dri"], "gpus": "all",
                           "volumes": [{ "source": "models/box", "target": "/models",
                                         "read_only": true }] },
                  "expect": { "exit": 0 } }
            ],
            "rollback": "auto"
        }]
    })
}

/// A made-up recipe that keeps a container, publishing a port.
fn kept() -> Value {
    let mut recipe = once();
    recipe["id"] = json!("engine.box/serve");
    recipe["verb"] = json!("serve");
    recipe["variants"][0]["steps"] = json!([
        { "id": "kept", "kind": "container", "image": "example.box",
          "run": { "remove": false, "ports": [{ "host": 18080, "container": 8080 }] } }
    ]);
    recipe
}

fn entry(recipe: &Value, class: &str) -> Value {
    json!({
        "path": "engines/box/recipes/x.yaml", "recipe": recipe, "safety": class, "consent": [],
        "variants": [{ "id": "linux", "safety": class, "consent": [], "second_reviewer": false,
                       "downloads": [], "download_bytes": 0 }]
    })
}

fn files() -> BTreeMap<String, Vec<u8>> {
    let mut files = sample_files();
    let path = IndexName::Artifacts.bundle_path();
    let mut artifacts: Value = serde_json::from_slice(&files[&path]).unwrap();
    artifacts["items"].as_array_mut().unwrap().push(json!({
        "group": "example",
        "pin": {
            "id": "example.box", "kind": "container-image", "image": IMAGE,
            "bytes": 1000, "sha256": DIGEST, "licence": "MIT", "supply_chain": "hashed-archive"
        },
        "bundle_path": null
    }));
    files.insert(path, serde_json::to_vec(&artifacts).unwrap());
    files.insert(
        IndexName::Recipes.bundle_path(),
        serde_json::to_vec(&json!({
            "schema": "ever-fire/kb@1", "index": "recipes",
            "items": [entry(&once(), "S2"), entry(&kept(), "S2"), entry(&instance(), "S2")]
        }))
        .unwrap(),
    );
    files.insert(
        IndexName::Services.bundle_path(),
        serde_json::to_vec(&json!({
            "schema": "ever-fire/kb@1", "index": "services", "items": [box_server()]
        }))
        .unwrap(),
    );
    files
}

/// A made-up definition of `engine.boxed` whose server runs as a container (spec F10, D-F10-81).
fn box_server() -> Value {
    json!({
        "engine": "engine.boxed",
        "service": {
            "id": "box-server", "lifecycle": "managed",
            "exec": {
                "container": { "image": "example.box", "port": 8080, "gpus": "all" },
                "args": ["--example", "4"],
                "env": { "EXAMPLE_LEVEL": "2", "EXAMPLE_KEY": "{upstream_key}" }
            },
            "ready": [{ "http": { "method": "GET", "path": fire_standin_engine::READY_ROUTE },
                        "expect": { "status": 200 }, "timeout_s": 20 }],
            "stop": { "signal": "term", "grace_s": 2 },
            "restart": { "policy": "on-failure", "max_in_10_min": 3 },
            "memory_claim": "none",
            "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "bearer" }
        }
    })
}

/// A made-up recipe that fetches the image and registers the server that runs in it, on any
/// system: where it is refused is resolve's to say.
fn instance() -> Value {
    let mut recipe = once();
    recipe["id"] = json!("engine.boxed/install");
    recipe["subject"] = json!("engine.boxed");
    recipe["variants"][0]["when"] = json!({ "fact": "os.arch", "eq": "x86_64" });
    recipe["variants"][0]["steps"] = json!([
        { "id": "image", "kind": "fetch", "artifact": "example.box" },
        { "id": "register", "kind": "service", "op": "register", "service": "box-server" }
    ]);
    recipe
}

struct World {
    _folder: tempfile::TempDir,
    dir: StateDir,
    lock: StateLock,
    release: Arc<Release>,
}

fn world() -> World {
    let folder = tempfile::tempdir().unwrap();
    let files = files();
    let mut builder = BundleBuilder::new().release(9);
    builder.files = files.clone();
    let bundle = builder.build();
    let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    let release = Release::load(manifest, bundle.manifest_sha256.clone(), &files).unwrap();
    World {
        dir: StateDir::new(folder.path()),
        lock: StateLock::acquire(folder.path(), "test", "0").unwrap(),
        _folder: folder,
        release,
    }
}

fn machine(installed: &[&str]) -> JsonFacts {
    JsonFacts::new(json!({
        "os": { "family": "linux", "arch": "x86_64",
                "container": { "inside": false, "installed": installed } }
    }))
}

struct Now(JsonFacts);

impl FactsNow for Now {
    fn read(&mut self) -> Box<dyn fire_kb::Facts + '_> {
        Box::new(&self.0)
    }
}

struct Nowhere;

impl Transport for Nowhere {
    fn open(&self, request: &Request<'_>) -> fire_net::Result<Opened> {
        Err(NetError::NotHttps(request.url.to_owned()))
    }
}

/// A runtime kept in memory: its images by reference, its containers by name, every call.
struct Recording {
    images: RefCell<BTreeMap<String, String>>,
    containers: RefCell<BTreeMap<String, String>>,
    calls: RefCell<Vec<String>>,
    /// The digest a pull leaves the image at. `None`: the one it was pulled by.
    pulled_as: Option<String>,
    /// How a container it runs ends.
    end: ContainerEnd,
    /// What happens on the machine while a container it runs is running.
    meanwhile: Option<Box<dyn Fn()>>,
    /// The variables a detached start was handed beside its words, with their values.
    beside: RefCell<Vec<(String, String)>>,
}

fn runtime() -> Recording {
    Recording {
        images: RefCell::new(BTreeMap::new()),
        containers: RefCell::new(BTreeMap::new()),
        calls: RefCell::new(Vec::new()),
        pulled_as: None,
        end: ContainerEnd::Exited {
            code: Some(0),
            output: b"ready\n".to_vec(),
        },
        meanwhile: None,
        beside: RefCell::new(Vec::new()),
    }
}

impl Recording {
    fn said(&self, call: String) {
        self.calls.borrow_mut().push(call);
    }

    fn calls(&self, starting: &str) -> Vec<String> {
        self.calls
            .borrow()
            .iter()
            .filter(|call| call.starts_with(starting))
            .cloned()
            .collect()
    }
}

impl Containers for Recording {
    fn holds(&self, runtime: ContainerRuntime, reference: &str) -> Result<Option<String>, String> {
        self.said(format!("holds {runtime:?} {reference}"));
        Ok(self.images.borrow().get(reference).cloned())
    }

    fn pull(&self, runtime: ContainerRuntime, reference: &str) -> Result<(), String> {
        self.said(format!("pull {runtime:?} {reference}"));
        let digest = self.pulled_as.clone().unwrap_or_else(|| {
            reference
                .split_once('@')
                .map(|(_, digest)| digest.to_owned())
                .unwrap()
        });
        self.images
            .borrow_mut()
            .insert(reference.to_owned(), digest);
        Ok(())
    }

    fn remove_image(&self, runtime: ContainerRuntime, reference: &str) -> Result<(), String> {
        self.said(format!("rmi {runtime:?} {reference}"));
        self.images.borrow_mut().remove(reference);
        Ok(())
    }

    fn run(
        &self,
        runtime: ContainerRuntime,
        (name, args): (&str, &[String]),
        _timeout: Duration,
        _cancel: &Cancel,
    ) -> Result<ContainerEnd, String> {
        self.said(format!("run {runtime:?} {}", args.join(" ")));
        let made_from = args
            .iter()
            .find_map(|arg| arg.split_once('@').map(|(_, digest)| digest.to_owned()))
            .unwrap();
        self.containers
            .borrow_mut()
            .insert(name.to_owned(), made_from);
        if let Some(meanwhile) = &self.meanwhile {
            meanwhile();
        }
        Ok(self.end.clone())
    }

    fn exists(&self, runtime: ContainerRuntime, name: &str) -> Result<Option<String>, String> {
        self.said(format!("exists {runtime:?} {name}"));
        Ok(self.containers.borrow().get(name).cloned())
    }

    fn remove(&self, runtime: ContainerRuntime, name: &str) -> Result<(), String> {
        self.said(format!("rm {runtime:?} {name}"));
        self.containers.borrow_mut().remove(name);
        Ok(())
    }

    fn run_detached(
        &self,
        runtime: ContainerRuntime,
        (name, args): (&str, &[String]),
        secrets: &[(&str, &str)],
    ) -> Result<String, String> {
        self.said(format!("run-detached {runtime:?} {}", args.join(" ")));
        self.beside.borrow_mut().extend(
            secrets
                .iter()
                .map(|(name, secret)| ((*name).to_owned(), (*secret).to_owned())),
        );
        let made_from = args
            .iter()
            .find_map(|arg| arg.split_once('@').map(|(_, digest)| digest.to_owned()))
            .unwrap_or_default();
        self.containers
            .borrow_mut()
            .insert(name.to_owned(), made_from);
        Ok(format!("id-of-{name}"))
    }

    fn inspect(
        &self,
        runtime: ContainerRuntime,
        name: &str,
    ) -> Result<Option<InspectedContainer>, String> {
        self.said(format!("inspect {runtime:?} {name}"));
        Ok(self
            .containers
            .borrow()
            .get(name)
            .map(|digest| InspectedContainer {
                image_digest: Some(digest.clone()),
                started: Some("2026-11-17T10:00:00.123456789Z".to_owned()),
                running: true,
                labels: [("co.ever.fire.service".to_owned(), name.to_owned())].into(),
            }))
    }

    fn stop(&self, runtime: ContainerRuntime, name: &str, grace: Duration) -> Result<(), String> {
        self.said(format!("stop {runtime:?} {name} {}", grace.as_secs()));
        Ok(())
    }

    fn list(&self, runtime: ContainerRuntime, label: &str) -> Result<Vec<String>, String> {
        self.said(format!("list {runtime:?} {label}"));
        Ok(self.containers.borrow().keys().cloned().collect())
    }
}

/// Spec F04 A-F04-70 (D-F04-150): the four calls a container instance needs are recorded with
/// their arguments and answered as the fake holds things.
#[test]
fn the_four_calls_of_a_container_instance_are_recorded_and_answered() {
    let fake = runtime();
    let runtime = ContainerRuntime::Podman;
    let args: Vec<String> = ["run", "--detach", "image@sha256:abc"]
        .iter()
        .map(|word| (*word).to_owned())
        .collect();
    assert_eq!(
        fake.run_detached(runtime, ("ever-fire-svc_x", &args), &[])
            .unwrap(),
        "id-of-ever-fire-svc_x"
    );
    let seen = fake.inspect(runtime, "ever-fire-svc_x").unwrap().unwrap();
    assert_eq!(seen.image_digest.as_deref(), Some("sha256:abc"));
    assert!(seen.running);
    assert_eq!(fake.inspect(runtime, "absent").unwrap(), None);
    assert_eq!(
        fake.list(runtime, "co.ever.fire.root=abc").unwrap(),
        ["ever-fire-svc_x"]
    );
    fake.stop(runtime, "ever-fire-svc_x", Duration::from_secs(10))
        .unwrap();
    assert_eq!(
        fake.calls(""),
        [
            "run-detached Podman run --detach image@sha256:abc",
            "inspect Podman ever-fire-svc_x",
            "inspect Podman absent",
            "list Podman co.ever.fire.root=abc",
            "stop Podman ever-fire-svc_x 10",
        ]
    );
}

fn grants() -> Grants {
    serde_json::from_value(json!({
        "approval": { "by": "user", "at": "2026-11-16T10:00:00.000Z" },
        "consent": [], "max_class": "S2"
    }))
    .unwrap()
}

fn new_run(world: &World) -> RunHandle<'_> {
    RunStore::new(&world.dir)
        .create(
            &world.lock,
            &RunRecord::new(MachineId::generate(), RunKind::Setup, RunState::Execute),
        )
        .unwrap()
}

/// The actions of `recipe` for a machine with `installed` runtimes.
fn actions(world: &World, recipe: &Value) -> Vec<fire_types::action::Action> {
    let listed: RecipeEntry = serde_json::from_value(entry(recipe, "S2")).unwrap();
    let typed = fire_recipe::read(&listed).unwrap();
    let facts = machine(&["docker", "podman"]);
    let build = Capabilities::m4("linux", false)
        .with_runtimes(&[ContainerRuntime::Docker, ContainerRuntime::Podman]);
    let selection = select(&typed, &world.release, &facts, &build);
    resolve(&typed, &selection, &Sources::of(&facts), &world.release, 1)
        .unwrap()
        .actions
}

/// Carries `list` out over `world` through `containers`.
fn go(
    world: &World,
    run: &RunHandle<'_>,
    list: &[fire_types::action::Action],
    containers: Option<&dyn Containers>,
) -> RunEnd {
    let mut now = Now(machine(&["docker"]));
    let transport = Nowhere;
    let mut executor = Executor::new(
        Setup {
            dir: &world.dir,
            lock: &world.lock,
            release: &world.release,
            run: run.run_id(),
            via: Via::network(&transport),
            fetch: FetchOptions::default(),
            limits: Limits::default(),
        },
        &mut now,
    );
    if let Some(containers) = containers {
        executor = executor.with_containers(containers);
    }
    let mut recorder =
        StateRecorder::open(&world.dir, &world.lock, run, RunState::Execute).unwrap();
    let approved = digest(list);
    executor.run(
        &Approved {
            actions: list,
            digest: Some(&approved),
            grants: &grants(),
        },
        &History::read(run).unwrap(),
        &mut recorder,
        &Cancel::new(),
        &mut Silent,
    )
}

fn undo(world: &World, run: &RunHandle<'_>, containers: &dyn Containers) {
    let report = replay(
        run,
        &world.lock,
        RunState::RollingBack,
        &mut Inverse::new(&world.dir, &world.lock, Models::Keep).with_containers(containers),
    )
    .unwrap();
    assert!(report.failed.is_none(), "{report:?}");
}

/// A-F04-62: an image pulled by its digest and removed by the undo; a container run once with the
/// argument array of D-F04-87, judged as a `run` step is, and removed when it ended.
#[test]
fn an_image_is_pulled_by_its_digest_and_a_container_runs_with_its_argument_array() {
    let world = world();
    let list = actions(&world, &once());
    assert!(matches!(
        list[0].body(),
        ActionBody::PullImage {
            runtime: ContainerRuntime::Docker,
            ..
        }
    ));
    assert_eq!(list[0].safety(), SafetyClass::S2);
    let ActionBody::Container { remove, gpus, .. } = list[1].body() else {
        panic!("not a container: {:?}", list[1].body());
    };
    assert!(*remove && *gpus);
    assert_eq!(list[1].safety(), SafetyClass::S1);

    let fake = runtime();
    let run = new_run(&world);
    assert_eq!(go(&world, &run, &list, Some(&fake)), RunEnd::Done);
    assert_eq!(fake.calls("pull"), [format!("pull Docker {}", reference())]);
    let name = format!("ever-fire-{}-2", run.run_id());
    let ran = fake.calls("run");
    assert_eq!(ran.len(), 1);
    let root = world.dir.root().join("models").join("box");
    let expected: Vec<String> = [
        "run",
        "Docker",
        "run",
        "--detach",
        "--pull",
        "never",
        "--name",
        &name,
        "--label",
        &format!("co.ever.fire.run={}", run.run_id()),
        "--network",
        "none",
        "-v",
        &format!("{}:/models:ro", root.display()),
        "--device",
        "/dev/dri",
        "--gpus",
        "all",
        "-e",
        "EXAMPLE_LEVEL=2",
        &reference(),
        "--example",
        "4",
    ]
    .map(str::to_owned)
    .to_vec();
    assert_eq!(ran[0], expected.join(" "));
    // Removed once it ended, and nothing recorded for it: only the image has a record.
    assert_eq!(fake.calls("rm"), [format!("rm Docker {name}")]);
    let records = run.read_undo().unwrap().0;
    assert_eq!(records.len(), 1);
    assert!(matches!(records[0].action, UndoAction::RemoveImage { .. }));
    assert_eq!(records[0].safety, SafetyClass::S2);
    // What it wrote is the step's log.
    let journal = run.read_journal().unwrap().0;
    let result = journal
        .iter()
        .rfind(|line| line.outputs.get("action") == Some(&json!(2)))
        .unwrap();
    assert_eq!(result.outputs["exit"], json!(0));
    let log = result.outputs["log"].as_str().unwrap();
    assert_eq!(
        std::fs::read(world.dir.root().join(log)).unwrap(),
        b"ready\n"
    );

    // A second run finds the image in place and pulls nothing.
    let again = new_run(&world);
    assert_eq!(go(&world, &again, &list, Some(&fake)), RunEnd::Done);
    assert_eq!(fake.calls("pull").len(), 1);
    assert_eq!(again.read_undo().unwrap().0.len(), 0);

    // The undo removes the image the run pulled.
    undo(&world, &run, &fake);
    assert_eq!(fake.calls("rmi"), [format!("rmi Docker {}", reference())]);
    assert!(fake.images.borrow().is_empty());
    assert!(!standing(&run).unwrap().has_open_effects());
}

/// A-F04-62: an image whose digest after the pull is not the pin's is `DIGEST_MISMATCH`, and is
/// removed again; a container that ends with another code than the recipe's is a failure.
#[test]
fn an_image_of_another_digest_is_removed_and_a_container_is_judged() {
    let world = world();
    let list = actions(&world, &once());
    let wrong = Recording {
        pulled_as: Some("sha256:0000".to_owned()),
        ..runtime()
    };
    let run = new_run(&world);
    assert_eq!(
        go(&world, &run, &list, Some(&wrong)),
        RunEnd::Failed {
            n: 1,
            code: ActionCode::DigestMismatch
        }
    );
    assert_eq!(wrong.calls("rmi").len(), 1);
    assert!(wrong.images.borrow().is_empty());
    assert!(!standing(&run).unwrap().has_open_effects());

    let failing = Recording {
        end: ContainerEnd::Exited {
            code: Some(3),
            output: Vec::new(),
        },
        ..runtime()
    };
    let other = new_run(&world);
    assert_eq!(
        go(&world, &other, &list, Some(&failing)),
        RunEnd::Failed {
            n: 2,
            code: ActionCode::ExitUnexpected
        }
    );
    // Removed all the same.
    assert_eq!(failing.calls("rm").len(), 1);
}

/// A-F04-62: a kept container is the effect, recorded as `remove_container`, found in place by a
/// second run and removed by the undo; it publishes its port on the loopback address.
#[test]
fn a_kept_container_is_recorded_found_in_place_and_removed_by_the_undo() {
    let world = world();
    let fake = runtime();
    fake.images
        .borrow_mut()
        .insert(reference(), format!("sha256:{DIGEST}"));
    let list = actions(&world, &kept());
    assert_eq!(list[0].safety(), SafetyClass::S2);
    let run = new_run(&world);
    assert_eq!(go(&world, &run, &list, Some(&fake)), RunEnd::Done);
    let ran = fake.calls("run");
    assert!(ran[0].contains(" -p 127.0.0.1:18080:8080 "), "{ran:?}");
    assert!(!ran[0].contains("--network none"));
    assert!(
        fake.calls("rm").is_empty(),
        "a kept container is not removed"
    );
    let records = run.read_undo().unwrap().0;
    assert_eq!(records.len(), 1);
    let name = format!("ever-fire-{}-1", run.run_id());
    assert_eq!(
        records[0].action,
        UndoAction::RemoveContainer { name: name.clone() }
    );

    // A second call of the same run runs nothing more: the action is done.
    assert_eq!(go(&world, &run, &list, Some(&fake)), RunEnd::Done);
    assert_eq!(fake.calls("run").len(), 1);
    // A container of the action's name made from that image is in place, and nothing is
    // recorded for it.
    let again = new_run(&world);
    fake.containers.borrow_mut().insert(
        format!("ever-fire-{}-1", again.run_id()),
        format!("sha256:{DIGEST}"),
    );
    assert_eq!(go(&world, &again, &list, Some(&fake)), RunEnd::Done);
    assert_eq!(fake.calls("run").len(), 1);
    assert_eq!(again.read_undo().unwrap().0.len(), 0);
    fake.containers
        .borrow_mut()
        .remove(&format!("ever-fire-{}-1", again.run_id()));
    // The undo removes the one the run kept.
    undo(&world, &run, &fake);
    assert_eq!(fake.calls("rm"), [format!("rm Docker {name}")]);
    assert!(fake.containers.borrow().is_empty());
}

/// A-F04-62: a `ref: port` is refused by `check` for a container; a machine with no runtime
/// passes the variant over; a run given no runtime does not start the list.
#[test]
fn what_a_container_may_not_be_is_refused_before_anything_runs() {
    let world = world();
    let mut by_parameter = kept();
    by_parameter["params"] = json!({ "port": { "type": "ref", "ref": "port", "from": "plan" } });
    by_parameter["variants"][0]["steps"][0]["run"]["ports"] =
        json!([{ "host": "{port}", "container": 8080 }]);
    let listed: RecipeEntry = serde_json::from_value(entry(&by_parameter, "S2")).unwrap();
    let typed = fire_recipe::read(&listed).unwrap();
    let findings = check(&typed, &world.release);
    assert!(
        findings
            .iter()
            .any(|finding| finding.field.ends_with("run.ports.0.host")),
        "{findings:?}"
    );

    let listed: RecipeEntry = serde_json::from_value(entry(&once(), "S2")).unwrap();
    let typed = fire_recipe::read(&listed).unwrap();
    let facts = machine(&[]);
    let selection = select(
        &typed,
        &world.release,
        &facts,
        &Capabilities::m4("linux", false),
    );
    assert!(selection.variant().is_none());
    assert_eq!(selection.reasons()[0].code, ActionCode::StepKindNotBuilt);

    let list = actions(&world, &once());
    let run = new_run(&world);
    assert!(matches!(
        go(&world, &run, &list, None),
        RunEnd::Refused {
            code: ActionCode::StepKindNotBuilt,
            ..
        }
    ));
    assert_eq!(run.read_undo().unwrap().0.len(), 0);
}

// ── a container as an instance (spec F10, D-F10-101, D-F10-102) ──────────────

/// The register of [`instance`] on a machine of `family` that reports `installed` runtimes.
fn registered(
    world: &World,
    family: &str,
    installed: &[&str],
) -> Result<Vec<fire_types::action::Action>, fire_recipe::Refused> {
    let listed: RecipeEntry = serde_json::from_value(entry(&instance(), "S2")).unwrap();
    let typed = fire_recipe::read(&listed).unwrap();
    let facts = JsonFacts::new(json!({
        "os": { "family": family, "arch": "x86_64",
                "container": { "inside": false, "installed": installed } },
        "plan": { "context": 4096, "sequences": 1 }
    }));
    let runtimes: Vec<ContainerRuntime> = installed
        .iter()
        .map(|word| serde_json::from_value(json!(word)).unwrap())
        .collect();
    let build = Capabilities::m4(family, false).with_runtimes(&runtimes);
    let selection = select(&typed, &world.release, &facts, &build);
    let mut sources = Sources::of(&facts);
    sources.slot = Some("text");
    sources.model = Some(fire_recipe::ModelSource {
        id: fire_types::KbRef::from("model.box"),
        artifact: fire_types::KbRef::from("example.box-model"),
        parts: BTreeMap::new(),
        folder: false,
    });
    sources.serve = Some(fire_types::estimate::ServeFacts {
        context: Some(4096),
        sequences: Some(1),
        ..fire_types::estimate::ServeFacts::default()
    });
    resolve(&typed, &selection, &sources, &world.release, 1).map(|resolved| resolved.actions)
}

/// Spec F10, A-F10-36 (D-F10-102, D-F10-81): on Linux, with a runtime Fire starts, a definition
/// that runs as a container is registered with the image by the pin's digest, the port inside
/// and the cards; elsewhere it is `LIFECYCLE_NOT_BUILT`; with no runtime its variant is passed
/// over.
#[test]
fn a_server_that_runs_as_a_container_is_registered_on_linux_only() {
    let world = world();
    let list = registered(&world, "linux", &["docker"]).unwrap();
    let ActionBody::Service {
        spec: Some(spec), ..
    } = list[1].body()
    else {
        panic!("not a register: {:?}", list[1].body());
    };
    assert_eq!(spec.exec.bin, "");
    assert_eq!(
        spec.exec.container,
        Some(fire_types::service::RecordedContainer {
            runtime: ContainerRuntime::Docker,
            image: fire_types::KbRef::from("example.box"),
            reference: reference(),
            port: 8080,
            gpus: true,
            shm_mib: None,
        })
    );
    // The record names no program at all, and the secret by its reference (D-F10-132).
    let written = serde_json::to_value(spec.as_ref()).unwrap();
    assert!(written["exec"].get("bin").is_none(), "{written}");
    assert_eq!(
        written["exec"]["env"]["EXAMPLE_KEY"],
        json!({ "late": "{upstream_key}" })
    );

    let refused = registered(&world, "windows", &["docker"]).unwrap_err();
    assert_eq!(refused.code(), ActionCode::LifecycleNotBuilt, "{refused:?}");

    let listed: RecipeEntry = serde_json::from_value(entry(&instance(), "S2")).unwrap();
    let typed = fire_recipe::read(&listed).unwrap();
    let selection = select(
        &typed,
        &world.release,
        &machine(&[]),
        &Capabilities::m4("linux", false),
    );
    assert!(selection.variant().is_none());
    assert_eq!(selection.reasons()[0].code, ActionCode::StepKindNotBuilt);
}

/// Spec F10, A-F10-36 (D-F10-101): an instance's container is run through the run's own
/// `Containers`, with the array a step's is written by — detached, never pulled, labelled with
/// its root and itself, its one port on the loopback address only, its folders — and the other
/// calls reach the same runtime.
#[test]
fn an_instance_is_run_with_the_words_a_step_is_and_its_one_port_on_the_loopback_address() {
    use fire_engines::{ContainerCalls, ContainerStart, Mount};

    let fake = runtime();
    let calls = fire_recipe::exec::InstanceContainers(&fake);
    let start = ContainerStart {
        name: "ever-fire-svc_x".to_owned(),
        labels: [
            ("co.ever.fire.root".to_owned(), "abc".to_owned()),
            ("co.ever.fire.service".to_owned(), "svc_x".to_owned()),
        ]
        .into(),
        reference: reference(),
        publish: (41000, 8080),
        mounts: vec![
            Mount {
                source: "/state/services/svc_x".to_owned(),
                target: "/fire/instance".to_owned(),
                read_only: false,
            },
            Mount {
                source: "/state/models/box.bin".to_owned(),
                target: "/fire/models/box.bin".to_owned(),
                read_only: true,
            },
        ],
        gpus: true,
        shm_mib: Some(512),
        env: [("EXAMPLE_LEVEL".to_owned(), "2".to_owned())].into(),
        secrets: [("EXAMPLE_KEY".to_owned(), SecretValue::new("a-secret-value"))].into(),
        args: vec![
            "--example-file".to_owned(),
            "/fire/models/box.bin".to_owned(),
        ],
        user: None,
        groups: Vec::new(),
    };
    assert_eq!(
        calls.start(ContainerRuntime::Docker, &start).unwrap(),
        "id-of-ever-fire-svc_x"
    );
    let expected: Vec<String> = [
        "run-detached",
        "Docker",
        "run",
        "--detach",
        "--pull",
        "never",
        "--name",
        "ever-fire-svc_x",
        "--label",
        "co.ever.fire.root=abc",
        "--label",
        "co.ever.fire.service=svc_x",
        "-p",
        "127.0.0.1:41000:8080",
        "-v",
        "/state/services/svc_x:/fire/instance",
        "-v",
        "/state/models/box.bin:/fire/models/box.bin:ro",
        "--gpus",
        "all",
        // The definition's shared memory (spec F10, D-F10-124).
        "--shm-size",
        "512m",
        "-e",
        "EXAMPLE_LEVEL=2",
        // The secret's variable by its name, its value beside the words (spec F10, D-F10-132).
        "-e",
        "EXAMPLE_KEY",
        &reference(),
        "--example-file",
        "/fire/models/box.bin",
    ]
    .map(str::to_owned)
    .to_vec();
    assert_eq!(fake.calls("run-detached"), [expected.join(" ")]);
    assert_eq!(
        *fake.beside.borrow(),
        [("EXAMPLE_KEY".to_owned(), "a-secret-value".to_owned())]
    );

    assert!(
        calls
            .inspect(ContainerRuntime::Docker, "ever-fire-svc_x")
            .unwrap()
            .is_some()
    );
    calls
        .stop(
            ContainerRuntime::Docker,
            "ever-fire-svc_x",
            Duration::from_secs(2),
        )
        .unwrap();
    calls
        .remove(ContainerRuntime::Docker, "ever-fire-svc_x")
        .unwrap();
    assert_eq!(
        calls
            .list(ContainerRuntime::Docker, "co.ever.fire.root=abc")
            .unwrap(),
        Vec::<String>::new()
    );
    assert_eq!(
        calls.holds(ContainerRuntime::Docker, &reference()).unwrap(),
        None
    );
    assert_eq!(
        fake.calls("")[1..],
        [
            "inspect Docker ever-fire-svc_x".to_owned(),
            "stop Docker ever-fire-svc_x 2".to_owned(),
            "rm Docker ever-fire-svc_x".to_owned(),
            "list Docker co.ever.fire.root=abc".to_owned(),
            format!("holds Docker {}", reference()),
        ]
    );
}

// ── at a system root, a `container` step under the engines' account (spec F19, D-F19-75) ──

/// The account every system root of this test process uses. No test of this file starts a
/// process — the runtime is a recording one — so the ids are made up on every system. Roots of
/// the other tests hold no install record, and read no account.
fn step_account() -> &'static fire_engines::RecordingAccount {
    static ACCOUNT: std::sync::OnceLock<fire_engines::RecordingAccount> =
        std::sync::OnceLock::new();
    let account = ACCOUNT.get_or_init(|| fire_engines::RecordingAccount {
        account: Some(fire_engines::account::Account {
            name: "engines".to_owned(),
            uid: 4242,
            gid: 4343,
            sid: None,
        }),
        starts: Some(fire_engines::RunAs {
            uid: 4242,
            gid: 4343,
            name: "engines",
            groups: [Some(109), Some(44)],
        }),
        ..fire_engines::RecordingAccount::default()
    });
    let _ = fire_engines::account::use_in_this_process(Box::new(account));
    account
}

/// F19's A-F19-37 (D-F19-75): at a system root a `container` step's read-only folder is shared
/// and its writable one made and the account's own before the runtime is asked; the `run` array
/// names the account's ids and its device groups after the name; once the container ended the
/// writable folder is given back and, in `models/`, shared again; the outputs say the account.
/// At user scope nothing of it is done.
#[test]
fn at_a_system_root_a_container_step_runs_as_the_account_and_gives_its_folders_back() {
    use fire_engines::account::FolderAct;

    let account = step_account();
    let mut recipe = once();
    recipe["variants"][0]["steps"][1]["run"]["volumes"] = json!([
        { "source": "models/box", "target": "/models", "read_only": true },
        { "source": "models/out", "target": "/out", "read_only": false }
    ]);
    let world = world();
    drop(world.lock);
    let root = world.dir.root().to_path_buf();
    fire_state::layout::init_guarded(
        &root,
        &fire_state::InitOptions {
            scope: fire_types::InstallScope::System,
            version: "0.0.0".to_owned(),
            channel: fire_types::Channel::Edge,
        },
        Some(&fire_state::FakeGuard::default()),
    )
    .unwrap();
    let world = World {
        lock: StateLock::acquire(&root, "test", "0").unwrap(),
        ..world
    };
    let list = actions(&world, &recipe);
    let fake = runtime();
    let run = new_run(&world);
    assert_eq!(go(&world, &run, &list, Some(&fake)), RunEnd::Done);

    let name = format!("ever-fire-{}-2", run.run_id());
    let ran = fake.calls("run");
    assert_eq!(ran.len(), 1);
    assert!(
        ran[0].contains(&format!(
            "--name {name} --user 4242:4343 --group-add 109 --group-add 44 --label"
        )),
        "{}",
        ran[0]
    );
    assert!(root.join("models/out").is_dir(), "made for the step");
    let acts: Vec<FolderAct> = account
        .acts()
        .into_iter()
        .filter(|act| act.path().starts_with(&root))
        .collect();
    assert_eq!(
        acts,
        [
            FolderAct::Share {
                path: root.join("models/box")
            },
            FolderAct::Own {
                path: root.join("models/out"),
                mode: 0o700
            },
            FolderAct::GiveBack {
                path: root.join("models/out")
            },
            FolderAct::Share {
                path: root.join("models/out")
            },
        ]
    );
    let journal = run.read_journal().unwrap().0;
    let result = journal
        .iter()
        .rfind(|line| line.outputs.get("action") == Some(&json!(2)))
        .unwrap();
    assert_eq!(result.outputs["account"], "engines", "{:?}", result.outputs);

    // At user scope the same step asks nothing of the account, and the array names no user.
    let plain = self::world();
    let list = actions(&plain, &recipe);
    let fake = runtime();
    let run = new_run(&plain);
    assert_eq!(go(&plain, &run, &list, Some(&fake)), RunEnd::Done);
    assert!(!fake.calls("run")[0].contains("--user"));
    assert!(
        !account
            .acts()
            .iter()
            .any(|act| act.path().starts_with(plain.dir.root()))
    );
}

/// F19's A-F19-37 (D-F19-75), Linux and macOS: what was in a writable folder before the step is
/// Fire's and passes the owner check; an entry another account owns that appears while the
/// container runs — here whatever the test makes, to an account of made-up ids — fails the step
/// with `PATH_REFUSED` although the container ended well; the folder is given back all the same,
/// and the entry that is a hard link is gone from it while the file it named is where it was.
#[cfg(unix)]
#[test]
fn a_container_steps_folder_that_gains_an_entry_of_another_account_is_refused() {
    use fire_engines::account::FolderAct;

    let account = step_account();
    let mut recipe = once();
    recipe["variants"][0]["steps"][1]["run"]["volumes"] = json!([
        { "source": "models/kept", "target": "/out", "read_only": false }
    ]);
    let system_root = || {
        let world = world();
        drop(world.lock);
        let root = world.dir.root().to_path_buf();
        fire_state::layout::init_guarded(
            &root,
            &fire_state::InitOptions {
                scope: fire_types::InstallScope::System,
                version: "0.0.0".to_owned(),
                channel: fire_types::Channel::Edge,
            },
            Some(&fire_state::FakeGuard::default()),
        )
        .unwrap();
        std::fs::create_dir_all(root.join("models/kept")).unwrap();
        std::fs::write(root.join("models/kept/there"), "before the step").unwrap();
        let lock = StateLock::acquire(&root, "test", "0").unwrap();
        (World { lock, ..world }, root)
    };

    // Nothing appears while the container runs: what was there before passes.
    let (world, _root) = system_root();
    let list = actions(&world, &recipe);
    let fake = runtime();
    let run = new_run(&world);
    assert_eq!(go(&world, &run, &list, Some(&fake)), RunEnd::Done);

    // A hard link to a file elsewhere appears while it runs.
    let (world, root) = system_root();
    let list = actions(&world, &recipe);
    let elsewhere = root.join("secret");
    std::fs::write(&elsewhere, "kept elsewhere").unwrap();
    let (original, linked) = (elsewhere.clone(), root.join("models/kept/linked"));
    let fake = Recording {
        meanwhile: Some(Box::new(move || {
            std::fs::hard_link(&original, &linked).unwrap();
        })),
        ..runtime()
    };
    let run = new_run(&world);
    assert_eq!(
        go(&world, &run, &list, Some(&fake)),
        RunEnd::Failed {
            n: 2,
            code: ActionCode::PathRefused
        }
    );
    assert_eq!(fake.calls("run").len(), 1, "the container ran");
    assert!(!root.join("models/kept/linked").exists());
    assert_eq!(
        std::fs::read_to_string(&elsewhere).unwrap(),
        "kept elsewhere"
    );
    assert!(root.join("models/kept/there").is_file());
    // Given back all the same, and shared again in `models/`.
    let acts: Vec<FolderAct> = account
        .acts()
        .into_iter()
        .filter(|act| act.path().starts_with(&root))
        .collect();
    assert_eq!(
        acts[acts.len() - 2..],
        [
            FolderAct::GiveBack {
                path: root.join("models/kept")
            },
            FolderAct::Share {
                path: root.join("models/kept")
            },
        ]
    );
}
