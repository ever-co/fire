// SPDX-License-Identifier: Apache-2.0
//! The executor against real files (spec F04, A-F04-14 … A-F04-21, A-F04-24, A-F04-26,
//! A-F04-28).
//!
//! Every test works in a temporary state root it creates and removes. **No test contacts a
//! host**: a pin's address is answered by a transport inside the test, or by a folder through
//! the development source. The archives are made up inside the test, and so is the subject
//! every recipe here is about, `engine.example`.

// A test reads top to bottom as one account of one rule; splitting it would hide the rule.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value
)]

mod common;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{Cursor, Read};
use std::net::{TcpListener, TcpStream};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use common::example;
use fire_kb::test_support::BundleBuilder;
use fire_kb::verify::sha256_hex;
use fire_kb::{Facts, JsonFacts, Release};
use fire_net::NetError;
use fire_net::download::{Opened, Request, Transport};
use fire_recipe::exec::{
    Approved, Executor, History, Inverse, Models, RunEnd, Setup, StateRecorder, undo_order,
};
use fire_recipe::{
    Cancel, Capabilities, Effects, FactsNow, Limits, ModelSource, Progress, Recorder, Silent,
    Sources, digest, resolve, select, store_model, store_model_folder,
};
use fire_state::{OwnershipManifest, RunHandle, RunStore, StateDir, StateLock, replay, standing};
use fire_store::{FetchOptions, Via, development_source, files_of};
use fire_types::action::{Action, ActionBody, ActionOutcome, EnvRecord, Grants, PyEnvArg};
use fire_types::kb::{ArticleType, BundleManifest, IndexName, TrustLevel};
use fire_types::recipe::{Recipe, Verb};
use fire_types::service::ResolvedValue;
use fire_types::{
    ActionCode, BeforeState, JournalKind, JournalRecord, KbRef, MachineId, Object, OwnedKind,
    OwnershipChange, RunId, RunKind, RunRecord, RunState, StepKind, StepResult, UndoAction,
    UndoRecord,
};
use serde_json::{Value, json};

// ── the made-up release ──────────────────────────────────────────────────────

const ARCHIVE: &str = "example.archive";
const HOSTILE: &str = "example.hostile";
const MODEL: &str = "example.model";
const ARCHIVE_URL: &str = "https://example.org/files/archive.bin";
const HOSTILE_URL: &str = "https://example.org/files/hostile.bin";
const MODEL_URL: &str = "https://example.org/files/model.bin";

/// A made-up tarball. Its bytes are the same every time it is made.
fn tar_gz(entries: &[(&str, &[u8], u32, tar::EntryType)]) -> Vec<u8> {
    let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    let mut builder = tar::Builder::new(encoder);
    for (name, bytes, mode, kind) in entries {
        let mut header = tar::Header::new_gnu();
        header.as_old_mut().name[..name.len()].copy_from_slice(name.as_bytes());
        header.set_entry_type(*kind);
        header.set_mode(*mode);
        header.set_size(bytes.len() as u64);
        header.set_cksum();
        builder.append(&header, *bytes).unwrap();
    }
    builder.into_inner().unwrap().finish().unwrap()
}

fn archive() -> Vec<u8> {
    static DATA: [u8; 2000] = [7; 2000];
    let file = tar::EntryType::Regular;
    tar_gz(&[
        ("./bin/", b"", 0o755, tar::EntryType::Directory),
        ("./bin/tool", b"a program's bytes", 0o755, file),
        ("./README.txt", b"read me", 0o644, file),
        ("./lib/data.bin", &DATA, 0o644, file),
    ])
}

/// An archive whose second entry is a link.
fn hostile() -> Vec<u8> {
    tar_gz(&[
        ("fine.txt", b"fine", 0o644, tar::EntryType::Regular),
        ("shortcut-out", b"", 0o777, tar::EntryType::Symlink),
    ])
}

fn model() -> Vec<u8> {
    (0..65_536_u32).map(|at| (at * 31 % 253) as u8).collect()
}

fn pin(id: &str, kind: &str, url: &str, bytes: &[u8], format: Option<&str>) -> Value {
    let mut pin = json!({
        "id": id, "kind": kind, "urls": [url], "bytes": bytes.len(), "sha256": sha256_hex(bytes),
        "licence": "MIT", "supply_chain": "hashed-archive",
        "restricted": "none", "requires_acceptance": false, "gated": false
    });
    if let Some(format) = format {
        pin["format"] = json!(format);
    }
    json!({ "group": "example", "pin": pin, "bundle_path": null })
}

fn provenance() -> Value {
    json!({ "status": "derived",
            "derived_from": [{ "url": "https://example.org/readme", "read": "2026-11-14" }] })
}

fn params() -> Value {
    json!({
        "engine_dir": { "type": "ref", "ref": "fire_path",
                        "default": "engines/example/{pin.build}", "from": "plan" },
        "threads": { "type": "int", "range": { "min": 1, "max": 512 },
                     "from": "profile", "fact": "cpu.cores.performance" }
    })
}

fn recipe(verb: &str, steps: Value, verify: Value) -> Value {
    json!({
        "schema": "ever-fire/recipe@1",
        "id": format!("engine.example/{verb}"), "subject": "engine.example", "verb": verb,
        "summary": "A made-up recipe.", "params": params(),
        "variants": [{
            "id": "windows", "when": { "fact": "os.family", "eq": "windows" },
            "priority": 50, "provenance": provenance(),
            "steps": steps, "verify": verify, "rollback": "auto"
        }]
    })
}

/// Fetch the archive, unpack it, write a file into it; then two reads.
fn install() -> Value {
    recipe(
        "install",
        json!([
            { "id": "get", "kind": "fetch", "artifact": ARCHIVE },
            { "id": "unpack", "kind": "unpack", "artifact": ARCHIVE, "dest": "{engine_dir}" },
            { "id": "configure", "kind": "write_file", "format": "json",
              "template": "files/engines/example/config.tmpl", "dest": "{engine_dir}/config.json" }
        ]),
        json!([
            { "id": "here", "kind": "probe", "facet": "os",
              "expect": { "fact": "os.family", "eq": "windows" } },
            { "id": "settled", "kind": "wait", "timeout_s": 2,
              "until": { "fact": "os.family", "eq": "windows" } }
        ]),
    )
}

/// Write the same file again, with other content: something is replaced.
fn configure() -> Value {
    recipe(
        "configure",
        json!([{ "id": "reconfigure", "kind": "write_file", "format": "json",
                 "template": "files/engines/example/again.tmpl", "dest": "{engine_dir}/config.json" }]),
        json!([]),
    )
}

/// Fetch and unpack an archive that holds a link.
fn update() -> Value {
    recipe(
        "update",
        json!([
            { "id": "get", "kind": "fetch", "artifact": HOSTILE },
            { "id": "unpack", "kind": "unpack", "artifact": HOSTILE, "dest": "{engine_dir}-next" }
        ]),
        json!([]),
    )
}

fn release() -> Arc<Release> {
    release_with(&[install(), configure(), update()], false, &[])
}

/// A made-up release that holds `recipes`, the made-up program's pin when `program`, and the
/// made-up service definitions `services`.
fn release_with(recipes: &[Value], program: bool, services: &[Value]) -> Arc<Release> {
    load_release(&release_files(recipes, program, services))
}

/// The files of [`release_with`]'s release, for a test that adds to them.
fn release_files(
    recipes: &[Value],
    program: bool,
    services: &[Value],
) -> BTreeMap<String, Vec<u8>> {
    let mut files = common::compiled_files();
    let index = |name: IndexName, items: Value| {
        serde_json::to_vec(
            &json!({ "schema": "ever-fire/kb@1", "index": name.as_str(), "items": items }),
        )
        .unwrap()
    };
    // A link reaches outside the state root through its target: class S2 (D-F04-85).
    let recipes: Vec<Value> = recipes
        .iter()
        .map(|recipe| {
            let links = recipe.to_string().contains(r#""kind":"link""#);
            example::entry(recipe, if links { "S2" } else { "S1" })
        })
        .collect();
    files.insert(
        IndexName::Recipes.bundle_path(),
        index(IndexName::Recipes, json!(recipes)),
    );
    files.insert(
        IndexName::Artifacts.bundle_path(),
        index(
            IndexName::Artifacts,
            json!([
                pin(
                    ARCHIVE,
                    "engine-archive",
                    ARCHIVE_URL,
                    &archive(),
                    Some("tar.gz")
                ),
                pin(
                    HOSTILE,
                    "engine-archive",
                    HOSTILE_URL,
                    &hostile(),
                    Some("tar.gz")
                ),
                pin(MODEL, "model-file", MODEL_URL, &model(), None),
            ]),
        ),
    );
    files.insert(
        IndexName::Articles.bundle_path(),
        serde_json::to_vec(&json!({
            "schema": "ever-fire/kb@1", "index": "articles",
            "token_estimator": "chars-div-4", "items": [example::article("slots")]
        }))
        .unwrap(),
    );
    if !services.is_empty() {
        files.insert(
            IndexName::Services.bundle_path(),
            index(IndexName::Services, json!(services)),
        );
        files.insert(TURN.to_owned(), b"{ \"prompt\": \"hello\" }\n".to_vec());
        // A file a check's form sends, shipped in the bundle (spec F04, D-F04-152).
        let path = IndexName::Artifacts.bundle_path();
        let mut artifacts: Value = serde_json::from_slice(&files[&path]).unwrap();
        artifacts["items"].as_array_mut().unwrap().push(json!({
            "group": "bench-inputs",
            "pin": {
                "id": SHIPPED, "kind": "bench-input", "kb_file": "bench/clips/example.wav",
                "bytes": shipped().len(), "sha256": sha256_hex(&shipped()), "licence": "MIT",
                "supply_chain": "hashed-archive"
            },
            "bundle_path": SHIPPED_FILE
        }));
        files.insert(path, serde_json::to_vec(&artifacts).unwrap());
        files.insert(SHIPPED_FILE.to_owned(), shipped());
        // A file a check's form sends as a plain field (spec F04, D-F04-167).
        files.insert(
            example::PROMPT_FILE.to_owned(),
            example::PROMPT.as_bytes().to_vec(),
        );
    }
    if program {
        let path = IndexName::Artifacts.bundle_path();
        let mut artifacts: Value = serde_json::from_slice(&files[&path]).unwrap();
        artifacts["items"].as_array_mut().unwrap().push(pin(
            PROGRAM,
            "engine-archive",
            PROGRAM_URL,
            &program_archive(),
            Some("zip"),
        ));
        files.insert(path, serde_json::to_vec(&artifacts).unwrap());
    }
    let path = IndexName::Policy.bundle_path();
    let mut policy: Value = serde_json::from_slice(&files[&path]).unwrap();
    policy["hosts"] = json!({
        "hosts": [{ "host": "example.org", "role": "download", "immutable_paths": ["^/files/[^/]+$"] }],
        "reviewed": "2026-11-14"
    });
    files.insert(path, serde_json::to_vec(&policy).unwrap());
    files.insert(
        "files/engines/example/config.tmpl".to_owned(),
        b"{{ \"workers\": {threads} }}\n".to_vec(),
    );
    files.insert(
        "files/engines/example/again.tmpl".to_owned(),
        b"{{ \"dir\": \"{engine_dir}\", \"workers\": {threads} }}\n".to_vec(),
    );
    files
}

/// A release of `files`, whose downloads come from `example.org`.
fn load_release(files: &BTreeMap<String, Vec<u8>>) -> Arc<Release> {
    let bundle = BundleBuilder::new().build();
    let mut manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    manifest.hosts = vec!["example.org".to_owned()];
    Release::load(manifest, bundle.manifest_sha256, files).unwrap()
}

fn machine() -> JsonFacts {
    JsonFacts::new(json!({
        "os": { "family": "windows", "arch": "x86_64" },
        "cpu": { "cores": { "performance": 4 } },
        "network": { "metered": false }
    }))
}

/// The facts as they are now: for these tests, what they always were.
struct Now(JsonFacts);

impl FactsNow for Now {
    fn read(&mut self) -> Box<dyn Facts + '_> {
        Box::new(&self.0)
    }
}

/// The machine as it is now, and a run that is cancelled the first time an action reads it:
/// a cancel that falls inside the action by an event, not after a pause.
struct CancelOnRead {
    facts: JsonFacts,
    cancel: Arc<Cancel>,
    /// When the cancel was set. `None`: nothing read the machine.
    set: Option<Instant>,
}

impl FactsNow for CancelOnRead {
    fn read(&mut self) -> Box<dyn Facts + '_> {
        if self.set.is_none() {
            self.cancel.set();
            self.set = Some(Instant::now());
        }
        Box::new(&self.facts)
    }
}

/// The actions of one made-up recipe, numbered from `first`.
fn resolved(release: &Release, recipe: &Value, facts: &JsonFacts, first: u32) -> Vec<Action> {
    let typed = example::typed(recipe);
    let selection = select(&typed, release, facts, &Capabilities::m3());
    resolve(&typed, &selection, &Sources::of(facts), release, first)
        .unwrap_or_else(|refused| panic!("{refused:?}"))
        .actions
}

/// The whole made-up plan: install (five actions), then the model.
fn whole_plan(release: &Release) -> Vec<Action> {
    let mut actions = resolved(release, &install(), &machine(), 1);
    actions.push(store_model("text", &KbRef::from(MODEL), release, &machine(), 6).unwrap());
    actions
}

fn approved() -> Grants {
    serde_json::from_value(json!({
        "approval": { "by": "user", "at": "2026-11-14T10:00:00.000Z" },
        "consent": [], "max_class": "S1"
    }))
    .unwrap()
}

// ── a transport inside the test ──────────────────────────────────────────────

#[derive(Clone, Copy)]
enum Trouble {
    /// The line goes away after this many bytes.
    Break(usize),
    /// Nothing more arrives after this many bytes.
    Stall(usize),
    /// A file of the right size arrives, and it is not the pinned one.
    Wrong,
}

struct Body {
    bytes: Cursor<Vec<u8>>,
    then: Option<Trouble>,
    released: Arc<AtomicBool>,
}

impl Read for Body {
    fn read(&mut self, into: &mut [u8]) -> std::io::Result<usize> {
        let read = self.bytes.read(into)?;
        if read > 0 {
            return Ok(read);
        }
        match self.then {
            None | Some(Trouble::Wrong) => Ok(0),
            Some(Trouble::Break(_)) => {
                Err(std::io::Error::from(std::io::ErrorKind::ConnectionReset))
            }
            Some(Trouble::Stall(_)) => {
                while !self.released.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(20));
                }
                Ok(0)
            }
        }
    }
}

/// The three made-up files, each at its pin's address, with a validator to resume against.
#[derive(Default)]
struct Hosts {
    asked: Mutex<Vec<(String, u64)>>,
    /// What goes wrong at one address, the first time it is asked.
    trouble: Mutex<Option<(&'static str, Trouble)>>,
    released: Arc<AtomicBool>,
}

impl Hosts {
    fn with(url: &'static str, trouble: Trouble) -> Self {
        let hosts = Self::default();
        *hosts.trouble.lock().unwrap() = Some((url, trouble));
        hosts
    }

    fn asked(&self) -> Vec<(String, u64)> {
        self.asked.lock().unwrap().clone()
    }
}

impl Drop for Hosts {
    fn drop(&mut self) {
        self.released.store(true, Ordering::SeqCst);
    }
}

impl Transport for Hosts {
    fn open(&self, request: &Request<'_>) -> fire_net::Result<Opened> {
        self.asked
            .lock()
            .unwrap()
            .push((request.url.to_owned(), request.offset));
        let mut file = match request.url {
            ARCHIVE_URL => archive(),
            HOSTILE_URL => hostile(),
            MODEL_URL => model(),
            TOOLS_URL => tools_archive(),
            INTERPRETER_URL => interpreter_archive(),
            SETTINGS_URL => settings(),
            ENGINE_BUILD_URL => engine_build(),
            WORDS_URL => words(),
            LINKED_URL => linked_build(),
            PROGRAM_URL => program_archive(),
            other => {
                return Err(NetError::Status {
                    url: other.to_owned(),
                    status: 404,
                });
            }
        };
        let total = file.len();
        let from = if request.if_range == Some("\"v1\"") {
            usize::try_from(request.offset).unwrap()
        } else {
            0
        };
        let mut trouble = self.trouble.lock().unwrap();
        let then = trouble
            .filter(|(url, _)| *url == request.url)
            .map(|(_, trouble)| trouble);
        if then.is_some() {
            *trouble = None;
        }
        let until = match then {
            Some(Trouble::Break(after) | Trouble::Stall(after)) => (from + after).min(total),
            Some(Trouble::Wrong) => {
                for byte in &mut file {
                    *byte = !*byte;
                }
                total
            }
            None => total,
        };
        Ok(Opened::Body {
            from: from as u64,
            total: Some(total as u64),
            validator: Some("\"v1\"".to_owned()),
            body: Box::new(Body {
                bytes: Cursor::new(file[from..until].to_vec()),
                then,
                released: self.released.clone(),
            }),
        })
    }
}

// ── a state root, a run, and what is under them ──────────────────────────────

struct World {
    folder: tempfile::TempDir,
    dir: StateDir,
    lock: StateLock,
}

/// A state root that already holds two files of the person's own.
fn world() -> World {
    let folder = tempfile::tempdir().unwrap();
    for (path, bytes) in [
        ("engines/other/keep.txt", "theirs"),
        ("models/mine.bin", "mine"),
    ] {
        let path = folder.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }
    World {
        dir: StateDir::new(folder.path()),
        lock: StateLock::acquire(folder.path(), "test", "0").unwrap(),
        folder,
    }
}

fn new_run<'d>(dir: &'d StateDir, lock: &StateLock) -> RunHandle<'d> {
    // A run's id orders it among the runs; two made in one instant would have no order.
    std::thread::sleep(Duration::from_millis(3));
    RunStore::new(dir)
        .create(
            lock,
            &RunRecord::new(MachineId::generate(), RunKind::Setup, RunState::Execute),
        )
        .unwrap()
}

/// Every file under the state root that is not one of the records, with its size and its
/// SHA-256. The records only grow, and are not part of what an undo puts back: the runs'
/// folders, the ownership manifest, the lock.
fn listing(root: &Path) -> BTreeMap<String, (u64, String)> {
    fn walk(root: &Path, folder: &Path, out: &mut BTreeMap<String, (u64, String)>) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            // Records an undo never takes back: the runs' own, and the telemetry events a
            // supervisor writes of every move it made (spec F18, D-F18-50; F01, D-F01-31).
            if [
                "runs",
                "tmp",
                "ownership.jsonl",
                "lock",
                "lock.json",
                "telemetry",
            ]
            .contains(&name.as_str())
            {
                continue;
            }
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                out.insert(name, (bytes.len() as u64, sha256_hex(&bytes)));
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

fn fetching() -> FetchOptions {
    FetchOptions {
        limits: fire_store::Limits {
            idle: Duration::from_secs(60),
            block_bytes: 512,
            ..fire_store::Limits::default()
        },
        ..FetchOptions::default()
    }
}

/// One call of the executor over a run's files.
struct Go<'g> {
    dir: &'g StateDir,
    lock: &'g StateLock,
    release: &'g Release,
    run: &'g RunHandle<'g>,
    actions: &'g [Action],
    via: Via<'g>,
    grants: Grants,
    fetch: FetchOptions,
    limits: Limits,
    /// The facts as they are when an action reads them.
    now: RefCell<Box<dyn FactsNow + 'g>>,
}

/// The made-up machine, as the facts of now.
fn now<'g>() -> RefCell<Box<dyn FactsNow + 'g>> {
    RefCell::new(Box::new(Now(machine())))
}

impl Go<'_> {
    fn with(
        &self,
        recorder: &mut dyn Recorder,
        cancel: &Cancel,
        progress: &mut dyn Progress,
    ) -> RunEnd {
        let mut now = self.now.borrow_mut();
        let mut executor = Executor::new(
            Setup {
                dir: self.dir,
                lock: self.lock,
                release: self.release,
                run: self.run.run_id(),
                via: self.via,
                fetch: self.fetch,
                limits: self.limits,
            },
            &mut **now,
        );
        let approved = digest(self.actions);
        executor.run(
            &Approved {
                actions: self.actions,
                digest: Some(&approved),
                grants: &self.grants,
            },
            &History::read(self.run).unwrap(),
            recorder,
            cancel,
            progress,
        )
    }

    fn go(&self) -> RunEnd {
        let mut recorder =
            StateRecorder::open(self.dir, self.lock, self.run, RunState::Execute).unwrap();
        self.with(&mut recorder, &Cancel::new(), &mut Silent)
    }
}

fn going<'g>(
    world: &'g World,
    release: &'g Release,
    run: &'g RunHandle<'g>,
    actions: &'g [Action],
    hosts: &'g Hosts,
) -> Go<'g> {
    Go {
        dir: &world.dir,
        lock: &world.lock,
        release,
        run,
        actions,
        via: Via::network(hosts),
        grants: approved(),
        fetch: fetching(),
        limits: Limits::default(),
        now: now(),
    }
}

fn action_of(line: &JournalRecord) -> Option<u64> {
    line.outputs.get("action").and_then(Value::as_u64)
}

fn lines(run: &RunHandle<'_>, kind: JournalKind) -> Vec<JournalRecord> {
    run.read_journal()
        .unwrap()
        .0
        .into_iter()
        .filter(|line| line.kind == kind)
        .collect()
}

/// What the journal and the undo log of a run must always say together (A-F04-16,
/// A-F04-17): an action that finished has no later `step` line, and a `result` that names an
/// undo record names the one written for its own `step` line.
fn the_records_agree(run: &RunHandle<'_>) {
    let history = History::read(run).unwrap();
    let mut finished: BTreeMap<u64, u64> = BTreeMap::new();
    let mut last_step: BTreeMap<u64, u64> = BTreeMap::new();
    for line in &history.journal {
        let Some(action) = action_of(line) else {
            continue;
        };
        match (line.kind, line.result) {
            (JournalKind::Step, _) => {
                assert!(
                    !finished.contains_key(&action),
                    "action {action} was run again after it had finished"
                );
                last_step.insert(action, line.seq);
            }
            (JournalKind::Result, result) => {
                if matches!(result, Some(StepResult::Ok | StepResult::Skipped)) {
                    finished.insert(action, line.seq);
                }
                if let Some(seq) = line.undo_ref {
                    let record = history
                        .undo
                        .iter()
                        .find(|record| record.seq == seq)
                        .unwrap_or_else(|| {
                            panic!("action {action} names an undo record that is not there")
                        });
                    assert_eq!(record.journal_seq, last_step[&action], "action {action}");
                    assert!(record.journal_seq < line.seq);
                }
            }
            _ => {}
        }
    }
}

// ── the order of an effect ───────────────────────────────────────────────────

#[test]
fn a_run_carries_the_list_out_and_a_second_run_finds_everything_in_place() {
    let (world, release, hosts) = (world(), release(), Hosts::default());
    let actions = whole_plan(&release);
    assert_eq!(actions.len(), 6);
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );

    let root = world.folder.path();
    let made = root.join("engines/example/b1");
    assert_eq!(
        std::fs::read(made.join("bin/tool")).unwrap(),
        b"a program's bytes"
    );
    assert_eq!(
        std::fs::read(made.join("config.json")).unwrap(),
        b"{ \"workers\": 4 }\n"
    );
    assert!(made.join(".fire-manifest.json").is_file());
    assert!(!root.join("engines/example/b1.fire-unpacking").exists());
    assert_eq!(
        hosts.asked(),
        [(ARCHIVE_URL.to_owned(), 0), (MODEL_URL.to_owned(), 0)]
    );

    // One `step` and one `result` per action, in order; four of them made something, and
    // each of those wrote its inverse down first.
    let results = lines(&run, JournalKind::Result);
    assert_eq!(lines(&run, JournalKind::Step).len(), 6);
    assert_eq!(results.len(), 6);
    assert!(
        results
            .iter()
            .all(|line| line.result == Some(StepResult::Ok))
    );
    let undo = run.read_undo().unwrap().0;
    let inverses: Vec<&UndoAction> = undo.iter().map(|record| &record.action).collect();
    assert!(matches!(
        inverses[..],
        [
            UndoAction::RemoveArtifact { .. },
            UndoAction::RemovePath { .. },
            UndoAction::RestoreFile { .. },
            UndoAction::RemoveArtifact { .. }
        ]
    ));
    assert_eq!(undo[2].before.as_ref().unwrap().existed, Some(false));
    the_records_agree(&run);
    let owned = OwnershipManifest::new(&world.dir).read().unwrap().0;
    let targets: Vec<(OwnedKind, &str)> = owned
        .iter()
        .map(|line| (line.kind, line.target.as_str()))
        .collect();
    assert_eq!(targets.len(), 4);
    assert_eq!(targets[1], (OwnedKind::Dir, "engines/example/b1"));
    assert_eq!(
        targets[2],
        (OwnedKind::File, "engines/example/b1/config.json")
    );
    assert!(
        owned
            .iter()
            .all(|line| line.change == OwnershipChange::Created)
    );

    // A finished action is never run twice: the same run again does nothing and writes
    // nothing.
    let journal = run.read_journal().unwrap().0.len();
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    assert_eq!(run.read_journal().unwrap().0.len(), journal);
    assert_eq!(hosts.asked().len(), 2);

    // A second run on the same root: everything is in place. It fetches nothing, unpacks
    // nothing, and writes no undo record.
    let before = listing(root);
    let second = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &second, &actions, &hosts).go(),
        RunEnd::Done
    );
    assert_eq!(hosts.asked().len(), 2, "nothing was asked of a host");
    assert_eq!(second.read_undo().unwrap().0, Vec::new());
    assert_eq!(listing(root), before);
    let results = lines(&second, JournalKind::Result);
    let already: Vec<bool> = results
        .iter()
        .map(|line| line.outputs.get("already") == Some(&json!(true)))
        .collect();
    assert_eq!(already, [true, true, true, false, false, true]);
    assert!(results.iter().all(|line| line.undo_ref.is_none()));
    assert_eq!(
        OwnershipManifest::new(&world.dir).read().unwrap().0.len(),
        4
    );
}

/// A recorder that stops the run at one of the five writes of one action, as a process that
/// ends there would: after the write was made, or — for the fourth, the effect — once the
/// effect is made and before its result is written.
struct StopsAt<'r> {
    inner: &'r mut dyn Recorder,
    action: u32,
    write: u8,
    current: u32,
}

impl StopsAt<'_> {
    fn stop(&self, write: u8) -> Result<(), String> {
        if self.current == self.action && self.write == write {
            Err(format!("stopped after write {write}"))
        } else {
            Ok(())
        }
    }
}

impl Recorder for StopsAt<'_> {
    fn started(&mut self, action: &Action, outputs: Object) -> Result<u64, String> {
        self.current = action.n();
        let seq = self.inner.started(action, outputs)?;
        self.stop(1).map(|()| seq)
    }

    fn next_undo(&self) -> u64 {
        self.inner.next_undo()
    }

    fn undo(
        &mut self,
        action: &Action,
        journal_seq: u64,
        inverse: UndoAction,
        before: Option<BeforeState>,
    ) -> Result<UndoRecord, String> {
        let record = self.inner.undo(action, journal_seq, inverse, before)?;
        self.stop(2).map(|()| record)
    }

    fn owned(
        &mut self,
        kind: OwnedKind,
        target: &str,
        change: OwnershipChange,
    ) -> Result<(), String> {
        self.inner.owned(kind, target, change)?;
        self.stop(3)
    }

    fn finished(&mut self, action: &Action, outcome: &ActionOutcome) -> Result<(), String> {
        self.stop(4)?;
        self.inner.finished(action, outcome)?;
        self.stop(5)
    }

    fn reverted(&mut self, record: &UndoRecord) -> Result<(), String> {
        self.inner.reverted(record)
    }
}

#[test]
fn a_stop_after_each_of_the_five_writes_resumes_to_the_same_end() {
    let release = release();
    let actions = whole_plan(&release);
    // What an uninterrupted run leaves.
    let reference = {
        let (world, hosts) = (world(), Hosts::default());
        let run = new_run(&world.dir, &world.lock);
        assert_eq!(
            going(&world, &release, &run, &actions, &hosts).go(),
            RunEnd::Done
        );
        listing(world.folder.path())
    };
    assert_eq!(reference.len(), 11);

    // Every kind that has an effect, at each of its five writes; and one that has none, at
    // the three it has.
    let mut cases: Vec<(u32, u8)> = Vec::new();
    for action in [1, 2, 3, 6] {
        cases.extend((1..=5).map(|write| (action, write)));
    }
    cases.extend([(4, 1), (4, 4), (4, 5)]);
    for (action, write) in cases {
        let (world, hosts) = (world(), Hosts::default());
        let run = new_run(&world.dir, &world.lock);
        let go = going(&world, &release, &run, &actions, &hosts);
        {
            let mut plain =
                StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap();
            let mut stopping = StopsAt {
                inner: &mut plain,
                action,
                write,
                current: 0,
            };
            let ended = go.with(&mut stopping, &Cancel::new(), &mut Silent);
            assert_eq!(
                ended,
                RunEnd::Stopped {
                    reason: format!("stopped after write {write}")
                },
                "action {action}, write {write}"
            );
        }
        // The files alone say where the run is: an action that has its result is done, one
        // that has a `step` line and no result is in doubt.
        let steps = |run: &RunHandle<'_>| {
            lines(run, JournalKind::Step)
                .iter()
                .filter(|line| action_of(line) == Some(u64::from(action)))
                .count()
        };
        assert_eq!(steps(&run), 1);
        assert_eq!(go.go(), RunEnd::Done, "action {action}, write {write}");
        assert_eq!(
            listing(world.folder.path()),
            reference,
            "action {action}, write {write}"
        );
        the_records_agree(&run);
        // After its fifth write an action is finished, and is not run again; before that it
        // was in doubt, and was run once more.
        assert_eq!(
            steps(&run),
            if write == 5 { 1 } else { 2 },
            "action {action}, write {write}"
        );
        // Every other action ran exactly once.
        for other in (1..=6_u64).filter(|other| *other != u64::from(action)) {
            let ran = lines(&run, JournalKind::Step)
                .iter()
                .filter(|line| action_of(line) == Some(other))
                .count();
            assert_eq!(
                ran, 1,
                "action {other} when {action} stopped at write {write}"
            );
        }
        // An action in doubt that had made something was put back first, and that is written
        // down; a download in doubt is not: what arrived of it is what a resume is for.
        let reverted = lines(&run, JournalKind::Undo).len();
        let expected = usize::from(matches!(action, 2 | 3) && matches!(write, 2..=4));
        assert_eq!(reverted, expected, "action {action}, write {write}");
    }
}

