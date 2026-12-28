// SPDX-License-Identifier: Apache-2.0
//! The executor carrying out the kinds that change the machine for every user, through the
//! helper's own library over a system kept in memory (spec F04, D-F04-74, A-F04-33, A-F04-41).
//!
//! The helper here is `fire_helper::Helper`, the very checks the binary runs, over
//! `FakeSystem`: nothing is elevated, installed, set or restarted on the machine the tests run
//! on. Its ledger is a folder of the test's own.

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::assert_is_empty
)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use fire_helper::{FakeSystem, Handled, Helper, HelperLimits, Ledger};
use fire_kb::test_support::{BundleBuilder, NOW, sample_files};
use fire_kb::{JsonFacts, Release, TrustedKeys};
use fire_net::NetError;
use fire_net::download::{Opened, Request, Transport};
use fire_recipe::exec::{
    Approved, Executor, History, Inverse, Models, RunEnd, Setup, StateRecorder,
};
use fire_recipe::{
    Cancel, Capabilities, Elevated, Elevation, FactsNow, Limits, Personal, Recorder, RollBack,
    Silent, Sources, Waiting, digest, preview, resolve, select,
};
use fire_state::{RunHandle, RunStore, StateDir, StateLock, replay};
use fire_store::{FetchOptions, Via};
use fire_types::action::{Action, ActionBody, Binding, Grants};
use fire_types::helper::LedgerEvent;
use fire_types::kb::{BundleManifest, IndexName, RecipeEntry, Sha256Hex};
use fire_types::recipe::{PkgManager, SettingValue};
use fire_types::undo::BeforeState;
use fire_types::{
    ActionCode, Channel, ElevationPrompt, JournalKind, KbRef, MachineId, RunId, RunKind, RunRecord,
    RunState, SafetyClass, StepPhase, StepResult, UndoAction, UndoKind, UndoRecord,
};
use serde_json::{Value, json};

const RELEASE: u64 = 7;

fn provenance() -> Value {
    json!({ "status": "derived",
            "derived_from": [{ "url": "https://example.org/readme", "read": "2026-11-14" }] })
}

fn recipe() -> Value {
    json!({
        "schema": "ever-fire/recipe@1",
        "id": "driver.example/install", "subject": "driver.example", "verb": "install",
        "summary": "Install the made-up runtime and tune the machine for it.",
        "variants": [{
            "id": "linux", "when": { "fact": "os.family", "eq": "linux" },
            "priority": 50, "provenance": provenance(),
            "steps": [
                { "id": "packages", "kind": "pkg", "manager": "apt",
                  "packages": [{ "name": "example-runtime", "version": "1.2-1" }] },
                { "id": "tuning", "kind": "os_setting", "setting": "sysctl",
                  "key": "vm.example", "value": 5 }
            ],
            "rollback": "auto"
        }]
    })
}

fn index(name: IndexName, items: Value) -> Vec<u8> {
    serde_json::to_vec(
        &json!({ "schema": "ever-fire/kb@1", "index": name.as_str(), "items": items }),
    )
    .unwrap()
}

/// A made-up recipe that installs a package and then needs the machine to restart.
fn restarting() -> Value {
    let mut recipe = recipe();
    recipe["id"] = json!("driver.example/configure");
    recipe["verb"] = json!("configure");
    recipe["variants"][0]["steps"] = json!([
        { "id": "packages", "kind": "pkg", "manager": "apt",
          "packages": [{ "name": "example-runtime", "version": "1.2-1" }] },
        { "id": "restart", "kind": "reboot", "reason": "reason.example" }
    ]);
    recipe
}

/// A made-up recipe of one step: `step`, under the id `id`.
fn one_step(id: &str, step: &Value) -> Value {
    let mut recipe = recipe();
    recipe["id"] = json!(id);
    recipe["subject"] = json!(id.split('/').next().unwrap());
    recipe["verb"] = json!(id.split('/').nth(1).unwrap());
    recipe["variants"][0]["steps"] = json!([step]);
    recipe
}

/// A setting of the person's own profile (class S2).
fn person_setting() -> Value {
    one_step(
        "driver.person/configure",
        &json!({ "id": "variable", "kind": "os_setting", "setting": "user_env",
                 "key": "EXAMPLE_VARIABLE", "value": "on" }),
    )
}

/// The account the person's own process runs as, in the tests of lingering.
const PERSON: &str = "person";

/// The person's account keeps its services running after it signs out (class S3, Linux).
fn lingering() -> Value {
    one_step(
        "driver.linger/configure",
        &json!({ "id": "linger", "kind": "os_setting", "setting": "linger", "key": PERSON }),
    )
}

/// A kernel module's option, which takes effect when the machine starts again (class S3).
fn module_setting() -> Value {
    one_step(
        "driver.module/configure",
        &json!({ "id": "option", "kind": "os_setting", "setting": "kernel_module_option",
                 "key": "example.option", "value": 1 }),
    )
}

/// A made-up recipe whose variant changes the machine in a way it says it cannot take back by
/// itself, and declares its own way back (spec F04, D-F04-88, D-F04-132).
fn with_its_own_way_back() -> Value {
    let mut recipe = one_step(
        "driver.rollback/install",
        &json!({ "id": "tuning", "kind": "os_setting", "setting": "sysctl",
                 "key": "vm.example", "value": 5, "irreversible": true }),
    );
    recipe["variants"][0]["steps"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "id": "packages", "kind": "pkg", "manager": "apt",
                      "packages": [{ "name": "example-runtime", "version": "1.2-1" }] }));
    recipe["variants"][0]["rollback"] = json!([
        { "id": "untune", "kind": "os_setting", "setting": "sysctl", "key": "vm.other",
          "value": 7 }
    ]);
    recipe
}

/// A made-up recipe whose first variant fails a check after a change it cannot take back by
/// itself, and declares what may follow: another variant of the recipe, one that needs a
/// restart, and another recipe (spec F04, D-F04-89, D-F04-133).
fn switching() -> Value {
    let linux = json!({ "fact": "os.family", "eq": "linux" });
    json!({
        "schema": "ever-fire/recipe@1",
        "id": "driver.switch/install", "subject": "driver.switch", "verb": "install",
        "summary": "Install the made-up runtime one way, or another.",
        "variants": [
            {
                "id": "first", "when": linux, "priority": 60, "provenance": provenance(),
                "steps": [
                    { "id": "tuning", "kind": "os_setting", "setting": "sysctl",
                      "key": "vm.example", "value": 5, "irreversible": true },
                    { "id": "check", "kind": "probe", "facet": "os",
                      "expect": { "fact": "os.family", "eq": "plan9" } }
                ],
                "on_failure": { "check": [
                    { "alt": "fall-back", "do": "switch_variant", "to": "second" },
                    { "alt": "with-restart", "do": "switch_variant", "to": "third" },
                    { "alt": "elsewhere", "do": "switch_variant", "to": "driver.example/install" }
                ] },
                "rollback": [
                    { "id": "untune", "kind": "os_setting", "setting": "sysctl",
                      "key": "vm.other", "value": 7 }
                ]
            },
            {
                "id": "second", "when": linux, "priority": 50, "provenance": provenance(),
                "steps": [
                    { "id": "packages", "kind": "pkg", "manager": "apt",
                      "packages": [{ "name": "example-runtime", "version": "1.2-1" }] }
                ],
                "rollback": "auto"
            },
            {
                "id": "third", "when": linux, "priority": 40, "provenance": provenance(),
                "steps": [
                    { "id": "packages", "kind": "pkg", "manager": "apt",
                      "packages": [{ "name": "example-runtime", "version": "1.2-1" }] },
                    { "id": "restart", "kind": "reboot", "reason": "reason.example" }
                ],
                "rollback": "auto"
            }
        ]
    })
}