const HELPER_ROOT: &str = "FIRE_RECIPE_TEST_HELPER_ROOT";
const HELPER_SOURCE: &str = "FIRE_RECIPE_TEST_HELPER_SOURCE";
const HELPER_RUN: &str = "FIRE_RECIPE_TEST_HELPER_RUN";

/// Not a test of its own: the process `a_run_resumes_after_its_process_was_killed` starts and
/// kills. Run without its variables it does nothing.
#[test]
fn helper_carries_a_run_slowly() {
    let (Ok(root), Ok(source), Ok(run)) = (
        std::env::var(HELPER_ROOT),
        std::env::var(HELPER_SOURCE),
        std::env::var(HELPER_RUN),
    ) else {
        return;
    };
    let release = release();
    let dir = StateDir::new(&root);
    let lock = StateLock::acquire(Path::new(&root), "test", "0").unwrap();
    let run = RunStore::new(&dir)
        .open(run.parse::<RunId>().unwrap())
        .unwrap();
    let source = development_source(Path::new(&source), TrustLevel::Development).unwrap();
    let actions = whole_plan(&release);
    // Slow enough that the model is still arriving when the process is killed.
    let _ = Go {
        dir: &dir,
        lock: &lock,
        release: &release,
        run: &run,
        actions: &actions,
        via: source.via(),
        grants: approved(),
        fetch: FetchOptions {
            rate: Some(4096),
            ..fetching()
        },
        limits: Limits::default(),
        now: now(),
    }
    .go();
}

#[test]
fn a_run_resumes_after_its_process_was_killed() {
    let release = release();
    let actions = whole_plan(&release);
    let source_folder = tempfile::tempdir().unwrap();
    std::fs::write(source_folder.path().join("archive.bin"), archive()).unwrap();
    std::fs::write(source_folder.path().join("model.bin"), model()).unwrap();
    let source = development_source(source_folder.path(), TrustLevel::Development).unwrap();

    // What an uninterrupted run from the same folder leaves.
    let reference = {
        let world = world();
        let run = new_run(&world.dir, &world.lock);
        let go = Go {
            dir: &world.dir,
            lock: &world.lock,
            release: &release,
            run: &run,
            actions: &actions,
            via: source.via(),
            grants: approved(),
            fetch: fetching(),
            limits: Limits::default(),
            now: now(),
        };
        assert_eq!(go.go(), RunEnd::Done);
        listing(world.folder.path())
    };

    let World { folder, dir, lock } = world();
    let run_id = new_run(&dir, &lock).run_id();
    // The other process holds the lock while it carries the run.
    drop(lock);
    let part = folder
        .path()
        .join(format!("downloads/{}.part", sha256_hex(&model())));
    let mut helper = std::process::Command::new(std::env::current_exe().unwrap())
        .args(["--exact", "helper_carries_a_run_slowly", "--test-threads=1"])
        .env(HELPER_ROOT, folder.path())
        .env(HELPER_SOURCE, source_folder.path())
        .env(HELPER_RUN, run_id.to_string())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .unwrap();
    // It is killed while the model is half-way: by the handle held here, and waited for.
    let started = Instant::now();
    let arrived = loop {
        let arrived = std::fs::metadata(&part).map_or(0, |found| found.len());
        if arrived >= 2048 {
            helper.kill().unwrap();
            helper.wait().unwrap();
            break std::fs::metadata(&part).unwrap().len();
        }
        if let Some(ended) = helper.try_wait().unwrap() {
            panic!("the helper ended by itself ({ended}) with {arrived} bytes of the model");
        }
        assert!(
            started.elapsed() < Duration::from_secs(90),
            "the helper never reached the model"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!((2048..65_536).contains(&arrived), "{arrived}");

    // The lock is free, and the run's files alone say where it stopped: five actions have
    // their result, and the sixth has a `step` line and none.
    let lock = StateLock::acquire(folder.path(), "test", "0").unwrap();
    let run = RunStore::new(&dir).open(run_id).unwrap();
    assert_eq!(lines(&run, JournalKind::Result).len(), 5);
    assert_eq!(lines(&run, JournalKind::Step).len(), 6);
    let go = Go {
        dir: &dir,
        lock: &lock,
        release: &release,
        run: &run,
        actions: &actions,
        via: source.via(),
        grants: approved(),
        fetch: fetching(),
        limits: Limits::default(),
        now: now(),
    };
    assert_eq!(go.go(), RunEnd::Done);
    assert_eq!(listing(folder.path()), reference);
    the_records_agree(&run);
    let ran = |action: u64| {
        lines(&run, JournalKind::Step)
            .iter()
            .filter(|line| action_of(line) == Some(action))
            .count()
    };
    assert_eq!(
        (1..=5).map(ran).collect::<Vec<usize>>(),
        [1; 5],
        "no finished action ran twice"
    );
    assert_eq!(ran(6), 2, "the action in doubt was run once more");
    // What had arrived was kept, not put back: nothing was reverted.
    assert_eq!(lines(&run, JournalKind::Undo), Vec::new());
}

#[test]
fn a_missing_flag_an_unapproved_plan_and_a_changed_list_write_nothing() {
    let (world, release, hosts) = (world(), release(), Hosts::default());
    let actions = whole_plan(&release);
    let run = new_run(&world.dir, &world.lock);
    let before = listing(world.folder.path());
    let nothing_happened = |what: &str| {
        assert_eq!(listing(world.folder.path()), before, "{what}");
        assert_eq!(run.read_journal().unwrap().0, Vec::new(), "{what}");
        assert_eq!(run.read_undo().unwrap().0, Vec::new(), "{what}");
        assert_eq!(hosts.asked(), Vec::new(), "{what}");
        assert_eq!(
            OwnershipManifest::new(&world.dir).read().unwrap().0,
            Vec::new(),
            "{what}"
        );
    };

    // The plan is not approved.
    let mut go = going(&world, &release, &run, &actions, &hosts);
    go.grants.approval = None;
    assert!(matches!(
        go.go(),
        RunEnd::Refused {
            code: ActionCode::ConsentMissing,
            n: Some(1),
            ..
        }
    ));
    nothing_happened("an unapproved plan");

    // What was approved allows no write: the first action that writes is named.
    let mut go = going(&world, &release, &run, &actions, &hosts);
    go.grants.max_class = fire_types::SafetyClass::S0;
    assert!(matches!(
        go.go(),
        RunEnd::Refused {
            code: ActionCode::ClassNotAllowed,
            n: Some(1),
            ..
        }
    ));
    nothing_happened("a class above what was approved");

    // On a metered connection every download needs a consent; it was not given.
    let metered = JsonFacts::new(json!({
        "os": { "family": "windows" }, "cpu": { "cores": { "performance": 4 } },
        "network": { "metered": true }
    }));
    let needing = resolved(&release, &install(), &metered, 1);
    let go = going(&world, &release, &run, &needing, &hosts);
    let refused = go.go();
    let RunEnd::Refused { code, n, detail } = &refused else {
        panic!("{refused:?}");
    };
    assert_eq!((*code, *n), (ActionCode::ConsentMissing, Some(1)));
    assert!(detail.contains("metered_network"), "{detail}");
    nothing_happened("a consent that was not given");
    // One action alone is refused the same way, before its first record.
    let mut now = Now(machine());
    let mut executor = Executor::new(
        Setup {
            dir: &world.dir,
            lock: &world.lock,
            release: &release,
            run: run.run_id(),
            via: Via::network(&hosts),
            fetch: fetching(),
            limits: Limits::default(),
        },
        &mut now,
    );
    let mut recorder =
        StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap();
    let outcome = executor
        .apply(
            &needing[0],
            &approved(),
            &mut recorder,
            &Cancel::new(),
            &mut Silent,
        )
        .unwrap();
    assert_eq!(
        (outcome.result, outcome.code),
        (StepResult::Failed, Some(ActionCode::ConsentMissing))
    );
    drop(recorder);
    nothing_happened("one action without its consent");

    // The list is not the one the plan recorded; and a plan that recorded none.
    let other = digest(&actions[..5]);
    for recorded in [Some(&other), None] {
        let ended = executor.run(
            &Approved {
                actions: &actions,
                digest: recorded,
                grants: &approved(),
            },
            &History::default(),
            &mut StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap(),
            &Cancel::new(),
            &mut Silent,
        );
        assert!(matches!(
            ended,
            RunEnd::Refused {
                code: ActionCode::ActionsChanged,
                n: None,
                ..
            }
        ));
    }
    nothing_happened("a list that is not the approved one");

    // A list that holds a kind this build does not carry out is not started at all: its
    // first five actions, which this build could carry out, are not carried out either. The
    // one kind left is a benchmark, of a profile the release carries.
    let bench: Value =
        serde_json::from_slice(&common::compiled_files()[&IndexName::Bench.bundle_path()]).unwrap();
    let measure = recipe(
        "benchmark",
        json!([{ "id": "measure", "kind": "benchmark", "service": SERVER,
                 "profile": bench["items"][0]["id"] }]),
        json!([]),
    );
    let measuring = release_with(&[measure], true, &[example_service(&[], 4)]);
    let mut unfinishable = resolved(&release, &install(), &machine(), 1);
    unfinishable.extend(service_plan(&measuring, 6));
    assert_eq!(unfinishable[5].body().kind(), StepKind::Benchmark);
    let ended = going(&world, &release, &run, &unfinishable, &hosts).go();
    assert!(
        matches!(
            ended,
            RunEnd::Refused {
                code: ActionCode::StepKindNotBuilt,
                n: Some(6),
                ..
            }
        ),
        "{ended:?}"
    );
    nothing_happened("a list this build cannot finish");
}

// ── undo ─────────────────────────────────────────────────────────────────────

fn undo(world: &World, run: &RunHandle<'_>, models: Models) -> fire_state::UndoReport {
    replay(
        run,
        &world.lock,
        RunState::RollingBack,
        &mut Inverse::new(&world.dir, &world.lock, models),
    )
    .unwrap()
}

#[test]
fn the_undo_invariant_holds_in_both_forms() {
    let (world, release, hosts) = (world(), release(), Hosts::default());
    let actions = whole_plan(&release);
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    let after_run = listing(root);

    // A default undo: everything the run made is gone, and the verified model is kept.
    let report = undo(&world, &run, Models::Keep);
    assert!(report.is_complete());
    assert_eq!((report.undone.len(), report.kept.len()), (3, 1));
    let after_undo = listing(root);
    // What is kept is computed from the records and the store, and compared for equality:
    // the earlier listing "or more" would prove nothing.
    let kept: Vec<String> = files_of(&world.dir, &KbRef::from(MODEL));
    assert_eq!(kept.len(), 2);
    let mut expected = before.clone();
    for path in &kept {
        expected.insert(path.clone(), after_run[path].clone());
    }
    assert_eq!(after_undo, expected);
    // Kept is a fact on disk: the record stands and is said to be kept once, the run has no
    // open effect, and the ownership manifest still says the file is Fire's.
    assert_eq!(
        lines(&run, JournalKind::Undo)
            .iter()
            .filter(|line| line.is_kept_undo())
            .count(),
        1
    );
    let stands = standing(&run).unwrap();
    assert_eq!(
        (stands.open.len(), stands.kept.len(), stands.undone.len()),
        (0, 1, 3)
    );
    assert!(!stands.has_open_effects());
    let owned = OwnershipManifest::new(&world.dir).read().unwrap().0;
    let removed: Vec<&str> = owned
        .iter()
        .filter(|line| line.change == OwnershipChange::Removed)
        .map(|line| line.target.as_str())
        .collect();
    assert_eq!(removed.len(), 3);
    assert!(
        !removed.contains(&kept[0].as_str()),
        "the kept model has no `removed` line"
    );

    // A second default undo keeps it again, and does not say so a second time.
    let journal = run.read_journal().unwrap().0.len();
    let again = undo(&world, &run, Models::Keep);
    assert_eq!(
        (
            again.already_undone.len(),
            again.kept.len(),
            again.undone.len()
        ),
        (3, 1, 0)
    );
    assert_eq!(run.read_journal().unwrap().0.len(), journal);
    assert_eq!(listing(root), expected);

    // The one way a kept model is removed: the same record, applied.
    let with_models = undo(&world, &run, Models::Remove);
    assert_eq!((with_models.undone.len(), with_models.kept.len()), (1, 0));
    let after_models = listing(root);
    assert_eq!(after_models, before);
    assert_eq!(
        files_of(&world.dir, &KbRef::from(MODEL)),
        Vec::<String>::new()
    );
    assert!(
        OwnershipManifest::new(&world.dir)
            .read()
            .unwrap()
            .0
            .iter()
            .any(|line| line.change == OwnershipChange::Removed && line.target == kept[0])
    );
    // And then there is nothing to undo.
    let nothing = undo(&world, &run, Models::Remove);
    assert_eq!((nothing.undone.len(), nothing.already_undone.len()), (0, 4));

    if let Some(path) = common::report_to("FIRE_RECIPE_UNDO_REPORT") {
        let bytes = |listing: &BTreeMap<String, (u64, String)>| {
            listing.values().map(|(bytes, _)| bytes).sum::<u64>()
        };
        let report = json!({
            "before": { "files": before.len(), "bytes": bytes(&before) },
            "after_run": { "files": after_run.len(), "bytes": bytes(&after_run) },
            "after_undo": { "files": after_undo.len(), "bytes": bytes(&after_undo), "kept": kept.len() },
            "after_undo_with_models": { "files": after_models.len(), "bytes": bytes(&after_models) },
        });
        std::fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    }
}

#[test]
fn runs_are_undone_newest_first_and_a_kept_model_holds_nothing_back() {
    let (world, release, hosts) = (world(), release(), Hosts::default());
    let root = world.folder.path();
    let before = listing(root);
    let plan = whole_plan(&release);
    let config = root.join("engines/example/b1/config.json");

    // Run A installs and fetches the model. Run B replaces a file run A wrote.
    let a = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &a, &plan, &hosts).go(),
        RunEnd::Done
    );
    let written_by_a = std::fs::read(&config).unwrap();
    let again = resolved(&release, &configure(), &machine(), 1);
    let b = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &b, &again, &hosts).go(),
        RunEnd::Done
    );
    // What was there was copied before it was replaced, under the record's own number.
    let text = String::from_utf8(std::fs::read(&config).unwrap()).unwrap();
    let place = root.to_string_lossy().replace('\\', "/");
    assert_eq!(
        text,
        format!("{{ \"dir\": \"{place}/engines/example/b1\", \"workers\": 4 }}\n")
    );
    let record = &b.read_undo().unwrap().0[0];
    let was = record.before.as_ref().unwrap();
    assert_eq!(was.existed, Some(true));
    assert_eq!(
        was.sha256.as_deref(),
        Some(sha256_hex(&written_by_a).as_str())
    );
    let copy = was.backup_path.clone().unwrap();
    assert_eq!(copy, format!("runs/{}/backup/{}", b.run_id(), record.seq));
    assert_eq!(std::fs::read(root.join(&copy)).unwrap(), written_by_a);

    // A may not be undone while B, which rests on it, still has effects.
    let refused = undo_order(&world.dir, a.run_id()).unwrap_err();
    assert_eq!(refused.code, ActionCode::UndoOutOfOrder);
    assert!(
        refused.detail.contains(&b.run_id().to_string()),
        "{}",
        refused.detail
    );
    assert_eq!(undo_order(&world.dir, b.run_id()), Ok(()));

    // B is undone: the file holds exactly what A wrote.
    assert!(undo(&world, &b, Models::Keep).is_complete());
    assert_eq!(std::fs::read(&config).unwrap(), written_by_a);
    assert_eq!(undo_order(&world.dir, a.run_id()), Ok(()));

    // A is undone and its model kept: A has no open effect, so it holds nothing back.
    assert_eq!(undo(&world, &a, Models::Keep).kept.len(), 1);
    assert!(!standing(&a).unwrap().has_open_effects());
    let kept = files_of(&world.dir, &KbRef::from(MODEL));
    assert_eq!(kept.len(), 2);

    // Run C finds the model in place and writes no undo record for it. While C has effects
    // the model may not be removed: C may be the one serving it.
    let c = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &c, &plan, &hosts).go(),
        RunEnd::Done
    );
    let recorded = c.read_undo().unwrap().0;
    assert_eq!(recorded.len(), 3);
    assert!(recorded.iter().all(|record| {
        !matches!(&record.action, UndoAction::RemoveArtifact { artifact } if artifact.as_str() == MODEL)
    }));
    assert_eq!(
        undo_order(&world.dir, a.run_id()).unwrap_err().code,
        ActionCode::UndoOutOfOrder
    );
    // Undoing C leaves the model: C did not put it there.
    let report = undo(&world, &c, Models::Keep);
    assert_eq!((report.undone.len(), report.kept.len()), (3, 0));
    assert_eq!(files_of(&world.dir, &KbRef::from(MODEL)), kept);

    // Now it is removed, through A's record, and A's journal and the manifest say so.
    assert_eq!(undo_order(&world.dir, a.run_id()), Ok(()));
    let report = undo(&world, &a, Models::Remove);
    assert_eq!((report.undone.len(), report.kept.len()), (1, 0));
    assert_eq!(standing(&a).unwrap().kept, Vec::<u64>::new());
    assert_eq!(listing(root), before);
}

#[test]
fn a_partial_model_is_not_kept() {
    let (world, release) = (world(), release());
    let root = world.folder.path();
    let before = listing(root);
    let plan = whole_plan(&release);
    let hosts = Hosts::with(MODEL_URL, Trouble::Break(4096));
    let run = new_run(&world.dir, &world.lock);
    // The line drops while the model arrives. The action failed and left what had arrived,
    // on purpose; the five before it stand.
    let ended = going(&world, &release, &run, &plan, &hosts).go();
    assert_eq!(
        ended,
        RunEnd::Failed {
            n: 6,
            code: ActionCode::Offline
        }
    );
    let partial = files_of(&world.dir, &KbRef::from(MODEL));
    assert_eq!(partial.len(), 2);
    assert!(partial.iter().all(|path| path.starts_with("downloads/")));
    assert_eq!(
        std::fs::metadata(root.join(&partial[1])).unwrap().len(),
        4096
    );
    assert!(root.join("engines/example/b1/config.json").is_file());
    let last = lines(&run, JournalKind::Result).pop().unwrap();
    assert_eq!(last.result, Some(StepResult::Failed));
    assert_eq!(last.outputs["code"], json!("OFFLINE"));
    assert!(
        last.undo_ref.is_some(),
        "what was left is accounted for by its record"
    );
    the_records_agree(&run);

    // A default undo keeps a verified model. This is not one: it goes with everything else.
    let report = undo(&world, &run, Models::Keep);
    assert_eq!((report.undone.len(), report.kept.len()), (4, 0));
    assert_eq!(listing(root), before);
}

#[test]
fn each_inverse_tolerates_nothing_to_undo_and_none_can_name_the_journal() {
    let world = world();
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    let record = |seq: u64, action: Value, was: Option<Value>| -> UndoRecord {
        let mut record = json!({
            "seq": seq, "at": "2026-11-14T10:00:00.000Z", "run_id": run.run_id(),
            "journal_seq": 1, "safety": "S1", "action": action
        });
        if let Some(was) = was {
            record["before"] = was;
        }
        serde_json::from_value(record).unwrap()
    };
    let mut inverse = Inverse::new(&world.dir, &world.lock, Models::Keep);
    let mut apply = |record: &UndoRecord| fire_state::UndoEffects::apply(&mut inverse, record);

    // The effect never happened: each inverse succeeds, twice, and changes nothing.
    let never = [
        record(
            1,
            json!({ "op": "remove_artifact", "artifact": MODEL }),
            None,
        ),
        record(
            2,
            json!({ "op": "remove_path", "path": "engines/example/b1", "kind": "dir" }),
            None,
        ),
        record(
            3,
            json!({ "op": "remove_path", "path": "engines/example/b1/x", "kind": "file" }),
            None,
        ),
        record(
            4,
            json!({ "op": "restore_file", "path": "engines/example/b1/config.json" }),
            Some(json!({ "existed": false })),
        ),
    ];
    for record in &never {
        for _ in 0..2 {
            assert_eq!(
                apply(record),
                Ok(fire_state::Applied::Undone),
                "{:?}",
                record.action
            );
        }
    }
    assert_eq!(listing(root), before);
    assert_eq!(
        OwnershipManifest::new(&world.dir).read().unwrap().0,
        Vec::new()
    );

    // Nothing that is the journal's, the release's, the settings', a secret's or the lock's
    // can be named, by any spelling; nor anything outside the state root.
    for path in [
        "runs/x",
        "kb/x",
        "config.json",
        "admin.token",
        "secrets.json",
        "ownership.jsonl",
        "lock",
        "lock.json",
        "fire.json",
        "store/blobs/x",
        "tmp/x",
        "../x",
        "/x",
        "C:/x",
        "engines/../runs/x",
        "engines\\..\\runs",
        "",
        ".",
    ] {
        for (action, was) in [
            (
                json!({ "op": "remove_path", "path": path, "kind": "dir" }),
                None,
            ),
            (
                json!({ "op": "remove_path", "path": path, "kind": "file" }),
                None,
            ),
            (
                json!({ "op": "restore_file", "path": path }),
                Some(json!({ "existed": false })),
            ),
        ] {
            let refused = apply(&record(9, action, was)).unwrap_err();
            assert!(refused.starts_with("UNDO_FAILED"), "{path:?}: {refused}");
        }
    }
    // Something a person put under one of Fire's folders is removed only by a record that
    // names it — and no record of a run of this build does. The files of theirs stand.
    assert_eq!(listing(root), before);

    // A record that does not say what was there, and a copy that is not the recorded one.
    let config = "engines/example/b1/config.json";
    let silent = record(5, json!({ "op": "restore_file", "path": config }), None);
    assert!(apply(&silent).unwrap_err().starts_with("UNDO_FAILED"));
    let copy = format!("runs/{}/backup/6", run.run_id());
    std::fs::create_dir_all(root.join(&copy).parent().unwrap()).unwrap();
    std::fs::write(root.join(&copy), b"what was there").unwrap();
    let was = |sha256: &str, path: &str| json!({ "existed": true, "sha256": sha256, "backup_path": path });
    let right = sha256_hex(b"what was there");
    let wrong_digest = record(
        6,
        json!({ "op": "restore_file", "path": config }),
        Some(was(&sha256_hex(b"else"), &copy)),
    );
    assert!(apply(&wrong_digest).unwrap_err().starts_with("UNDO_FAILED"));
    let not_its_own = record(
        6,
        json!({ "op": "restore_file", "path": config }),
        Some(was(&right, "runs/x/backup/6")),
    );
    assert!(apply(&not_its_own).unwrap_err().starts_with("UNDO_FAILED"));
    assert!(!root.join(config).exists());
    // The right copy is put back, exactly, and a second time changes nothing.
    let good = record(
        6,
        json!({ "op": "restore_file", "path": config }),
        Some(was(&right, &copy)),
    );
    for _ in 0..2 {
        assert_eq!(apply(&good), Ok(fire_state::Applied::Undone));
        assert_eq!(std::fs::read(root.join(config)).unwrap(), b"what was there");
    }
    // An inverse this build does not carry out is a failure, not a success.
    let other = record(7, json!({ "op": "drop_reference", "reference": "x" }), None);
    assert!(apply(&other).unwrap_err().starts_with("UNDO_FAILED"));
}

#[test]
fn an_undo_record_that_names_a_root_alone_is_refused_and_removes_nothing() {
    let world = world();
    let root = world.folder.path();
    let run = new_run(&world.dir, &world.lock);
    let roots = ["engines", "envs", "models", "services", "downloads"];
    // Something stands under every root, and beside every root where the folder an unpack
    // works in would be.
    for name in roots {
        for folder in [name.to_owned(), format!("{name}.fire-unpacking")] {
            std::fs::create_dir_all(root.join(&folder)).unwrap();
            std::fs::write(root.join(&folder).join("theirs.txt"), b"theirs").unwrap();
        }
    }
    let before = listing(root);
    assert_eq!(before.len(), 12);

    let mut inverse = Inverse::new(&world.dir, &world.lock, Models::Remove);
    for name in roots {
        for spelled in [
            name.to_owned(),
            format!("{name}/"),
            format!("{name}/."),
            format!("./{name}"),
        ] {
            for (action, was) in [
                (
                    json!({ "op": "remove_path", "path": spelled, "kind": "dir" }),
                    None,
                ),
                (
                    json!({ "op": "remove_path", "path": spelled, "kind": "file" }),
                    None,
                ),
                (
                    json!({ "op": "restore_file", "path": spelled }),
                    Some(json!({ "existed": false })),
                ),
            ] {
                let mut record = json!({
                    "seq": 1, "at": "2026-11-14T10:00:00.000Z", "run_id": run.run_id(),
                    "journal_seq": 1, "safety": "S1", "action": action
                });
                if let Some(was) = was {
                    record["before"] = was;
                }
                let record: UndoRecord = serde_json::from_value(record).unwrap();
                let refused = fire_state::UndoEffects::apply(&mut inverse, &record).unwrap_err();
                assert!(refused.starts_with("UNDO_FAILED"), "{spelled:?}: {refused}");
            }
        }
    }
    // Every file under every root is still there, and so is every folder beside one.
    assert_eq!(listing(root), before);
    for name in roots {
        assert!(root.join(name).join("theirs.txt").is_file(), "{name}");
    }
    assert_eq!(
        OwnershipManifest::new(&world.dir).read().unwrap().0,
        Vec::new()
    );
}

// ── a failed action, and a cancelled one (A-F04-24, A-F04-26) ────────────────

#[test]
fn a_hostile_archive_and_a_foreign_destination_leave_nothing_of_the_action() {
    let (world, release, hosts) = (world(), release(), Hosts::default());
    let root = world.folder.path();

    // An archive that holds a link: the unpack fails, and removes what it had begun.
    let actions = resolved(&release, &update(), &machine(), 1);
    let run = new_run(&world.dir, &world.lock);
    let ended = going(&world, &release, &run, &actions, &hosts).go();
    assert_eq!(
        ended,
        RunEnd::Failed {
            n: 2,
            code: ActionCode::UnpackRefused
        }
    );
    let made: Vec<String> = std::fs::read_dir(root.join("engines/example"))
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(
        made,
        Vec::<String>::new(),
        "no destination and no folder it worked in"
    );
    let last = lines(&run, JournalKind::Result).pop().unwrap();
    let detail = last.outputs["detail"].as_str().unwrap();
    // The entry is named by its position, never by its name.
    assert!(detail.starts_with("entry 2: "), "{detail}");
    assert!(!detail.contains("shortcut"), "{detail}");
    assert_eq!(last.undo_ref, None, "nothing of it is left to undo");
    // Its own inverse was applied and journalled; the fetch before it stands.
    let stands = standing(&run).unwrap();
    assert_eq!((stands.open.len(), stands.undone.len()), (1, 1));
    assert_eq!(files_of(&world.dir, &KbRef::from(HOSTILE)).len(), 2);
    the_records_agree(&run);
    assert!(undo(&world, &run, Models::Keep).is_complete());

    // A destination that is there and that nobody accounts for: nothing is unpacked over it,
    // and nothing is written down as Fire's to remove.
    let foreign = root.join("engines/example/b1");
    std::fs::create_dir_all(&foreign).unwrap();
    std::fs::write(foreign.join("theirs.txt"), b"theirs").unwrap();
    let plan = whole_plan(&release);
    let run = new_run(&world.dir, &world.lock);
    let ended = going(&world, &release, &run, &plan, &hosts).go();
    assert_eq!(
        ended,
        RunEnd::Failed {
            n: 2,
            code: ActionCode::DestExists
        }
    );
    assert_eq!(
        std::fs::read(foreign.join("theirs.txt")).unwrap(),
        b"theirs"
    );
    let recorded = run.read_undo().unwrap().0;
    assert_eq!(recorded.len(), 1, "the fetch, and nothing for the unpack");
    assert!(matches!(
        recorded[0].action,
        UndoAction::RemoveArtifact { .. }
    ));
    assert!(undo(&world, &run, Models::Keep).is_complete());
    assert!(
        foreign.join("theirs.txt").is_file(),
        "an undo removes what a run put there, not what it found"
    );
}

/// Two archives into one folder (spec F04, D-F04-106, A-F04-46): each is read from the store,
/// and a name the second holds that the first already put there leaves nothing of the action.
#[test]
fn two_archives_that_share_a_name_leave_nothing_of_the_one_folder() {
    let (world, hosts) = (world(), Hosts::default());
    let root = world.folder.path();
    let both = recipe(
        "install",
        json!([
            { "id": "get", "kind": "fetch", "artifact": ARCHIVE },
            { "id": "get-program", "kind": "fetch", "artifact": PROGRAM },
            { "id": "unpack", "kind": "unpack", "artifact": ARCHIVE, "also": [PROGRAM],
              "dest": "{engine_dir}" }
        ]),
        json!([]),
    );
    let release = release_with(std::slice::from_ref(&both), true, &[]);
    let actions = resolved(&release, &both, &machine(), 1);
    let run = new_run(&world.dir, &world.lock);
    let ended = going(&world, &release, &run, &actions, &hosts).go();
    // Both archives hold `README.txt`: the second may not write over the first.
    assert_eq!(
        ended,
        RunEnd::Failed {
            n: 3,
            code: ActionCode::UnpackRefused
        }
    );
    let last = lines(&run, JournalKind::Result).pop().unwrap();
    let detail = last.outputs["detail"].as_str().unwrap();
    assert!(detail.starts_with("archive 2, entry "), "{detail}");
    assert!(!detail.contains("README"), "{detail}");
    let made: Vec<String> = std::fs::read_dir(root.join("engines/example"))
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(made, Vec::<String>::new(), "no folder, whole or half");
    the_records_agree(&run);
    assert!(undo(&world, &run, Models::Keep).is_complete());
}

/// The same two archives, the second laid over the first (spec F04, D-F04-170, A-F04-79): the
/// files both hold are the second's, the folder's account names the second as laid over, a
/// second run finds it in place, and the undo removes the folder.
#[test]
fn an_archive_laid_over_another_is_one_folder_that_a_second_run_finds_in_place() {
    let (world, hosts) = (world(), Hosts::default());
    let root = world.folder.path();
    let laid = recipe(
        "install",
        json!([
            { "id": "get", "kind": "fetch", "artifact": ARCHIVE },
            { "id": "get-program", "kind": "fetch", "artifact": PROGRAM },
            { "id": "unpack", "kind": "unpack", "artifact": ARCHIVE, "over": [PROGRAM],
              "dest": "{engine_dir}" }
        ]),
        json!([]),
    );
    let release = release_with(std::slice::from_ref(&laid), true, &[]);
    let actions = resolved(&release, &laid, &machine(), 1);
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    let made = root.join("engines/example/b1");
    // What only the first holds, what only the second holds, and what both do.
    assert_eq!(
        std::fs::read(made.join("bin/tool")).unwrap(),
        b"a program's bytes"
    );
    assert!(made.join(TOOL).is_file());
    assert_eq!(std::fs::read(made.join("README.txt")).unwrap(), b"read me");
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(made.join(".fire-manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["over_sha256"].as_array().unwrap().len(), 1);
    assert!(manifest.get("also_sha256").is_none(), "{manifest}");
    let listed: Vec<&str> = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        listed,
        ["README.txt", "bin/tool", TOOL, "lib/data.bin"],
        "each file once"
    );
    the_records_agree(&run);

    // A second run finds the folder in place and records nothing for it.
    let second = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &second, &actions, &hosts).go(),
        RunEnd::Done
    );
    assert_eq!(second.read_undo().unwrap().0, Vec::new());

    // The undo removes the one folder, and with it what both archives put there.
    assert!(undo(&world, &run, Models::Keep).is_complete());
    assert!(!made.exists());
}

/// A progress that asks the run to stop as soon as an unpack has written its first entry.
struct StopsUnpack<'c>(&'c Cancel);

impl Progress for StopsUnpack<'_> {
    fn entries(&mut self, _: u32, _: u64) {
        self.0.set();
    }
}

/// A progress that asks the run to stop once the download of action `n` has written `after`
/// bytes, and says when it did: the event a cancel during a silent line waits for, so that no
/// length of time stands in for it.
struct StopsDownload<'c> {
    cancel: &'c Cancel,
    n: u32,
    after: u64,
    at: Option<Instant>,
}

impl Progress for StopsDownload<'_> {
    fn bytes(&mut self, n: u32, done: u64, _: u64) {
        if n == self.n && done >= self.after && self.at.is_none() {
            self.cancel.set();
            self.at = Some(Instant::now());
        }
    }
}

#[test]
fn a_cancel_stops_clean_and_the_run_goes_on_from_its_files() {
    let release = release();
    let plan = whole_plan(&release);

    // Set before the run: nothing is started, and nothing is written.
    let (world, hosts) = (world(), Hosts::default());
    let run = new_run(&world.dir, &world.lock);
    let cancel = Cancel::new();
    cancel.set();
    let go = going(&world, &release, &run, &plan, &hosts);
    let mut recorder =
        StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap();
    assert_eq!(
        go.with(&mut recorder, &cancel, &mut Silent),
        RunEnd::Cancelled { n: None }
    );
    drop(recorder);
    assert_eq!(run.read_journal().unwrap().0, Vec::new());
    assert_eq!(hosts.asked(), Vec::new());

    // During an unpack, between two entries: the destination is absent, and so is the
    // folder it worked in. The fetch before it stands.
    let cancel = Cancel::new();
    let mut recorder =
        StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap();
    assert_eq!(
        go.with(&mut recorder, &cancel, &mut StopsUnpack(&cancel)),
        RunEnd::Cancelled { n: Some(2) }
    );
    drop(recorder);
    let root = world.folder.path();
    assert!(!root.join("engines/example/b1").exists());
    assert!(!root.join("engines/example/b1.fire-unpacking").exists());
    let last = lines(&run, JournalKind::Result).pop().unwrap();
    assert_eq!(last.result, Some(StepResult::Cancelled));
    assert_eq!(last.outputs["code"], json!("CANCELLED"));
    assert_eq!(files_of(&world.dir, &KbRef::from(ARCHIVE)).len(), 2);
    // The same run again carries on: the cancelled action is run, the finished one is not.
    assert_eq!(go.go(), RunEnd::Done);
    assert_eq!(
        hosts
            .asked()
            .iter()
            .filter(|(url, _)| url == ARCHIVE_URL)
            .count(),
        1
    );
    the_records_agree(&run);

    // During a download, while the line is silent: the run ends at once, what had arrived is
    // kept, and the next call asks only for the rest.
    let (world, hosts) = (crate::world(), Hosts::with(MODEL_URL, Trouble::Stall(2048)));
    let run = new_run(&world.dir, &world.lock);
    let cancel = Cancel::new();
    let go = going(&world, &release, &run, &plan, &hosts);
    let mut recorder =
        StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap();
    // The cancel is set once the model's download has written what the line hands over before
    // it goes silent: the store says so through the run's progress, after the bytes are written.
    // A length of time would stand for that only on a machine as fast as the one it was chosen
    // on — at 2048 bytes and a busy machine, nothing had been written yet after 300 ms.
    let mut stops = StopsDownload {
        cancel: &cancel,
        n: 6,
        after: 2048,
        at: None,
    };
    let ended = go.with(&mut recorder, &cancel, &mut stops);
    assert_eq!(ended, RunEnd::Cancelled { n: Some(6) });
    let cancelled = stops.at.expect("the download reached the silence");
    drop(recorder);
    // The run ends because it was cancelled, not because the silence ran out: the time is
    // counted from the cancel, so what the five actions before it took is not in it.
    assert!(
        cancelled.elapsed() < Duration::from_secs(20),
        "{:?}",
        cancelled.elapsed()
    );
    let partial = files_of(&world.dir, &KbRef::from(MODEL));
    assert_eq!(
        std::fs::metadata(world.folder.path().join(&partial[1]))
            .unwrap()
            .len(),
        2048
    );
    assert_eq!(go.go(), RunEnd::Done);
    assert_eq!(hosts.asked().last(), Some(&(MODEL_URL.to_owned(), 2048)));
    the_records_agree(&run);
}

#[test]
fn wrong_bytes_leave_nothing() {
    let (world, release) = (world(), release());
    let plan = whole_plan(&release);
    let hosts = Hosts::with(MODEL_URL, Trouble::Wrong);
    let run = new_run(&world.dir, &world.lock);
    let ended = going(&world, &release, &run, &plan, &hosts).go();
    assert_eq!(
        ended,
        RunEnd::Failed {
            n: 6,
            code: ActionCode::DigestMismatch
        }
    );
    // Bytes that are not the pinned ones are not kept to be gone on with: nothing of the
    // model is left, and the action's own inverse was applied and journalled.
    assert_eq!(
        files_of(&world.dir, &KbRef::from(MODEL)),
        Vec::<String>::new()
    );
    let last = lines(&run, JournalKind::Result).pop().unwrap();
    assert_eq!(last.outputs["code"], json!("DIGEST_MISMATCH"));
    assert_eq!(last.undo_ref, None, "nothing of it is left to undo");
    let stands = standing(&run).unwrap();
    assert_eq!((stands.open.len(), stands.undone.len()), (3, 1));
    the_records_agree(&run);

    // The next call asks for the file from its start, and this time it is the pinned one.
    assert_eq!(
        going(&world, &release, &run, &plan, &hosts).go(),
        RunEnd::Done
    );
    assert_eq!(hosts.asked().last(), Some(&(MODEL_URL.to_owned(), 0)));
    assert_eq!(files_of(&world.dir, &KbRef::from(MODEL)).len(), 2);
    the_records_agree(&run);
}

#[test]
fn a_probe_and_a_wait_read_the_machine_as_it_is_now() {
    let (world, release, hosts) = (world(), release(), Hosts::default());
    let plan = whole_plan(&release);
    let run = new_run(&world.dir, &world.lock);
    let setup = || Setup {
        dir: &world.dir,
        lock: &world.lock,
        release: &release,
        run: run.run_id(),
        via: Via::network(&hosts),
        fetch: fetching(),
        limits: Limits::default(),
    };
    let mut recorder =
        StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap();
    let (probe, wait) = (&plan[3], &plan[4]);

    // The plan was made for one machine. A check is made against the machine as it is when
    // the action runs, and not against what the plan remembers of it.
    let mut elsewhere = Now(JsonFacts::new(json!({ "os": { "family": "linux" } })));
    let mut executor = Executor::new(setup(), &mut elsewhere);
    let outcome = executor
        .apply(
            probe,
            &approved(),
            &mut recorder,
            &Cancel::new(),
            &mut Silent,
        )
        .unwrap();
    assert_eq!(
        (outcome.result, outcome.code),
        (StepResult::Failed, Some(ActionCode::CheckFailed))
    );
    assert_eq!(outcome.outputs.get("unknown"), None);

    // What a wait waits for does not happen: it gives up when the recipe says, not before.
    let started = Instant::now();
    let outcome = executor
        .apply(
            wait,
            &approved(),
            &mut recorder,
            &Cancel::new(),
            &mut Silent,
        )
        .unwrap();
    assert_eq!(
        (outcome.result, outcome.code),
        (StepResult::Failed, Some(ActionCode::WaitTimeout))
    );
    assert!(
        started.elapsed() >= Duration::from_secs(2),
        "{:?}",
        started.elapsed()
    );

    // A wait is stopped while it waits, well inside its time. The cancel is set by the wait's
    // own first reading of the machine, so it falls inside the wait whatever this machine's
    // speed: a thread told to set it after a pause can be kept waiting, on a crowded machine,
    // past the wait's two seconds, and the wait then ends by its time instead.
    let cancel = Arc::new(Cancel::new());
    let mut cancelling = CancelOnRead {
        facts: JsonFacts::new(json!({ "os": { "family": "linux" } })),
        cancel: Arc::clone(&cancel),
        set: None,
    };
    let mut waiting = Executor::new(setup(), &mut cancelling);
    let outcome = waiting
        .apply(wait, &approved(), &mut recorder, &cancel, &mut Silent)
        .unwrap();
    let ended = Instant::now();
    let cancelled = cancelling.set.expect("the wait read the machine");
    // That it ended as cancelled, and not as a wait whose time ran out, is what shows the
    // cancel was seen inside the wait's two seconds: at its next look, a poll later.
    assert_eq!(
        (outcome.result, outcome.code),
        (StepResult::Cancelled, Some(ActionCode::Cancelled))
    );
    assert!(
        ended.duration_since(cancelled) < Duration::from_secs(2),
        "{:?}",
        ended.duration_since(cancelled)
    );

    // A fact the machine does not report is said, and is not taken for a "no".
    let mut silent = Now(JsonFacts::new(json!({})));
    let mut executor = Executor::new(setup(), &mut silent);
    let outcome = executor
        .apply(
            probe,
            &approved(),
            &mut recorder,
            &Cancel::new(),
            &mut Silent,
        )
        .unwrap();
    assert_eq!(outcome.code, Some(ActionCode::CheckFailed));
    let unknown = outcome.outputs["unknown"].to_string();
    assert!(unknown.contains("os.family"), "{unknown}");

    // Neither kind makes anything: no undo record and no ownership line was written.
    drop(recorder);
    assert_eq!(run.read_undo().unwrap().0, Vec::new());
    assert_eq!(
        OwnershipManifest::new(&world.dir).read().unwrap().0,
        Vec::new()
    );
    assert_eq!(lines(&run, JournalKind::Result).len(), 4);
}

#[test]
fn a_stored_value_becomes_a_path_only_when_the_store_holds_it() {
    let (world, release, hosts) = (world(), release(), Hosts::default());
    let plan = whole_plan(&release);
    let run = new_run(&world.dir, &world.lock);
    let values = [
        ResolvedValue::Text("--weights".to_owned()),
        ResolvedValue::Stored {
            stored: KbRef::from(MODEL),
        },
        ResolvedValue::Path {
            path: "engines/example/b1".to_owned(),
        },
    ];
    let stored_paths = |values: &[ResolvedValue]| {
        let mut now = Now(machine());
        Executor::new(
            Setup {
                dir: &world.dir,
                lock: &world.lock,
                release: &release,
                run: run.run_id(),
                via: Via::network(&hosts),
                fetch: fetching(),
                limits: Limits::default(),
            },
            &mut now,
        )
        .stored_paths(values)
    };
    // Before the model is fetched there is no file to name, and nothing stands in its place.
    let refused = stored_paths(&values).unwrap_err();
    assert_eq!(refused.code, ActionCode::ParamUnresolved);

    assert_eq!(
        going(&world, &release, &run, &plan, &hosts).go(),
        RunEnd::Done
    );
    let placed = stored_paths(&values).unwrap();
    assert_eq!(placed[0], values[0]);
    assert_eq!(
        placed[1],
        ResolvedValue::Path {
            path: format!("store/blobs/{}", sha256_hex(&model()))
        }
    );
    assert_eq!(placed[2], values[2]);
}

// ── a program a step runs ────────────────────────────────────────────────────

const PROGRAM: &str = "example.program";
const PROGRAM_URL: &str = "https://example.org/files/program.bin";
/// Where the stand-in engine is in the made-up archive. The archive states no file modes,
/// so the name is what marks it as a program.
const TOOL: &str = "bin/tool.exe";

/// The stand-in engine, packed with two files that are not programs.
fn program_archive() -> Vec<u8> {
    static MADE: OnceLock<Vec<u8>> = OnceLock::new();
    MADE.get_or_init(|| {
        let program = std::fs::read(fire_standin_engine::binary()).unwrap();
        common::zip_stored(&[
            (TOOL, &program),
            ("README.txt", b"read me"),
            ("lib/data.bin", &[7; 2000]),
        ])
    })
    .clone()
}

/// One `run` step of the made-up program.
fn run_step(id: &str, file: &str, args: Value, more: Value) -> Value {
    let mut step = json!({
        "id": id, "kind": "run", "bin": format!("{{engine_dir}}/{file}"), "args": args
    });
    for (name, value) in more.as_object().unwrap() {
        step[name] = value.clone();
    }
    step
}

/// Fetch the made-up program's archive, unpack it, write a file beside it; then `runs`.
fn program_release(runs: Value) -> Arc<Release> {
    let install = recipe(
        "install",
        json!([
            { "id": "get", "kind": "fetch", "artifact": PROGRAM },
            { "id": "unpack", "kind": "unpack", "artifact": PROGRAM, "dest": "{engine_dir}" },
            { "id": "configure", "kind": "write_file", "format": "json",
              "template": "files/engines/example/config.tmpl", "dest": "{engine_dir}/config.json" }
        ]),
        runs,
    );
    release_with(&[install], true, &[])
}

/// [`program_release`] with a step whose values may name the model's stored file
/// (`{model_file}`): its plan stores the model first (spec F19, D-F19-80).
fn model_step_release(args: Value) -> Arc<Release> {
    let mut install = recipe(
        "install",
        json!([
            { "id": "get", "kind": "fetch", "artifact": PROGRAM },
            { "id": "unpack", "kind": "unpack", "artifact": PROGRAM, "dest": "{engine_dir}" },
            { "id": "configure", "kind": "write_file", "format": "json",
              "template": "files/engines/example/config.tmpl", "dest": "{engine_dir}/config.json" }
        ]),
        json!([run_step(
            "read",
            TOOL,
            args,
            json!({ "expect": { "exit": 0 } })
        )]),
    );
    install["params"]["model_file"] = json!({ "type": "ref", "ref": "model", "from": "plan" });
    release_with(&[install], true, &[])
}

/// The model stored, then [`model_step_release`]'s recipe.
fn model_step_plan(release: &Release) -> Vec<Action> {
    let recipe = release
        .recipes()
        .iter()
        .map(|entry| fire_recipe::read(entry).unwrap())
        .next()
        .unwrap();
    let facts = machine();
    let selection = select(&recipe, release, &facts, &Capabilities::m3());
    let mut sources = Sources::of(&facts);
    sources.model = Some(ModelSource {
        id: KbRef::from("model.example"),
        artifact: KbRef::from(MODEL),
        parts: std::collections::BTreeMap::new(),
        folder: false,
    });
    let mut actions = vec![store_model("text", &KbRef::from(MODEL), release, &facts, 1).unwrap()];
    actions.extend(
        resolve(&recipe, &selection, &sources, release, 2)
            .unwrap_or_else(|refused| panic!("{refused:?}"))
            .actions,
    );
    actions
}

fn program_plan(release: &Release) -> Vec<Action> {
    let recipe = release
        .recipes()
        .iter()
        .map(|entry| fire_recipe::read(entry).unwrap())
        .next()
        .unwrap();
    let selection = select(&recipe, release, &machine(), &Capabilities::m3());
    resolve(&recipe, &selection, &Sources::of(&machine()), release, 1)
        .unwrap_or_else(|refused| panic!("{refused:?}"))
        .actions
}

/// One action alone, through its own records, on a root where the ones before it are done.
fn alone(
    world: &World,
    release: &Release,
    run: &RunHandle<'_>,
    action: &Action,
    limits: Limits,
    cancel: &Cancel,
) -> ActionOutcome {
    let hosts = Hosts::default();
    let mut now = Now(machine());
    let mut executor = Executor::new(
        Setup {
            dir: &world.dir,
            lock: &world.lock,
            release,
            run: run.run_id(),
            via: Via::network(&hosts),
            fetch: fetching(),
            limits,
        },
        &mut now,
    );
    let mut recorder =
        StateRecorder::open(&world.dir, &world.lock, run, RunState::Execute).unwrap();
    executor
        .apply(action, &approved(), &mut recorder, cancel, &mut Silent)
        .unwrap()
}

/// A-F05-26 (spec F05, D-F05-46): an adoption carried out. A found file remembered as the
/// model's pin is brought into the store and nothing is downloaded — the test's hosts answer
/// nothing. A found file that changed since it was read is `FOUND_FILE_CHANGED`, nothing is
/// stored, and still nothing is downloaded.
#[test]
fn a_model_adopted_from_a_found_file_is_stored_without_a_download() {
    let release = release_with(&[], false, &[]);
    let elsewhere = tempfile::tempdir().unwrap();
    let file = elsewhere.path().join("model.gguf");
    std::fs::write(&file, model()).unwrap();
    let candidate = fire_store::Candidate {
        path: file.clone(),
        shown: "~/elsewhere/model.gguf".to_owned(),
        store: KbRef::from("scan.example-models"),
        digest_named: false,
    };
    let found = fire_types::FoundSource {
        store: KbRef::from("scan.example-models"),
        link: false,
    };
    let carried = |world: &World| {
        let run = new_run(&world.dir, &world.lock);
        let action = fire_recipe::store_model_found(
            "text",
            &KbRef::from(MODEL),
            &release,
            &machine(),
            1,
            Some(found.clone()),
        )
        .unwrap();
        let hosts = Hosts::default();
        let mut now = Now(machine());
        let candidates = [candidate.clone()];
        let mut executor = Executor::new(
            Setup {
                dir: &world.dir,
                lock: &world.lock,
                release: &release,
                run: run.run_id(),
                via: Via::network(&hosts),
                fetch: fetching(),
                limits: Limits::default(),
            },
            &mut now,
        )
        .with_found(&candidates, false);
        let mut recorder =
            StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap();
        executor
            .apply(
                &action,
                &approved(),
                &mut recorder,
                &Cancel::new(),
                &mut Silent,
            )
            .unwrap()
    };
    let remembered = |world: &World| {
        fire_store::Store::new(&world.dir, &world.lock)
            .read_found(
                std::slice::from_ref(&candidate),
                &std::collections::BTreeSet::from([model().len() as u64]),
                &AtomicBool::new(false),
                &mut |_, _| {},
            )
            .unwrap();
    };
    let pin = &release.artifact(MODEL).unwrap().pin;

    let world = world();
    remembered(&world);
    let outcome = carried(&world);
    assert_eq!(outcome.code, None, "{outcome:?}");
    assert_eq!(outcome.outputs["source"], json!("found"));
    assert_eq!(outcome.outputs["fetched"], json!(false));
    assert!(fire_store::path_of(&world.dir, pin).is_some());
    assert_eq!(
        std::fs::read(&file).unwrap(),
        model(),
        "the found file is as it was"
    );

    // Changed since it was read: not stored, and not downloaded in its place.
    let world = self::world();
    std::fs::write(&file, model()).unwrap();
    remembered(&world);
    let mut changed = model();
    changed[0] ^= 0xFF;
    std::fs::write(&file, &changed).unwrap();
    let read_at = std::fs::metadata(&file).unwrap().modified().unwrap();
    let later = read_at + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(later)
        .unwrap();
    let outcome = carried(&world);
    assert_eq!(
        outcome.code,
        Some(ActionCode::FoundFileChanged),
        "{outcome:?}"
    );
    assert!(fire_store::path_of(&world.dir, pin).is_none());

    // A remembered digest made stale: the bytes changed in place and the file's time set back to
    // what was read, so it is still as the plan saw it, and the store's verification refuses its
    // bytes with `DIGEST_MISMATCH`. Nothing is stored, and nothing downloaded (A-F05-26).
    let world = self::world();
    std::fs::write(&file, model()).unwrap();
    let read_at = std::fs::metadata(&file).unwrap().modified().unwrap();
    remembered(&world);
    let mut stale = model();
    stale[0] ^= 0xFF;
    let mut handle = std::fs::File::options().write(true).open(&file).unwrap();
    std::io::Write::write_all(&mut handle, &stale).unwrap();
    handle.set_modified(read_at).unwrap();
    drop(handle);
    let outcome = carried(&world);
    assert_eq!(
        outcome.code,
        Some(ActionCode::DigestMismatch),
        "{outcome:?}"
    );
    assert!(fire_store::path_of(&world.dir, pin).is_none());
    assert_eq!(
        std::fs::read(&file).unwrap(),
        stale,
        "the found file is left as it is"
    );
}

/// Nothing is left in the folder programs work in.
fn no_scratch_is_left(world: &World) {
    let left: Vec<_> = std::fs::read_dir(world.folder.path().join("tmp"))
        .map(|entries| entries.map(|entry| entry.unwrap().file_name()).collect())
        .unwrap_or_default();
    assert_eq!(left, Vec::<std::ffi::OsString>::new());
}

#[test]
fn a_run_step_keeps_its_folder_whole_with_a_manifest_and_finds_it_in_place() {
    // A-F04-83 (D-F04-176): what the program wrote in its working folder becomes the folder
    // `keep_as` names, with a manifest; a second run finds it in place; another folder there
    // is `DEST_EXISTS`.
    let kept_as = |args: Value, keep_as: &str, exit: u32| {
        program_release(json!([run_step(
            "convert",
            TOOL,
            args,
            json!({ "expect": { "exit": exit }, "keep_as": keep_as }),
        )]))
    };
    let kept = |args: Value| kept_as(args, "models/derived/example", 0);
    let release = kept(json!(["--write", "made", "converted.bin"]));
    let actions = program_plan(&release);
    let (world, hosts) = (world(), Hosts::default());
    let root = world.folder.path();
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    let folder = root.join("models/derived/example");
    assert!(folder.join("converted.bin").is_file());
    let manifest: Value =
        serde_json::from_slice(&std::fs::read(folder.join(".fire-manifest.json")).unwrap())
            .unwrap();
    let files: Vec<&str> = manifest["files"]
        .as_array()
        .unwrap()
        .iter()
        .map(|file| file["path"].as_str().unwrap())
        .collect();
    assert!(files.contains(&"converted.bin"), "{manifest}");
    // No file of it is a program.
    assert!(
        manifest["files"]
            .as_array()
            .unwrap()
            .iter()
            .all(|file| file["executable"] != json!(true)),
        "{manifest}"
    );
    // The working folder went with the step: it is the kept folder now.
    assert!(std::fs::read_dir(root.join("tmp")).map_or(true, |entries| entries.count() == 0));
    let last = lines(&run, JournalKind::Result).pop().unwrap();
    assert_eq!(last.outputs["dest"], json!("models/derived/example"));

    // A second run of the same list finds it in place and writes nothing.
    let again = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &again, &actions, &hosts).go(),
        RunEnd::Done
    );
    let last = lines(&again, JournalKind::Result).pop().unwrap();
    assert_eq!(
        last.outputs.get("already"),
        Some(&json!(true)),
        "{:?}",
        last.outputs
    );

    // The same folder made by other arguments is not this step's: `DEST_EXISTS`.
    let other = kept(json!(["--write", "made", "other.bin"]));
    let actions = program_plan(&other);
    let third = new_run(&world.dir, &world.lock);
    let ended = going(&world, &other, &third, &actions, &hosts).go();
    assert!(
        matches!(
            ended,
            RunEnd::Failed {
                code: ActionCode::DestExists,
                ..
            }
        ),
        "{ended:?}"
    );
    assert!(!folder.join("other.bin").exists());

    // A program that does not end as `expect` says leaves nothing at `keep_as`.
    let failing = kept_as(
        json!(["--write", "made", "converted.bin"]),
        "models/derived/failed",
        3,
    );
    let actions = program_plan(&failing);
    let fourth = new_run(&world.dir, &world.lock);
    let ended = going(&world, &failing, &fourth, &actions, &hosts).go();
    assert!(matches!(ended, RunEnd::Failed { .. }), "{ended:?}");
    assert!(!root.join("models/derived/failed").exists());
}

#[test]
fn a_program_gets_its_arguments_element_for_element_and_its_output_stays_in_its_step() {
    // A step may write only inside its own folder, which goes with the step (D-F04-91): the
    // program says what it was given on its output, which the step's log keeps.
    let said = |_: &str| fire_standin_engine::REPORT_TO_OUTPUT.to_owned();
    let awkward = "semi;colon & \"quote\" %PATH% $HOME";
    let release = program_release(json!([
        run_step(
            "first",
            TOOL,
            json!([
                "--print",
                "build 4711-abc",
                "two  spaces",
                "{engine_dir}",
                awkward
            ]),
            json!({
                "env": { fire_standin_engine::REPORT_ENV: said("first"), "EXAMPLE_FOLDER": "{engine_dir}" },
                "timeout_s": 60,
                "expect": {
                    "exit": 0,
                    "capture": {
                        "build": { "matches": "[0-9]+-[a-z]+", "type": "first" },
                        "lines": { "matches": "build", "type": "count" },
                        "absent": { "matches": "nothing-like-this", "type": "present" }
                    },
                    "assert": { "captured": "build", "eq": "4711-abc" }
                }
            }),
        ),
        run_step(
            "second",
            TOOL,
            json!(["--print", "second", { "prefix": "--folder=", "ref": "{engine_dir}" }]),
            json!({ "env": { fire_standin_engine::REPORT_ENV: said("second"),
                             "EXAMPLE_JOINED": { "prefix": "folder=", "ref": "{engine_dir}" } },
                    "expect": { "exit": 0 } }),
        ),
    ]));
    let actions = program_plan(&release);
    assert_eq!(actions.len(), 5);
    let (world, hosts) = (world(), Hosts::default());
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );

    // The program got its array, element for element: a space, a quote and a character a
    // command interpreter would read stay inside the one element they were written in, and
    // a path is the place on this machine.
    let folder = world
        .dir
        .root()
        .join("engines")
        .join("example")
        .join("b1")
        .to_string_lossy()
        .into_owned();
    let results = lines(&run, JournalKind::Result);
    let reported = |n: usize| {
        let log = root.join(results[n].outputs["log"].as_str().unwrap());
        fire_standin_engine::report_in_output(&std::fs::read_to_string(log).unwrap()).unwrap()
    };
    let first = reported(3);
    assert_eq!(
        first.arguments,
        [
            "--print",
            "build 4711-abc",
            "two  spaces",
            folder.as_str(),
            awkward
        ]
    );
    // Its environment is the launcher's, built from nothing, and the step's own two values.
    assert_eq!(first.environment.get("EXAMPLE_FOLDER"), Some(&folder));
    assert!(
        first
            .environment
            .contains_key(fire_standin_engine::REPORT_ENV)
    );
    for (name, _) in std::env::vars().filter(|(name, _)| name.starts_with("CARGO_")) {
        assert!(
            !first.environment.contains_key(&name),
            "{name} reached the program"
        );
    }
    // It worked in a folder of its own, which went with the step.
    assert!(first.working_folder.is_some());
    no_scratch_is_left(&world);
    // A value after a literal is one argument and one environment value: the literal, then
    // the place on this machine, joined when the program was started (D-F04-172).
    assert_eq!(
        reported(4).environment.get("EXAMPLE_JOINED"),
        Some(&format!("folder={folder}"))
    );

    // What was captured is written down in the step that captured it.
    assert_eq!(results.len(), 5);
    let outputs = &results[3].outputs;
    assert_eq!(outputs["exit"], json!(0));
    assert_eq!(
        outputs["captured"],
        json!({ "absent": false, "build": "4711-abc", "lines": 1 })
    );
    assert_eq!(outputs.get("capture_not_known"), None);
    let log = root.join(outputs["log"].as_str().unwrap());
    let written = std::fs::read_to_string(&log).unwrap();
    assert!(written.contains("build 4711-abc"), "{written}");
    assert!(
        outputs["log"]
            .as_str()
            .unwrap()
            .starts_with(&format!("runs/{}/logs/", run.run_id()))
    );
    // And it is in no later action: the list was fixed before anything ran, the second
    // program was given exactly what the recipe wrote, and nothing of the first one's output.
    let later = serde_json::to_string(&actions[4]).unwrap();
    assert!(!later.contains("4711"), "{later}");
    let second = reported(4);
    assert_eq!(
        second.arguments,
        ["--print", "second", format!("--folder={folder}").as_str()]
    );
    assert!(
        second
            .environment
            .values()
            .all(|value| !value.contains("4711"))
    );
    // The `step` line says which program and how many arguments, never their text.
    let step = serde_json::to_string(&lines(&run, JournalKind::Step)[3]).unwrap();
    assert!(step.contains("engines/example/b1/bin/tool.exe"), "{step}");
    assert!(!step.contains("two  spaces"), "{step}");

    // A program is not an effect: it has no undo record, and an undo leaves nothing of it
    // outside the records.
    assert_eq!(run.read_undo().unwrap().0.len(), 3);
    the_records_agree(&run);
    assert!(undo(&world, &run, Models::Keep).is_complete());
    assert_eq!(listing(root), before);
}