/// An index entry for `recipe`, with each of its variants at the class given.
fn entry_of(recipe: &Value, classes: &[(&str, &str)]) -> Value {
    json!({
        "path": "drivers/switch/recipes/install.yaml", "recipe": recipe, "safety": "S4",
        "consent": [],
        "variants": classes.iter().map(|(id, class)| json!({
            "id": id, "safety": class, "consent": [], "second_reviewer": false,
            "downloads": [], "download_bytes": 0
        })).collect::<Vec<_>>()
    })
}

fn entry(recipe: &Value, class: &str) -> Value {
    json!({
        "path": "drivers/example/recipes/x.yaml", "recipe": recipe, "safety": class,
        "consent": [],
        "variants": [{ "id": "linux", "safety": class, "consent": [], "second_reviewer": false,
                       "downloads": [], "download_bytes": 0 }]
    })
}

fn files() -> BTreeMap<String, Vec<u8>> {
    let mut files = sample_files();
    files.insert(
        IndexName::Recipes.bundle_path(),
        index(
            IndexName::Recipes,
            json!([
                entry(&recipe(), "S3"),
                entry(&restarting(), "S4"),
                entry(&person_setting(), "S2"),
                entry(&module_setting(), "S3"),
                entry(&with_its_own_way_back(), "S3"),
                entry(&lingering(), "S3"),
                entry_of(
                    &switching(),
                    &[("first", "S3"), ("second", "S3"), ("third", "S4")]
                )
            ]),
        ),
    );
    files
}

/// A state root with the signed release on disk where the knowledge-base client keeps it.
struct World {
    folder: tempfile::TempDir,
    dir: StateDir,
    lock: StateLock,
    release: Arc<Release>,
    keys: TrustedKeys,
}

fn world() -> World {
    let folder = tempfile::tempdir().unwrap();
    let files = files();
    let mut builder = BundleBuilder::new().release(RELEASE);
    builder.files = files.clone();
    let bundle = builder.build();
    let on_disk = folder.path().join("kb/releases").join(RELEASE.to_string());
    for (name, bytes) in &files {
        let at = on_disk.join(name);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, bytes).unwrap();
    }
    std::fs::write(on_disk.join("manifest.json"), &bundle.manifest_bytes).unwrap();
    std::fs::write(
        on_disk.join("manifest.json.minisig"),
        &bundle.signature_text,
    )
    .unwrap();
    let manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    let release = Release::load(manifest, bundle.manifest_sha256.clone(), &files).unwrap();
    World {
        dir: StateDir::new(folder.path()),
        lock: StateLock::acquire(folder.path(), "test", "0").unwrap(),
        folder,
        release,
        keys: bundle.keys,
    }
}

fn new_run<'d>(dir: &'d StateDir, lock: &StateLock) -> RunHandle<'d> {
    RunStore::new(dir)
        .create(
            lock,
            &RunRecord::new(MachineId::generate(), RunKind::Setup, RunState::Execute),
        )
        .unwrap()
}

fn machine() -> JsonFacts {
    JsonFacts::new(json!({ "os": { "family": "linux", "arch": "x86_64" } }))
}

struct Now(JsonFacts);

impl FactsNow for Now {
    fn read(&mut self) -> Box<dyn fire_kb::Facts + '_> {
        Box::new(&self.0)
    }
}

/// No action of these lists fetches anything.
struct Nowhere;

impl Transport for Nowhere {
    fn open(&self, request: &Request<'_>) -> fire_net::Result<Opened> {
        Err(NetError::NotHttps(request.url.to_owned()))
    }
}

/// What a person's answer to the system's prompt is, in a test.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Prompt {
    Approved,
    Declined,
}

/// The helper's library over a fake system, as an elevation: what the binary does, with
/// nothing of the machine touched.
struct Helped {
    system: RefCell<FakeSystem>,
    ledger: Ledger,
    keys: TrustedKeys,
    prompt: Prompt,
    asked: RefCell<u32>,
    /// The account the helper acts for.
    user: &'static str,
    /// The word said before the prompt (spec F04, D-F04-148). `None`: an administrator already,
    /// asked nothing.
    says: Option<ElevationPrompt>,
}

impl Elevation for Helped {
    fn before(&self, body: &ActionBody) -> Result<Option<BeforeState>, String> {
        fire_helper::before_of(&*self.system.borrow(), body, self.user).map_err(|e| e.to_string())
    }

    fn ask(
        &self,
        request: &Path,
        run_id: RunId,
        journal_seq: u64,
        asking: &mut dyn FnMut(ElevationPrompt) -> Result<(), String>,
    ) -> Elevated {
        *self.asked.borrow_mut() += 1;
        // As the launcher does (spec F04, D-F04-148): the word first, then the prompt; an
        // administrator already is asked nothing.
        if let Some(word) = self.says
            && let Err(why) = asking(word)
        {
            return Elevated::Unavailable(why);
        }
        if self.prompt == Prompt::Declined {
            return Elevated::Declined;
        }
        let keys = self.keys.clone();
        let source = move |_: Channel| keys.clone();
        let mut system = self.system.borrow_mut();
        let mut helper = Helper {
            keys: &source,
            system: &mut *system,
            ledger: &self.ledger,
            user: self.user.to_owned(),
            now: NOW,
            fire_version: env!("CARGO_PKG_VERSION"),
            limits: HelperLimits::default(),
            accept: fire_types::kb::TrustLevel::BuiltIn,
        };
        match helper.handle(request) {
            Handled::Written(_) => {}
            Handled::Unreadable(why) => return Elevated::Unavailable(why),
        }
        let last = self
            .ledger
            .about(&run_id, journal_seq)
            .unwrap()
            .into_iter()
            .last()
            .unwrap();
        Elevated::Ended {
            line: last.line,
            code: last.code,
            detail: last.detail,
        }
    }
}

fn helped(world: &World, prompt: Prompt, ledger: &Path) -> Helped {
    let mut system = FakeSystem::new().with_package(PkgManager::Apt, "unrelated", "3.0");
    system.settings.push((
        fire_helper::SettingRef {
            setting: fire_types::recipe::OsSetting::Sysctl,
            key: "vm.example".to_owned(),
            hive: None,
        },
        fire_types::recipe::SettingValue::Text("60".to_owned()),
    ));
    Helped {
        system: RefCell::new(system),
        ledger: Ledger::at(ledger),
        keys: world.keys.clone(),
        prompt,
        asked: RefCell::new(0),
        user: "1000",
        says: Some(ElevationPrompt::Terminal),
    }
}

fn grants() -> Grants {
    grants_up_to("S3")
}

fn grants_up_to(class: &str) -> Grants {
    serde_json::from_value(json!({
        "approval": { "by": "user", "at": "2026-11-14T10:00:00.000Z" },
        "consent": [], "max_class": class
    }))
    .unwrap()
}

/// Carries the made-up recipe out over `world`, through `helped`.
fn go(world: &World, run: &RunHandle<'_>, helped: &Helped) -> RunEnd {
    go_with(world, run, helped, &recipe(), None)
}

/// The boot and the resume hook kept in memory.
struct Restarts {
    boot: RefCell<String>,
    hooks: RefCell<Vec<RunId>>,
}

impl Waiting for Restarts {
    fn boot(&self) -> Result<String, String> {
        Ok(self.boot.borrow().clone())
    }