#[test]
fn a_changed_program_and_a_file_that_is_no_program_are_not_started() {
    // A step may write only inside its own folder (D-F04-91), so whether a program ran is
    // whether its step says how it ended.
    let env = json!({});
    let ran = |outputs: &fire_types::Object| outputs.get("exit") == Some(&json!(0));
    let release = program_release(json!([
        run_step("good", TOOL, json!([]), env.clone()),
        // A file `write_file` wrote; a file the archive lists that is no program; no file.
        run_step("written", "config.json", json!([]), env.clone()),
        run_step("listed", "README.txt", json!([]), env.clone()),
        run_step("absent", "bin/other.exe", json!([]), env),
    ]));
    let actions = program_plan(&release);
    let (world, hosts) = (world(), Hosts::default());
    let root = world.folder.path();
    let run = new_run(&world.dir, &world.lock);
    let go = going(&world, &release, &run, &actions, &hosts);

    // The program itself runs. The next step names a file Fire wrote, and nothing is started.
    assert_eq!(
        go.go(),
        RunEnd::Failed {
            n: 5,
            code: ActionCode::PathRefused
        }
    );
    assert_eq!(
        lines(&run, JournalKind::Result)
            .iter()
            .filter(|line| ran(&line.outputs))
            .count(),
        1,
        "the program ran once"
    );
    for action in &actions[4..] {
        let outcome = alone(
            &world,
            &release,
            &run,
            action,
            Limits::default(),
            &Cancel::new(),
        );
        assert_eq!(
            (outcome.result, outcome.code),
            (StepResult::Failed, Some(ActionCode::PathRefused)),
            "{:?}",
            outcome.outputs
        );
        assert!(!ran(&outcome.outputs), "something was started");
    }

    // One byte of the program is changed, and its size is not: the launch is refused, with
    // the code a person sees as "not what the release pins", and nothing is started.
    let program = root.join("engines/example/b1").join(TOOL);
    let original = std::fs::read(&program).unwrap();
    let mut changed = original.clone();
    let middle = changed.len() / 2;
    changed[middle] ^= 1;
    std::fs::write(&program, &changed).unwrap();
    let outcome = alone(
        &world,
        &release,
        &run,
        &actions[3],
        Limits::default(),
        &Cancel::new(),
    );
    assert_eq!(
        (outcome.result, outcome.code),
        (StepResult::Failed, Some(ActionCode::ManifestMismatch))
    );
    assert_eq!(ActionCode::ManifestMismatch.exit_code(), 23);
    assert!(!ran(&outcome.outputs), "a changed program was started");
    // A run that goes on from its files finds the damaged folder before it starts anything.
    let refused = go.go();
    assert!(
        matches!(
            refused,
            RunEnd::Refused {
                code: ActionCode::ManifestMismatch,
                n: Some(2),
                ..
            }
        ),
        "{refused:?}"
    );

    // Another file of the same archive has another size: the program is whole, and it is
    // still not started, because the install is not the one that was unpacked.
    std::fs::write(&program, &original).unwrap();
    std::fs::write(
        root.join("engines/example/b1/README.txt"),
        b"read me, longer",
    )
    .unwrap();
    let outcome = alone(
        &world,
        &release,
        &run,
        &actions[3],
        Limits::default(),
        &Cancel::new(),
    );
    assert_eq!(outcome.code, Some(ActionCode::ManifestMismatch));
    assert!(!ran(&outcome.outputs));

    // Put back as it was unpacked, it runs again.
    std::fs::write(root.join("engines/example/b1/README.txt"), b"read me").unwrap();
    let outcome = alone(
        &world,
        &release,
        &run,
        &actions[3],
        Limits::default(),
        &Cancel::new(),
    );
    assert_eq!((outcome.result, outcome.code), (StepResult::Ok, None));
    assert!(ran(&outcome.outputs));
    no_scratch_is_left(&world);
}

/// A listener a stand-in engine holds a connection to: a TCP port on the loopback address,
/// or — for a `run` step, which is kept off the network (D-F04-91) — a socket's file on
/// Linux and macOS, which a confined program may still reach.
trait Held {
    /// One connection to it.
    type Stream: HeldStream;
    /// Accepts at once, or says there is nothing to accept.
    fn take(&self) -> std::io::Result<Self::Stream>;
    /// Makes `take` return at once.
    fn at_once(&self);
}

/// One connection a stand-in engine holds.
trait HeldStream: Read {
    /// Reads wait at most `limit`.
    fn bounded(&self, limit: Duration);
}

impl Held for TcpListener {
    type Stream = TcpStream;
    fn take(&self) -> std::io::Result<TcpStream> {
        let (stream, _) = self.accept()?;
        stream.set_nonblocking(false)?;
        Ok(stream)
    }
    fn at_once(&self) {
        self.set_nonblocking(true).unwrap();
    }
}

impl HeldStream for TcpStream {
    fn bounded(&self, limit: Duration) {
        self.set_read_timeout(Some(limit)).unwrap();
    }
}

#[cfg(unix)]
impl Held for std::os::unix::net::UnixListener {
    type Stream = std::os::unix::net::UnixStream;
    fn take(&self) -> std::io::Result<Self::Stream> {
        let (stream, _) = self.accept()?;
        stream.set_nonblocking(false)?;
        Ok(stream)
    }
    fn at_once(&self) {
        self.set_nonblocking(true).unwrap();
    }
}

#[cfg(unix)]
impl HeldStream for std::os::unix::net::UnixStream {
    fn bounded(&self, limit: Duration) {
        self.set_read_timeout(Some(limit)).unwrap();
    }
}

/// What a `run` step's program holds a connection to, and the address it is told: a socket's
/// file in `folder` on Linux and macOS, where a step is kept off the network.
#[cfg(unix)]
fn step_listener(folder: &Path) -> (std::os::unix::net::UnixListener, String) {
    let path = folder.join("held.sock");
    let listener = std::os::unix::net::UnixListener::bind(&path).unwrap();
    (listener, format!("unix:{}", path.display()))
}

/// What a `run` step's program holds a connection to, and the address it is told: a TCP port
/// on Windows, where a step's network is not confined (D-F10-68).
#[cfg(windows)]
fn step_listener(_folder: &Path) -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = listener.local_addr().unwrap().to_string();
    (listener, address)
}

/// Every process that said who it is on `listener`, until `count` have or the time is up.
fn callers<L: Held>(listener: &L, count: usize) -> Vec<L::Stream> {
    listener.at_once();
    let started = Instant::now();
    let mut streams = Vec::new();
    while streams.len() < count && started.elapsed() < Duration::from_secs(30) {
        match listener.take() {
            Ok(stream) => streams.push(stream),
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    streams
}

/// Whether the process at the other end has ended: its end of the connection is closed. A
/// process that is still there says nothing more, and the wait for it runs out.
fn has_ended<S: HeldStream>(mut stream: S) -> bool {
    stream.bounded(Duration::from_secs(10));
    let mut rest = Vec::new();
    match stream.read_to_end(&mut rest) {
        Ok(_) => true,
        Err(error) => !matches!(
            error.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ),
    }
}

#[test]
fn a_program_past_its_time_or_cancelled_is_ended_with_everything_it_started() {
    // The program is told to do nothing until it is ended, to start a child that does the
    // same, and to keep a connection to this test open for as long as each of them lives:
    // the test sees a process end as its connection closing, and looks no process up.
    let sockets = tempfile::tempdir().unwrap();
    let (listener, here) = step_listener(sockets.path());
    let waits = json!(["--idle", "--spawn-child", "--hold", here]);
    let release = program_release(json!([
        run_step("slow", TOOL, waits.clone(), json!({ "timeout_s": 2 })),
        run_step("patient", TOOL, waits, json!({ "timeout_s": 60 })),
    ]));
    let actions = program_plan(&release);
    let (world, hosts) = (world(), Hosts::default());
    let run = new_run(&world.dir, &world.lock);

    // Its time runs out: the action fails, and says so apart from a program that ended.
    let started = Instant::now();
    let ended = going(&world, &release, &run, &actions, &hosts).go();
    assert_eq!(
        ended,
        RunEnd::Failed {
            n: 4,
            code: ActionCode::RunTimeout
        }
    );
    assert!(started.elapsed() >= Duration::from_secs(2));
    let last = lines(&run, JournalKind::Result).pop().unwrap();
    assert_eq!(last.outputs["code"], json!("RUN_TIMEOUT"));
    assert_eq!(
        last.outputs.get("exit"),
        None,
        "a program Fire ended has no exit code"
    );
    assert_eq!(last.outputs.get("left"), None);
    let streams = callers(&listener, 2);
    assert_eq!(streams.len(), 2, "the program and its child both started");
    assert!(
        streams.into_iter().all(has_ended),
        "something was left running"
    );
    no_scratch_is_left(&world);

    // A cancel while it runs: seen within a poll, the program ended through its handle.
    let cancel = Arc::new(Cancel::new());
    let watcher = {
        let (cancel, listener) = (cancel.clone(), listener.try_clone().unwrap());
        std::thread::spawn(move || {
            let streams = callers(&listener, 2);
            cancel.set();
            streams
        })
    };
    let started = Instant::now();
    let outcome = alone(
        &world,
        &release,
        &run,
        &actions[4],
        Limits::default(),
        &cancel,
    );
    assert_eq!(
        (outcome.result, outcome.code),
        (StepResult::Cancelled, Some(ActionCode::Cancelled))
    );
    assert!(
        started.elapsed() < Duration::from_secs(45),
        "{:?}",
        started.elapsed()
    );
    let streams = watcher.join().unwrap();
    assert_eq!(streams.len(), 2);
    assert!(
        streams.into_iter().all(has_ended),
        "something was left running"
    );
    no_scratch_is_left(&world);
    the_records_agree(&run);
}

#[test]
fn an_exit_code_nobody_expected_fails_and_output_above_the_cap_is_dropped_and_said() {
    let release = program_release(json!([
        run_step(
            "fails",
            TOOL,
            json!(["--exit-while-loading", "7"]),
            json!({ "expect": { "exit": 0 } }),
        ),
        run_step(
            "floods",
            TOOL,
            json!(["--flood", "20000"]),
            json!({ "expect": {
                "exit": 0,
                "capture": {
                    "digits": { "matches": "[0-9]+", "type": "count" },
                    "any": { "matches": "[0-9]", "type": "present" }
                },
                "assert": { "captured": "any", "eq": true }
            } }),
        ),
        run_step(
            "counts",
            TOOL,
            json!(["--flood", "2000"]),
            json!({ "expect": {
                "exit": 0,
                "capture": { "digits": { "matches": "[0-9]+", "type": "count" } },
                "assert": { "captured": "digits", "gte": 1 }
            } }),
        ),
    ]));
    let actions = program_plan(&release);
    let (world, hosts) = (world(), Hosts::default());
    let root = world.folder.path();
    let run = new_run(&world.dir, &world.lock);

    let ended = going(&world, &release, &run, &actions, &hosts).go();
    assert_eq!(
        ended,
        RunEnd::Failed {
            n: 4,
            code: ActionCode::ExitUnexpected
        }
    );
    let last = lines(&run, JournalKind::Result).pop().unwrap();
    assert_eq!(last.outputs["exit"], json!(7));
    assert_eq!(last.outputs["code"], json!("EXIT_UNEXPECTED"));

    // More output than a step's log may hold: the middle is dropped, the action says how
    // much, and what a search found in the rest is still true.
    let small = Limits {
        log_bytes: 4096,
        ..Limits::default()
    };
    let outcome = alone(&world, &release, &run, &actions[4], small, &Cancel::new());
    assert_eq!(
        (outcome.result, outcome.code),
        (StepResult::Ok, None),
        "{:?}",
        outcome.outputs
    );
    let written = outcome.outputs["output_bytes"].as_u64().unwrap();
    let dropped = outcome.outputs["dropped_bytes"].as_u64().unwrap();
    assert!(
        written > 100_000 && dropped > 0 && dropped < written,
        "{written} {dropped}"
    );
    let kept = std::fs::metadata(root.join(outcome.outputs["log"].as_str().unwrap()))
        .unwrap()
        .len();
    assert!(kept < 3 * 4096, "{kept}");
    assert_eq!(outcome.outputs["captured"], json!({ "any": true }));
    // How often is not known when part was dropped, and what is not known is not a number.
    assert_eq!(outcome.outputs["capture_not_known"], json!(["digits"]));
    // A comparison of a value that is not known does not pass.
    let outcome = alone(&world, &release, &run, &actions[5], small, &Cancel::new());
    assert_eq!(
        (outcome.result, outcome.code),
        (StepResult::Failed, Some(ActionCode::AssertFailed))
    );
    // With room for all of it, the same step counts every line and passes.
    let outcome = alone(
        &world,
        &release,
        &run,
        &actions[5],
        Limits::default(),
        &Cancel::new(),
    );
    assert_eq!(
        (outcome.result, outcome.code),
        (StepResult::Ok, None),
        "{:?}",
        outcome.outputs
    );
    assert_eq!(outcome.outputs["dropped_bytes"], json!(0));
    assert!(outcome.outputs["captured"]["digits"].as_u64().unwrap() >= 2000);
    no_scratch_is_left(&world);
}

// ── the first path's install, carried out (A-F04-20 at crate level) ──────────

/// The recorded machine, as the facts of now.
struct Recorded(common::Machine);

impl FactsNow for Recorded {
    fn read(&mut self) -> Box<dyn Facts + '_> {
        Box::new(&self.0)
    }
}

/// The first path's own `install` recipe — the compiled release's, read from its index and
/// not written here — resolved on the recorded machine and **carried out**: fetch, unpack,
/// and its checks that start the program.
///
/// What stands in for what, exactly:
///
/// - *The archive.* The release pins the engine's real archive by size and SHA-256. This
///   test never has that archive and never asks a host for it. It makes a small archive of
///   its own, in the format the pin states, and gives the pin of a **copy** of the release
///   that archive's size and digest; everything else of the release is as compiled.
/// - *The program.* Inside the made-up archive, at the path the recipe's own `run` steps
///   name, is the stand-in engine of this workspace. It ignores arguments it does not know
///   and ends with nought, which is all the recipe's checks compare.
/// - *The host.* The bytes come from a folder, through the development source.
///
/// So this shows that the real recipe resolves to actions this executor carries out, in
/// order, with the program started exactly as the recipe says. It does **not** show that
/// the real engine answers these checks: the real archive has never been run here.
#[test]
fn the_first_paths_install_is_carried_out_against_a_stand_in() {
    let mut files = common::compiled_files();
    let compiled = common::release_of(&files);
    let install = |release: &Release| -> Recipe {
        release
            .recipes()
            .iter()
            .map(|entry| fire_recipe::read(entry).unwrap())
            .find(|recipe| {
                recipe.verb == Verb::Install
                    && release
                        .article(recipe.subject.as_str())
                        .is_some_and(|article| article.article_type == ArticleType::Engine)
            })
            .expect("the release has an engine's install recipe")
    };
    let plan = |release: &Release| -> Vec<Action> {
        let machine = common::recorded_windows(release);
        let recipe = install(release);
        let selection = select(&recipe, release, &machine, &Capabilities::m3());
        resolve(&recipe, &selection, &Sources::of(&machine), release, 1)
            .unwrap_or_else(|refused| panic!("{refused:?}"))
            .actions
    };

    // What the real recipe asks for: one archive, one folder, and the programs it starts.
    let as_compiled = plan(&compiled);
    let (id, dest) = as_compiled
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Unpack { pin, dest, .. } => Some((pin.id.clone(), dest.clone())),
            _ => None,
        })
        .expect("the recipe unpacks an archive");
    let mut programs: Vec<String> = as_compiled
        .iter()
        .filter_map(|action| match action.body() {
            ActionBody::Run { bin, .. } => Some(
                bin.strip_prefix(&format!("{dest}/"))
                    .expect("the program is in the unpacked folder")
                    .to_owned(),
            ),
            _ => None,
        })
        .collect();
    assert!(
        !programs.is_empty(),
        "the recipe checks the engine by starting it"
    );
    programs.sort();
    programs.dedup();

    // The stand-in archive, and a copy of the release whose pin is that archive's.
    let standin = std::fs::read(fire_standin_engine::binary()).unwrap();
    let path = IndexName::Artifacts.bundle_path();
    let mut index: Value = serde_json::from_slice(&files[&path]).unwrap();
    let pinned = index["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .map(|item| &mut item["pin"])
        .find(|pin| pin["id"] == json!(id))
        .unwrap();
    let entries: Vec<(&str, &[u8])> = programs
        .iter()
        .map(|program| (program.as_str(), standin.as_slice()))
        .collect();
    let archive = match pinned["format"].as_str() {
        Some("zip") => common::zip_stored(&entries),
        Some("tar.gz") => tar_gz(
            &entries
                .iter()
                .map(|(name, bytes)| (*name, *bytes, 0o755, tar::EntryType::Regular))
                .collect::<Vec<_>>(),
        ),
        other => panic!("the test packs no {other:?} archive"),
    };
    let address = pinned["urls"][0].as_str().unwrap().to_owned();
    pinned["sha256"] = json!(sha256_hex(&archive));
    pinned["bytes"] = json!(archive.len());
    for stated in ["unpacked_bytes", "entries"] {
        pinned.as_object_mut().unwrap().remove(stated);
    }
    files.insert(path, serde_json::to_vec(&index).unwrap());
    // The signed manifest of a real release lists the hosts its pins may be fetched from;
    // the manifest made for this test lists the one this pin names.
    let host = address.split('/').nth(2).unwrap().to_owned();
    let bundle = BundleBuilder::new().build();
    let mut manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    manifest.hosts = vec![host];
    let release = Release::load(manifest, bundle.manifest_sha256, &files).unwrap();
    let actions = plan(&release);
    let kinds: Vec<StepKind> = actions.iter().map(|action| action.body().kind()).collect();
    assert_eq!(
        kinds,
        as_compiled
            .iter()
            .map(|action| action.body().kind())
            .collect::<Vec<_>>()
    );
    assert_eq!(kinds[..2], [StepKind::Fetch, StepKind::Unpack]);
    assert!(
        kinds[2..].iter().all(|kind| *kind == StepKind::Run),
        "{kinds:?}"
    );

    // The bytes come from a folder.
    let source_folder = tempfile::tempdir().unwrap();
    let name = address.rsplit('/').next().unwrap();
    std::fs::write(source_folder.path().join(name), &archive).unwrap();
    let source = development_source(source_folder.path(), TrustLevel::Development).unwrap();

    let world = world();
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    let consent: Vec<_> = actions
        .iter()
        .flat_map(|action| action.consent().to_vec())
        .collect();
    let grants: Grants = serde_json::from_value(json!({
        "approval": { "by": "user", "at": "2026-11-14T10:00:00.000Z" },
        "consent": consent,
        "max_class": actions.iter().map(Action::safety).max().unwrap()
    }))
    .unwrap();
    let go = Go {
        dir: &world.dir,
        lock: &world.lock,
        release: &release,
        run: &run,
        actions: &actions,
        via: source.via(),
        grants,
        fetch: fetching(),
        limits: Limits::default(),
        now: RefCell::new(Box::new(Recorded(common::recorded_windows(&release)))),
    };
    assert_eq!(go.go(), RunEnd::Done);

    // Every action has its result; every program ended by itself with nought.
    let results = lines(&run, JournalKind::Result);
    assert_eq!(results.len(), actions.len());
    assert!(
        results
            .iter()
            .all(|line| line.result == Some(StepResult::Ok))
    );
    for line in &results[2..] {
        assert_eq!(line.outputs["exit"], json!(0));
        assert!(root.join(line.outputs["log"].as_str().unwrap()).is_file());
    }
    for program in &programs {
        assert!(root.join(&dest).join(program).is_file(), "{program}");
    }
    assert_eq!(run.read_undo().unwrap().0.len(), 2);
    the_records_agree(&run);
    no_scratch_is_left(&world);

    // And it is undone: the state root holds what it held before, to the byte.
    assert!(undo(&world, &run, Models::Keep).is_complete());
    assert_eq!(listing(root), before);
}

// ── an engine a run registers, starts and asks ────────────────────────────────

/// The made-up definition's id, and the file of the made-up release its proof sends.
const SERVER: &str = "example-server";
const TURN: &str = "files/engines/example/turn.json";

/// The stand-in engine as a service of `engine.example`: its own routes, its own credential,
/// and the switches a test gives it. `ready_s` is how long its readiness is waited for.
fn example_service(switches: &[String], ready_s: u32) -> Value {
    let mut args = vec![json!(fire_standin_engine::PORT), json!("{port}")];
    args.extend(switches.iter().map(|switch| json!(switch)));
    // A stand-in told to hold a connection to the test reaches it on the loopback address: its
    // definition says so, as a real one must (spec F10, D-F10-65).
    let hardening = if switches.iter().any(|switch| switch == "--hold") {
        json!({ "self_update": "off", "network": "loopback" })
    } else {
        json!({ "self_update": "off" })
    };
    json!({
        "engine": "engine.example",
        "service": {
            "id": SERVER,
            "lifecycle": "managed",
            "exec": {
                "bin": format!("{{engine_dir}}/{TOOL}"),
                "args": args,
                "env": { fire_standin_engine::KEY_ENV: "{upstream_key}" }
            },
            "ready": [{ "http": { "method": "GET", "path": fire_standin_engine::READY_ROUTE },
                        "expect": { "status": 200 }, "timeout_s": ready_s }],
            "proof": [{ "http": { "method": "POST", "path": fire_standin_engine::COMPLETE_ROUTE,
                                  "body_ref": TURN },
                        "expect": { "status": 200, "json": { "path": "text", "non_empty": true } },
                        "timeout_s": 3 }],
            "stop": { "signal": "term", "grace_s": 2 },
            "restart": { "policy": "on-failure", "max_in_10_min": 3 },
            "memory_claim": "none",
            "hardening": hardening,
            "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "bearer" }
        }
    })
}

/// The artifact the release ships for a check's form, where, and its bytes.
const SHIPPED: &str = "bench-input.example";
/// Where the bundle holds it: under `files/`, as the knowledge base's compiler puts a pin's
/// `kb_file`.
const SHIPPED_FILE: &str = "files/bench/clips/example.wav";
fn shipped() -> Vec<u8> {
    let mut bytes = b"RIFF\r\n--".to_vec();
    bytes.resize(2048, 3);
    bytes
}

/// One check of the made-up service.
fn check_step(id: &str, method: &str, path: &str, body: bool, expect: Value) -> Value {
    let mut request = json!({ "method": method, "path": path });
    if body {
        request["body_ref"] = json!(TURN);
    }
    json!({ "id": id, "kind": "http_check", "service": SERVER, "request": request, "expect": expect })
}

/// Fetch the made-up program, unpack it, register it as a service and start it; then
/// `checks`.
fn serving_release(switches: &[String], ready_s: u32, checks: Value) -> Arc<Release> {
    release_with(
        &[serving_recipe(checks)],
        true,
        &[example_service(switches, ready_s)],
    )
}

/// The recipe of [`serving_release`]: install, register and start the server, then `checks`.
fn serving_recipe(checks: Value) -> Value {
    recipe(
        "install",
        json!([
            { "id": "get", "kind": "fetch", "artifact": PROGRAM },
            { "id": "unpack", "kind": "unpack", "artifact": PROGRAM, "dest": "{engine_dir}" },
            { "id": "register", "kind": "service", "op": "register", "service": SERVER },
            { "id": "start", "kind": "service", "op": "start", "service": SERVER }
        ]),
        checks,
    )
}

/// The made-up machine with what a plan states for the slot.
fn planned_machine() -> JsonFacts {
    JsonFacts::new(json!({
        "os": { "family": "windows", "arch": "x86_64" },
        "cpu": { "cores": { "performance": 4 } },
        "network": { "metered": false },
        "plan": { "context": 4096, "sequences": 1 }
    }))
}

/// The actions of the one recipe of `release`, resolved for the text slot and a made-up
/// model, numbered from `first`.
fn service_plan(release: &Release, first: u32) -> Vec<Action> {
    let recipe = release
        .recipes()
        .iter()
        .map(|entry| fire_recipe::read(entry).unwrap())
        .next()
        .unwrap();
    let facts = planned_machine();
    let selection = select(&recipe, release, &facts, &Capabilities::m3());
    let mut sources = Sources::of(&facts);
    sources.slot = Some("text");
    sources.model = Some(ModelSource {
        id: KbRef::from("model.example"),
        artifact: KbRef::from(MODEL),
        parts: std::collections::BTreeMap::new(),
        folder: false,
    });
    sources.serve = Some(common::serve_of(&facts));
    resolve(&recipe, &selection, &sources, release, first)
        .unwrap_or_else(|refused| panic!("{refused:?}"))
        .actions
}

/// The switches that make the stand-in engine keep a connection to `listener` open for as
/// long as it lives.
fn held_by(listener: &TcpListener) -> Vec<String> {
    vec![
        "--hold".to_owned(),
        listener.local_addr().unwrap().to_string(),
    ]
}

#[test]
fn a_service_is_registered_started_asked_and_stopped_with_the_run() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let release = serving_release(
        &held_by(&listener),
        20,
        json!([
            check_step(
                "ready",
                "GET",
                fire_standin_engine::READY_ROUTE,
                false,
                json!({ "status": 200, "json": { "path": "ready", "eq": true } })
            ),
            check_step(
                "generates",
                "POST",
                fire_standin_engine::COMPLETE_ROUTE,
                true,
                json!({ "status": 200, "json": { "path": "tokens[0]", "eq": "one" } })
            ),
            check_step(
                "started",
                "GET",
                fire_standin_engine::STARTED_ROUTE,
                false,
                json!({ "status": 200, "json": { "path": "port", "gte": 1 } })
            ),
        ]),
    );
    let actions = service_plan(&release, 1);
    assert_eq!(actions.len(), 7);
    let (world, hosts) = (world(), Hosts::default());
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    let go = going(&world, &release, &run, &actions, &hosts);
    assert_eq!(go.go(), RunEnd::Done);

    // The engine was started — it said so on the connection it holds — and when the run
    // ended it was stopped: the connection is closed, and nothing was looked up.
    let streams = callers(&listener, 1);
    assert_eq!(streams.len(), 1, "the engine started");
    assert!(
        streams.into_iter().all(has_ended),
        "the engine was left running"
    );

    // Seven results, all good. The register says which instance it made; the start that it
    // was ready, proven, and checked not to listen beyond this machine.
    let results = lines(&run, JournalKind::Result);
    assert_eq!(results.len(), 7);
    assert!(
        results
            .iter()
            .all(|line| line.result == Some(StepResult::Ok))
    );
    let id = results[2].outputs["service_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(id.starts_with("svc_"), "{id}");
    assert_eq!(results[2].outputs["definition"], json!(SERVER));
    assert_eq!(results[3].outputs["service_id"], json!(id));
    assert_eq!(results[3].outputs["proven"], json!(true));
    assert!(results[3].outputs["loopback_checked"].is_boolean());
    for line in &results[4..] {
        assert_eq!(line.outputs["status"], json!(200));
    }
    // An instance is not a definition: the two are never the same string.
    assert_ne!(id, SERVER);

    // Each of the two effects has its undo record, written for its own step, and the folder
    // is written down as Fire's.
    let undo_log = run.read_undo().unwrap().0;
    let inverses: Vec<Value> = undo_log
        .iter()
        .map(|record| serde_json::to_value(&record.action).unwrap())
        .collect();
    assert_eq!(inverses.len(), 4);
    assert_eq!(
        inverses[2],
        json!({ "op": "service", "operation": "unregister", "service": id })
    );
    assert_eq!(
        inverses[3],
        json!({ "op": "service", "operation": "stop", "service": id })
    );
    the_records_agree(&run);
    let owned = OwnershipManifest::new(&world.dir).read().unwrap().0;
    assert!(owned.iter().any(|line| line.kind == OwnedKind::Dir
        && line.target == format!("services/{id}")
        && line.change == OwnershipChange::Created));

    // The instance's record holds what it was registered as: the port and the credential as
    // what they are — values only a start has — and never as a number or a secret. Neither
    // is in the journal, in the undo log or in the record.
    let record: Value = serde_json::from_slice(
        &std::fs::read(root.join(format!("services/{id}/service.json"))).unwrap(),
    )
    .unwrap();
    assert_eq!(record["exec"]["args"][1], json!({ "late": "{port}" }));
    assert_eq!(record["serve"], json!({ "context": 4096, "sequences": 1 }));
    assert!(!root.join(format!("services/{id}/pid.json")).exists());
    let written: String = ["journal.jsonl", "undo.jsonl"]
        .iter()
        .map(|name| {
            std::fs::read_to_string(root.join(format!("runs/{}/{name}", run.run_id()))).unwrap()
        })
        .collect();
    assert!(
        !written.contains("\"port\""),
        "a port is in the run's files"
    );
    assert!(
        !written.contains("upstream"),
        "a credential is named in the run's files"
    );

    // The same run again: everything is finished, nothing is left to carry out, so nothing
    // is started and nothing is written.
    let journal = run.read_journal().unwrap().0.len();
    assert_eq!(go.go(), RunEnd::Done);
    assert_eq!(run.read_journal().unwrap().0.len(), journal);
    assert_eq!(callers_now(&listener), 0, "the engine was started again");

    // Undone: the instance is unregistered, its folder is gone, and the root holds what it
    // held before.
    let report = undo(&world, &run, Models::Keep);
    assert!(report.is_complete());
    assert_eq!((report.undone.len(), report.kept.len()), (4, 0));
    assert!(!root.join("services").join(&id).exists());
    assert_eq!(listing(root), before);
    // And each inverse a second time, and on an instance that was never there, is a success.
    let again = undo(&world, &run, Models::Keep);
    assert_eq!((again.undone.len(), again.already_undone.len()), (0, 4));
    let mut inverse = Inverse::new(&world.dir, &world.lock, Models::Keep);
    for record in &undo_log[2..] {
        assert_eq!(
            fire_state::UndoEffects::apply(&mut inverse, record),
            Ok(fire_state::Applied::Undone)
        );
    }
}

/// Fetch the made-up program, unpack it and register `service`.
fn registering(service: Value) -> Arc<Release> {
    let serve = recipe(
        "install",
        json!([
            { "id": "get", "kind": "fetch", "artifact": PROGRAM },
            { "id": "unpack", "kind": "unpack", "artifact": PROGRAM, "dest": "{engine_dir}" },
            { "id": "register", "kind": "service", "op": "register", "service": SERVER }
        ]),
        json!([]),
    );
    release_with(&[serve], true, &[service])
}

#[test]
fn a_definition_this_build_may_not_start_is_never_registered() {
    // A program that replaces its own files is no longer the artifact that was pinned: the
    // register is refused, with the engine's code, and no instance is made.
    let mut service = example_service(&[], 4);
    service["service"]["hardening"] = json!({ "self_update": "on" });
    let release = registering(service);
    let actions = service_plan(&release, 1);
    let (world, hosts) = (world(), Hosts::default());
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    let ended = going(&world, &release, &run, &actions, &hosts).go();
    assert_eq!(
        ended,
        RunEnd::Failed {
            n: 3,
            code: ActionCode::HardeningRefused
        }
    );
    assert_eq!(ActionCode::HardeningRefused.exit_code_executing(), 50);
    assert!(!root.join("services").exists(), "an instance was made");
    assert_eq!(
        run.read_undo().unwrap().0.len(),
        2,
        "the fetch and the unpack"
    );
    assert!(undo(&world, &run, Models::Keep).is_complete());
    assert_eq!(listing(root), before);

    // A definition whose process is somebody else's is passed over when a plan is made: no
    // variant is selected, so no action that would register it is ever resolved.
    let mut service = example_service(&[], 4);
    service["service"]["lifecycle"] = json!("external");
    service["service"]["scope"] = json!("user");
    service["service"].as_object_mut().unwrap().remove("exec");
    let release = registering(service);
    let recipe = release
        .recipes()
        .iter()
        .map(|entry| fire_recipe::read(entry).unwrap())
        .next()
        .unwrap();
    let selection = select(&recipe, &release, &planned_machine(), &Capabilities::m3());
    assert!(selection.variant().is_none());
    assert!(selection.code().is_some());
}