    fn set_hook(&self, run: RunId) -> Result<bool, String> {
        self.hooks.borrow_mut().push(run);
        Ok(true)
    }

    fn clear_hook(&self, run: RunId) -> Result<(), String> {
        self.hooks.borrow_mut().retain(|hook| *hook != run);
        Ok(())
    }
}

/// Carries `recipe` out over `world`, through `helped`, waiting for restarts through
/// `waiting` when it is given.
fn go_with(
    world: &World,
    run: &RunHandle<'_>,
    helped: &Helped,
    recipe: &Value,
    waiting: Option<&dyn Waiting>,
) -> RunEnd {
    let entry: RecipeEntry = serde_json::from_value(entry(recipe, "S4")).unwrap();
    let typed = fire_recipe::read(&entry).unwrap();
    let facts = machine();
    let build = Capabilities::m4("linux", true).with_max_class(SafetyClass::S4);
    let selection = select(&typed, &world.release, &facts, &build);
    let resolved = resolve(&typed, &selection, &Sources::of(&facts), &world.release, 1).unwrap();
    let mut bindings = BTreeMap::new();
    bindings.insert(typed.id.clone(), resolved.bindings.clone());
    let approved = digest(&resolved.actions);
    let mut now = Now(facts);
    let transport = Nowhere;
    let executor = Executor::new(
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
    let mut executor = executor.with_elevation(helped, RELEASE, &bindings);
    if let Some(waiting) = waiting {
        executor = executor.with_waiting(waiting);
    }
    if let Some(personal) = PERSONAL.with(|cell| *cell.borrow()) {
        executor = executor.with_personal(personal);
    }
    let mut recorder =
        StateRecorder::open(&world.dir, &world.lock, run, RunState::Execute).unwrap();
    executor.run(
        &Approved {
            actions: &resolved.actions,
            digest: Some(&approved),
            grants: &grants_up_to("S4"),
        },
        &History::read(run).unwrap(),
        &mut recorder,
        &Cancel::new(),
        &mut Silent,
    )
}

#[test]
fn a_run_waits_for_a_restart_and_goes_on_only_on_another_boot() {
    let world = world();
    let ledger = tempfile::tempdir().unwrap();
    let helped = helped(&world, Prompt::Approved, ledger.path());
    let restarts = Restarts {
        boot: RefCell::new("boot-1".to_owned()),
        hooks: RefCell::new(Vec::new()),
    };
    let run = new_run(&world.dir, &world.lock);
    let go = || go_with(&world, &run, &helped, &restarting(), Some(&restarts));

    // The package is installed, then the run waits: the hook is set, and the boot recorded.
    assert_eq!(go(), RunEnd::WaitingRestart { n: 2 });
    assert_eq!(*restarts.hooks.borrow(), [run.run_id()]);
    // On the same boot nothing is done, and the run still waits.
    let asked = *helped.asked.borrow();
    assert_eq!(go(), RunEnd::WaitingRestart { n: 2 });
    assert_eq!(*helped.asked.borrow(), asked);
    // After a restart the hook is cleared through its record, and the run is done.
    *restarts.boot.borrow_mut() = "boot-2".to_owned();
    assert_eq!(go(), RunEnd::Done);
    assert!(restarts.hooks.borrow().is_empty());

    // Without a way to wait, a list that needs one is not started.
    let other = new_run(&world.dir, &world.lock);
    assert!(matches!(
        go_with(&world, &other, &helped, &restarting(), None),
        RunEnd::Refused { n: Some(2), .. }
    ));

    // An undo of a run that waits clears its hook with everything else.
    let waiting = new_run(&world.dir, &world.lock);
    *restarts.boot.borrow_mut() = "boot-3".to_owned();
    assert_eq!(
        go_with(&world, &waiting, &helped, &restarting(), Some(&restarts)),
        RunEnd::WaitingRestart { n: 2 }
    );
    assert_eq!(*restarts.hooks.borrow(), [waiting.run_id()]);
    let report = replay(
        &waiting,
        &world.lock,
        RunState::RollingBack,
        &mut Inverse::new(&world.dir, &world.lock, Models::Keep)
            .with_elevation(&helped)
            .with_waiting(&restarts),
    )
    .unwrap();
    assert!(report.failed.is_none(), "{report:?}");
    assert!(restarts.hooks.borrow().is_empty());
}

/// Spec F19, D-F19-16 (`AR-F04-F19-1`, A-F19-12 in part): a restart the controller makes. The
/// wait is written as always — the boot, the undo record, the `result` line — but no hook is set
/// in a profile: the line says `hook: service` and `restart_by: controller`, the same boot keeps
/// it waiting, another boot carries it on, and the undo record removes nothing.
#[test]
fn a_restart_the_controller_makes_sets_no_hook_and_the_run_goes_on_after_it() {
    let world = world();
    let ledger = tempfile::tempdir().unwrap();
    let helped = helped(&world, Prompt::Approved, ledger.path());
    let restarts = Restarts {
        boot: RefCell::new("boot-1".to_owned()),
        hooks: RefCell::new(Vec::new()),
    };
    let delegated = fire_recipe::Restarts {
        waiting: &restarts,
        by: fire_types::RestartBy::Controller,
    };
    let run = new_run(&world.dir, &world.lock);
    let go = || go_with(&world, &run, &helped, &restarting(), Some(&delegated));

    assert_eq!(go(), RunEnd::WaitingRestart { n: 2 });
    assert!(restarts.hooks.borrow().is_empty(), "no entry in a profile");
    let waited = run
        .read_journal()
        .unwrap()
        .0
        .into_iter()
        .rev()
        .find(|line| line.outputs.get("waiting") == Some(&json!(true)))
        .unwrap();
    assert_eq!(waited.outputs["hook"], "service", "{waited:?}");
    assert_eq!(waited.outputs["restart_by"], "controller");
    assert_eq!(waited.outputs["boot"], "boot-1");
    // The same boot: nothing is done, and the run still waits.
    let lines = run.read_journal().unwrap().0.len();
    assert_eq!(go(), RunEnd::WaitingRestart { n: 2 });
    assert_eq!(run.read_journal().unwrap().0.len(), lines);
    // Another boot: the run goes on, and nothing was ever set to clear.
    *restarts.boot.borrow_mut() = "boot-2".to_owned();
    assert_eq!(go(), RunEnd::Done);
    assert!(restarts.hooks.borrow().is_empty());

    // Who restarts is written beside a person's hook too.
    let by_person = fire_recipe::Restarts {
        waiting: &restarts,
        by: fire_types::RestartBy::Person,
    };
    let other = new_run(&world.dir, &world.lock);
    *restarts.boot.borrow_mut() = "boot-3".to_owned();
    assert_eq!(
        go_with(&world, &other, &helped, &restarting(), Some(&by_person)),
        RunEnd::WaitingRestart { n: 2 }
    );
    assert_eq!(*restarts.hooks.borrow(), [other.run_id()]);
    let waited = other
        .read_journal()
        .unwrap()
        .0
        .into_iter()
        .rev()
        .find(|line| line.outputs.get("waiting") == Some(&json!(true)))
        .unwrap();
    assert_eq!(waited.outputs["hook"], "set");
    assert_eq!(waited.outputs["restart_by"], "person");
}

#[test]
fn an_elevated_action_is_carried_out_by_the_helper_and_undone_through_its_ledger() {
    let world = world();
    let ledger = tempfile::tempdir().unwrap();
    let helped = helped(&world, Prompt::Approved, ledger.path());
    let untouched = helped.system.borrow().clone();
    let run = new_run(&world.dir, &world.lock);

    assert_eq!(go(&world, &run, &helped), RunEnd::Done);
    assert_eq!(*helped.asked.borrow(), 2, "one prompt per elevated action");
    {
        let system = helped.system.borrow();
        assert_eq!(
            system.version(PkgManager::Apt, "example-runtime"),
            Some("1.2-1")
        );
        assert_eq!(
            system.settings[0].1,
            fire_types::recipe::SettingValue::Int(5)
        );
    }
    // Every action has its undo record before its result, of the class the helper undoes.
    let records = run.read_undo().unwrap().0;
    assert_eq!(records.len(), 2);
    assert!(
        records
            .iter()
            .all(|record| record.safety == SafetyClass::S3)
    );
    // A second run finds both in place and asks nothing.
    let again = new_run(&world.dir, &world.lock);
    assert_eq!(go(&world, &again, &helped), RunEnd::Done);
    assert_eq!(
        *helped.asked.borrow(),
        2,
        "nothing in place is asked for again"
    );

    // Undo goes through the helper, which puts back what its ledger says it changed.
    let report = replay(
        &run,
        &world.lock,
        RunState::RollingBack,
        &mut Inverse::new(&world.dir, &world.lock, Models::Keep).with_elevation(&helped),
    )
    .unwrap();
    assert!(report.failed.is_none(), "{report:?}");
    let system = helped.system.borrow();
    assert_eq!(system.packages, untouched.packages);
    assert_eq!(system.settings, untouched.settings);
    let events: Vec<LedgerEvent> = helped
        .ledger
        .lines()
        .unwrap()
        .iter()
        .map(|line| line.line)
        .collect();
    assert_eq!(
        events,
        [
            LedgerEvent::Intent,
            LedgerEvent::Done,
            LedgerEvent::Intent,
            LedgerEvent::Done,
            LedgerEvent::Undone,
            LedgerEvent::Undone,
        ]
    );
    drop(world.folder);
}

/// A recorder that writes everything but a note: the run's memory fails at the note that says
/// how the person is asked (spec F04, D-F04-148).
struct NoNotes<'a>(StateRecorder<'a>);

impl Recorder for NoNotes<'_> {
    fn started(&mut self, action: &Action, outputs: fire_types::Object) -> Result<u64, String> {
        self.0.started(action, outputs)
    }

    fn next_undo(&self) -> u64 {
        self.0.next_undo()
    }

    fn undo(
        &mut self,
        action: &Action,
        journal_seq: u64,
        inverse: UndoAction,
        before: Option<BeforeState>,
    ) -> Result<UndoRecord, String> {
        self.0.undo(action, journal_seq, inverse, before)
    }

    fn owned(
        &mut self,
        kind: fire_types::OwnedKind,
        target: &str,
        change: fire_types::OwnershipChange,
    ) -> Result<(), String> {
        self.0.owned(kind, target, change)
    }

    fn finished(
        &mut self,
        action: &Action,
        outcome: &fire_types::action::ActionOutcome,
    ) -> Result<(), String> {
        self.0.finished(action, outcome)
    }

    fn reverted(&mut self, record: &UndoRecord) -> Result<(), String> {
        self.0.reverted(record)
    }

    fn note(&mut self, _outputs: fire_types::Object, _message: &str) -> Result<(), String> {
        Err("the disk is full".to_owned())
    }
}

/// Carries the made-up recipe out over `world` through `helped`, with notes that cannot be
/// written.
fn go_without_notes(world: &World, run: &RunHandle<'_>, helped: &Helped) -> RunEnd {
    let entry: RecipeEntry = serde_json::from_value(entry(&recipe(), "S4")).unwrap();
    let typed = fire_recipe::read(&entry).unwrap();
    let facts = machine();
    let build = Capabilities::m4("linux", true).with_max_class(SafetyClass::S4);
    let selection = select(&typed, &world.release, &facts, &build);
    let resolved = resolve(&typed, &selection, &Sources::of(&facts), &world.release, 1).unwrap();
    let mut bindings = BTreeMap::new();
    bindings.insert(typed.id.clone(), resolved.bindings.clone());
    let approved = digest(&resolved.actions);
    let mut now = Now(facts);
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
    )
    .with_elevation(helped, RELEASE, &bindings);
    let mut recorder =
        NoNotes(StateRecorder::open(&world.dir, &world.lock, run, RunState::Execute).unwrap());
    executor.run(
        &Approved {
            actions: &resolved.actions,
            digest: Some(&approved),
            grants: &grants_up_to("S4"),
        },
        &History::read(run).unwrap(),
        &mut recorder,
        &Cancel::new(),
        &mut Silent,
    )
}

/// Spec F04, D-F04-148 (A-F04-68): how the person is asked is written down between the four
/// writes before the effect and its result; a helper that asks nobody writes nothing of it; a
/// note that cannot be written stops the run, and the helper is not asked.
#[test]
fn how_the_person_is_asked_is_written_down_before_the_helper_is_started() {
    let world = world();
    let ledger = tempfile::tempdir().unwrap();
    let helped = helped(&world, Prompt::Approved, ledger.path());
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(go(&world, &run, &helped), RunEnd::Done);

    let journal = run.read_journal().unwrap().0;
    let action = |line: &fire_types::JournalRecord| {
        line.outputs
            .get("action")
            .and_then(Value::as_u64)
            .unwrap_or_default()
    };
    let said: Vec<&fire_types::JournalRecord> = journal
        .iter()
        .filter(|line| {
            line.kind == JournalKind::Note
                && line.outputs.get("code").and_then(Value::as_str)
                    == Some(fire_types::ELEVATION_REQUESTED)
        })
        .collect();
    assert_eq!(said.len(), 2, "one word per elevated action");
    for note in said {
        assert_eq!(note.outputs["prompt"], "terminal");
        let n = action(note);
        // Of the action's own lines, the note is between its `step` and its `result`.
        let own: Vec<JournalKind> = journal
            .iter()
            .filter(|line| action(line) == n && line.kind != JournalKind::Undo)
            .map(|line| line.kind)
            .collect();
        assert_eq!(
            own,
            [JournalKind::Step, JournalKind::Note, JournalKind::Result],
            "action {n}"
        );
        assert!(
            run.read_undo()
                .unwrap()
                .0
                .iter()
                .any(|record| record.journal_seq < note.seq),
            "the undo record is written before the word"
        );
    }

    // An administrator already is asked nothing, and nothing of it is written.
    let world = self::world();
    let ledger = tempfile::tempdir().unwrap();
    let quiet = Helped {
        says: None,
        ..self::helped(&world, Prompt::Approved, ledger.path())
    };
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(go(&world, &run, &quiet), RunEnd::Done);
    assert!(run.read_journal().unwrap().0.iter().all(|line| {
        line.outputs.get("code").and_then(Value::as_str) != Some(fire_types::ELEVATION_REQUESTED)
    }));

    // A word that cannot be written down: the run stops, and the helper changes nothing.
    let world = self::world();
    let ledger = tempfile::tempdir().unwrap();
    let helped = self::helped(&world, Prompt::Approved, ledger.path());
    let untouched = helped.system.borrow().clone();
    let run = new_run(&world.dir, &world.lock);
    let ended = go_without_notes(&world, &run, &helped);
    assert!(
        matches!(&ended, RunEnd::Stopped { reason } if reason.contains("disk is full")),
        "{ended:?}"
    );
    assert_eq!(helped.system.borrow().packages, untouched.packages);
    assert!(helped.ledger.lines().unwrap_or_default().is_empty());
}