/// How many processes are waiting on `listener` right now, without waiting for one.
fn callers_now(listener: &TcpListener) -> usize {
    listener.set_nonblocking(true).unwrap();
    let mut found = 0;
    while listener.accept().is_ok() {
        found += 1;
    }
    found
}

#[test]
fn a_start_that_fails_says_how_and_leaves_no_process_and_nothing_to_undo() {
    // Each row: the switches the stand-in engine is given, how long its readiness is waited
    // for, and how the start then ends.
    let rows: [(&[&str], u32, ActionCode); 3] = [
        (
            &["--exit-while-loading", "7"],
            30,
            ActionCode::ExitedBeforeReady,
        ),
        (&["--never-ready"], 2, ActionCode::ReadyTimeout),
        (&["--fail-proof"], 30, ActionCode::ProofFailed),
    ];
    for (switches, ready_s, code) in rows {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let mut given = held_by(&listener);
        given.extend(switches.iter().map(|switch| (*switch).to_owned()));
        let release = serving_release(&given, ready_s, json!([]));
        let actions = service_plan(&release, 1);
        let (world, hosts) = (world(), Hosts::default());
        let root = world.folder.path();
        let before = listing(root);
        let run = new_run(&world.dir, &world.lock);
        let started = Instant::now();
        let ended = going(&world, &release, &run, &actions, &hosts).go();
        assert_eq!(ended, RunEnd::Failed { n: 4, code }, "{switches:?}");
        // A start that fails is the engine's failure, whenever it happens.
        assert_eq!(code.exit_code_executing(), 50);
        // An engine that ends while it loads is not waited for until its time is up.
        assert!(started.elapsed() < Duration::from_secs(25), "{switches:?}");

        // The engine started — it said so on the connection it holds — and it is gone.
        let streams = callers(&listener, 1);
        assert_eq!(streams.len(), 1, "{switches:?}: the engine started");
        assert!(
            streams.into_iter().all(has_ended),
            "{switches:?}: left running"
        );

        // The result says how it failed, with the engine's own exit code where it has one,
        // and names no undo record: the start's inverse was applied and journalled.
        let last = lines(&run, JournalKind::Result).pop().unwrap();
        assert_eq!(last.outputs["code"], serde_json::to_value(code).unwrap());
        if code == ActionCode::ExitedBeforeReady {
            assert_eq!(
                last.outputs["start"]["exit"]["code"],
                json!(7),
                "{}",
                last.outputs["start"]
            );
        }
        assert_eq!(last.undo_ref, None);
        let stands = standing(&run).unwrap();
        assert_eq!(
            (stands.open.len(), stands.undone.len()),
            (3, 1),
            "{switches:?}"
        );
        the_records_agree(&run);

        // Undone, the root holds what it held before.
        assert!(undo(&world, &run, Models::Keep).is_complete());
        assert_eq!(listing(root), before, "{switches:?}");
    }
}

#[test]
fn a_check_that_fails_and_a_cancel_while_an_engine_loads_end_the_run_and_the_engine() {
    // A check whose answer is not the expected one: what was expected and what came, and
    // nothing else of the answer.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let release = serving_release(
        &held_by(&listener),
        20,
        json!([check_step(
            "generates",
            "POST",
            fire_standin_engine::COMPLETE_ROUTE,
            true,
            json!({ "status": 200, "json": { "path": "tokens[0]", "eq": "four" } })
        )]),
    );
    let actions = service_plan(&release, 1);
    let (world, hosts) = (world(), Hosts::default());
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    let ended = going(&world, &release, &run, &actions, &hosts).go();
    assert_eq!(
        ended,
        RunEnd::Failed {
            n: 5,
            code: ActionCode::CheckFailed
        }
    );
    let last = lines(&run, JournalKind::Result).pop().unwrap();
    assert_eq!(
        last.outputs["detail"],
        json!("`tokens[0]` was `one`, and `four` was expected")
    );
    assert_eq!(last.outputs["status"], json!(200));
    assert!(
        !serde_json::to_string(&last.outputs)
            .unwrap()
            .contains("two"),
        "the answer's body is in the journal"
    );
    // The run ended, so the engine it had started was stopped.
    let streams = callers(&listener, 1);
    assert_eq!(streams.len(), 1);
    assert!(
        streams.into_iter().all(has_ended),
        "the engine was left running"
    );
    assert!(undo(&world, &run, Models::Keep).is_complete());
    assert_eq!(listing(root), before);

    // A cancel while the engine loads: the start ends as cancelled, well inside the time
    // its readiness is given, and the engine is ended.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut given = held_by(&listener);
    given.push("--never-ready".to_owned());
    let release = serving_release(&given, 60, json!([]));
    let actions = service_plan(&release, 1);
    let (world, hosts) = (crate::world(), Hosts::default());
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    let cancel = Arc::new(Cancel::new());
    let watcher = {
        let (cancel, listener) = (cancel.clone(), listener.try_clone().unwrap());
        std::thread::spawn(move || {
            let streams = callers(&listener, 1);
            cancel.set();
            streams
        })
    };
    let go = going(&world, &release, &run, &actions, &hosts);
    let mut recorder =
        StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap();
    let started = Instant::now();
    assert_eq!(
        go.with(&mut recorder, &cancel, &mut Silent),
        RunEnd::Cancelled { n: Some(4) }
    );
    drop(recorder);
    assert!(
        started.elapsed() < Duration::from_secs(45),
        "{:?}",
        started.elapsed()
    );
    let streams = watcher.join().unwrap();
    assert_eq!(streams.len(), 1);
    assert!(
        streams.into_iter().all(has_ended),
        "the engine was left running"
    );
    assert_eq!(ActionCode::Cancelled.exit_code_executing(), 13);
    the_records_agree(&run);
    assert!(undo(&world, &run, Models::Keep).is_complete());
    assert_eq!(listing(root), before);
}

/// How many instances a state root holds a record of.
fn registered(root: &Path) -> usize {
    std::fs::read_dir(root.join("services")).map_or(0, |folders| {
        folders
            .filter(|folder| {
                folder
                    .as_ref()
                    .is_ok_and(|folder| folder.path().join("service.json").is_file())
            })
            .count()
    })
}

/// `register` keeps the order of the five writes (D-F04-21): the id is reserved, the undo
/// record and the ownership line name it, and only then is the instance made. A run that
/// stops between the record and the instance — as a process that is killed there does —
/// leaves a record that names nothing; the run that goes on takes that record back, to no
/// effect, and registers once.
#[test]
fn a_stop_between_a_registers_record_and_its_instance_leaves_nothing_registered() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let release = serving_release(&held_by(&listener), 20, json!([]));
    let actions = service_plan(&release, 1);
    let register = actions
        .iter()
        .find(|action| {
            matches!(
                action.body(),
                ActionBody::Service {
                    op: fire_types::recipe::ServiceOp::Register,
                    ..
                }
            )
        })
        .unwrap()
        .n();
    let (world, hosts) = (crate::world(), Hosts::default());
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    let go = going(&world, &release, &run, &actions, &hosts);

    // After the undo record, and — in the run that goes on — after the ownership line.
    for write in [2_u8, 3] {
        let mut inner =
            StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap();
        let mut stopping = StopsAt {
            inner: &mut inner,
            action: register,
            write,
            current: 0,
        };
        let end = go.with(&mut stopping, &Cancel::new(), &mut Silent);
        assert!(matches!(end, RunEnd::Stopped { .. }), "{end:?}");
        // The record is there and names an instance; no instance is.
        assert_eq!(registered(root), 0, "after write {write}");
        let last = run.read_undo().unwrap().0.pop().unwrap();
        assert!(
            matches!(last.action, UndoAction::Service { .. }),
            "{:?}",
            last.action
        );
    }
    assert_eq!(callers_now(&listener), 0, "an engine was started");

    // Carried on: each record that names nothing is taken back, and one instance is made.
    assert_eq!(go.go(), RunEnd::Done);
    assert_eq!(registered(root), 1);
    let streams = callers(&listener, 1);
    assert_eq!(streams.len(), 1, "the engine started once");
    assert!(streams.into_iter().all(has_ended));
    the_records_agree(&run);
    assert!(undo(&world, &run, Models::Keep).is_complete());
    assert_eq!(registered(root), 0);
    assert_eq!(listing(root), before);
}

/// A cancel is seen **inside** a check: the engine takes the request and never answers, the
/// run is stopped once the check has begun, and the check ends as cancelled long before the
/// time a check has to wait for an answer.
#[test]
fn a_cancel_is_seen_while_a_check_waits_for_its_answer() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let mut given = held_by(&listener);
    given.push("--silent".to_owned());
    let release = serving_release(
        &given,
        60,
        json!([check_step(
            "asks",
            "POST",
            fire_standin_engine::SERVED_CHAT,
            true,
            json!({ "status": 200 })
        )]),
    );
    let actions = service_plan(&release, 1);
    let check = actions
        .iter()
        .find(|action| matches!(action.body(), ActionBody::HttpCheck { .. }))
        .unwrap()
        .n();
    let (world, hosts) = (crate::world(), Hosts::default());
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    let journal = root
        .join("runs")
        .join(run.run_id().to_string())
        .join("journal.jsonl");
    let cancel = Arc::new(Cancel::new());
    // The watcher waits for the thing itself: the journal's line that says the check began.
    let watcher = {
        let cancel = cancel.clone();
        std::thread::spawn(move || {
            let asked = Instant::now();
            loop {
                let begun = std::fs::read_to_string(&journal)
                    .unwrap_or_default()
                    .lines()
                    .filter_map(|line| serde_json::from_str::<Value>(line).ok())
                    .any(|line| {
                        line["kind"] == "step" && line["outputs"]["action"] == json!(check)
                    });
                if begun {
                    cancel.set();
                    return Some(Instant::now());
                }
                if asked.elapsed() > Duration::from_secs(300) {
                    return None;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        })
    };
    let go = going(&world, &release, &run, &actions, &hosts);
    let mut recorder =
        StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap();
    let end = go.with(&mut recorder, &cancel, &mut Silent);
    let ended = Instant::now();
    drop(recorder);
    let set = watcher.join().unwrap().expect("the check began");
    assert_eq!(end, RunEnd::Cancelled { n: Some(check) });
    // Counted from the cancel, and generous: a check has ten minutes for its answer.
    assert!(
        ended.duration_since(set) < Duration::from_secs(60),
        "{:?}",
        ended.duration_since(set)
    );
    let streams = callers(&listener, 1);
    assert_eq!(streams.len(), 1);
    assert!(
        streams.into_iter().all(has_ended),
        "the engine was left running"
    );
    the_records_agree(&run);
    assert!(undo(&world, &run, Models::Keep).is_complete());
    assert_eq!(listing(root), before);
}

/// A run that goes on after its `start` finished starts the engine again (D-F04-60): a call
/// owns its supervisor, so the engine of the call that stopped ended with it, and a check
/// that is still to be made needs one. Nothing else that finished is carried out again.
#[test]
fn a_run_that_goes_on_after_a_finished_start_starts_the_engine_again() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let release = serving_release(
        &held_by(&listener),
        20,
        json!([
            check_step(
                "ready",
                "GET",
                fire_standin_engine::READY_ROUTE,
                false,
                json!({ "status": 200, "json": { "path": "ready", "eq": true } })
            ),
            check_step(
                "started",
                "GET",
                fire_standin_engine::STARTED_ROUTE,
                false,
                json!({ "status": 200, "json": { "path": "port", "gte": 1 } })
            ),
        ]),
    );
    let actions = service_plan(&release, 1);
    let first_check = actions
        .iter()
        .find(|action| matches!(action.body(), ActionBody::HttpCheck { .. }))
        .unwrap()
        .n();
    let (world, hosts) = (crate::world(), Hosts::default());
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    let go = going(&world, &release, &run, &actions, &hosts);

    // The run stops at the first write of the first check: the start before it has finished.
    {
        let mut inner =
            StateRecorder::open(&world.dir, &world.lock, &run, RunState::Execute).unwrap();
        let mut stopping = StopsAt {
            inner: &mut inner,
            action: first_check,
            write: 1,
            current: 0,
        };
        let end = go.with(&mut stopping, &Cancel::new(), &mut Silent);
        assert!(matches!(end, RunEnd::Stopped { .. }), "{end:?}");
    }
    // The engine of that call ended with it.
    let streams = callers(&listener, 1);
    assert_eq!(streams.len(), 1, "the engine was started");
    assert!(streams.into_iter().all(has_ended));
    let finished = |n: u32| {
        lines(&run, JournalKind::Result)
            .iter()
            .filter(|line| action_of(line) == Some(u64::from(n)))
            .count()
    };
    let start = first_check - 1;
    assert_eq!(finished(start), 1);

    // Carried on: the engine is started again for the checks, and it is the same instance.
    assert_eq!(go.go(), RunEnd::Done);
    let streams = callers(&listener, 1);
    assert_eq!(streams.len(), 1, "the engine was started again");
    assert!(streams.into_iter().all(has_ended));
    assert_eq!(registered(root), 1);
    // The fetch, the unpack and the register finished once; the start, twice.
    for n in 1..start {
        assert_eq!(finished(n), 1, "action {n}");
    }
    assert_eq!(finished(start), 2);
    // (`the_records_agree` holds that no finished action is run again, which this start is
    // the one stated exception to; what it checks beside that is checked above and below.)
    assert!(undo(&world, &run, Models::Keep).is_complete());
    assert_eq!(listing(root), before);
}

/// `restart`, `stop` and `unregister` as steps of a recipe: each does to the instance this
/// run registered what its name says, each says which instance, and an undo of the run finds
/// nothing of the instance left to take back.
#[test]
fn a_restart_a_stop_and_an_unregister_are_carried_out_as_steps() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let service =
        |id: &str, op: &str| json!({ "id": id, "kind": "service", "op": op, "service": SERVER });
    let install = recipe(
        "install",
        json!([
            { "id": "get", "kind": "fetch", "artifact": PROGRAM },
            { "id": "unpack", "kind": "unpack", "artifact": PROGRAM, "dest": "{engine_dir}" },
            service("register", "register"),
            service("start", "start"),
            service("again", "restart"),
            service("stop", "stop"),
            service("stopped", "stop"),
            service("gone", "unregister")
        ]),
        json!([]),
    );
    let release = release_with(
        &[install],
        true,
        &[example_service(&held_by(&listener), 20)],
    );
    let actions = service_plan(&release, 1);
    let ops: Vec<String> = actions
        .iter()
        .filter_map(|action| match action.body() {
            ActionBody::Service { op, .. } => Some(serde_json::to_value(op).unwrap()),
            _ => None,
        })
        .map(|op| op.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(
        ops,
        ["register", "start", "restart", "stop", "stop", "unregister"]
    );
    let (world, hosts) = (crate::world(), Hosts::default());
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    let go = going(&world, &release, &run, &actions, &hosts);
    assert_eq!(go.go(), RunEnd::Done);

    // The start and the restart each made a process, and both have ended: the restart ended
    // the first, and the stop the second.
    let streams = callers(&listener, 2);
    assert_eq!(
        streams.len(),
        2,
        "one process for the start, one for the restart"
    );
    assert!(streams.into_iter().all(has_ended));
    assert_eq!(registered(root), 0, "the instance was unregistered");

    let results = lines(&run, JournalKind::Result);
    let of = |id: &str| {
        results
            .iter()
            .find(|line| line.step.as_ref().and_then(|step| step.id.as_deref()) == Some(id))
            .unwrap_or_else(|| panic!("a result for `{id}`"))
    };
    let instance = of("register").outputs["service_id"].clone();
    for id in ["start", "again", "stop"] {
        assert_eq!(of(id).result, Some(StepResult::Ok), "{id}");
        assert_eq!(of(id).outputs["service_id"], instance, "{id}");
    }
    assert_eq!(of("again").outputs["op"], json!("restart"));
    assert_eq!(of("again").outputs["proven"], json!(true));
    // A stop of what is stopped is nothing to do, and says so.
    assert_eq!(of("stopped").result, Some(StepResult::Skipped));
    assert_eq!(of("stopped").outputs["already"], json!(true));
    assert_eq!(of("gone").outputs["unregistered"], instance);

    // An undo applies the inverses of the register, the start and the restart to an instance
    // that is no longer there, to no effect, and takes the rest back.
    the_records_agree(&run);
    assert!(undo(&world, &run, Models::Keep).is_complete());
    assert_eq!(listing(root), before);
}

// ── the whole first path, against the stand-in engine (A-F04-11, A-F04-20) ───

/// A model of the catalog the engine runs, and its file: the first the catalog lists.
fn model_for(release: &Release, engine: &KbRef) -> (String, String) {
    for model in &release.models().models {
        let Some(files) = model.field("artifacts").and_then(Value::as_array) else {
            continue;
        };
        for file in files {
            let runs = file["engines"]
                .as_array()
                .is_some_and(|engines| engines.iter().any(|found| found == engine.as_str()));
            if runs {
                return (
                    model.id.clone(),
                    file["artifact"].as_str().unwrap().to_owned(),
                );
            }
        }
    }
    panic!("the catalog lists no model for {engine}");
}

/// Sets the member of `body` at a dotted path, making the objects on the way.
fn set_member(body: &mut Value, path: &str, value: Value) {
    assert!(!path.contains('['), "the test makes up no list: {path}");
    let mut at = body;
    let parts: Vec<&str> = path.split('.').collect();
    let (last, way) = parts.split_last().unwrap();
    for part in way {
        at = at
            .as_object_mut()
            .unwrap()
            .entry((*part).to_owned())
            .or_insert_with(|| json!({}));
    }
    at[*last] = value;
}

/// The first path, whole: the compiled release's own `install`, `serve` and `verify` recipes
/// for its engine — found by the subject's type and the verb, nothing of them written here —
/// resolved on the recorded machine for a model of the catalog, and **all thirteen actions
/// carried out in order**: fetch, unpack, two checks that start the program, the model into
/// the store, register, start (ready, proven, checked not to listen beyond this machine),
/// the two checks of `serve` and the four of `verify`. Then the run ends and no process is
/// left; then it is undone.
///
/// What stands in for what, exactly:
///
/// - *The engine's archive* is made by the test, in the format the pin states, and a copy
///   of the release has that pin's size and SHA-256 replaced by the made-up archive's.
/// - *The program* in it, at the path the recipes and the service definition name, is the
///   stand-in engine of this workspace. It takes the port the definition hands it, ignores
///   every other argument, and keeps what it was given.
/// - *The model* is 64 KiB of made-up bytes, and the copy of the release has the model
///   pin's size and SHA-256 replaced by theirs. No model is loaded: the stand-in engine has
///   none.
/// - *The hosts* are a folder, through the development source.
/// - *What the engine answers.* The stand-in engine knows no engine's routes. The test
///   writes them beside it, **from the release's own data**: every route the definition's
///   probes and the recipes' checks ask, each answering the status that is expected and a
///   body in which the member that is compared holds — where the recipe compares with one
///   of its parameters — the value the stand-in engine was *started with* for that
///   parameter, and otherwise a figure this test states. So a check of an applied value
///   passes only if the supervisor really started the program with the plan's value.
///
/// So this shows that the real recipes resolve to actions the executor carries out, in
/// order, through the real launcher, supervisor and loopback client, with the plan's context
/// and sequences reaching the program. It does **not** show that the real engine starts,
/// loads a model or answers: the real archive and a real model have never been run here.
#[test]
fn the_whole_first_path_is_carried_out_against_the_stand_in_engine() {
    use std::fmt::Write as _;
    const CONTEXT: u64 = 6144;

    let mut files = common::compiled_files();
    let compiled = common::release_of(&files);
    let of_engine = |release: &Release, verb: Verb| -> Recipe {
        release
            .recipes()
            .iter()
            .map(|entry| fire_recipe::read(entry).unwrap())
            .find(|recipe| {
                recipe.verb == verb
                    && release
                        .article(recipe.subject.as_str())
                        .is_some_and(|article| article.article_type == ArticleType::Engine)
            })
            .unwrap_or_else(|| panic!("the engine has a {verb:?} recipe"))
    };
    let subject = of_engine(&compiled, Verb::Install).subject.clone();
    let (model_id, artifact) = model_for(&compiled, &subject);
    // The plan's list, in the order a plan places it: install, the model, serve, verify.
    let plan = |release: &Release| -> Vec<Action> {
        let machine = common::recorded_windows(release)
            .with(json!({ "plan": { "context": CONTEXT, "sequences": 1 } }));
        let serve = common::serve_facts();
        let mut actions: Vec<Action> = Vec::new();
        for verb in [Verb::Install, Verb::Serve, Verb::Verify] {
            let next = || u32::try_from(actions.len()).unwrap() + 1;
            if verb == Verb::Serve {
                let stored = store_model(
                    "text",
                    &KbRef::from(artifact.as_str()),
                    release,
                    &machine,
                    next(),
                );
                actions.push(stored.unwrap());
            }
            let recipe = of_engine(release, verb);
            let selection = select(&recipe, release, &machine, &Capabilities::m3());
            let sources = common::sources(&machine, &serve, &model_id, &artifact);
            let first = u32::try_from(actions.len()).unwrap() + 1;
            actions.extend(
                resolve(&recipe, &selection, &sources, release, first)
                    .unwrap_or_else(|refused| panic!("{}: {refused:?}", recipe.id))
                    .actions,
            );
        }
        actions
    };
    let as_compiled = plan(&compiled);
    assert_eq!(as_compiled.len(), 13);

    // What the real recipes ask for: an archive, a folder, a program, a service.
    let (engine_pin, dest) = as_compiled
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Unpack { pin, dest, .. } => Some((pin.id.clone(), dest.clone())),
            _ => None,
        })
        .unwrap();
    let spec = as_compiled
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Service {
                spec: Some(spec), ..
            } => Some(spec.as_ref().clone()),
            _ => None,
        })
        .expect("the serve recipe registers a service");
    let mut programs: Vec<String> = as_compiled
        .iter()
        .filter_map(|action| match action.body() {
            ActionBody::Run { bin, .. } => Some(bin.clone()),
            _ => None,
        })
        .chain([spec.exec.bin.clone()])
        .map(|bin| bin.strip_prefix(&format!("{dest}/")).unwrap().to_owned())
        .collect();
    programs.sort();
    programs.dedup();

    // The release's own words for the service and for the recipes' checks.
    let read = |files: &BTreeMap<String, Vec<u8>>, name: IndexName| -> Value {
        serde_json::from_slice(&files[&name.bundle_path()]).unwrap()
    };
    let recipes_index = read(&files, IndexName::Recipes);
    let definition = read(&files, IndexName::Services)["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["service"].clone())
        .find(|service| service["id"] == json!(spec.definition))
        .unwrap();
    let of_subject: Vec<&Value> = recipes_index["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| &item["recipe"])
        .filter(|recipe| recipe["subject"] == json!(subject))
        .collect();
    // The argument the definition hands one parameter of the recipe in: the element before
    // the reference to it.
    let argument_of = |param: &str| -> String {
        let args = definition["exec"]["args"].as_array().unwrap();
        let at = args
            .iter()
            .position(|arg| arg == &json!(format!("{{{param}}}")))
            .unwrap_or_else(|| panic!("the definition hands `{param}` to the program"));
        args[at - 1].as_str().unwrap().to_owned()
    };
    // The parameter of the serve recipe a condition holds for.
    let param_where = |holds: &dyn Fn(&Value) -> bool| -> String {
        of_subject
            .iter()
            .filter_map(|recipe| recipe["params"].as_object())
            .flat_map(|params| params.iter())
            .find(|(_, param)| holds(param))
            .map(|(name, _)| name.clone())
            .expect("the engine's recipes have such a parameter")
    };

    // Every route that is asked, with what it must answer.
    let mut routes: BTreeMap<(String, String), (u64, Value)> = BTreeMap::new();
    let mut given: Vec<(String, String)> = Vec::new();
    let mut ask = |http: &Value, expect: &Value, params: Option<&Value>| {
        let route = (
            http["method"].as_str().unwrap().to_owned(),
            http["path"].as_str().unwrap().to_owned(),
        );
        let status = expect["status"].as_u64().unwrap();
        let (held, body) = routes.entry(route).or_insert((status, json!({})));
        assert_eq!(*held, status);
        let Some(test) = expect.get("json") else {
            return;
        };
        let compared = ["eq", "gte", "lte"].iter().find_map(|name| test.get(*name));
        let param = compared
            .and_then(Value::as_str)
            .and_then(|text| text.strip_prefix('{')?.strip_suffix('}'));
        let answer = match (param, compared) {
            // Compared with a parameter: the answer is what the program was started with.
            (Some(param), _) => {
                let argument = argument_of(param);
                let number = params.is_some_and(|params| params[param]["type"] == "int");
                let marker = format!("@@{argument}@@");
                given.push(if number {
                    (format!("\"{marker}\""), format!("{{{{{argument}}}}}"))
                } else {
                    (marker.clone(), format!("{{{{{argument}}}}}"))
                });
                json!(marker)
            }
            // Compared with a figure: this test states one that passes — two above a least.
            (None, Some(Value::Number(least))) if test.get("gte").is_some() => {
                json!(least.as_u64().unwrap() + 2)
            }
            (None, Some(literal)) => literal.clone(),
            (None, None) => json!("made up"),
        };
        set_member(body, test["path"].as_str().unwrap(), answer);
    };
    for probe in ["ready", "proof"]
        .iter()
        .flat_map(|list| definition[*list].as_array().into_iter().flatten())
    {
        ask(&probe["http"], &probe["expect"], None);
    }
    for recipe in &of_subject {
        for step in recipe["variants"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|variant| ["steps", "verify"].map(|list| &variant[list]))
            .flat_map(|list| list.as_array().into_iter().flatten())
            .filter(|step| step["kind"] == "http_check")
        {
            ask(&step["request"], &step["expect"], Some(&recipe["params"]));
        }
    }
    let mut made_up = String::new();
    if let Some((name, _)) = definition["exec"]["env"]
        .as_object()
        .into_iter()
        .flatten()
        .find(|(_, value)| **value == json!("{upstream_key}"))
    {
        writeln!(made_up, "key-env {name}").unwrap();
    }
    for ((method, path), (status, body)) in &routes {
        let mut body = serde_json::to_string(body).unwrap();
        for (marker, with) in &given {
            body = body.replace(marker, with);
        }
        writeln!(made_up, "route {method} {path} {status}\n{body}").unwrap();
    }

    // The made-up archive and the made-up model, and a copy of the release that pins them.
    let standin = std::fs::read(fire_standin_engine::binary()).unwrap();
    let mut entries: Vec<(String, Vec<u8>)> = Vec::new();
    for program in &programs {
        entries.push((program.clone(), standin.clone()));
        entries.push((
            fire_standin_engine::routes_file(Path::new(program))
                .to_string_lossy()
                .replace('\\', "/"),
            made_up.clone().into_bytes(),
        ));
    }
    let borrowed: Vec<(&str, &[u8])> = entries
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let mut index = read(&files, IndexName::Artifacts);
    let pin_of = |index: &Value, id: &str| -> usize {
        index["items"]
            .as_array()
            .unwrap()
            .iter()
            .position(|item| item["pin"]["id"] == json!(id))
            .unwrap()
    };
    let at = pin_of(&index, &engine_pin);
    let archive = match index["items"][at]["pin"]["format"].as_str() {
        Some("zip") => common::zip_stored(&borrowed),
        Some("tar.gz") => tar_gz(
            &borrowed
                .iter()
                .map(|(name, bytes)| (*name, *bytes, 0o755, tar::EntryType::Regular))
                .collect::<Vec<_>>(),
        ),
        other => panic!("the test packs no {other:?} archive"),
    };
    let made_model = model();
    let source_folder = tempfile::tempdir().unwrap();
    let mut hosts: Vec<String> = Vec::new();
    for (id, bytes) in [
        (engine_pin.as_str(), &archive),
        (artifact.as_str(), &made_model),
    ] {
        let at = pin_of(&index, id);
        let pin = &mut index["items"][at]["pin"];
        let address = pin["urls"][0].as_str().unwrap().to_owned();
        pin["sha256"] = json!(sha256_hex(bytes));
        pin["bytes"] = json!(bytes.len());
        for stated in ["unpacked_bytes", "entries"] {
            pin.as_object_mut().unwrap().remove(stated);
        }
        hosts.push(address.split('/').nth(2).unwrap().to_owned());
        std::fs::write(
            source_folder
                .path()
                .join(address.rsplit('/').next().unwrap()),
            bytes,
        )
        .unwrap();
    }
    files.insert(
        IndexName::Artifacts.bundle_path(),
        serde_json::to_vec(&index).unwrap(),
    );
    hosts.sort();
    hosts.dedup();
    let bundle = BundleBuilder::new().build();
    let mut manifest: BundleManifest = serde_json::from_slice(&bundle.manifest_bytes).unwrap();
    manifest.hosts = hosts;
    let release = Release::load(manifest, bundle.manifest_sha256, &files).unwrap();
    let source = development_source(source_folder.path(), TrustLevel::Development).unwrap();

    let actions = plan(&release);
    let kinds: Vec<StepKind> = actions.iter().map(|action| action.body().kind()).collect();
    let (fetch, check) = (StepKind::Fetch, StepKind::HttpCheck);
    assert_eq!(
        kinds,
        [
            fetch,
            StepKind::Unpack,
            StepKind::Run,
            StepKind::Run,
            fetch,
            StepKind::Service,
            StepKind::Service,
            check,
            check,
            check,
            check,
            check,
            check
        ]
    );

    // Carried out.
    let world = world();
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    let consent: Vec<_> = actions
        .iter()
        .flat_map(|action| action.consent().to_vec())
        .collect();
    let grants: Grants = serde_json::from_value(json!({
        "approval": { "by": "user", "at": "2026-11-14T10:00:00.000Z" },
        "consent": consent,
        "max_class": actions.iter().map(Action::safety).max().unwrap()
    }))
    .unwrap();
    let go = Go {
        dir: &world.dir,
        lock: &world.lock,
        release: &release,
        run: &run,
        actions: &actions,
        via: source.via(),
        grants,
        fetch: fetching(),
        limits: Limits::default(),
        now: RefCell::new(Box::new(Recorded(common::recorded_windows(&release)))),
    };
    assert_eq!(go.go(), RunEnd::Done);

    // Thirteen results, in order, all good.
    let results = lines(&run, JournalKind::Result);
    assert_eq!(results.len(), 13);
    for (line, n) in results.iter().zip(1_u64..) {
        assert_eq!(action_of(line), Some(n));
        assert_eq!(
            line.result,
            Some(StepResult::Ok),
            "action {n}: {:?}",
            line.outputs
        );
    }
    for line in &results[2..4] {
        assert_eq!(line.outputs["exit"], json!(0));
    }
    let id = results[5].outputs["service_id"]
        .as_str()
        .unwrap()
        .to_owned();
    // Ready, proven, and — where the machine has another address to try — checked not to
    // listen beyond the loopback address.
    assert_eq!(results[6].outputs["proven"], json!(true));
    assert!(results[6].outputs["loopback_checked"].is_boolean());
    for line in &results[7..] {
        assert_eq!(line.outputs["status"], json!(200));
    }
    the_records_agree(&run);

    // The instance's record shows what the engine was started with: the plan's context and
    // its one sequence, each the element after the argument the definition hands it in; the
    // model as a path under the store; the port as a value only a start has.
    let record: Value = serde_json::from_slice(
        &std::fs::read(root.join(format!("services/{id}/service.json"))).unwrap(),
    )
    .unwrap();
    let args = record["exec"]["args"].as_array().unwrap();
    let after = |param: &str| -> Value {
        let argument = argument_of(param);
        let at = args.iter().position(|arg| *arg == json!(argument)).unwrap();
        args[at + 1].clone()
    };
    let context = param_where(&|param| param["fact"] == "plan.context");
    let sequences = param_where(&|param| param["fact"] == "plan.sequences");
    let model_file = param_where(&|param| param["ref"] == "model");
    assert_eq!(after(&context), json!(CONTEXT.to_string()));
    assert_eq!(after(&sequences), json!("1"));
    assert_eq!(
        record["serve"],
        json!({ "context": CONTEXT, "sequences": 1 })
    );
    assert!(
        after(&model_file)["path"]
            .as_str()
            .unwrap()
            .starts_with("store/")
    );
    assert!(args.contains(&json!({ "late": "{port}" })));
    assert_eq!(
        args.len(),
        definition["exec"]["args"].as_array().unwrap().len()
    );

    // The run ended, so the engine it started was stopped: its process record is gone, and
    // nothing is left in the folder programs work in.
    assert!(!root.join(format!("services/{id}/pid.json")).exists());
    no_scratch_is_left(&world);

    if let Some(path) = common::report_to("FIRE_RECIPE_PATH_REPORT") {
        let report = json!({ "made_up_routes": made_up, "arguments": args, "programs": programs });
        std::fs::write(path, serde_json::to_vec_pretty(&report).unwrap()).unwrap();
    }

    // Undone: the root holds what it held before and the kept model's files, exactly; with
    // models removed, what it held before. Removing the engine's folder on a system that
    // does not let a running program's file be removed is one more sign that none runs.
    let report = undo(&world, &run, Models::Keep);
    assert!(report.is_complete());
    assert_eq!((report.undone.len(), report.kept.len()), (4, 1));
    let kept = files_of(&world.dir, &KbRef::from(artifact.as_str()));
    assert_eq!(kept.len(), 2);
    let after_undo = listing(root);
    let mut expected = before.clone();
    for path in &kept {
        expected.insert(path.clone(), after_undo[path].clone());
    }
    assert_eq!(after_undo, expected);
    assert!(!root.join("services").join(&id).exists());
    let report = undo(&world, &run, Models::Remove);
    assert_eq!((report.undone.len(), report.kept.len()), (1, 0));
    assert_eq!(listing(root), before);
}

/// A document a run replaces whole, as an effect that is no action of its list (D-F04-70):
/// the five writes in their order, and the inverse that puts back what was there. When the
/// effect is not made, the record is closed by its inverse and the result says `failed`; the
/// run goes on. An instance's record is such a document while its folder stands (D-F10-61);
/// once the instance is gone there is nothing to put back.
#[test]
fn a_replaced_document_is_written_down_first_and_put_back_by_its_undo() {
    let world = world();
    let root = world.folder.path();
    let run = new_run(&world.dir, &world.lock);
    let service = fire_types::ServiceId::generate();
    let relative = format!("services/{service}/service.json");
    std::fs::create_dir_all(root.join(format!("services/{service}"))).unwrap();
    std::fs::write(root.join(&relative), b"as registered").unwrap();
    let step = fire_types::StepRef {
        recipe: KbRef::from(fire_types::BuiltinAction::TuneKeep.as_str()),
        variant: None,
        n: 1,
        kind: StepKind::WriteFile,
        id: None,
        phase: None,
    };
    let mut outputs = Object::new();
    outputs.insert("service_id".to_owned(), json!(service));
    {
        let mut recorder =
            StateRecorder::open(&world.dir, &world.lock, &run, RunState::Tune).unwrap();
        // Made: the line, the copy, the record, the ownership line, the file, the result.
        let place = root.join(&relative);
        let made = recorder
            .replace(&step, &relative, outputs.clone(), &mut || {
                std::fs::write(&place, b"as tuned").map_err(|error| error.to_string())
            })
            .unwrap();
        assert_eq!(made, Ok(()));
        // Not made: refused before anything changed, and closed by its own inverse.
        let refused = recorder
            .replace(&step, &relative, outputs, &mut || Err("refused".to_owned()))
            .unwrap();
        assert_eq!(refused, Err("refused".to_owned()));
    }
    assert_eq!(std::fs::read(root.join(&relative)).unwrap(), b"as tuned");
    let history = History::read(&run).unwrap();
    let lines: Vec<(JournalKind, Option<StepResult>)> = history
        .journal
        .iter()
        .map(|line| (line.kind, line.result))
        .collect();
    assert_eq!(
        lines,
        [
            (JournalKind::Step, None),
            (JournalKind::Result, Some(StepResult::Ok)),
            (JournalKind::Step, None),
            (JournalKind::Undo, Some(StepResult::Ok)),
            (JournalKind::Result, Some(StepResult::Failed)),
        ]
    );
    assert_eq!(history.undo.len(), 2);
    assert_eq!(history.undo[0].journal_seq, history.journal[0].seq);
    assert_eq!(history.journal[1].undo_ref, Some(history.undo[0].seq));
    assert!(history.journal[4].undo_ref.is_none());

    // The undo puts back what the record held.
    let mut inverse = Inverse::new(&world.dir, &world.lock, Models::Keep);
    assert_eq!(
        fire_state::UndoEffects::apply(&mut inverse, &history.undo[0]),
        Ok(fire_state::Applied::Undone)
    );
    assert_eq!(
        std::fs::read(root.join(&relative)).unwrap(),
        b"as registered"
    );
    // With the instance gone, nothing is put back and no folder is made for it.
    std::fs::remove_dir_all(root.join(format!("services/{service}"))).unwrap();
    assert_eq!(
        fire_state::UndoEffects::apply(&mut inverse, &history.undo[0]),
        Ok(fire_state::Applied::Undone)
    );
    assert!(!root.join(format!("services/{service}")).exists());
    // Only an instance's record is such a document: nothing else of its folder, and nothing
    // in a folder that is not an instance's.
    for path in [
        format!("services/{service}/pid.json"),
        "services/not-an-instance/service.json".to_owned(),
        format!("services/{service}/logs/service.json"),
    ] {
        let mut record = history.undo[0].clone();
        record.action = UndoAction::RestoreFile { path: path.clone() };
        let refused = fire_state::UndoEffects::apply(&mut inverse, &record).unwrap_err();
        assert!(refused.starts_with("UNDO_FAILED"), "{path}: {refused}");
    }
}

// ── a build that is a folder (D-F04-175, A-F04-82) ───────────────────────────

/// Two further files of the made-up model's build: with the model's own file they are its
/// folder.
const SETTINGS: &str = "example.model-settings";
const WORDS: &str = "example.model-words";
const SETTINGS_URL: &str = "https://example.org/files/settings.bin";
const WORDS_URL: &str = "https://example.org/files/words.bin";

fn settings() -> Vec<u8> {
    b"{ \"window\": 8 }\n".to_vec()
}

fn words() -> Vec<u8> {
    b"one two three\n".to_vec()
}

/// The made-up build's folder: each path, its pin and its bytes. One file lies in a folder of
/// the folder.
fn folder_files() -> [(&'static str, &'static str, Vec<u8>); 3] {
    [
        ("weights.bin", MODEL, model()),
        ("settings.json", SETTINGS, settings()),
        ("words/list.txt", WORDS, words()),
    ]
}

/// The made-up release with `recipes` and the made-up program, whose catalog holds a model
/// `model.example` with one build: the folder of [`folder_files`], or — `folder: false` — the
/// model's one file.
fn folder_release(recipes: &[Value], services: &[Value], folder: bool) -> Arc<Release> {
    let mut files = release_files(recipes, true, services);
    let path = IndexName::Artifacts.bundle_path();
    let mut artifacts: Value = serde_json::from_slice(&files[&path]).unwrap();
    let items = artifacts["items"].as_array_mut().unwrap();
    items.push(pin(SETTINGS, "model-file", SETTINGS_URL, &settings(), None));
    items.push(pin(WORDS, "model-file", WORDS_URL, &words(), None));
    items.push(pin(
        ENGINE_BUILD,
        "engine-archive",
        ENGINE_BUILD_URL,
        &engine_build(),
        Some("tar.gz"),
    ));
    files.insert(path, serde_json::to_vec(&artifacts).unwrap());

    // An entry of the compiled release, made the made-up model's: one build, of the made-up
    // pins.
    let path = IndexName::Models.bundle_path();
    let mut models: Value = serde_json::from_slice(&files[&path]).unwrap();
    let mut entry = models["models"][0].clone();
    entry["id"] = json!("model.example");
    let mut build = entry["artifacts"][0].clone();
    build["artifact"] = json!(MODEL);
    build["engines"] = json!(["engine.example"]);
    let stated = build.as_object_mut().unwrap();
    stated.remove("parts");
    if folder {
        stated.insert(
            "folder".to_owned(),
            folder_files()
                .iter()
                .map(|(path, artifact, _)| json!({ "path": path, "artifact": artifact }))
                .collect(),
        );
    }
    entry["artifacts"] = json!([build]);
    models["models"].as_array_mut().unwrap().push(entry);
    files.insert(path, serde_json::to_vec(&models).unwrap());
    load_release(&files)
}

/// A made-up recipe that unpacks the made-up program and then starts it with the folder of the
/// model's build: the program finds each file under the one path it is handed, or ends.
fn loading() -> Value {
    let mut args = vec![json!({ "prefix": "--weights-dir=", "ref": "{model_dir}" })];
    for (path, ..) in folder_files() {
        args.extend([json!("--load-file"), json!(path), json!("{model_dir}")]);
    }
    let mut recipe = recipe(
        "install",
        json!([
            { "id": "get", "kind": "fetch", "artifact": PROGRAM },
            { "id": "unpack", "kind": "unpack", "artifact": PROGRAM, "dest": "{engine_dir}" }
        ]),
        json!([run_step(
            "load",
            TOOL,
            json!(args),
            json!({ "env": { fire_standin_engine::REPORT_ENV: fire_standin_engine::REPORT_TO_OUTPUT,
                             "EXAMPLE_MODEL": "{model_dir}" },
                    "expect": { "exit": 0 } })
        )]),
    );
    recipe["params"]["model_dir"] = json!({ "type": "ref", "ref": "model_folder", "from": "plan" });
    recipe
}

/// The folder of the made-up build, as the release's catalog joins it.
fn folder_of_the_build(release: &Release) -> Vec<fire_types::CatalogFolderFile> {
    let catalog = fire_store::catalog(release.models(), release.artifacts());
    catalog
        .entry("model.example")
        .unwrap()
        .artifact(MODEL)
        .unwrap()
        .folder
        .clone()
}

/// What a plan lists for the made-up build: each file of its folder fetched once, the folder
/// laid out, then the recipe that hands it over.
fn folder_plan(release: &Release) -> Vec<Action> {
    let recipe = release
        .recipes()
        .iter()
        .map(|entry| fire_recipe::read(entry).unwrap())
        .next()
        .unwrap();
    let facts = machine();
    let folder = folder_of_the_build(release);
    let mut actions: Vec<Action> = folder
        .iter()
        .zip(1..)
        .map(|(file, n)| store_model("text", &file.artifact, release, &facts, n).unwrap())
        .collect();
    actions.push(
        store_model_folder(
            "text",
            &KbRef::from("model.example"),
            &KbRef::from(MODEL),
            &folder,
            release,
            4,
        )
        .unwrap(),
    );
    let selection = select(&recipe, release, &facts, &Capabilities::m3());
    let mut sources = Sources::of(&facts);
    sources.model = Some(ModelSource {
        id: KbRef::from("model.example"),
        artifact: KbRef::from(MODEL),
        parts: std::collections::BTreeMap::new(),
        folder: true,
    });
    actions.extend(
        resolve(&recipe, &selection, &sources, release, 5)
            .unwrap_or_else(|refused| panic!("{refused:?}"))
            .actions,
    );
    actions
}

/// A-F04-82: a model whose build states a folder is fetched file by file and laid out by one
/// action of its own; the program is handed the folder as one path — whole, after a literal and
/// in its environment — and finds each file under it; a second run records nothing; an undo
/// removes the folder and keeps every stored file, and one that removes models removes those
/// by their own records.
#[test]
fn a_build_that_is_a_folder_is_fetched_laid_out_handed_over_and_undone_without_its_files() {
    let (world, hosts) = (world(), Hosts::default());
    let release = folder_release(&[loading()], &[], true);
    let actions = folder_plan(&release);
    // Three fetches, the lay-out, then the recipe's three.
    assert_eq!(actions.len(), 7);
    let laying = &actions[3];
    assert_eq!(
        (laying.safety(), laying.undo(), laying.consent().len()),
        (fire_types::SafetyClass::S1, fire_types::UndoKind::Auto, 0)
    );
    let written = serde_json::to_value(laying).unwrap();
    assert_eq!(written["kind"], json!("store_model_folder"));
    assert_eq!(written["step"]["recipe"], json!("store/model_folder"));
    assert_eq!(
        (&written["model"], &written["artifact"]),
        (&json!("model.example"), &json!(MODEL))
    );
    // In the paths' order, each with its pin, its size and its digest — and no place on disk.
    assert_eq!(
        written["files"],
        json!([
            { "path": "settings.json", "artifact": SETTINGS,
              "bytes": settings().len(), "sha256": sha256_hex(&settings()) },
            { "path": "weights.bin", "artifact": MODEL,
              "bytes": model().len(), "sha256": sha256_hex(&model()) },
            { "path": "words/list.txt", "artifact": WORDS,
              "bytes": words().len(), "sha256": sha256_hex(&words()) }
        ])
    );
    let listed = fire_recipe::canonical(&actions);
    assert!(
        listed.contains(r#"{"stored_folder":"example.model"}"#),
        "{listed}"
    );
    assert!(!listed.contains("store/folders/"), "{listed}");

    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    // Each file was asked for once.
    let asked: Vec<String> = hosts.asked().into_iter().map(|(url, _)| url).collect();
    for url in [MODEL_URL, SETTINGS_URL, WORDS_URL] {
        assert_eq!(
            asked.iter().filter(|asked| *asked == url).count(),
            1,
            "{url}"
        );
    }

    // The folder is where the store says, with each file under its path and the pin's bytes.
    let root = world.folder.path();
    let catalog = fire_store::catalog(release.models(), release.artifacts());
    let build = catalog
        .entry("model.example")
        .unwrap()
        .artifact(MODEL)
        .unwrap();
    let place = fire_store::folder_of(&world.dir, build).expect("the folder is laid out");
    let id = fire_store::folder_id(&build.folder).unwrap();
    assert_eq!(place, format!("store/folders/{id}"));
    for (path, _, bytes) in folder_files() {
        assert_eq!(std::fs::read(root.join(&place).join(path)).unwrap(), bytes);
    }
    let results = lines(&run, JournalKind::Result);
    assert_eq!(results[3].outputs["path"], json!(place));
    assert_eq!(results[3].outputs["files"], json!(3));

    // The program was handed the folder as this machine's path, three ways, and found every
    // file under it: it ended as the step expects only because it did.
    let log = root.join(results[6].outputs["log"].as_str().unwrap());
    let said = std::fs::read_to_string(log).unwrap();
    let given = fire_standin_engine::report_in_output(&said).unwrap();
    let here = fire_state::RelPath::new(&place)
        .unwrap()
        .under(root)
        .to_string_lossy()
        .into_owned();
    assert_eq!(given.arguments[0], format!("--weights-dir={here}"));
    assert_eq!(
        given
            .arguments
            .iter()
            .filter(|argument| **argument == here)
            .count(),
        3,
        "{:?}",
        given.arguments
    );
    assert_eq!(given.environment.get("EXAMPLE_MODEL"), Some(&here));
    for (path, ..) in folder_files() {
        assert!(
            said.contains(&format!("{}{path}", fire_standin_engine::READ)),
            "{path}: {said}"
        );
    }

    // Its own record, and its own line of what the run owns.
    let undo_log = run.read_undo().unwrap().0;
    let record = undo_log
        .iter()
        .find(|record| matches!(record.action, UndoAction::RemoveModelFolder { .. }))
        .expect("the lay-out wrote its undo record");
    assert_eq!(
        record.action,
        UndoAction::RemoveModelFolder {
            artifact: KbRef::from(MODEL),
            folder: id.clone(),
        }
    );
    let owned = OwnershipManifest::new(&world.dir).read().unwrap().0;
    assert!(
        owned
            .iter()
            .any(|line| line.kind == OwnedKind::Dir && line.target == place)
    );

    // A second run on the same root finds the files and the folder in place: nothing recorded.
    let second = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &second, &actions, &hosts).go(),
        RunEnd::Done
    );
    assert_eq!(second.read_undo().unwrap().0, Vec::new());
    let again = lines(&second, JournalKind::Result);
    assert_eq!(again[3].outputs.get("already"), Some(&json!(true)));
    assert_eq!(again[3].outputs["path"], json!(place));

    // Undone, models kept: the folder and its reference are gone, and every stored file is
    // where it was, with its bytes.
    let report = undo(&world, &run, Models::Keep);
    assert_eq!(report.kept.len(), 3, "{report:?}");
    assert!(!root.join(&place).exists());
    assert!(
        !root.join("store/folders").exists(),
        "the empty folder went too"
    );
    assert!(!root.join(format!("store/refs/folders/{id}.json")).exists());
    assert_eq!(fire_store::folder_of(&world.dir, build), None);
    for (_, artifact, bytes) in folder_files() {
        let stored = fire_store::stored_path(&world.dir, &KbRef::from(artifact)).unwrap();
        assert_eq!(
            std::fs::read(root.join(stored)).unwrap(),
            bytes,
            "{artifact}"
        );
    }

    // Undone again with the models: each file goes by its own record.
    let report = undo(&world, &run, Models::Remove);
    assert!(report.is_complete(), "{report:?}");
    for (_, artifact, _) in folder_files() {
        assert_eq!(
            fire_store::stored_path(&world.dir, &KbRef::from(artifact)),
            None,
            "{artifact}"
        );
    }
}

/// A-F04-82: a folder somebody wrote into is refused before any record — it is neither laid
/// out over nor removed as if the action had made it — and a file of the build that is not in
/// the store leaves nothing in the folder's place; a build of one file has no folder for a
/// variant that uses the parameter.
#[test]
fn a_changed_folder_and_a_missing_file_leave_no_folder_and_one_file_has_none() {
    let (world, hosts) = (world(), Hosts::default());
    let release = folder_release(&[loading()], &[], true);
    let actions = folder_plan(&release);
    let root = world.folder.path();
    let folder = folder_of_the_build(&release);
    let id = fire_store::folder_id(&folder).unwrap();
    let place = format!("store/folders/{id}");

    // The lay-out alone, with one file of the build not fetched: nothing stands in its place.
    let run = new_run(&world.dir, &world.lock);
    let facts = machine();
    let only = vec![
        store_model("text", &KbRef::from(MODEL), &release, &facts, 1).unwrap(),
        store_model("text", &KbRef::from(SETTINGS), &release, &facts, 2).unwrap(),
        store_model_folder(
            "text",
            &KbRef::from("model.example"),
            &KbRef::from(MODEL),
            &folder,
            &release,
            3,
        )
        .unwrap(),
    ];
    assert_eq!(
        going(&world, &release, &run, &only, &hosts).go(),
        RunEnd::Failed {
            n: 3,
            code: ActionCode::ParamUnresolved
        }
    );
    assert!(!root.join(&place).exists());
    // The two files it did fetch are the run's; the lay-out's record was taken back.
    assert_eq!(standing(&run).unwrap().open.len(), 2);

    // The whole list: the folder is laid out.
    let whole = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &whole, &actions, &hosts).go(),
        RunEnd::Done
    );
    // Somebody makes one file of it longer. On a volume that links, the file is the stored
    // file under a second name, so the copy is replaced by one of this test's own.
    let changed = root.join(&place).join("settings.json");
    std::fs::remove_file(&changed)
        .or_else(|_| {
            let mut permissions = std::fs::metadata(&changed)?.permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            std::fs::set_permissions(&changed, permissions)?;
            std::fs::remove_file(&changed)
        })
        .unwrap();
    std::fs::write(&changed, b"{ \"window\": 8, \"more\": true }\n").unwrap();
    let third = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &third, &actions, &hosts).go(),
        RunEnd::Failed {
            n: 4,
            code: ActionCode::SizeMismatch
        }
    );
    // Refused before any record: the run owns nothing, and what is there was left as it is.
    assert_eq!(third.read_undo().unwrap().0, Vec::new());
    assert!(changed.is_file());

    // A build of one file: the same recipe is refused for the parameter it uses, by name.
    let plain = folder_release(&[loading()], &[], false);
    assert_eq!(folder_of_the_build(&plain), Vec::new());
    let recipe = plain
        .recipes()
        .iter()
        .map(|entry| fire_recipe::read(entry).unwrap())
        .next()
        .unwrap();
    let selection = select(&recipe, &plain, &facts, &Capabilities::m3());
    let mut sources = Sources::of(&facts);
    sources.model = Some(ModelSource {
        id: KbRef::from("model.example"),
        artifact: KbRef::from(MODEL),
        parts: std::collections::BTreeMap::new(),
        folder: false,
    });
    let refused = resolve(&recipe, &selection, &sources, &plain, 1).unwrap_err();
    assert_eq!(refused.code(), ActionCode::ParamUnresolved);
    assert!(
        refused
            .findings
            .iter()
            .any(|finding| finding.field == "params.model_dir"
                && finding.detail.contains("one file")),
        "{refused:?}"
    );
    // And the built-in has nothing to lay out of it.
    let refused = store_model_folder(
        "text",
        &KbRef::from("model.example"),
        &KbRef::from(MODEL),
        &[],
        &plain,
        1,
    )
    .unwrap_err();
    assert_eq!(refused.code, ActionCode::ParamUnresolved);
}

// ── py_env: a named program, a pinned interpreter (D-F04-173, D-F04-174, A-F04-84) ──

/// A tool's archive of two programs: the stand-in engine, which builds environments, and
/// another.
const TOOLS: &str = "example.tools";
const TOOLS_URL: &str = "https://example.org/files/tools.bin";
/// A self-contained interpreter's archive, and its interpreter inside it.
const INTERPRETER: &str = "example.interpreter";
const INTERPRETER_URL: &str = "https://example.org/files/interpreter.bin";
const INTERPRETER_BIN: &str = "python/python.exe";

fn tools_archive() -> Vec<u8> {
    static MADE: OnceLock<Vec<u8>> = OnceLock::new();
    MADE.get_or_init(|| {
        let program = std::fs::read(fire_standin_engine::binary()).unwrap();
        common::zip_stored(&[
            ("bin/other.exe", b"another program of the tool's"),
            (TOOL, &program),
            ("README.txt", b"read me"),
        ])
    })
    .clone()
}

fn interpreter_archive() -> Vec<u8> {
    common::zip_stored(&[
        (INTERPRETER_BIN, b"an interpreter, as its archive ships it"),
        ("python/lib/os.py", b"# a module of the interpreter's\n"),
    ])
}

/// The runtime article of the tool of two programs: its arguments, and the program it names.
fn tools_article(args: &Value, program: Option<&str>) -> Value {
    let mut py_env = json!({ "args": args });
    if let Some(program) = program {
        py_env["program"] = json!(program);
    }
    json!({
        "id": "runtime.example-tools", "type": "runtime", "path": "runtimes/example-tools/article.md",
        "meta": { "id": "runtime.example-tools", "type": "runtime", "title": "Example tools",
                  "pin": { "tool": TOOLS, "pinned": "2026-11-21" }, "py_env": py_env },
        "brief_tokens": 0, "sections": []
    })
}

/// Fetch and unpack the tool of two programs, fetch the interpreter when `pinned`, and build
/// the environment on it.
fn tools_recipe(pinned: Option<&str>) -> Value {
    let mut steps = vec![
        json!({ "id": "get", "kind": "fetch", "artifact": TOOLS }),
        json!({ "id": "unpack", "kind": "unpack", "artifact": TOOLS, "dest": "{engine_dir}" }),
    ];
    let mut py_env = json!({
        "id": "env", "kind": "py_env", "env": "example", "python": "3.12",
        "lock": LOCK, "tool": TOOLS
    });
    if let Some(bin) = pinned {
        steps.push(json!({ "id": "get-python", "kind": "fetch", "artifact": INTERPRETER }));
        py_env["interpreter"] = json!(INTERPRETER);
        py_env["interpreter_bin"] = json!(bin);
    }
    steps.push(py_env);
    recipe("install", json!(steps), json!([]))
}

/// A release of `recipe`, the tool of two programs and the interpreter's archive, the lock in
/// its bundle and `article` among the articles.
fn tools_release(recipe: &Value, article: Value) -> Arc<Release> {
    let mut files = release_files(std::slice::from_ref(recipe), false, &[]);
    let path = IndexName::Artifacts.bundle_path();
    let mut artifacts: Value = serde_json::from_slice(&files[&path]).unwrap();
    let items = artifacts["items"].as_array_mut().unwrap();
    items.push(pin(
        TOOLS,
        "engine-archive",
        TOOLS_URL,
        &tools_archive(),
        Some("zip"),
    ));
    items.push(pin(
        INTERPRETER,
        "runtime-archive",
        INTERPRETER_URL,
        &interpreter_archive(),
        Some("zip"),
    ));
    items.push(json!({
        "group": "locks", "bundle_path": LOCK_FILE,
        "pin": { "id": LOCK, "kind": "python-lock", "bytes": lock_bytes().len(),
                 "sha256": sha256_hex(&lock_bytes()), "licence": "MIT",
                 "supply_chain": "hashed-archive", "kb_file": "locks/example.lock" }
    }));
    files.insert(path, serde_json::to_vec(&artifacts).unwrap());
    files.insert(LOCK_FILE.to_owned(), lock_bytes());
    let path = IndexName::Articles.bundle_path();
    let mut articles: Value = serde_json::from_slice(&files[&path]).unwrap();
    articles["items"].as_array_mut().unwrap().push(article);
    files.insert(path, serde_json::to_vec(&articles).unwrap());
    load_release(&files)
}

/// A-F04-84 (D-F04-173, D-F04-174): a tool whose folder holds two programs is started by the
/// one its article names; the environment is built on the pinned interpreter's archive, which
/// the tool is handed as `{interpreter}`; that interpreter is the folder's one program, and its
/// record names the archive; a second run finds it in place.
#[test]
fn an_environment_is_built_by_the_named_program_on_the_pinned_interpreter() {
    use fire_standin_engine::READ;

    let release = tools_release(
        &tools_recipe(Some(INTERPRETER_BIN)),
        tools_article(
            &build_args(&["--read", "interpreter", "{interpreter}"]),
            Some(TOOL),
        ),
    );
    let actions = env_actions(&release).unwrap_or_else(|refused| panic!("{refused:?}"));
    assert_eq!(actions.len(), 4);
    let ActionBody::PyEnv {
        args,
        program,
        interpreter,
        interpreter_bin,
        ..
    } = actions[3].body()
    else {
        panic!("{:?}", actions[3].body());
    };
    assert_eq!(program.as_deref(), Some(TOOL));
    assert_eq!(
        interpreter.as_ref().map(|pin| pin.id.as_str()),
        Some(INTERPRETER)
    );
    assert_eq!(interpreter_bin.as_deref(), Some(INTERPRETER_BIN));
    assert_eq!(args.last(), Some(&PyEnvArg::Interpreter));

    let (world, hosts) = (world(), Hosts::default());
    let root = world.folder.path();
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    // The archive's interpreter and its module are the environment's, beside what the tool
    // installed.
    let env = root.join(ENV);
    assert_eq!(
        std::fs::read(env.join(INTERPRETER_BIN)).unwrap(),
        b"an interpreter, as its archive ships it"
    );
    assert!(env.join("python/lib/os.py").is_file());
    assert_eq!(
        std::fs::read(env.join("lib/lock.txt")).unwrap(),
        lock_bytes()
    );
    // The program the article named is the one that ran, and it was handed the interpreter.
    let results = lines(&run, JournalKind::Result);
    let built = &results[3].outputs;
    assert_eq!(built["interpreter"], json!(INTERPRETER_BIN));
    let log = std::fs::read_to_string(root.join(built["log"].as_str().unwrap())).unwrap();
    assert!(log.contains(&format!("{READ}interpreter")), "{log}");
    let record: EnvRecord =
        serde_json::from_slice(&std::fs::read(env.join(".fire-env.json")).unwrap()).unwrap();
    let standin = std::fs::read(fire_standin_engine::binary()).unwrap();
    assert_eq!(record.tool_sha256.as_str(), sha256_hex(&standin));
    assert_eq!(
        (
            record.interpreter.as_ref().map(KbRef::as_str),
            record
                .interpreter_sha256
                .as_ref()
                .map(|sha| sha.as_str().to_owned())
        ),
        (Some(INTERPRETER), Some(sha256_hex(&interpreter_archive())))
    );
    // The interpreter is the folder's one program: what a start checks.
    let manifest: fire_types::action::UnpackManifest =
        serde_json::from_slice(&std::fs::read(env.join(".fire-manifest.json")).unwrap()).unwrap();
    let programs: Vec<&str> = manifest
        .files
        .iter()
        .filter(|file| file.executable)
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!(programs, [INTERPRETER_BIN]);
    no_scratch_is_left(&world);

    // In place on a second run: nothing recorded.
    let second = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &second, &actions, &hosts).go(),
        RunEnd::Done
    );
    assert_eq!(second.read_undo().unwrap().0, Vec::new());
    assert_eq!(
        lines(&second, JournalKind::Result)[3]
            .outputs
            .get("already"),
        Some(&json!(true))
    );
}