#[test]
fn a_declined_prompt_leaves_nothing_and_the_run_is_carried_on_later() {
    let world = world();
    let ledger = tempfile::tempdir().unwrap();
    let declined = helped(&world, Prompt::Declined, ledger.path());
    let run = new_run(&world.dir, &world.lock);
    let ended = go(&world, &run, &declined);
    assert!(
        matches!(
            ended,
            RunEnd::Failed {
                code: ActionCode::ElevationDeclined,
                ..
            }
        ),
        "{ended:?}"
    );
    assert_eq!(ActionCode::ElevationDeclined.exit_code_executing(), 17);
    assert!(declined.system.borrow().calls.is_empty());
    // The record of the action that was declined is taken back, and nothing is open.
    assert!(!fire_state::standing(&run).unwrap().has_open_effects());
    // Carried on with the prompt approved, the same run finishes.
    let approved = Helped {
        prompt: Prompt::Approved,
        ..declined
    };
    assert_eq!(go(&world, &run, &approved), RunEnd::Done);
}

#[test]
fn without_a_helper_a_list_that_needs_one_is_not_started() {
    let world = world();
    let run = new_run(&world.dir, &world.lock);
    let entry: RecipeEntry = serde_json::from_value(json!({
        "path": "drivers/example/recipes/install.yaml", "recipe": recipe(), "safety": "S3",
        "consent": [], "variants": []
    }))
    .unwrap();
    let typed = fire_recipe::read(&entry).unwrap();
    let facts = machine();
    let build = Capabilities::m4("linux", true).with_max_class(SafetyClass::S3);
    let selection = select(&typed, &world.release, &facts, &build);
    let resolved = resolve(&typed, &selection, &Sources::of(&facts), &world.release, 1).unwrap();
    let approved = digest(&resolved.actions);
    let mut now = Now(facts);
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
    let mut recorder =
        StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap();
    let ended = executor.run(
        &Approved {
            actions: &resolved.actions,
            digest: Some(&approved),
            grants: &grants(),
        },
        &History::read(&run).unwrap(),
        &mut recorder,
        &Cancel::new(),
        &mut Silent,
    );
    assert!(
        matches!(
            ended,
            RunEnd::Refused {
                code: ActionCode::ElevationUnavailable,
                ..
            }
        ),
        "{ended:?}"
    );
    assert_eq!(run.read_undo().unwrap().0.len(), 0);
}

// ── the person's own settings, and waiting after an effect (spec F04, §13) ─────

/// The person's own settings over a system kept in memory, through the same functions the
/// command's real one uses.
struct Mine(RefCell<FakeSystem>);

impl Personal for Mine {
    fn before(&self, body: &ActionBody) -> Result<Option<BeforeState>, String> {
        fire_helper::before_of(&*self.0.borrow(), body, PERSON).map_err(|e| e.to_string())
    }

    fn set(&self, body: &ActionBody) -> Result<(), String> {
        fire_helper::set_personal(&mut *self.0.borrow_mut(), body).map_err(|e| e.to_string())
    }

    fn restore(
        &self,
        setting: &str,
        key: &str,
        before: Option<&BeforeState>,
    ) -> Result<(), String> {
        fire_helper::restore_personal(&mut *self.0.borrow_mut(), setting, key, before)
            .map_err(|e| e.to_string())
    }
}

thread_local! {
    /// The way to the person's own settings `go_with` hands the executor, when a test sets one.
    static PERSONAL: RefCell<Option<&'static dyn Personal>> = const { RefCell::new(None) };
}

/// A-F04-50: a setting of the person's own profile is made by Fire as the person — no prompt,
/// one undo record of class S2 — found in place by a second run, and put back by an undo.
#[test]
fn a_setting_of_the_persons_own_profile_is_made_as_the_person_and_put_back() {
    let world = world();
    let ledger = tempfile::tempdir().unwrap();
    let helped = helped(&world, Prompt::Approved, ledger.path());
    let mine: &'static Mine = Box::leak(Box::new(Mine(RefCell::new(FakeSystem::new()))));

    // Without a way to the person's settings the list is not started.
    let refused = new_run(&world.dir, &world.lock);
    assert!(matches!(
        go_with(&world, &refused, &helped, &person_setting(), None),
        RunEnd::Refused { n: Some(1), .. }
    ));

    PERSONAL.with(|cell| *cell.borrow_mut() = Some(mine));
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        go_with(&world, &run, &helped, &person_setting(), None),
        RunEnd::Done
    );
    assert_eq!(*helped.asked.borrow(), 0, "the helper is never asked");
    assert_eq!(mine.0.borrow().settings.len(), 1);
    let records = run.read_undo().unwrap().0;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].safety, SafetyClass::S2);

    // A second run finds it in place and records nothing.
    let again = new_run(&world.dir, &world.lock);
    assert_eq!(
        go_with(&world, &again, &helped, &person_setting(), None),
        RunEnd::Done
    );
    assert_eq!(again.read_undo().unwrap().0.len(), 0);

    // The undo puts back what was there: nothing.
    let report = replay(
        &run,
        &world.lock,
        RunState::RollingBack,
        &mut Inverse::new(&world.dir, &world.lock, Models::Keep).with_personal(mine),
    )
    .unwrap();
    assert!(report.failed.is_none(), "{report:?}");
    assert_eq!(mine.0.borrow().settings.len(), 0);
    PERSONAL.with(|cell| *cell.borrow_mut() = None);
}

/// A-F04-51: a kernel module's option is set through the helper, and the run then waits for
/// a restart — the hook set as an effect of the same action — and goes on only on another boot;
/// without a way to wait it is not started; an undo clears the hook and puts the option back.
#[test]
fn a_module_option_makes_the_run_wait_for_a_restart_after_it() {
    let world = world();
    let ledger = tempfile::tempdir().unwrap();
    let helped = helped(&world, Prompt::Approved, ledger.path());
    let restarts = Restarts {
        boot: RefCell::new("2026-11-15T08:00:00.000Z".to_owned()),
        hooks: RefCell::new(Vec::new()),
    };
    let run = new_run(&world.dir, &world.lock);
    let go = || go_with(&world, &run, &helped, &module_setting(), Some(&restarts));

    assert_eq!(go(), RunEnd::WaitingRestart { n: 1 });
    assert_eq!(*restarts.hooks.borrow(), [run.run_id()]);
    assert_eq!(*helped.asked.borrow(), 1);
    // The same boot, read a few seconds later, is the same boot: nothing is done.
    *restarts.boot.borrow_mut() = "2026-11-15T08:00:03.000Z".to_owned();
    assert_eq!(go(), RunEnd::WaitingRestart { n: 1 });
    assert_eq!(*helped.asked.borrow(), 1);
    // Another boot: the hook is cleared and the run is done.
    *restarts.boot.borrow_mut() = "2026-11-15T09:30:00.000Z".to_owned();
    assert_eq!(go(), RunEnd::Done);
    assert!(restarts.hooks.borrow().is_empty());

    // Without a way to wait, a list that needs one is not started.
    let other = new_run(&world.dir, &world.lock);
    assert!(matches!(
        go_with(&world, &other, &helped, &module_setting(), None),
        RunEnd::Refused { n: Some(1), .. }
    ));

    // An undo of a run that waits clears its hook and puts the option back.
    let waiting = new_run(&world.dir, &world.lock);
    helped.system.borrow_mut().settings.clear();
    assert_eq!(
        go_with(
            &world,
            &waiting,
            &helped,
            &module_setting(),
            Some(&restarts)
        ),
        RunEnd::WaitingRestart { n: 1 }
    );
    let report = replay(
        &waiting,
        &world.lock,
        RunState::RollingBack,
        &mut Inverse::new(&world.dir, &world.lock, Models::Keep)
            .with_elevation(&helped)
            .with_waiting(&restarts),
    )
    .unwrap();
    assert!(report.failed.is_none(), "{report:?}");
    assert!(restarts.hooks.borrow().is_empty());
}

/// A-F04-52: a restart asked for while the run waits (`--reboot now`) is one request with
/// `op: restart` for the `reboot` action, which the helper's library checks and carries out
/// over the fake — one restart — and the run still waits on the same boot.
#[test]
fn a_restart_asked_for_is_the_helpers_and_the_run_still_waits() {
    let world = world();
    let ledger = tempfile::tempdir().unwrap();
    let helped = helped(&world, Prompt::Approved, ledger.path());
    let restarts = Restarts {
        boot: RefCell::new("boot-1".to_owned()),
        hooks: RefCell::new(Vec::new()),
    };
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        go_with(&world, &run, &helped, &restarting(), Some(&restarts)),
        RunEnd::WaitingRestart { n: 2 }
    );
    let entry: RecipeEntry = serde_json::from_value(entry(&restarting(), "S4")).unwrap();
    let typed = fire_recipe::read(&entry).unwrap();
    let facts = machine();
    let build = Capabilities::m4("linux", true).with_max_class(SafetyClass::S4);
    let selection = select(&typed, &world.release, &facts, &build);
    let resolved = resolve(&typed, &selection, &Sources::of(&facts), &world.release, 1).unwrap();
    let reboot = resolved
        .actions
        .iter()
        .find(|action| action.n() == 2)
        .unwrap();
    let asked = *helped.asked.borrow();
    fire_recipe::exec::restart(
        &world.dir,
        &world.lock,
        run.run_id(),
        &History::read(&run).unwrap(),
        reboot,
        RELEASE,
        &resolved.bindings,
        &helped,
    )
    .unwrap();
    assert_eq!(
        *helped.asked.borrow(),
        asked + 1,
        "one prompt for the restart"
    );
    assert_eq!(
        helped
            .system
            .borrow()
            .calls
            .iter()
            .filter(|call| **call == fire_helper::Call::Restart)
            .count(),
        1
    );
    let requests: Vec<String> = std::fs::read_dir(
        world
            .folder
            .path()
            .join("runs")
            .join(run.run_id().to_string())
            .join("helper"),
    )
    .unwrap()
    .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
    .filter(|name| name.ends_with(".restart.json"))
    .collect();
    assert_eq!(requests.len(), 1, "{requests:?}");
    // The machine has not started again yet: the run still waits.
    assert_eq!(
        go_with(&world, &run, &helped, &restarting(), Some(&restarts)),
        RunEnd::WaitingRestart { n: 2 }
    );
}

// ── a variant's own rollback steps (spec F04, §15) ───────────────────────────

/// What carries a variant's own `rollback` steps out for the undo of one run: the executor in
/// its rollback mode over a list resolved here, through the helper's library over the fake.
struct WayBack<'w> {
    world: &'w World,
    run: &'w RunHandle<'w>,
    helped: &'w Helped,
    actions: &'w [Action],
    /// The digest the plan recorded of the list.
    approved: Sha256Hex,
    bindings: BTreeMap<KbRef, Vec<Binding>>,
}

impl RollBack for WayBack<'_> {
    fn roll_back(&self, record: &UndoRecord) -> Result<(), String> {
        let mut now = Now(machine());
        let transport = Nowhere;
        let mut executor = Executor::new(
            Setup {
                dir: &self.world.dir,
                lock: &self.world.lock,
                release: &self.world.release,
                run: self.run.run_id(),
                via: Via::network(&transport),
                fetch: FetchOptions::default(),
                limits: Limits::default(),
            },
            &mut now,
        )
        .with_elevation(self.helped, RELEASE, &self.bindings);
        let mut recorder = StateRecorder::open(
            &self.world.dir,
            &self.world.lock,
            self.run,
            RunState::RollingBack,
        )
        .map_err(|error| error.to_string())?;
        executor.roll_back(
            &Approved {
                actions: self.actions,
                digest: Some(&self.approved),
                grants: &grants_up_to("S4"),
            },
            record,
            &History::read(self.run).map_err(|error| error.to_string())?,
            &mut recorder,
            &Cancel::new(),
        )
    }
}