/// A-F04-84: what is refused. A program the article names that the tool's folder does not mark,
/// and two programs with none named, start nothing (`PATH_REFUSED`); an interpreter the archive
/// does not hold is `ASSERT_FAILED` and leaves nothing; `{interpreter}` without an interpreter,
/// and an interpreter no earlier step fetches, are passed over at selection.
#[test]
fn a_program_or_an_interpreter_that_is_not_there_builds_nothing() {
    let args = build_args(&["--read", "interpreter", "{interpreter}"]);
    for (program, bin, code) in [
        (
            Some("bin/missing.exe"),
            INTERPRETER_BIN,
            ActionCode::PathRefused,
        ),
        (None, INTERPRETER_BIN, ActionCode::PathRefused),
        (Some(TOOL), "python/missing.exe", ActionCode::AssertFailed),
    ] {
        let release = tools_release(&tools_recipe(Some(bin)), tools_article(&args, program));
        let actions = env_actions(&release).unwrap_or_else(|refused| panic!("{refused:?}"));
        let (world, hosts) = (world(), Hosts::default());
        let run = new_run(&world.dir, &world.lock);
        assert_eq!(
            going(&world, &release, &run, &actions, &hosts).go(),
            RunEnd::Failed { n: 4, code },
            "{program:?} {bin}"
        );
        assert!(!world.folder.path().join(ENV).exists(), "{program:?} {bin}");
        no_scratch_is_left(&world);
    }

    // `{interpreter}` handed to a tool whose step pins none.
    let release = tools_release(&tools_recipe(None), tools_article(&args, Some(TOOL)));
    assert!(env_actions(&release).is_err());
    // An interpreter no earlier step fetches.
    let mut recipe = tools_recipe(Some(INTERPRETER_BIN));
    recipe["variants"][0]["steps"]
        .as_array_mut()
        .unwrap()
        .retain(|step| step["id"] != "get-python");
    let release = tools_release(&recipe, tools_article(&args, Some(TOOL)));
    let (recipe, facts) = (only_recipe(&release), planned_machine());
    let selection = select(&recipe, &release, &facts, &m4());
    assert!(
        selection
            .reasons()
            .iter()
            .any(|reason| reason.detail.contains("is not fetched by an earlier step")),
        "{:?}",
        selection.reasons()
    );
}

// ── a new engine's serve on the stand-in path (A-F04-86) ───────────────────────────────

/// An engine's build as its publisher ships it: one folder at the top, named for its version
/// and its platform, with the server under it — the stand-in engine standing for it.
const ENGINE_BUILD: &str = "example.engine-build";
const ENGINE_BUILD_URL: &str = "https://example.org/files/engine-build.bin";
const SERVER_BIN: &str = "bin/server.exe";
/// The definition the proof registers.
const FOLDER_SERVER: &str = "example-folder-server";

fn engine_build() -> Vec<u8> {
    static MADE: OnceLock<Vec<u8>> = OnceLock::new();
    MADE.get_or_init(|| {
        let program = std::fs::read(fire_standin_engine::binary()).unwrap();
        let file = tar::EntryType::Regular;
        tar_gz(&[
            (
                "example-engine-1.2.3-x64/",
                b"",
                0o755,
                tar::EntryType::Directory,
            ),
            (
                "example-engine-1.2.3-x64/bin/",
                b"",
                0o755,
                tar::EntryType::Directory,
            ),
            (
                "example-engine-1.2.3-x64/bin/server.exe",
                &program,
                0o755,
                file,
            ),
            (
                "example-engine-1.2.3-x64/LICENSE",
                b"a licence",
                0o644,
                file,
            ),
        ])
    })
    .clone()
}

/// The engine's server as a definition in the shape the new engines' will have: its address
/// and port as one value, its model as one folder, under which it loads each file before it
/// listens, and its own credential.
fn folder_service() -> Value {
    let mut args = vec![json!({ "prefix": "--listen-on=127.0.0.1:", "ref": "{port}" })];
    for (path, ..) in folder_files() {
        args.extend([json!("--load-file"), json!(path), json!("{model_dir}")]);
    }
    // What the plan's memory rests on reaches the engine, as a serve recipe must hand it
    // (D-F04-15).
    args.extend([
        json!("--context"),
        json!("{context}"),
        json!("--sequences"),
        json!("{sequences}"),
        json!("--lifetime-s"),
        json!("120"),
    ]);
    json!({
        "engine": "engine.example",
        "service": {
            "id": FOLDER_SERVER,
            "lifecycle": "managed",
            "exec": {
                "bin": format!("{{engine_dir}}/{SERVER_BIN}"),
                "args": args,
                "env": { fire_standin_engine::KEY_ENV: "{upstream_key}" }
            },
            "ready": [{ "http": { "method": "GET", "path": fire_standin_engine::READY_ROUTE },
                        "expect": { "status": 200 }, "timeout_s": 20 }],
            "proof": [{ "http": { "method": "POST", "path": fire_standin_engine::COMPLETE_ROUTE,
                                  "body_ref": TURN },
                        "expect": { "status": 200, "json": { "path": "text", "non_empty": true } },
                        "timeout_s": 3 }],
            "stop": { "signal": "term", "grace_s": 2 },
            "restart": { "policy": "on-failure", "max_in_10_min": 3 },
            "memory_claim": "none",
            "hardening": { "self_update": "off" },
            "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "bearer" }
        }
    })
}

/// The engine's install and serve, as one recipe: its build unpacked without its top folder,
/// registered with the model's folder and started; then asked, as its `verify` would.
fn folder_serving() -> Value {
    let ask = |id: &str, method: &str, path: &str, body: bool, expect: Value| {
        let mut request = json!({ "method": method, "path": path });
        if body {
            request["body_ref"] = json!(TURN);
        }
        json!({ "id": id, "kind": "http_check", "service": FOLDER_SERVER, "request": request,
                "expect": expect })
    };
    let mut recipe = recipe(
        "serve",
        json!([
            { "id": "get", "kind": "fetch", "artifact": ENGINE_BUILD },
            { "id": "unpack", "kind": "unpack", "artifact": ENGINE_BUILD, "dest": "{engine_dir}",
              "drop_top_folder": true },
            { "id": "register", "kind": "service", "op": "register", "service": FOLDER_SERVER },
            { "id": "start", "kind": "service", "op": "start", "service": FOLDER_SERVER }
        ]),
        json!([
            ask(
                "ready",
                "GET",
                fire_standin_engine::READY_ROUTE,
                false,
                json!({ "status": 200, "json": { "path": "ready", "eq": true } })
            ),
            ask(
                "generates",
                "POST",
                fire_standin_engine::COMPLETE_ROUTE,
                true,
                json!({ "status": 200, "json": { "path": "tokens[0]", "eq": "one" } })
            ),
        ]),
    );
    recipe["params"]["model_dir"] = json!({ "type": "ref", "ref": "model_folder", "from": "plan" });
    recipe["params"]["context"] = json!({ "type": "int", "range": { "min": 1, "max": 1_048_576 },
                                          "from": "plan", "fact": "plan.context" });
    recipe["params"]["sequences"] = json!({ "type": "int", "range": { "min": 1, "max": 256 },
                                            "from": "plan", "fact": "plan.sequences" });
    recipe
}

/// What a plan lists for the proof: the model's files and its folder, then the engine's
/// recipe resolved for the text slot, with what the plan's memory rests on.
fn serving_folder_plan(release: &Release) -> Vec<Action> {
    let facts = planned_machine();
    let folder = folder_of_the_build(release);
    let mut actions: Vec<Action> = folder
        .iter()
        .zip(1..)
        .map(|(file, n)| store_model("text", &file.artifact, release, &facts, n).unwrap())
        .collect();
    actions.push(
        store_model_folder(
            "text",
            &KbRef::from("model.example"),
            &KbRef::from(MODEL),
            &folder,
            release,
            4,
        )
        .unwrap(),
    );
    let recipe = only_recipe(release);
    let selection = select(&recipe, release, &facts, &Capabilities::m3());
    let mut sources = Sources::of(&facts);
    sources.slot = Some("text");
    sources.model = Some(ModelSource {
        id: KbRef::from("model.example"),
        artifact: KbRef::from(MODEL),
        parts: std::collections::BTreeMap::new(),
        folder: true,
    });
    sources.serve = Some(common::serve_of(&facts));
    actions.extend(
        resolve(&recipe, &selection, &sources, release, 5)
            .unwrap_or_else(|refused| panic!("{refused:?}"))
            .actions,
    );
    actions
}

/// A-F04-86: one new engine's serve, in the shape its recipe will have, end to end on the stand-in
/// path — its build unpacked with its top folder dropped, a model that is a folder of several files
/// fetched file by file and laid out, the server registered with the folder as an argument and its
/// address and port as one prefixed value, ready once it loaded every file of the folder, answering
/// through the run's checks, and undone: the engine, its instance and the folder gone, the model's
/// files kept until an undo that removes models takes them too.
#[test]
fn a_new_engines_serve_runs_end_to_end_on_the_stand_in_path_and_is_undone() {
    let release = folder_release(&[folder_serving()], &[folder_service()], true);
    let actions = serving_folder_plan(&release);
    // Three fetches of the model's files, its folder, then the engine's four and its two
    // checks.
    assert_eq!(actions.len(), 10);
    let registered = actions
        .iter()
        .find_map(|action| match action.body() {
            ActionBody::Service {
                spec: Some(spec), ..
            } => Some(spec.exec.args.clone()),
            _ => None,
        })
        .unwrap();
    // The record names the port after its address, and the folder by its build: no path of
    // this machine is in the plan.
    assert_eq!(
        serde_json::to_value(&registered[0]).unwrap(),
        json!({ "prefix": "--listen-on=127.0.0.1:", "then": { "late": "{port}" } })
    );
    assert!(registered.contains(&ResolvedValue::StoredFolder {
        stored_folder: KbRef::from(MODEL)
    }));

    let (world, hosts) = (world(), Hosts::default());
    let root = world.folder.path();
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    let results = lines(&run, JournalKind::Result);
    assert_eq!(results.len(), 10);
    assert!(
        results
            .iter()
            .all(|line| line.result == Some(StepResult::Ok)),
        "{results:?}"
    );
    // The build's top folder was dropped: the server is where the definition says.
    let engine = root.join("engines/example");
    let builds: Vec<_> = std::fs::read_dir(&engine)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .collect();
    assert_eq!(builds.len(), 1, "{builds:?}");
    assert!(builds[0].join(SERVER_BIN).is_file());
    assert!(builds[0].join("LICENSE").is_file());
    // The engine was handed the folder and found each file under it, and the checks of its
    // answers held: it served the model it loaded.
    let id = results[6].outputs["service_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert_eq!(results[7].outputs["proven"], json!(true));
    for check in &results[8..] {
        assert_eq!(check.outputs["status"], json!(200));
    }
    let said =
        std::fs::read_to_string(root.join(format!("services/{id}/logs/engine.log"))).unwrap();
    for (path, ..) in folder_files() {
        assert!(
            said.contains(&format!("{}{path}", fire_standin_engine::READ)),
            "{path}: {said}"
        );
    }

    // Undone, models kept: the engine's folder, its instance and the model's folder are gone;
    // the model's three files stay.
    let report = undo(&world, &run, Models::Keep);
    assert_eq!(report.kept.len(), 3, "{report:?}");
    assert!(!engine.exists());
    assert!(!root.join(format!("services/{id}")).exists());
    assert!(!root.join("store/folders").exists());
    for (_, artifact, _) in folder_files() {
        assert!(
            fire_store::stored_path(&world.dir, &KbRef::from(artifact)).is_some(),
            "{artifact}"
        );
    }
    // And with the models: nothing of the run is left in the store.
    let report = undo(&world, &run, Models::Remove);
    assert!(report.is_complete(), "{report:?}");
    for (_, artifact, _) in folder_files() {
        assert_eq!(
            fire_store::stored_path(&world.dir, &KbRef::from(artifact)),
            None
        );
    }
}

// ── link (D-F04-130, A-F04-54) ───────────────────────────────────────────────

/// A made-up recipe of one `link` step: the model's stored file, into `models/linked/`.
fn linking() -> Value {
    let mut recipe = recipe(
        "adopt",
        json!([{ "id": "link", "kind": "link", "source": "{model_file}", "into": "{link_path}" }]),
        json!([]),
    );
    recipe["params"]["model_file"] = json!({ "type": "ref", "ref": "model", "from": "plan" });
    recipe["params"]["link_path"] = json!({ "type": "ref", "ref": "fire_path",
                                            "default": "models/linked/model.bin", "from": "plan" });
    recipe
}

/// The link recipe as Fire reads it, from an index entry that states its class, S2.
fn typed_link() -> fire_types::recipe::Recipe {
    let entry: fire_types::kb::RecipeEntry =
        serde_json::from_value(example::entry(&linking(), "S2")).unwrap();
    fire_recipe::read(&entry).unwrap()
}

/// The model, then the link to its stored file.
fn link_plan(release: &Release) -> Vec<Action> {
    let recipe = typed_link();
    let facts = machine();
    let selection = select(
        &recipe,
        release,
        &facts,
        &Capabilities::m4("windows", false).with_max_class(fire_types::SafetyClass::S2),
    );
    let mut sources = Sources::of(&facts);
    sources.model = Some(ModelSource {
        id: KbRef::from("model.example"),
        artifact: KbRef::from(MODEL),
        parts: std::collections::BTreeMap::new(),
        folder: false,
    });
    let mut actions =
        vec![store_model("text", &KbRef::from(MODEL), release, &machine(), 1).unwrap()];
    actions.extend(
        resolve(&recipe, &selection, &sources, release, 2)
            .unwrap_or_else(|refused| panic!("{refused:?}"))
            .actions,
    );
    actions
}

#[test]
fn a_link_names_the_stored_model_is_found_in_place_and_is_undone_without_its_file() {
    let (world, hosts) = (world(), Hosts::default());
    let release = release_with(&[install(), linking()], false, &[]);
    let actions = link_plan(&release);
    assert_eq!(actions.len(), 2);
    assert_eq!(
        serde_json::to_value(actions[1].body()).unwrap(),
        json!({ "kind": "link", "model": MODEL, "into": "models/linked/model.bin" })
    );
    assert_eq!(actions[1].safety(), fire_types::SafetyClass::S2);

    let mut grants = approved();
    grants.max_class = fire_types::SafetyClass::S2;
    let run = new_run(&world.dir, &world.lock);
    let mut go = going(&world, &release, &run, &actions, &hosts);
    go.grants = grants.clone();
    assert_eq!(go.go(), RunEnd::Done);

    let root = world.folder.path();
    let link = root.join("models/linked/model.bin");
    assert_eq!(std::fs::read(&link).unwrap(), model());
    let stored = fire_store::stored_path(&world.dir, &KbRef::from(MODEL)).unwrap();
    if cfg!(unix) {
        assert!(
            std::fs::symlink_metadata(&link)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }
    let undo_log = run.read_undo().unwrap().0;
    assert!(matches!(
        &undo_log[1].action,
        UndoAction::RemoveLink { path, artifact: Some(artifact) }
            if path == "models/linked/model.bin" && artifact.as_str() == MODEL
    ));
    let owned = OwnershipManifest::new(&world.dir).read().unwrap().0;
    assert!(
        owned
            .iter()
            .any(|line| line.kind == OwnedKind::Link && line.target == "models/linked/model.bin")
    );

    // A second run on the same root finds it in place and records nothing.
    let second = new_run(&world.dir, &world.lock);
    let mut go = going(&world, &release, &second, &actions, &hosts);
    go.grants = grants;
    assert_eq!(go.go(), RunEnd::Done);
    assert_eq!(second.read_undo().unwrap().0, Vec::new());
    let results = lines(&second, JournalKind::Result);
    assert_eq!(results[1].outputs.get("already"), Some(&json!(true)));

    // Undone, models kept: the link is gone, and the model's stored file is as it was.
    let report = undo(&world, &run, Models::Keep);
    assert!(report.is_complete());
    assert!(std::fs::symlink_metadata(&link).is_err());
    assert_eq!(std::fs::read(root.join(&stored)).unwrap(), model());
}

#[test]
fn a_file_that_is_not_the_link_is_left_by_the_undo() {
    let (world, hosts) = (world(), Hosts::default());
    let release = release_with(&[install(), linking()], false, &[]);
    let actions = link_plan(&release);
    let mut grants = approved();
    grants.max_class = fire_types::SafetyClass::S2;
    let run = new_run(&world.dir, &world.lock);
    let mut go = going(&world, &release, &run, &actions, &hosts);
    go.grants = grants;
    assert_eq!(go.go(), RunEnd::Done);

    // Something else now stands where the link was: the undo refuses it and leaves it.
    let link = world.folder.path().join("models/linked/model.bin");
    std::fs::remove_file(&link).unwrap();
    std::fs::write(&link, b"somebody's own file").unwrap();
    let report = undo(&world, &run, Models::Keep);
    assert!(!report.is_complete());
    assert_eq!(std::fs::read(&link).unwrap(), b"somebody's own file");
}

/// Spec F04 A-F04-71 (D-F04-152): a check sends a form with an artifact the release ships, and
/// one compares an answer that is not JSON by its media type and its least length; the variant
/// is selected and carried out.
#[test]
fn a_check_sends_a_form_and_compares_an_answer_that_is_not_json() {
    let form = json!({
        "id": "form", "kind": "http_check", "service": SERVER,
        "request": { "method": "POST", "path": fire_standin_engine::FORM_ROUTE,
                     "multipart": { "file": { "artifact": SHIPPED }, "response_format": "json" } },
        "expect": { "status": 200, "json": { "path": "parts.file", "eq": 2048 } }
    });
    let audio = |least: usize| {
        json!({
            "id": format!("audio-{least}"), "kind": "http_check", "service": SERVER,
            "request": { "method": "POST", "path": fire_standin_engine::AUDIO_ROUTE },
            "expect": { "status": 200,
                        "body": { "content_type": "audio/wav", "min_bytes": least } }
        })
    };
    let release = serving_release(
        &[],
        20,
        json!([form, audio(fire_standin_engine::AUDIO_BYTES)]),
    );
    let entry = release
        .artifact(SHIPPED)
        .expect("the release pins the shipped file");
    assert_eq!(
        entry.bundle_path.as_deref(),
        Some(SHIPPED_FILE),
        "{entry:?}"
    );
    assert!(
        release.file(SHIPPED_FILE).is_some(),
        "the bundle holds the shipped file"
    );
    let actions = service_plan(&release, 1);
    assert_eq!(actions.len(), 6);
    let (first, hosts) = (world(), Hosts::default());
    let run = new_run(&first.dir, &first.lock);
    let go = going(&first, &release, &run, &actions, &hosts);
    assert_eq!(go.go(), RunEnd::Done);
    let results = lines(&run, JournalKind::Result);
    assert!(
        results
            .iter()
            .all(|line| line.result == Some(StepResult::Ok)),
        "{results:?}"
    );

    // One byte more than the engine answers with: the check fails, and says what came.
    let release = serving_release(
        &[],
        20,
        json!([audio(fire_standin_engine::AUDIO_BYTES + 1)]),
    );
    let actions = service_plan(&release, 1);
    let (again, hosts) = (world(), Hosts::default());
    let run = new_run(&again.dir, &again.lock);
    let go = going(&again, &release, &run, &actions, &hosts);
    assert_ne!(go.go(), RunEnd::Done);
    let failed = lines(&run, JournalKind::Result)
        .into_iter()
        .find(|line| line.result != Some(StepResult::Ok))
        .unwrap();
    let said = serde_json::to_string(&failed).unwrap();
    assert!(said.contains("CHECK_FAILED"), "{said}");
    assert!(said.contains("audio/wav"), "{said}");
}

/// Spec F04 A-F04-77 (D-F04-167): a check's form sends the text of a file of the release as a
/// plain field, byte for byte — braces, quotes and a line break as they are, nothing substituted
/// — beside an artifact sent as a file; a file that is not text by the time the check asks is
/// the release's error.
#[test]
fn a_check_sends_the_text_of_a_file_of_the_release_as_a_plain_field() {
    let check = |id: &str, expect: Value| {
        json!({
            "id": id, "kind": "http_check", "service": SERVER,
            "request": { "method": "POST", "path": fire_standin_engine::FORM_ROUTE,
                         "multipart": { "image": { "artifact": SHIPPED },
                                        "prompt": { "text_ref": example::PROMPT_FILE } } },
            "expect": { "status": 200, "json": expect }
        })
    };
    let checks = json!([
        // The engine says how long each part was, and what each plain field held: the whole
        // text, of the file's length, is what arrived. The artifact came as a file, not a field.
        check(
            "length",
            json!({ "path": "parts.prompt", "eq": example::PROMPT.len() })
        ),
        check(
            "text",
            json!({ "path": "fields.prompt", "contains_any": [example::PROMPT] })
        ),
        check("file", json!({ "path": "parts.image", "eq": 2048 })),
    ]);
    let release = serving_release(&[], 20, checks.clone());
    let actions = service_plan(&release, 1);
    let (first, hosts) = (world(), Hosts::default());
    let run = new_run(&first.dir, &first.lock);
    assert_eq!(
        going(&first, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    let results = lines(&run, JournalKind::Result);
    assert!(
        results
            .iter()
            .all(|line| line.result == Some(StepResult::Ok)),
        "{results:?}"
    );

    // The same plan, asked with a release whose file is not text: the check is refused as the
    // release's error, and nothing of the file is repeated.
    let mut files = release_files(&[serving_recipe(checks)], true, &[example_service(&[], 20)]);
    files.insert(example::PROMPT_FILE.to_owned(), example::NOT_TEXT.to_vec());
    let changed = load_release(&files);
    let (again, hosts) = (world(), Hosts::default());
    let run = new_run(&again.dir, &again.lock);
    assert_ne!(
        going(&again, &changed, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    let failed = lines(&run, JournalKind::Result)
        .into_iter()
        .find(|line| line.result != Some(StepResult::Ok))
        .unwrap();
    let said = serde_json::to_string(&failed).unwrap();
    assert!(said.contains("RECIPE_INVALID"), "{said}");
    assert!(said.contains("not UTF-8 text"), "{said}");
}

// ── a model's parts (the knowledge base's R-K07-4, R-K07-11) ────────────────

const SPEECH: &str = "example-speech";

/// A recipe that declares a speech model's codec beside the rest, and registers `service`: the
/// text server, which never reads the codec, or the speech server, which does.
fn codec_recipe(service: &str) -> Value {
    let mut serve = recipe(
        "install",
        json!([
            { "id": "get", "kind": "fetch", "artifact": PROGRAM },
            { "id": "unpack", "kind": "unpack", "artifact": PROGRAM, "dest": "{engine_dir}" },
            { "id": "register", "kind": "service", "op": "register", "service": service }
        ]),
        json!([]),
    );
    serve["params"]["codec_path"] = json!({
        "type": "ref", "ref": "model_part", "part": "mmproj", "from": "plan",
        "describe": "The stored codec file of the planned speech model."
    });
    serve
}

/// The speech server: the text server with the codec among its arguments.
fn speech_service() -> Value {
    let mut speech = example_service(&[], 5);
    speech["service"]["id"] = json!(SPEECH);
    speech["service"]["exec"]["args"]
        .as_array_mut()
        .unwrap()
        .extend([json!("--mmproj"), json!("{codec_path}")]);
    speech
}

/// The actions of the one recipe of `release` for a model with these parts.
fn resolved_with_parts(
    release: &Release,
    parts: &[(&str, &str)],
) -> Result<Vec<Action>, fire_recipe::Refused> {
    let recipe = release
        .recipes()
        .iter()
        .map(|entry| fire_recipe::read(entry).unwrap())
        .next()
        .unwrap();
    let facts = planned_machine();
    let selection = select(&recipe, release, &facts, &Capabilities::m3());
    let mut sources = Sources::of(&facts);
    sources.slot = Some("tts");
    sources.model = Some(ModelSource {
        id: KbRef::from("model.example"),
        artifact: KbRef::from(MODEL),
        parts: parts
            .iter()
            .map(|(role, artifact)| ((*role).to_owned(), KbRef::from(*artifact)))
            .collect(),
        folder: false,
    });
    sources.serve = Some(common::serve_of(&facts));
    resolve(&recipe, &selection, &sources, release, 1).map(|resolved| resolved.actions)
}

#[test]
fn a_models_part_is_resolved_only_where_a_step_or_its_service_uses_it() {
    // R-K07-11: the text server never reads the codec, so a model without one is served as if
    // the recipe did not declare it — byte for byte the actions of the same recipe without it.
    let declared = release_with(
        &[codec_recipe(SERVER)],
        true,
        &[example_service(&[], 5), speech_service()],
    );
    let mut without = codec_recipe(SERVER);
    without["params"]
        .as_object_mut()
        .unwrap()
        .remove("codec_path");
    let plain = release_with(
        &[without],
        true,
        &[example_service(&[], 5), speech_service()],
    );
    let text = resolved_with_parts(&declared, &[]).unwrap_or_else(|refused| panic!("{refused:?}"));
    assert_eq!(
        text,
        resolved_with_parts(&plain, &[]).unwrap_or_else(|refused| panic!("{refused:?}"))
    );

    // The speech server reads it: a model without the part is refused, naming the role…
    let speech = release_with(
        &[codec_recipe(SPEECH)],
        true,
        &[example_service(&[], 5), speech_service()],
    );
    let refused = resolved_with_parts(&speech, &[]).unwrap_err();
    let finding = refused.findings.first().unwrap();
    assert_eq!(finding.code, ActionCode::ParamUnresolved, "{refused:?}");
    assert!(finding.detail.contains("mmproj"), "{}", finding.detail);

    // …and a model with it hands the stored file of the part to the service: here the one
    // model pin the made-up release has, standing for the codec's.
    let actions = resolved_with_parts(&speech, &[("mmproj", MODEL)])
        .unwrap_or_else(|refused| panic!("{refused:?}"));
    let written = serde_json::to_string(&actions).unwrap();
    assert!(written.contains(MODEL), "{written}");
}

// ── a Python environment, and its interpreter as an engine ─────────────────────────────

/// The lock's pin, where the bundle ships it, and its bytes.
const LOCK: &str = "lock.example";
const LOCK_FILE: &str = "files/locks/example.lock";
fn lock_bytes() -> Vec<u8> {
    b"example-package==1.0 --hash=sha256:0123\n".to_vec()
}

/// Where the made-up environment is built.
const ENV: &str = "envs/example";

/// The stand-in engine asked to build an environment, as the made-up tool's article says it
/// is: `--build-env` and the four placeholders, then `more`.
fn build_args(more: &[&str]) -> Value {
    let mut args = vec![
        json!("--build-env"),
        json!("{python}"),
        json!("{dest}"),
        json!("{lock}"),
        json!("{cache}"),
    ];
    args.extend(more.iter().map(|more| json!(more)));
    json!(args)
}

/// The runtime article of the made-up tool, the made-up program: `py_env.args` when given.
fn tool_article(args: Option<Value>) -> Value {
    let mut meta = json!({
        "id": "runtime.example-tool", "type": "runtime", "title": "Example tool",
        "pin": { "tool": PROGRAM, "pinned": "2026-11-14" }
    });
    if let Some(args) = args {
        meta["py_env"] = json!({ "args": args });
    }
    json!({
        "id": "runtime.example-tool", "type": "runtime", "path": "runtimes/example-tool/article.md",
        "meta": meta, "brief_tokens": 0, "sections": []
    })
}

fn py_env_step(more: Value) -> Value {
    let mut step = json!({
        "id": "env", "kind": "py_env", "env": "example", "python": "3.12",
        "lock": LOCK, "tool": PROGRAM
    });
    for (name, value) in more.as_object().unwrap() {
        step[name] = value.clone();
    }
    step
}

/// Fetch the made-up tool, unpack it (when `unpack`), build the environment; then `more`.
fn env_recipe(unpack: bool, py_env: Value, more: &[Value]) -> Value {
    let mut steps = vec![json!({ "id": "get", "kind": "fetch", "artifact": PROGRAM })];
    if unpack {
        steps.push(
            json!({ "id": "unpack", "kind": "unpack", "artifact": PROGRAM,
                           "dest": "{engine_dir}" }),
        );
    }
    steps.push(py_env);
    steps.extend(more.iter().cloned());
    recipe("install", json!(steps), json!([]))
}

/// A release with `recipe`, the made-up program as the tool, `article` among the articles, the
/// lock shipped in the bundle — or a download, when `shipped` is false — and `services`.
fn env_release(
    recipe: &Value,
    article: Option<Value>,
    shipped: bool,
    services: &[Value],
) -> Arc<Release> {
    let mut files = release_files(std::slice::from_ref(recipe), true, services);
    let path = IndexName::Artifacts.bundle_path();
    let mut artifacts: Value = serde_json::from_slice(&files[&path]).unwrap();
    let mut lock = json!({
        "id": LOCK, "kind": "python-lock", "bytes": lock_bytes().len(),
        "sha256": sha256_hex(&lock_bytes()), "licence": "MIT", "supply_chain": "hashed-archive"
    });
    let entry = if shipped {
        lock["kb_file"] = json!("locks/example.lock");
        json!({ "group": "locks", "pin": lock, "bundle_path": LOCK_FILE })
    } else {
        lock["urls"] = json!(["https://example.org/files/example.lock"]);
        lock["restricted"] = json!("none");
        lock["requires_acceptance"] = json!(false);
        lock["gated"] = json!(false);
        json!({ "group": "locks", "pin": lock, "bundle_path": null })
    };
    artifacts["items"].as_array_mut().unwrap().push(entry);
    files.insert(path, serde_json::to_vec(&artifacts).unwrap());
    files.insert(LOCK_FILE.to_owned(), lock_bytes());
    if let Some(article) = article {
        let path = IndexName::Articles.bundle_path();
        let mut articles: Value = serde_json::from_slice(&files[&path]).unwrap();
        articles["items"].as_array_mut().unwrap().push(article);
        files.insert(path, serde_json::to_vec(&articles).unwrap());
    }
    load_release(&files)
}

/// The one recipe of `release`, read.
fn only_recipe(release: &Release) -> Recipe {
    release
        .recipes()
        .iter()
        .map(|entry| fire_recipe::read(entry).unwrap())
        .next()
        .unwrap()
}

/// What M4 and later plan for on Windows, where the made-up variant applies.
fn m4() -> Capabilities {
    Capabilities::m4("windows", false)
}

/// The actions of the one recipe of `release`, resolved for the text slot and a made-up model.
fn env_actions(release: &Release) -> Result<Vec<Action>, fire_recipe::Refused> {
    let recipe = only_recipe(release);
    let facts = planned_machine();
    let selection = select(&recipe, release, &facts, &m4());
    let mut sources = Sources::of(&facts);
    sources.slot = Some("text");
    sources.model = Some(ModelSource {
        id: KbRef::from("model.example"),
        artifact: KbRef::from(MODEL),
        parts: std::collections::BTreeMap::new(),
        folder: false,
    });
    sources.serve = Some(common::serve_of(&facts));
    resolve(&recipe, &selection, &sources, release, 1).map(|resolved| resolved.actions)
}

/// Spec F04, A-F04-64 (D-F04-163, D-F04-166): built by the tool from its article's array with
/// the four placeholders filled, in a folder of the step's; its record and its manifest
/// written, the interpreter the one program; nothing left in `tmp`; in place on a second run;
/// removed by the undo.
#[test]
fn a_python_environment_is_built_by_its_tool_in_place_on_a_second_run_and_undone() {
    let release = env_release(
        &env_recipe(true, py_env_step(json!({})), &[]),
        Some(tool_article(Some(build_args(&[])))),
        true,
        &[],
    );
    let actions = env_actions(&release).unwrap();
    assert_eq!(actions.len(), 3);
    let ActionBody::PyEnv {
        env,
        python,
        lock,
        tool,
        tool_folder,
        args,
        program,
        interpreter,
        dest,
        ..
    } = actions[2].body()
    else {
        panic!("{:?}", actions[2].body());
    };
    assert_eq!(
        (
            env.as_str(),
            python.as_str(),
            tool_folder.as_str(),
            dest.as_str()
        ),
        ("example", "3.12", "engines/example/b1", ENV)
    );
    assert_eq!((lock.id.as_str(), tool.id.as_str()), (LOCK, PROGRAM));
    // No program named, no interpreter pinned: the action is written as it was before either.
    assert_eq!((program, interpreter), (&None, &None));
    let written = serde_json::to_value(&actions[2]).unwrap();
    for member in ["program", "interpreter", "interpreter_bin"] {
        assert!(written.get(member).is_none(), "{member}");
    }
    assert_eq!(
        args,
        &[
            PyEnvArg::Text("--build-env".to_owned()),
            PyEnvArg::Python,
            PyEnvArg::Dest,
            PyEnvArg::Lock,
            PyEnvArg::Cache
        ]
    );
    assert_eq!(actions[2].safety(), fire_types::SafetyClass::S1);
    assert_eq!(actions[2].undo(), fire_types::UndoKind::Auto);
    // The action holds no place the run makes: the same list on every state root.
    let written = serde_json::to_string(&actions[2]).unwrap();
    assert!(!written.contains("tmp"), "{written}");

    let (world, hosts) = (world(), Hosts::default());
    let root = world.folder.path();
    let before = listing(root);
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );

    // The tool built it: the interpreter, a file of the lock's.
    let env = root.join(ENV);
    let standin = std::fs::read(fire_standin_engine::binary()).unwrap();
    assert_eq!(
        std::fs::read(env.join(fire_standin_engine::ENV_INTERPRETER)).unwrap(),
        standin
    );
    assert_eq!(
        std::fs::read(env.join("lib/lock.txt")).unwrap(),
        lock_bytes()
    );
    // Its record names the lock, the tool's program and the Python.
    let record: EnvRecord =
        serde_json::from_slice(&std::fs::read(env.join(".fire-env.json")).unwrap()).unwrap();
    assert_eq!(
        (
            record.env.as_str(),
            record.lock.as_str(),
            record.lock_sha256.as_str(),
            record.tool.as_str(),
            record.tool_sha256.as_str(),
            record.python.as_str()
        ),
        (
            "example",
            LOCK,
            sha256_hex(&lock_bytes()).as_str(),
            PROGRAM,
            sha256_hex(&standin).as_str(),
            "3.12"
        )
    );
    // Its manifest lists every file, the interpreter the one program, made from the lock.
    let manifest: fire_types::action::UnpackManifest =
        serde_json::from_slice(&std::fs::read(env.join(".fire-manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest.artifact.as_str(), LOCK);
    let programs: Vec<&str> = manifest
        .files
        .iter()
        .filter(|file| file.executable)
        .map(|file| file.path.as_str())
        .collect();
    assert_eq!(programs, [fire_standin_engine::ENV_INTERPRETER]);
    for file in [".fire-env.json", "lib/lock.txt"] {
        assert!(
            manifest.files.iter().any(|listed| listed.path == file),
            "{file}"
        );
    }
    // What its result says, and what the tool said: the Python it was handed.
    let results = lines(&run, JournalKind::Result);
    assert!(
        results
            .iter()
            .all(|line| line.result == Some(StepResult::Ok))
    );
    let built = &results[2].outputs;
    assert_eq!(built["dest"], json!(ENV));
    assert_eq!(
        built["interpreter"],
        json!(fire_standin_engine::ENV_INTERPRETER)
    );
    assert_eq!(built["python"], json!("3.12"));
    assert_eq!(built["exit"], json!(0));
    assert_eq!(built["files"], json!(manifest.files.len()));
    let log = std::fs::read_to_string(root.join(built["log"].as_str().unwrap())).unwrap();
    assert!(
        log.contains(&format!("{}3.12", fire_standin_engine::BUILT_ENV)),
        "{log}"
    );
    // The step's folder, the cache in it and the lock's copy went with the step.
    no_scratch_is_left(&world);
    the_records_agree(&run);

    // In place on a second run: nothing is recorded.
    let again = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &again, &actions, &hosts).go(),
        RunEnd::Done
    );
    assert_eq!(
        lines(&again, JournalKind::Result)[2].outputs.get("already"),
        Some(&json!(true))
    );
    assert_eq!(again.read_undo().unwrap().0.len(), 0);

    // And undone: the state root holds what it held before.
    assert!(undo(&world, &run, Models::Keep).is_complete());
    assert_eq!(listing(root), before);
}

/// Spec F04, A-F04-64: a tool that does not end with nought leaves nothing at the
/// environment's place, and nothing in `tmp`.
#[test]
fn a_tool_that_does_not_end_with_nought_leaves_no_environment() {
    let release = env_release(
        &env_recipe(true, py_env_step(json!({})), &[]),
        Some(tool_article(Some(build_args(&[
            "--exit-while-loading",
            "3",
        ])))),
        true,
        &[],
    );
    let actions = env_actions(&release).unwrap();
    let (world, hosts) = (world(), Hosts::default());
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Failed {
            n: 3,
            code: ActionCode::ExitUnexpected
        }
    );
    assert!(!world.folder.path().join(ENV).exists());
    no_scratch_is_left(&world);
}

/// Why selection passed over the one variant of `release`, which must be the `py_env`'s.
fn passed_over(release: &Release) -> String {
    let recipe = only_recipe(release);
    let selection = select(&recipe, release, &machine(), &m4());
    assert!(selection.variant().is_none());
    let reason = &selection.reasons()[0];
    assert_eq!(reason.code, ActionCode::StepKindNotBuilt, "{reason:?}");
    assert_eq!(reason.step.as_deref(), Some("env"));
    reason.detail.clone()
}

/// Spec F04, A-F04-75 (D-F04-160, D-F04-161): a variant is passed over, with its sentence,
/// for each part a `py_env` lacks; with all of them it is selected; and its folder is under
/// `envs/` or the step is refused.
#[test]
fn a_python_environment_is_planned_only_with_its_article_its_tool_and_a_shipped_lock() {
    let built = || env_recipe(true, py_env_step(json!({})), &[]);
    let article = || Some(tool_article(Some(build_args(&[]))));
    for (release, sentence) in [
        (
            env_release(&built(), None, true, &[]),
            "no runtime article of the release says how the tool",
        ),
        (
            env_release(&built(), Some(tool_article(None)), true, &[]),
            "declares no `py_env.args`",
        ),
        (
            env_release(
                &built(),
                Some(tool_article(Some(json!(["--build-env", "{dest}"])))),
                true,
                &[],
            ),
            "does not hand its tool both `{dest}` and `{lock}`",
        ),
        (
            env_release(
                &env_recipe(false, py_env_step(json!({})), &[]),
                article(),
                true,
                &[],
            ),
            "the tool is not unpacked by exactly one earlier step of the variant",
        ),
        (
            env_release(&built(), article(), false, &[]),
            "is not a file of the release's bundle",
        ),
    ] {
        let detail = passed_over(&release);
        assert!(detail.contains(sentence), "{detail}");
    }

    // With all of them the variant is selected, by a build that carries `py_env` out.
    let release = env_release(&built(), article(), true, &[]);
    let recipe = only_recipe(&release);
    assert!(
        select(&recipe, &release, &machine(), &m4())
            .variant()
            .is_some()
    );
    assert!(
        select(&recipe, &release, &machine(), &Capabilities::m3())
            .variant()
            .is_none(),
        "M3 builds no environment"
    );

    // An environment is built under `envs/` and nowhere else.
    let elsewhere = env_release(
        &env_recipe(
            true,
            py_env_step(json!({ "dest": "{engine_dir}/env" })),
            &[],
        ),
        article(),
        true,
        &[],
    );
    let refused = env_actions(&elsewhere).unwrap_err();
    assert_eq!(refused.code(), ActionCode::PathRefused, "{refused:?}");
}

/// Spec F10, A-F10-35 (D-F10-100): the interpreter of an environment a `py_env` built is an
/// engine's program — registered, started through the launcher, ready and proven — and one
/// byte of it changed is `MANIFEST_MISMATCH` at the next start.
#[test]
fn an_environments_interpreter_is_an_engine_checked_as_one() {
    let mut service = example_service(&[], 20);
    service["service"]["exec"]["bin"] =
        json!(format!("{ENV}/{}", fire_standin_engine::ENV_INTERPRETER));
    let release = env_release(
        &env_recipe(
            true,
            py_env_step(json!({})),
            &[
                json!({ "id": "register", "kind": "service", "op": "register", "service": SERVER }),
                json!({ "id": "start", "kind": "service", "op": "start", "service": SERVER }),
            ],
        ),
        Some(tool_article(Some(build_args(&[])))),
        true,
        &[service],
    );
    let actions = env_actions(&release).unwrap();
    assert_eq!(actions.len(), 5);
    let (world, hosts) = (world(), Hosts::default());
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    let results = lines(&run, JournalKind::Result);
    assert!(
        results
            .iter()
            .all(|line| line.result == Some(StepResult::Ok)),
        "{results:?}"
    );

    // One byte of the interpreter changed: the next start refuses it.
    let interpreter = world
        .folder
        .path()
        .join(ENV)
        .join(fire_standin_engine::ENV_INTERPRETER);
    let mut bytes = std::fs::read(&interpreter).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 1;
    std::fs::write(&interpreter, &bytes).unwrap();
    let again = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &again, &actions, &hosts).go(),
        RunEnd::Failed {
            n: 5,
            code: ActionCode::ManifestMismatch
        }
    );
}

// ── at a system root, a step's and a build's program under the engines' account (spec F19,
//    D-F19-69) ────────────────────────────────────────────────────────────────────────────

/// The account every system root of this test process uses: on Linux and macOS the test's own
/// user and group, which a child may be given without an administrator, so the change of user
/// is really made; on Windows none, because a start as another account there is a logon only
/// the service may make, and nothing logs on here (D-F19-68). Roots of the other tests
/// hold no install record, and read no account.
fn step_account() -> &'static fire_engines::RecordingAccount {
    static ACCOUNT: OnceLock<fire_engines::RecordingAccount> = OnceLock::new();
    let account = ACCOUNT.get_or_init(|| {
        #[cfg(unix)]
        let (uid, gid) = {
            use std::os::unix::fs::MetadataExt;
            let made = tempfile::tempdir().unwrap();
            let own = std::fs::metadata(made.path()).unwrap();
            (own.uid(), own.gid())
        };
        #[cfg(not(unix))]
        let (uid, gid) = (0, 0);
        fire_engines::RecordingAccount {
            account: Some(fire_engines::account::Account {
                name: "engines".to_owned(),
                uid,
                gid,
                sid: None,
            }),
            starts: cfg!(unix).then_some(fire_engines::RunAs {
                uid,
                gid,
                name: "engines",
                groups: [None; 2],
            }),
            ..fire_engines::RecordingAccount::default()
        }
    });
    let _ = fire_engines::account::use_in_this_process(Box::new(account));
    account
}

/// At a system root an environment built on a pinned interpreter is refused before it is built,
/// and the refusal names the interpreter and the known gap. This test pins that behaviour so
/// that a change to it is made on purpose.
#[test]
fn at_a_system_root_an_environment_on_a_pinned_interpreter_is_refused_and_says_why() {
    let _account = step_account();
    let world = system_world();
    let release = tools_release(
        &tools_recipe(Some(INTERPRETER_BIN)),
        tools_article(&build_args(&[]), Some(TOOL)),
    );
    let actions = env_actions(&release).unwrap_or_else(|refused| panic!("{refused:?}"));
    let hosts = Hosts::default();
    let run = new_run(&world.dir, &world.lock);
    let ended = going(&world, &release, &run, &actions, &hosts).go();
    assert!(
        matches!(
            ended,
            RunEnd::Failed {
                code: ActionCode::PathRefused,
                ..
            }
        ),
        "{ended:?}"
    );
    let last = lines(&run, JournalKind::Result).pop().unwrap();
    let detail = last.outputs["detail"].as_str().unwrap();
    for said in [INTERPRETER_BIN, INTERPRETER, "known gap"] {
        assert!(detail.contains(said), "{detail}");
    }
    assert!(!world.folder.path().join(ENV).exists());
}

/// A state root of the whole machine, its access list recorded and never set.
fn system_world() -> World {
    let folder = tempfile::tempdir().unwrap();
    fire_state::layout::init_guarded(
        folder.path(),
        &fire_state::InitOptions {
            scope: fire_types::InstallScope::System,
            version: "0.0.0".to_owned(),
            channel: fire_types::Channel::Edge,
        },
        Some(&fire_state::FakeGuard::default()),
    )
    .unwrap();
    World {
        dir: StateDir::new(folder.path()),
        lock: StateLock::acquire(folder.path(), "test", "0").unwrap(),
        folder,
    }
}

/// F19's A-F19-31 (D-F19-69), through the executor: at a system root a `run` step's folder is
/// the account's for its program, which runs as the account where the system gives a child its
/// ids (the step's outputs say `account`), and is given back once it ended; a build shares its
/// lock file for reading and gives its folder back before what it built is placed.
#[test]
fn at_a_system_root_a_steps_program_runs_as_the_account_and_gives_its_folder_back() {
    use fire_engines::account::FolderAct;

    let account = step_account();
    let world = system_world();
    let root = world.folder.path().to_path_buf();
    let release = program_release(json!([run_step(
        "ids",
        TOOL,
        json!(["--ids"]),
        json!({ "expect": { "exit": 0 } })
    )]));
    let actions = program_plan(&release);
    let hosts = Hosts::default();
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    let results = lines(&run, JournalKind::Result);
    let step = results
        .iter()
        .find(|line| line.outputs.contains_key("sandbox"))
        .unwrap();
    if cfg!(unix) {
        assert_eq!(step.outputs["account"], "engines", "{:?}", step.outputs);
    } else {
        assert!(!step.outputs.contains_key("account"), "{:?}", step.outputs);
    }
    let said = std::fs::read_to_string(root.join(step.outputs["log"].as_str().unwrap())).unwrap();
    assert!(said.contains(fire_standin_engine::IDS), "{said}");
    // Its folder was the account's, and was given back after the program, then removed.
    let acts: Vec<FolderAct> = account
        .acts()
        .into_iter()
        .filter(|act| act.path().starts_with(&root))
        .collect();
    let owned = acts
        .iter()
        .position(|act| matches!(act, FolderAct::Own { path, .. } if path.parent() == Some(&root.join("tmp"))))
        .unwrap_or_else(|| panic!("{acts:?}"));
    let folder = acts[owned].path().to_path_buf();
    assert!(acts.contains(&FolderAct::Share {
        path: root.join("engines")
    }));
    assert_eq!(
        acts.last(),
        Some(&FolderAct::GiveBack {
            path: folder.clone()
        })
    );
    assert!(!folder.exists(), "the step's folder goes with the step");

    // A build: its lock file shared for reading, its folder given back before what it built is
    // placed.
    let release = env_release(
        &env_recipe(true, py_env_step(json!({})), &[]),
        Some(tool_article(Some(build_args(&[])))),
        true,
        &[],
    );
    let actions = env_actions(&release).unwrap();
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    let acts: Vec<FolderAct> = account
        .acts()
        .into_iter()
        .filter(|act| act.path().starts_with(&root))
        .collect();
    let lock = acts
        .iter()
        .find(|act| matches!(act, FolderAct::Share { path } if path.extension().is_some_and(|ext| ext == "lock")))
        .unwrap_or_else(|| panic!("{acts:?}"));
    let built = lock.path().with_extension("");
    assert!(acts.contains(&FolderAct::GiveBack {
        path: built.clone()
    }));
    assert!(root.join(ENV).join(".fire-env.json").is_file());
}

/// F19's A-F19-44 (D-F19-80), through the executor: at a system root a `run` step whose
/// values name the model's stored file — whole, and after a literal — has the account given
/// it: after the step's own plan, the two folders above the blob sealed and passed and the
/// blob shared, once; and the program reads it.
#[test]
fn at_a_system_root_what_a_steps_values_name_is_shared_with_the_account() {
    use fire_engines::account::FolderAct;
    use fire_standin_engine::{READ, READ_AT};

    let account = step_account();
    let world = system_world();
    let root = world.folder.path().to_path_buf();
    let release = model_step_release(json!([
        "--read",
        "blob",
        "{model_file}",
        { "prefix": format!("{READ_AT}joined="), "ref": "{model_file}" }
    ]));
    let actions = model_step_plan(&release);
    let hosts = Hosts::default();
    let run = new_run(&world.dir, &world.lock);
    let before = account.acts().len();
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    let acts: Vec<FolderAct> = account.acts()[before..]
        .iter()
        .filter(|act| act.path().starts_with(&root))
        .cloned()
        .collect();
    let blob = acts
        .iter()
        .find_map(|act| match act {
            FolderAct::Share { path } if path.starts_with(root.join("store/blobs")) => {
                Some(path.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("the blob was not shared: {acts:?}"));
    let shared = acts
        .iter()
        .filter(|act| **act == FolderAct::Share { path: blob.clone() })
        .count();
    assert_eq!(shared, 1, "once, though two values name it");
    for folder in ["store", "store/blobs"] {
        let path = root.join(folder);
        assert!(acts.contains(&FolderAct::Seal {
            folder: path.clone()
        }));
        assert!(acts.contains(&FolderAct::Pass { path, root: false }));
    }
    // After the step's own plan, and before its folder is given back.
    let given = acts
        .iter()
        .position(|act| matches!(act, FolderAct::Share { path } if *path == blob))
        .unwrap();
    let owned = acts
        .iter()
        .position(|act| matches!(act, FolderAct::Own { .. }))
        .unwrap();
    let back = acts
        .iter()
        .position(|act| matches!(act, FolderAct::GiveBack { .. }))
        .unwrap();
    assert!(owned < given && given < back, "{acts:?}");
    let results = lines(&run, JournalKind::Result);
    let step = results
        .iter()
        .find(|line| line.outputs.contains_key("sandbox"))
        .unwrap();
    let said = std::fs::read_to_string(root.join(step.outputs["log"].as_str().unwrap())).unwrap();
    for label in ["blob", "joined"] {
        assert!(said.contains(&format!("{READ}{label}")), "{label}: {said}");
    }
}

/// F19's A-F19-34, as root in the pipeline's Linux container (`scripts/demo-m8-linux.sh
/// container`, after `fire install --scope system` made the account): a `run` step of a system
/// root runs as `ever-fire` — the ids the stand-in program says are the account's — writes in
/// its own folder, reads a model, and can neither write the settings or `engines/` nor read the
/// admin token, which Fire's own account could; its outputs say the account.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "as root, after the system install made the engines' account: run by scripts/demo-m8-linux.sh container (FIRE_DEMO_PHASE=container)"]
fn in_a_container_a_step_runs_as_the_account_and_reaches_its_own_folder_only() {
    use std::os::unix::fs::MetadataExt;

    use fire_engines::EngineAccount;
    use fire_standin_engine::{IDS, NOT_READ, NOT_WRITTEN, READ, READ_AT, WROTE};

    if std::env::var("FIRE_DEMO_PHASE").ok().as_deref() != Some("container") {
        println!("FIRE_DEMO_PHASE is not container: nothing is done");
        return;
    }
    assert_eq!(
        std::fs::metadata("/proc/self").unwrap().uid(),
        0,
        "this test runs as root"
    );
    let account = fire_engines::SystemAccount
        .find()
        .unwrap()
        .expect("the system install made the engines' account");
    assert_eq!(account.name, "ever-fire");

    let root = Path::new("/var/lib/ever-fire-step-test");
    let _ = std::fs::remove_dir_all(root);
    std::fs::create_dir_all(root).unwrap();
    fire_state::layout::init_guarded(
        root,
        &fire_state::InitOptions {
            scope: fire_types::InstallScope::System,
            version: "0.0.0".to_owned(),
            channel: fire_types::Channel::Edge,
        },
        None,
    )
    .unwrap();
    std::fs::create_dir_all(root.join("models")).unwrap();
    std::fs::write(root.join("models/m.gguf"), "a model\n").unwrap();
    // A card's device file stands here as a file only `render` may read (spec F19, D-F19-74,
    // A-F19-38): the step's program is in the account's device groups too.
    let devices = fire_engines::account::device_groups_of(&account);
    assert_eq!(devices.len(), 2, "the phase makes both groups: {devices:?}");
    let device = Path::new("/var/lib/ever-fire-step-test-device");
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(device, "a card\n").unwrap();
        std::os::unix::fs::chown(device, Some(0), Some(devices[0].1)).unwrap();
        std::fs::set_permissions(device, std::fs::Permissions::from_mode(0o640)).unwrap();
    }
    // The store as it keeps its files: its two folders the administrator's alone, and a blob
    // in it that no step hands over (spec F19, D-F19-80).
    {
        use std::os::unix::fs::PermissionsExt;
        let owners_alone = |path: &Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        std::fs::create_dir_all(root.join("store/blobs")).unwrap();
        owners_alone(&root.join("store"), 0o700);
        owners_alone(&root.join("store/blobs"), 0o700);
        std::fs::write(root.join("store/blobs/other"), "another model\n").unwrap();
        owners_alone(&root.join("store/blobs/other"), 0o600);
    }
    let at = |rel: &str| root.join(rel).to_string_lossy().into_owned();
    let release = model_step_release(json!([
        "--ids",
        "--write",
        "own",
        "written.txt",
        "--write",
        "settings",
        at("config.json"),
        "--write",
        "engines",
        at("engines/new"),
        "--read",
        "model",
        at("models/m.gguf"),
        "--read",
        "admin",
        at("admin.token"),
        "--read",
        "device",
        device.to_string_lossy(),
        "--read",
        "blob",
        "{model_file}",
        { "prefix": format!("{READ_AT}joined="), "ref": "{model_file}" },
        "--read",
        "other-blob",
        at("store/blobs/other")
    ]));
    let actions = model_step_plan(&release);
    let world = World {
        dir: StateDir::new(root),
        lock: StateLock::acquire(root, "test", "0").unwrap(),
        folder: tempfile::tempdir().unwrap(),
    };
    let hosts = Hosts::default();
    let run = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &run, &actions, &hosts).go(),
        RunEnd::Done
    );
    let results = lines(&run, JournalKind::Result);
    let step = results
        .iter()
        .find(|line| line.outputs.contains_key("sandbox"))
        .unwrap();
    assert_eq!(step.outputs["account"], "ever-fire", "{:?}", step.outputs);
    let said = std::fs::read_to_string(root.join(step.outputs["log"].as_str().unwrap())).unwrap();
    println!("{said}");
    assert!(
        said.contains(&format!("{IDS}{} {}", account.uid, account.gid)),
        "{said}"
    );
    for (line, label) in [
        (WROTE, "own"),
        (NOT_WRITTEN, "settings"),
        (NOT_WRITTEN, "engines"),
        (READ, "model"),
        (NOT_READ, "admin"),
        (READ, "device"),
        (READ, "blob"),
        (READ, "joined"),
        (NOT_READ, "other-blob"),
    ] {
        assert!(
            said.contains(&format!("{line}{label}")),
            "{line}{label}: {said}"
        );
    }
    drop(run);
    drop(world);
    std::fs::remove_file(device).unwrap();
    std::fs::remove_dir_all(root).unwrap();
}

/// Spec F18 D-F18-54 (A-F18-25 in part; the knowledge base's R-K13-7): the step line of a
/// model's fetch names the file on the hub, `hub: {repo, revision, file, sha256}`, when its pin
/// carries it, as a build of the tier's does; a curated pin's names none.
#[test]
fn a_fetch_of_a_build_of_the_tier_names_its_file_on_the_hub_and_a_curated_one_does_not() {
    let hosts = Hosts::default();
    let curated = release();
    let hub = json!({
        "repo": "Maker/Seven-B-GGUF",
        "revision": "0123456789abcdef0123456789abcdef01234567",
        "file": "model-q.gguf",
        "sha256": sha256_hex(&model())
    });
    let mut files = release_files(&[install(), configure(), update()], false, &[]);
    let path = IndexName::Artifacts.bundle_path();
    let mut artifacts: Value = serde_json::from_slice(&files[&path]).unwrap();
    for item in artifacts["items"].as_array_mut().unwrap() {
        if item["pin"]["id"] == MODEL {
            item["pin"]["hub"] = hub.clone();
        }
    }
    files.insert(path, serde_json::to_vec(&artifacts).unwrap());
    let tier = load_release(&files);

    for (release, named) in [(&curated, Vec::new()), (&tier, vec![hub.clone()])] {
        let world = world();
        let actions = whole_plan(release);
        let run = new_run(&world.dir, &world.lock);
        assert_eq!(
            going(&world, release, &run, &actions, &hosts).go(),
            RunEnd::Done
        );
        let said: Vec<Value> = lines(&run, JournalKind::Step)
            .iter()
            .filter_map(|line| line.outputs.get("hub").cloned())
            .collect();
        assert_eq!(said, named);
    }
}

// ── an archive that holds symbolic links (D-F04-98, D-F04-185) ───────────────

/// An engine's build shaped as Linux builds of engines ship their libraries: one top folder; the
/// server, a library, and two symbolic links to the library beside it.
const LINKED: &str = "example.linked-build";
const LINKED_URL: &str = "https://example.org/files/linked-build.bin";

/// The server of [`linked_build`]: named as this system starts a program.
fn linked_server() -> String {
    format!("example-b1/example-server{}", std::env::consts::EXE_SUFFIX)
}

fn linked_build() -> Vec<u8> {
    static MADE: OnceLock<Vec<u8>> = OnceLock::new();
    MADE.get_or_init(|| {
        let program = std::fs::read(fire_standin_engine::binary()).unwrap();
        let encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let mut add = |name: &str, bytes: &[u8], mode: u32, link: Option<&str>| {
            let mut header = tar::Header::new_gnu();
            header.set_path(name).unwrap();
            header.set_mode(mode);
            if let Some(target) = link {
                header.set_entry_type(tar::EntryType::Symlink);
                header.set_link_name(target).unwrap();
                header.set_size(0);
            } else {
                header.set_entry_type(tar::EntryType::Regular);
                header.set_size(bytes.len() as u64);
            }
            header.set_cksum();
            builder.append(&header, bytes).unwrap();
        };
        add(&linked_server(), &program, 0o755, None);
        add(
            "example-b1/libexample.so.0.0.1",
            b"the library",
            0o755,
            None,
        );
        add(
            "example-b1/libexample.so.0",
            b"",
            0o777,
            Some("libexample.so.0.0.1"),
        );
        add(
            "example-b1/libexample.so",
            b"",
            0o777,
            Some("libexample.so.0"),
        );
        builder.into_inner().unwrap().finish().unwrap()
    })
    .clone()
}

/// A-F04-88, D-F04-185 (the first real unpack of an engine's build on Linux found it): an archive that holds symbolic links
/// is unpacked and its program then passes the check and runs — the links listed as links on
/// Linux and macOS, as files where they are made as hard links — and a second run finds the
/// folder in place.
#[test]
fn a_build_that_holds_symbolic_links_is_unpacked_checked_and_run() {
    let install = recipe(
        "install",
        json!([
            { "id": "get", "kind": "fetch", "artifact": LINKED },
            { "id": "unpack", "kind": "unpack", "artifact": LINKED, "dest": "{engine_dir}" }
        ]),
        json!([run_step(
            "version",
            &linked_server(),
            json!(["--print", "version 1"]),
            json!({ "expect": { "exit": 0 } })
        )]),
    );
    let mut files = release_files(&[install], false, &[]);
    let path = IndexName::Artifacts.bundle_path();
    let mut artifacts: Value = serde_json::from_slice(&files[&path]).unwrap();
    artifacts["items"].as_array_mut().unwrap().push(pin(
        LINKED,
        "engine-archive",
        LINKED_URL,
        &linked_build(),
        Some("tar.gz"),
    ));
    files.insert(path, serde_json::to_vec(&artifacts).unwrap());
    let release = load_release(&files);
    let actions = program_plan(&release);
    assert_eq!(actions.len(), 3);

    let (world, hosts) = (world(), Hosts::default());
    let run = new_run(&world.dir, &world.lock);
    let ended = going(&world, &release, &run, &actions, &hosts).go();
    let results = lines(&run, JournalKind::Result);
    assert_eq!(ended, RunEnd::Done, "{results:?}");
    assert_eq!(results[2].outputs["exit"], json!(0));

    let root = world.folder.path().join("engines/example/b1");
    let manifest: fire_types::action::UnpackManifest =
        serde_json::from_slice(&std::fs::read(root.join(".fire-manifest.json")).unwrap()).unwrap();
    let links: Vec<(&str, &str)> = manifest
        .links
        .iter()
        .map(|link| (link.path.as_str(), link.target.as_str()))
        .collect();
    if cfg!(unix) {
        assert_eq!(
            links,
            [
                ("example-b1/libexample.so", "libexample.so.0"),
                ("example-b1/libexample.so.0", "libexample.so.0.0.1")
            ]
        );
        assert_eq!(manifest.files.len(), 2);
    } else {
        assert_eq!(links, []);
        assert_eq!(manifest.files.len(), 4);
    }
    assert_eq!(
        std::fs::read(root.join("example-b1/libexample.so")).unwrap(),
        b"the library"
    );

    // In place on a second run: nothing recorded.
    let second = new_run(&world.dir, &world.lock);
    assert_eq!(
        going(&world, &release, &second, &actions, &hosts).go(),
        RunEnd::Done
    );
    assert_eq!(second.read_undo().unwrap().0, Vec::new());

    // A link changed under its manifest: the program is not started, and the step says
    // which entry and how.
    #[cfg(unix)]
    {
        let changed = root.join("example-b1/libexample.so");
        std::fs::remove_file(&changed).unwrap();
        std::os::unix::fs::symlink("libexample.so.0.0.1", &changed).unwrap();
        let third = new_run(&world.dir, &world.lock);
        let refused = going(&world, &release, &third, &actions, &hosts).go();
        assert!(
            matches!(
                refused,
                RunEnd::Refused {
                    code: ActionCode::ManifestMismatch,
                    ..
                } | RunEnd::Failed {
                    code: ActionCode::ManifestMismatch,
                    ..
                }
            ),
            "{refused:?}"
        );
    }
}