/// A-F04-60: a variant's own `rollback` steps are in its list — phase `rollback`, numbered
/// last, in the digest and the preview with their class; the run does not carry them out, and
/// writes one `rollback` record before the variant's first effect it cannot take back; an undo
/// that reaches the record carries them out — an S3 one through the helper over the fake — with
/// `step` and `result` lines and no undo record of their own; a list that changed is
/// `UNDO_FAILED`, and the record stays open for a later undo.
#[test]
fn a_variants_own_rollback_steps_are_listed_and_carried_out_by_an_undo_alone() {
    let world = world();
    let ledger = tempfile::tempdir().unwrap();
    let helped = helped(&world, Prompt::Approved, ledger.path());
    let recipe = with_its_own_way_back();
    let entry: RecipeEntry = serde_json::from_value(entry(&recipe, "S3")).unwrap();
    let typed = fire_recipe::read(&entry).unwrap();
    let facts = machine();

    // A build that does not carry them out passes the variant over.
    let m3 = select(&typed, &world.release, &facts, &Capabilities::m3());
    assert!(m3.variant().is_none());
    assert_eq!(m3.reasons()[0].code, ActionCode::StepKindNotBuilt);

    let build = Capabilities::m4("linux", true).with_max_class(SafetyClass::S4);
    let selection = select(&typed, &world.release, &facts, &build);
    let resolved = resolve(&typed, &selection, &Sources::of(&facts), &world.release, 1).unwrap();
    let phases: Vec<(u32, Option<StepPhase>)> = resolved
        .actions
        .iter()
        .map(|action| (action.n(), action.step().phase))
        .collect();
    assert_eq!(
        phases,
        [
            (1, Some(StepPhase::Steps)),
            (2, Some(StepPhase::Steps)),
            (3, Some(StepPhase::Rollback)),
        ]
    );
    assert_eq!(resolved.actions[0].undo(), UndoKind::Irreversible);
    // The way back is part of what is approved: its digest, and its preview with its class.
    assert_ne!(
        digest(&resolved.actions),
        digest(&resolved.actions[..2]),
        "the digest holds the rollback step"
    );
    let shown = preview(&resolved.actions, &world.release, &facts);
    assert_eq!(shown[2].step.phase, Some(StepPhase::Rollback));
    assert_eq!(shown[2].safety, SafetyClass::S3);

    // The run carries out the two steps and not the third, and writes the variant's way back
    // once, under the step of the change it cannot take back, before that change's own record.
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(go_with(&world, &run, &helped, &recipe, None), RunEnd::Done);
    assert_eq!(
        *helped.asked.borrow(),
        2,
        "the run does not carry the rollback step out"
    );
    let journal = run.read_journal().unwrap().0;
    assert!(
        journal
            .iter()
            .all(|line| line.outputs.get("action") != Some(&json!(3))),
        "{journal:?}"
    );
    let records = run.read_undo().unwrap().0;
    let way_back = UndoAction::Rollback {
        recipe: KbRef::from("driver.rollback/install"),
        variant: "linux".to_owned(),
    };
    assert_eq!(records.len(), 3, "{records:?}");
    assert_eq!(records[0].action, way_back);
    assert_eq!(records[0].journal_seq, records[1].journal_seq);
    assert!(
        records[1..].iter().all(|record| record.action != way_back),
        "once per variant per run"
    );

    let bindings: BTreeMap<KbRef, Vec<Binding>> =
        [(typed.id.clone(), resolved.bindings.clone())].into();
    let undo = |approved: Sha256Hex| {
        let steps = WayBack {
            world: &world,
            run: &run,
            helped: &helped,
            actions: &resolved.actions,
            approved,
            bindings: bindings.clone(),
        };
        replay(
            &run,
            &world.lock,
            RunState::RollingBack,
            &mut Inverse::new(&world.dir, &world.lock, Models::Keep)
                .with_elevation(&helped)
                .with_rollback(&steps),
        )
        .unwrap()
    };

    // A list that is not the approved one: nothing of it is carried out, and the record stays
    // open — after the later records were undone, newest first.
    let refused = undo(digest(&resolved.actions[..2]));
    let failed = refused.failed.unwrap();
    assert_eq!(failed.seq, records[0].seq);
    assert!(
        failed.reason.starts_with("UNDO_FAILED") && failed.reason.contains("approved list changed"),
        "{}",
        failed.reason
    );
    assert_eq!(refused.undone, [records[2].seq, records[1].seq]);
    assert_eq!(fire_state::standing(&run).unwrap().open, [records[0].seq]);
    assert_eq!(
        *helped.asked.borrow(),
        4,
        "only the two inverses were asked"
    );

    // The approved list: the rollback step is carried out through the helper's own checks.
    let done = undo(digest(&resolved.actions));
    assert!(done.failed.is_none(), "{done:?}");
    assert_eq!(done.undone, [records[0].seq]);
    assert_eq!(*helped.asked.borrow(), 5);
    {
        let system = helped.system.borrow();
        let value = |key: &str| {
            system
                .settings
                .iter()
                .find(|(setting, _)| setting.key == key)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(value("vm.other"), Some(SettingValue::Int(7)));
        assert_eq!(
            value("vm.example"),
            Some(SettingValue::Text("60".to_owned()))
        );
        assert_eq!(system.version(PkgManager::Apt, "example-runtime"), None);
    }
    let rolled: Vec<(JournalKind, Option<StepResult>)> = run
        .read_journal()
        .unwrap()
        .0
        .iter()
        .filter(|line| line.step.as_ref().and_then(|step| step.phase) == Some(StepPhase::Rollback))
        .map(|line| (line.kind, line.result))
        .collect();
    assert_eq!(
        rolled,
        [
            (JournalKind::Step, None),
            (JournalKind::Result, Some(StepResult::Ok))
        ]
    );
    assert_eq!(
        run.read_undo().unwrap().0.len(),
        3,
        "a rollback step has no undo of its own"
    );
    assert!(!fire_state::standing(&run).unwrap().has_open_effects());
}

/// A-F04-61, the engine's half: a `switch_variant` alternative to another variant of the same
/// recipe is listed — resolved with the same values, numbered from 1, the same actions numbered
/// after the list when it is resolved again — and one above the grant or naming another recipe
/// is not, with why; after the check fails, what the failed variant finished is taken back,
/// newest first, its own way back included, and the alternate's actions carry the run to its end.
#[test]
fn a_listed_alternate_is_switched_to_after_what_the_failed_variant_made_is_taken_back() {
    let world = world();
    let ledger = tempfile::tempdir().unwrap();
    let helped = helped(&world, Prompt::Approved, ledger.path());
    let recipe = switching();
    let entry: RecipeEntry = serde_json::from_value(entry_of(
        &recipe,
        &[("first", "S3"), ("second", "S3"), ("third", "S4")],
    ))
    .unwrap();
    let typed = fire_recipe::read(&entry).unwrap();
    let facts = machine();
    let build = Capabilities::m4("linux", true).with_max_class(SafetyClass::S3);
    let selection = select(&typed, &world.release, &facts, &build);
    let first = selection.variant().unwrap();
    assert_eq!(first.id, "first");
    let sources = Sources::of(&facts);
    let resolved = resolve(&typed, &selection, &sources, &world.release, 1).unwrap();
    assert_eq!(resolved.actions.len(), 3, "two steps and the way back");

    // What the plan lists for the check's failure, and what it does not, with why.
    let switched =
        |from: u32| fire_recipe::switches(&typed, first, &sources, &world.release, &build, from);
    let (listed, unlisted) = switched(1);
    assert_eq!(listed.len(), 1);
    let fall_back = &listed[0];
    assert_eq!(
        (
            fall_back.step.as_str(),
            fall_back.alt.as_str(),
            fall_back.variant.as_str()
        ),
        ("check", "fall-back", "second")
    );
    assert_eq!(
        fall_back.actions.iter().map(Action::n).collect::<Vec<_>>(),
        [1]
    );
    assert_eq!(
        fall_back.actions[0].step().variant.as_deref(),
        Some("second")
    );
    let why: Vec<(&str, &str)> = unlisted
        .iter()
        .map(|left| (left.alt.as_str(), left.why.as_str()))
        .collect();
    assert_eq!(why.len(), 2, "{why:?}");
    assert!(
        why[0].0 == "with-restart" && why[0].1.contains("S4"),
        "{why:?}"
    );
    assert!(
        why[1].0 == "elsewhere" && why[1].1.contains("another recipe"),
        "{why:?}"
    );
    // Resolved again after the list's last number: the same actions under other numbers.
    let (after, _) = switched(4);
    let alternate = after[0].actions.clone();
    assert_eq!(alternate.iter().map(Action::n).collect::<Vec<_>>(), [4]);
    assert_eq!(
        digest(&switched(1).0[0].actions),
        digest(&fall_back.actions)
    );

    // The first variant fails at its check, after a change of the machine.
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        go_with(&world, &run, &helped, &recipe, None),
        RunEnd::Failed {
            n: 2,
            code: ActionCode::CheckFailed
        }
    );
    assert_eq!(*helped.asked.borrow(), 1);

    // What it finished is taken back, newest first, its own way back included; a second time
    // finds nothing left.
    let bindings: BTreeMap<KbRef, Vec<Binding>> =
        [(typed.id.clone(), resolved.bindings.clone())].into();
    let mut now = Now(machine());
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
    )
    .with_elevation(&helped, RELEASE, &bindings);
    let mut recorder =
        StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap();
    let grants = grants_up_to("S3");
    let approved = digest(&resolved.actions);
    let plan = Approved {
        actions: &resolved.actions,
        digest: Some(&approved),
        grants: &grants,
    };
    for _ in 0..2 {
        executor
            .switch_back(
                &plan,
                (&typed.id, "first"),
                &History::read(&run).unwrap(),
                &mut recorder,
                &Cancel::new(),
            )
            .unwrap();
    }
    assert_eq!(
        *helped.asked.borrow(),
        3,
        "the setting put back, the way back carried out, nothing twice"
    );
    assert!(!fire_state::standing(&run).unwrap().has_open_effects());
    {
        let system = helped.system.borrow();
        let value = |key: &str| {
            system
                .settings
                .iter()
                .find(|(setting, _)| setting.key == key)
                .map(|(_, value)| value.clone())
        };
        assert_eq!(
            value("vm.example"),
            Some(SettingValue::Text("60".to_owned()))
        );
        assert_eq!(value("vm.other"), Some(SettingValue::Int(7)));
    }

    // The alternate's actions, numbered after the list, carry the run to its end.
    let switched_to = digest(&alternate);
    assert_eq!(
        executor.run(
            &Approved {
                actions: &alternate,
                digest: Some(&switched_to),
                grants: &grants,
            },
            &History::read(&run).unwrap(),
            &mut recorder,
            &Cancel::new(),
            &mut Silent,
        ),
        RunEnd::Done
    );
    assert_eq!(
        helped
            .system
            .borrow()
            .version(PkgManager::Apt, "example-runtime"),
        Some("1.2-1")
    );
}

// ── lingering (spec F04, D-F04-142) ──────────────────────────────────────────

/// A-F04-63: lingering is turned on as the person, asking nobody, and turned off again by the
/// undo as the person; where the system's policy refuses the person, the helper turns it on
/// behind the system's prompt and its ledger undoes it; on already is in place; a system that
/// does not say is `CHECK_FAILED` and nothing changes; a key that is no account, or a value, is
/// refused by `check`.
#[test]
fn lingering_is_turned_on_as_the_person_first_and_through_the_helper_only_when_refused() {
    let world = world();
    let ledger = tempfile::tempdir().unwrap();
    let helped = Helped {
        user: PERSON,
        ..helped(&world, Prompt::Approved, ledger.path())
    };
    helped.system.borrow_mut().lingering = Some(false);
    let off = FakeSystem {
        lingering: Some(false),
        ..FakeSystem::new()
    };
    let mine: &'static Mine = Box::leak(Box::new(Mine(RefCell::new(off.clone()))));
    PERSONAL.with(|cell| *cell.borrow_mut() = Some(mine));

    // As the person: no prompt, one record that says so.
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        go_with(&world, &run, &helped, &lingering(), None),
        RunEnd::Done
    );
    assert_eq!(*helped.asked.borrow(), 0, "the helper is not asked");
    assert_eq!(mine.0.borrow().lingering, Some(true));
    let records = run.read_undo().unwrap().0;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].safety, SafetyClass::S3);
    assert_eq!(
        records[0].before.as_ref().unwrap().value,
        Some(json!({ "through": "person" }))
    );
    // On already: in place, and nothing recorded.
    let again = new_run(&world.dir, &world.lock);
    assert_eq!(
        go_with(&world, &again, &helped, &lingering(), None),
        RunEnd::Done
    );
    assert_eq!(again.read_undo().unwrap().0.len(), 0);
    // The undo turns it off as the person, and asks nobody.
    let report = replay(
        &run,
        &world.lock,
        RunState::RollingBack,
        &mut Inverse::new(&world.dir, &world.lock, Models::Keep)
            .with_elevation(&helped)
            .with_personal(mine),
    )
    .unwrap();
    assert!(report.failed.is_none(), "{report:?}");
    assert_eq!(mine.0.borrow().lingering, Some(false));
    assert_eq!(*helped.asked.borrow(), 0);

    // The system's policy refuses the person: the helper is asked, behind the prompt.
    mine.0.borrow_mut().linger_refused = true;
    let refused = new_run(&world.dir, &world.lock);
    assert_eq!(
        go_with(&world, &refused, &helped, &lingering(), None),
        RunEnd::Done
    );
    assert_eq!(*helped.asked.borrow(), 1);
    assert_eq!(helped.system.borrow().lingering, Some(true));
    let journal = refused.read_journal().unwrap().0;
    let result = journal
        .iter()
        .rfind(|line| line.kind == JournalKind::Result)
        .unwrap();
    assert_eq!(result.outputs["through"], json!("helper"));
    // Its undo goes through the helper's ledger.
    let report = replay(
        &refused,
        &world.lock,
        RunState::RollingBack,
        &mut Inverse::new(&world.dir, &world.lock, Models::Keep)
            .with_elevation(&helped)
            .with_personal(mine),
    )
    .unwrap();
    assert!(report.failed.is_none(), "{report:?}");
    assert_eq!(helped.system.borrow().lingering, Some(false));

    // A system that does not say whether the account lingers: nothing is changed.
    mine.0.borrow_mut().lingering = None;
    let unknown = new_run(&world.dir, &world.lock);
    assert!(matches!(
        go_with(&world, &unknown, &helped, &lingering(), None),
        RunEnd::Failed {
            code: ActionCode::CheckFailed,
            ..
        }
    ));
    assert_eq!(unknown.read_undo().unwrap().0.len(), 0);
    PERSONAL.with(|cell| *cell.borrow_mut() = None);

    // What a `linger` step may not be.
    for (key, value) in [("Not An Account", None), (PERSON, Some(json!(1)))] {
        let mut step = json!({ "id": "linger", "kind": "os_setting", "setting": "linger",
                               "key": key });
        if let Some(value) = &value {
            step["value"] = value.clone();
        }
        let entry: RecipeEntry =
            serde_json::from_value(entry(&one_step("driver.linger/configure", &step), "S3"))
                .unwrap();
        let typed = fire_recipe::read(&entry).unwrap();
        assert!(
            !fire_recipe::check(&typed, &world.release).is_empty(),
            "{key} {value:?}"
        );
    }
}

/// A-F10-30, the executor's half: the built-in `os/firewall` is carried out through the helper
/// as an elevated action — its undo record first, one prompt — found in place by a second run,
/// and taken away by an undo through the helper's ledger.
#[test]
fn the_firewall_rule_of_an_engine_is_added_through_the_helper_and_undone_through_its_ledger() {
    let world = world();
    let program = "engines/example/b1/server.exe";
    // As this machine names it: one component at a time, with its own separator.
    let file = program
        .split('/')
        .fold(world.dir.root().to_path_buf(), |at, part| at.join(part));
    std::fs::create_dir_all(file.parent().unwrap()).unwrap();
    std::fs::write(&file, b"a program").unwrap();
    let ledger = tempfile::tempdir().unwrap();
    let helped = helped(&world, Prompt::Approved, ledger.path());
    let name = fire_types::confine::firewall_rule_name(program);
    let actions = vec![fire_recipe::firewall_rule(program, 1)];
    let approved = digest(&actions);
    let carry = |run: &RunHandle<'_>| {
        let mut now = Now(machine());
        let transport = Nowhere;
        let bindings = BTreeMap::new();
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
        )
        .with_elevation(&helped, RELEASE, &bindings);
        let mut recorder =
            StateRecorder::open(&world.dir, &world.lock, run, RunState::Execute).unwrap();
        executor.run(
            &Approved {
                actions: &actions,
                digest: Some(&approved),
                grants: &grants(),
            },
            &History::read(run).unwrap(),
            &mut recorder,
            &Cancel::new(),
            &mut Silent,
        )
    };

    let run = new_run(&world.dir, &world.lock);
    assert_eq!(carry(&run), RunEnd::Done);
    assert_eq!(*helped.asked.borrow(), 1);
    assert_eq!(
        helped
            .system
            .borrow()
            .firewall
            .get(&name)
            .map(String::as_str),
        Some(file.to_string_lossy().as_ref())
    );
    let records = run.read_undo().unwrap().0;
    assert_eq!(records.len(), 1);
    assert_eq!(records[0].safety, SafetyClass::S3);
    assert_eq!(
        records[0].action,
        fire_types::undo::UndoAction::RemoveFirewallRule { name: name.clone() }
    );

    // In place: a second run asks nothing.
    let again = new_run(&world.dir, &world.lock);
    assert_eq!(carry(&again), RunEnd::Done);
    assert_eq!(
        *helped.asked.borrow(),
        1,
        "a rule in place is not asked for again"
    );

    // Undone through the helper, from its ledger.
    let report = replay(
        &run,
        &world.lock,
        RunState::RollingBack,
        &mut Inverse::new(&world.dir, &world.lock, Models::Keep).with_elevation(&helped),
    )
    .unwrap();
    assert!(report.failed.is_none(), "{report:?}");
    assert!(helped.system.borrow().firewall.is_empty());
}
