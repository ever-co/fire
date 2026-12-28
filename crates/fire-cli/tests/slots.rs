// SPDX-License-Identifier: Apache-2.0
//! A setup of several slots through the built binary (spec F09, D-F09-124 … D-F09-130;
//! A-F09-59): `text`, `embeddings`, `stt`, `tts` and `image` planned for this machine against the
//! knowledge base's published release (`edge-270`), and carried out with the stand-in engine in
//! every engine's place.
//!
//! What stands in for what, exactly, as in the first path's test (`tests/path.rs`):
//!
//! - *The release* is the compiled release the evaluation harness carries, rebuilt and signed
//!   here by the knowledge-base client's own builder and synced with `--kb-source` and
//!   `--kb-keys`, so it is trusted for development and for nothing else. Five things of it are
//!   changed: the pin of every engine archive and model file states the size and SHA-256 of bytes
//!   this test makes; the threshold above which a download needs consent is lowered; every
//!   service definition is handed one more argument (`--serve-at-root`: the stand-in engine
//!   answers a check of the engine's own path and a client's request through Fire's endpoint
//!   alike, and leaves a gap between the events of a stream), and `--port {port}` where it names
//!   its port by another option, which the stand-in engine reads and a real engine never sees; every adapter is told the prefix under which the
//!   stand-in engine serves what a client of Fire asks; and the benchmark profiles' requirement
//!   of the machine's load is left out, since the test machine builds other things meanwhile.
//! - *The engines' archives* are made here; *the program* at every path the recipes and the
//!   definitions name is the stand-in engine, with the routes its definitions' probes and the
//!   recipes' checks ask written beside it from the release's own data.
//! - *The machine* is this machine's recorded profile, with a measured bandwidth.
//!
//! It shows that the residents are measured with each other loaded, that each slot loaded on
//! demand is loaded through the run's own endpoint, measured and unloaded, one load at a time;
//! that `VERIFY` loads each of them again by a request; and that `active.json` carries the
//! residency and the budgets. It does **not** show that a real engine of any slot runs here:
//! the path test on a real machine does (F11 §11.10).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use fire_kb::test_support::{BundleBuilder, TestKey, canonical};
use fire_kb::verify::sha256_hex;
use serde_json::{Value, json};

/// The files of a bundle.
type Files = BTreeMap<String, Vec<u8>>;

/// The published release, which serves every model type on this machine.
const RELEASE: &str = fire_eval::fixtures::GATE_RELEASE;
/// The slots planned, in the person's order.
const SLOTS: &str = "text,embeddings,stt,tts,image";
/// The consent this setup needs.
const CONSENT: &str = "large_download";
/// The prefix under which the stand-in engine serves what a client of Fire asks.
const SERVED: &str = "/standin";
/// The package and the program of the stand-in engine.
const STANDIN: &str = "fire-standin-engine";

fn fire() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fire"));
    command
        .env_remove("FIRE_STATE_DIR")
        .env_remove("FIRE_SCOPE")
        .stdin(Stdio::null());
    command
}

fn code(output: &Output) -> i32 {
    output.status.code().unwrap_or(-1)
}

fn out(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn err(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn read_lines(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// The stand-in engine's program, built by the build tool as the first path's test asks it.
fn standin_program() -> PathBuf {
    let workspace = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let tool = std::env::var_os("CARGO").unwrap_or_else(|| env!("CARGO").into());
    let built = Command::new(tool)
        .args(["build", "--quiet", "--message-format", "json"])
        .args(["--package", STANDIN, "--bin", STANDIN])
        .current_dir(workspace)
        .stdin(Stdio::null())
        .output()
        .expect("the build tool runs");
    assert!(built.status.success(), "{}", err(&built));
    out(&built)
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter_map(|message| message["executable"].as_str().map(PathBuf::from))
        .next_back()
        .filter(|program| program.is_file())
        .expect("the build names the program it built")
}

/// A zip archive of `entries`, each stored as it is.
fn zip_stored(entries: &[(String, Vec<u8>)]) -> Vec<u8> {
    let short = |number: usize| u16::try_from(number).unwrap().to_le_bytes();
    let long = |number: usize| u32::try_from(number).unwrap().to_le_bytes();
    let mut out = Vec::new();
    let mut directory = Vec::new();
    for (name, bytes) in entries {
        let mut checksum = flate2::Crc::new();
        checksum.update(bytes);
        let (checksum, offset) = (checksum.sum().to_le_bytes(), long(out.len()));
        out.extend(0x0403_4b50_u32.to_le_bytes());
        out.extend(short(20));
        out.extend(short(0));
        out.extend(short(0));
        out.extend(long(0));
        out.extend(checksum);
        out.extend(long(bytes.len()));
        out.extend(long(bytes.len()));
        out.extend(short(name.len()));
        out.extend(short(0));
        out.extend(name.as_bytes());
        out.extend(bytes);
        directory.extend(0x0201_4b50_u32.to_le_bytes());
        directory.extend(short(20));
        directory.extend(short(20));
        directory.extend(short(0));
        directory.extend(short(0));
        directory.extend(long(0));
        directory.extend(checksum);
        directory.extend(long(bytes.len()));
        directory.extend(long(bytes.len()));
        directory.extend(short(name.len()));
        for _ in 0..4 {
            directory.extend(short(0));
        }
        directory.extend(long(0));
        directory.extend(offset);
        directory.extend(name.as_bytes());
    }
    let (start, length) = (long(out.len()), long(directory.len()));
    out.extend(directory);
    out.extend(0x0605_4b50_u32.to_le_bytes());
    out.extend(short(0));
    out.extend(short(0));
    out.extend(short(entries.len()));
    out.extend(short(entries.len()));
    out.extend(length);
    out.extend(start);
    out.extend(short(0));
    out
}

/// Every index and file of the bundle under `folder`, by its bundle path.
fn bundle_files(root: &Path, folder: &Path, out: &mut Files) {
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        let name = path
            .strip_prefix(root)
            .unwrap()
            .to_string_lossy()
            .replace('\\', "/");
        if path.is_dir() {
            bundle_files(root, &path, out);
        } else if name.starts_with("index/") || name.starts_with("files/") {
            out.insert(name, std::fs::read(&path).unwrap());
        }
    }
}

fn index(files: &Files, name: &str) -> Value {
    serde_json::from_slice(&files[&format!("index/{name}.json")]).unwrap()
}

fn put(files: &mut Files, name: &str, value: &Value) {
    files.insert(format!("index/{name}.json"), canonical(value).into_bytes());
}

/// A state root with `files` synced into it as a release trusted for development.
fn synced(work: &Path, name: &str, files: &Files, hosts: &[String], number: u64) -> PathBuf {
    let mut builder = BundleBuilder::in_date().release(number);
    builder.files.clone_from(files);
    builder.hosts = hosts.to_vec();
    let bundle = work.join(format!("bundle-{name}"));
    builder.build().write_to(&bundle).unwrap();
    let keys = work.join("keys");
    std::fs::create_dir_all(&keys).unwrap();
    std::fs::write(
        keys.join("dev-local.pub"),
        TestKey::from_seed(11).public_file(),
    )
    .unwrap();
    let root = work.join(format!("state-{name}"));
    let init = fire()
        .args(["state", "init", "--state-dir"])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(code(&init), 0, "{}", err(&init));
    let sync = fire()
        .args(["kb", "sync", "--channel", "edge", "--kb-source"])
        .arg(&bundle)
        .arg("--kb-keys")
        .arg(&keys)
        .arg("--state-dir")
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(code(&sync), 0, "{}", err(&sync));
    root
}

/// One made-up file: 64 KiB, different for each seed.
fn made_up_bytes(seed: usize) -> Vec<u8> {
    (0..64 * 1024_usize)
        .map(|at| u8::try_from((at * 31 + seed * 7 + 3) % 251).unwrap())
        .collect()
}

/// Sets the pin `id` to `bytes`; gives back the name it is fetched by.
fn pin_to(artifacts: &mut Value, id: &str, bytes: &[u8]) -> String {
    let pin = artifacts["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .map(|item| &mut item["pin"])
        .find(|pin| pin["id"] == json!(id))
        .unwrap_or_else(|| panic!("the release pins `{id}`"));
    pin["sha256"] = json!(sha256_hex(bytes));
    pin["bytes"] = json!(bytes.len());
    for stated in ["unpacked_bytes", "entries"] {
        pin.as_object_mut().unwrap().remove(stated);
    }
    let address = pin["urls"][0].as_str().unwrap();
    address.rsplit('/').next().unwrap().to_owned()
}

/// Sets the member of `body` at a path of the checks' form — members, and lists by their index —
/// making what is on the way.
fn set_member(body: &mut Value, path: &str, value: Value) {
    let mut at = body;
    for part in path.split('.') {
        let (name, index) = match part.split_once('[') {
            Some((name, rest)) => (name, rest.trim_end_matches(']').parse::<usize>().ok()),
            None => (part, None),
        };
        at = at
            .as_object_mut()
            .unwrap()
            .entry(name.to_owned())
            .or_insert_with(|| {
                if index.is_some() {
                    json!([])
                } else {
                    json!({})
                }
            });
        if let Some(index) = index {
            let list = at.as_array_mut().unwrap();
            while list.len() <= index {
                list.push(json!({}));
            }
            at = &mut list[index];
        }
    }
    *at = value;
}

/// Deep-merges `from` into `into`: what two definitions of one program ask of one route.
fn merge(into: &mut Value, from: &Value) {
    match (into, from) {
        (Value::Object(into), Value::Object(from)) => {
            for (name, value) in from {
                merge(into.entry(name.clone()).or_insert(Value::Null), value);
            }
        }
        (Value::Array(into), Value::Array(from)) => {
            for (at, value) in from.iter().enumerate() {
                if at < into.len() {
                    merge(&mut into[at], value);
                } else {
                    into.push(value.clone());
                }
            }
        }
        (into, from) => {
            if into.is_null() {
                *into = from.clone();
            }
        }
    }
}

/// The routes the stand-in engine at one program answers besides its own, from every definition
/// that starts it and every recipe of its engine: each route's status, and a body in which the
/// member a check compares holds — where it compares with a parameter, the value the program
/// was started with. A check of an answer that is not JSON is left to the program's own routes
/// (`--serve-at-root`), and so is a parameter a definition does not hand the program.
fn made_up_routes(definitions: &[Value], recipes: &[Value]) -> String {
    let mut routes: BTreeMap<(String, String), (u64, Value)> = BTreeMap::new();
    let mut given: BTreeSet<(String, String)> = BTreeSet::new();
    for definition in definitions {
        let args = definition["exec"]["args"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let argument_of = |param: &str| {
            let at = args
                .iter()
                .position(|arg| arg == &json!(format!("{{{param}}}")))?;
            args.get(at.checked_sub(1)?)?.as_str().map(str::to_owned)
        };
        let mut ask = |http: &Value, expect: &Value, params: Option<&Value>| {
            if expect.get("body").is_some() {
                return;
            }
            let route = (
                http["method"].as_str().unwrap().to_owned(),
                http["path"].as_str().unwrap().to_owned(),
            );
            let status = expect["status"].as_u64().unwrap();
            let (_, body) = routes.entry(route).or_insert((status, json!({})));
            let Some(test) = expect.get("json") else {
                return;
            };
            let compared = ["eq", "gte", "lte"].iter().find_map(|name| test.get(*name));
            let param = compared
                .and_then(Value::as_str)
                .and_then(|text| text.strip_prefix('{')?.strip_suffix('}'));
            let answer = match (param, compared) {
                (Some(param), _) => {
                    let Some(argument) = argument_of(param) else {
                        return;
                    };
                    let number = params.is_some_and(|params| params[param]["type"] == "int");
                    let marker = format!("@@{argument}@@");
                    given.insert(if number {
                        (format!("\"{marker}\""), format!("{{{{{argument}}}}}"))
                    } else {
                        (marker.clone(), format!("{{{{{argument}}}}}"))
                    });
                    json!(marker)
                }
                (None, Some(Value::Number(least))) if test.get("gte").is_some() => {
                    json!(least.as_u64().unwrap() + 2)
                }
                (None, Some(literal)) => literal.clone(),
                (None, None) => test
                    .get("contains_any")
                    .and_then(|any| any.get(0))
                    .or_else(|| test.get("contains"))
                    .cloned()
                    .unwrap_or_else(|| json!("made up")),
            };
            let mut one = json!({});
            set_member(&mut one, test["path"].as_str().unwrap(), answer);
            merge(body, &one);
        };
        for probe in ["ready", "proof"]
            .iter()
            .flat_map(|list| definition[*list].as_array().into_iter().flatten())
        {
            ask(&probe["http"], &probe["expect"], None);
        }
        for recipe in recipes {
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
    }
    let mut made_up = String::new();
    let key_env = definitions.iter().find_map(|definition| {
        definition["exec"]["env"]
            .as_object()
            .into_iter()
            .flatten()
            .find(|(_, value)| **value == json!("{upstream_key}"))
            .map(|(name, _)| name.clone())
    });
    if let Some(name) = key_env {
        writeln!(made_up, "key-env {name}").unwrap();
    }
    for ((method, path), (status, body)) in &routes {
        let mut body = serde_json::to_string(body).unwrap();
        for (marker, with) in &given {
            body = body.replace(marker, with);
        }
        writeln!(made_up, "route {method} {path} {status}\n{body}").unwrap();
    }
    made_up
}

/// A state root with the release set up for the stand-in engine, the machine's profile and the
/// folder downloads come from.
struct Fixture {
    _work: tempfile::TempDir,
    slots: &'static str,
    root: PathBuf,
    profile: PathBuf,
    source: PathBuf,
}

impl Fixture {
    fn setup(&self) -> Output {
        fire()
            .args([
                "setup", "--intent", "balanced", "--brain", "none", "--slots", self.slots,
            ])
            .args(["--yes", "--consent", CONSENT])
            .arg("--profile")
            .arg(&self.profile)
            .arg("--artifact-source")
            .arg(&self.source)
            .arg("--state-dir")
            .arg(&self.root)
            .output()
            .unwrap()
    }
}

#[allow(clippy::too_many_lines)]
fn fixture(slots: &'static str) -> Fixture {
    let work = tempfile::tempdir().unwrap();
    let harness = fire_eval::fixtures::sync_release(
        &fire_eval::fixtures::release_dir(RELEASE),
        &work.path().join("read"),
    )
    .unwrap();
    let compiled = harness.kb.release().unwrap();
    let (number, hosts) = (compiled.release(), compiled.manifest().hosts.clone());
    let unpacked = harness.kb.store().release_dir(number).unwrap();
    let mut files = Files::new();
    bundle_files(&unpacked, &unpacked, &mut files);
    drop(harness);

    let source = work.path().join("source");
    std::fs::create_dir_all(&source).unwrap();
    // Every model file, and every part of one, is made-up bytes of its own.
    let model_kind = serde_json::to_value(fire_types::kb::PinKind::ModelFile).unwrap();
    let mut artifacts = index(&files, "artifacts");
    let models: Vec<String> = artifacts["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["pin"]["kind"] == model_kind)
        .map(|item| item["pin"]["id"].as_str().unwrap().to_owned())
        .collect();
    for (seed, id) in models.iter().enumerate() {
        let bytes = made_up_bytes(seed);
        let name = pin_to(&mut artifacts, id, &bytes);
        std::fs::write(source.join(name), bytes).unwrap();
    }
    put(&mut files, "artifacts", &artifacts);
    let mut policy = index(&files, "policy");
    policy["thresholds"]["large_download_bytes"] = json!(1024);
    put(&mut files, "policy", &policy);
    let mut services = index(&files, "services");
    for item in services["items"].as_array_mut().unwrap() {
        // The definition of an engine Fire finds running and never starts: there is no program
        // the stand-in engine could take the place of, so it stays as the release has it.
        let Some(args) = item["service"].pointer_mut("/exec/args") else {
            continue;
        };
        let args = args.as_array_mut().unwrap();
        args.push(json!("--serve-at-root"));
        // A stream with a gap between its events, so that generation has a time to divide by.
        args.extend([json!("--stream-gap-ms"), json!("25")]);
        // A definition that names its port by another option of its engine's: the stand-in
        // engine listens on the port it is handed after `--port`.
        if !args.contains(&json!("--port")) {
            args.extend([json!("--port"), json!("{port}")]);
        }
    }
    put(&mut files, "services", &services);
    let mut adapters = index(&files, "adapters");
    for item in adapters["items"].as_array_mut().unwrap() {
        item["adapter"]["path_prefix"] = json!(SERVED);
    }
    put(&mut files, "adapters", &adapters);
    // The benchmark profiles without what they require of the machine's load.
    let mut bench = index(&files, "bench");
    for item in bench["items"].as_array_mut().unwrap() {
        item.as_object_mut().unwrap().remove("require");
    }
    put(&mut files, "bench", &bench);

    // This machine, with the bandwidth a full probe measures.
    let mut machine: Value = serde_json::from_str(include_str!(
        "../../fire-probe/tests/profiles/this-machine.json"
    ))
    .unwrap();
    machine["memory"]["measured_bandwidth_gbps"] = json!(16.0);
    let profile = work.path().join("profile.json");
    std::fs::write(&profile, serde_json::to_vec(&machine).unwrap()).unwrap();

    // What the plan asks for: each engine's archive, the folder it is unpacked to, the programs
    // started from it and the definitions that start them.
    let first = synced(work.path(), "read-plan", &files, &hosts, number);
    let planned = fire()
        .args(["plan", "--intent", "balanced", "--brain", "none", "--json"])
        .args(["--slots", slots])
        .arg("--profile")
        .arg(&profile)
        .arg("--state-dir")
        .arg(&first)
        .output()
        .unwrap();
    let said = format!("{}{}", out(&planned), err(&planned));
    assert_eq!(
        code(&planned),
        0,
        "{}",
        &said[said.len().saturating_sub(3000)..]
    );
    let review: Value = serde_json::from_slice(&planned.stdout).unwrap();
    let actions = review["actions"].as_array().unwrap();
    let builtin = fire_types::BuiltinAction::StoreModel.as_str();
    let definitions_of = |id: &Value| -> Value {
        services["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["service"].clone())
            .find(|service| service["id"] == *id)
            .unwrap()
    };
    let recipes = index(&files, "recipes");
    let standin = std::fs::read(standin_program()).unwrap();
    for (at, fetch) in actions.iter().enumerate() {
        if fetch["kind"] != "fetch" || fetch["step"]["recipe"] == builtin {
            continue;
        }
        let pin = fetch["downloads"][0]["artifact"]
            .as_str()
            .unwrap()
            .to_owned();
        let engine = fetch["step"]["recipe"]
            .as_str()
            .unwrap()
            .split('/')
            .next()
            .unwrap()
            .to_owned();
        let dest = actions[at..]
            .iter()
            .find(|action| action["kind"] == "unpack")
            .unwrap()["writes"][0]
            .as_str()
            .unwrap()
            .to_owned();
        // Each program under the folder, with the definitions that start it.
        let mut programs: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for action in actions {
            let Some(bin) = action["launches"]["bin"].as_str() else {
                continue;
            };
            if !bin.starts_with(&format!("{dest}/")) {
                continue;
            }
            let started = programs.entry(bin.to_owned()).or_default();
            if action["kind"] == "service" {
                let definition = definitions_of(&action["service"]);
                if !started.contains(&definition) {
                    started.push(definition);
                }
            }
        }
        let of_engine: Vec<Value> = recipes["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|item| item["recipe"].clone())
            .filter(|recipe| recipe["subject"] == json!(engine))
            .collect();
        let mut entries = Vec::new();
        for (program, definitions) in &programs {
            let inside = program.strip_prefix(&format!("{dest}/")).unwrap();
            entries.push((inside.to_owned(), standin.clone()));
            entries.push((
                format!("{inside}.routes"),
                made_up_routes(definitions, &of_engine).into_bytes(),
            ));
        }
        let archive = zip_stored(&entries);
        let name = pin_to(&mut artifacts, &pin, &archive);
        std::fs::write(source.join(name), archive).unwrap();
    }
    put(&mut files, "artifacts", &artifacts);
    let root = synced(work.path(), "slots", &files, &hosts, number);
    Fixture {
        _work: work,
        slots,
        root,
        profile,
        source,
    }
}

/// The notes of the journal with `code`, in order.
fn noted<'a>(journal: &'a [Value], code: &str) -> Vec<&'a Value> {
    journal
        .iter()
        .filter(|line| line["kind"] == "note" && line["outputs"]["code"] == code)
        .collect()
}

#[test]
fn a_speech_slot_alone_stays_loaded_for_its_benchmark_and_verification() {
    // A-F09-90. A lone slot has no cold-load budget, even when the policy would
    // load that same slot on demand in a setup with more than one model.
    for slot in ["stt", "tts"] {
        let fixture = fixture(slot);
        let done = fixture.setup();
        assert_eq!(code(&done), 0, "{slot}: {}{}", out(&done), err(&done));
        let active: Value =
            serde_json::from_slice(&std::fs::read(fixture.root.join("active.json")).unwrap())
                .unwrap();
        assert_eq!(active["slots"].as_array().unwrap().len(), 1);
        assert_eq!(active["slots"][0]["slot"], slot);
        assert_eq!(active["slots"][0]["resident"], true);
        let journal = read_lines(
            &fixture
                .root
                .join("runs")
                .join(active["run_id"].as_str().unwrap())
                .join("journal.jsonl"),
        );
        for event in ["unloaded", "loaded", "loaded_by_request"] {
            assert_eq!(noted(&journal, event).len(), 0, "{slot}: {event}");
        }
        assert!(journal.iter().any(|line| line["state"] == "VERIFY"));
        let http_ok = |line: &&Value| line["kind"] == "result" && line["outputs"]["status"] == 200;
        if slot == "stt" {
            // This release checks health and recognition as part of the service start.
            let checks = journal
                .iter()
                .filter(http_ok)
                .filter(|line| line["state"] == "EXECUTE");
            assert_eq!(checks.count(), 2);
        } else {
            // Synthesis is checked through the endpoint after the benchmark. This
            // request used to find the service unloaded and unable to start again.
            let records = noted(&journal, "bench_record");
            assert_eq!(records.len(), 1);
            assert_eq!(records[0]["state"], "BENCH");
            assert_eq!(records[0]["outputs"]["metric"], "tts_rtf");
            assert!(records[0]["outputs"]["value"].is_number());
            assert!(journal.iter().filter(http_ok).any(|line| {
                line["state"] == "VERIFY" && line["outputs"]["through"] == "endpoint"
            }));
        }
    }
}

#[test]
#[allow(clippy::too_many_lines)]
fn several_slots_are_measured_as_they_will_be_served() {
    let fixture = fixture(SLOTS);
    let done = fixture.setup();
    let said = format!("{}{}", out(&done), err(&done));
    let tail = &said[said.len().saturating_sub(6000)..];
    assert_eq!(code(&done), 0, "{tail}");
    let runs: Vec<String> = std::fs::read_dir(fixture.root.join("runs"))
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    let run = runs.last().unwrap();
    let folder = fixture.root.join("runs").join(run);
    let plan: Value =
        serde_json::from_slice(&std::fs::read(folder.join("plan.json")).unwrap()).unwrap();
    let on_demand: Vec<String> = plan["residency"]["on_demand"]
        .as_array()
        .unwrap()
        .iter()
        .map(|slot| slot.as_str().unwrap().to_owned())
        .collect();
    assert!(!on_demand.is_empty(), "{plan}");
    let journal = read_lines(&folder.join("journal.jsonl"));
    let state_of = |line: &Value| line["state"].as_str().unwrap().to_owned();

    // Every slot measured once, in `BENCH`, through the run's own endpoint.
    let added = noted(&journal, "bench_record");
    assert_eq!(added.len(), 5, "{added:?}");
    assert!(added.iter().all(|line| state_of(line) == "BENCH"));
    let records = read_lines(&fixture.root.join("bench").join("results.jsonl"));
    let slot_of = |service: &Value| -> String {
        journal
            .iter()
            .find(|line| {
                line["kind"] == "result"
                    && line["outputs"]["service_id"] == *service
                    && line["outputs"]["slot"].is_string()
            })
            .map(|line| line["outputs"]["slot"].as_str().unwrap().to_owned())
            .unwrap()
    };
    let mut figures = BTreeMap::new();
    for record in &records {
        let slot = slot_of(&record["service_id"]);
        // Each slot's own figure, from the stand-in engine's answer on its own route.
        let kind = match slot.as_str() {
            "text" => "tg",
            "embeddings" => "emb_tps",
            "stt" => "asr_rtf",
            "tts" => "tts_rtf",
            "image" => "img_s",
            other => panic!("no slot {other}"),
        };
        let test = record["tests"]
            .as_array()
            .unwrap()
            .iter()
            .find(|test| test["test"] == kind)
            .unwrap();
        assert!(test["absent"].is_null(), "{slot}: {test}");
        let beside = record["row"]["conditions"]["engines_beside"].clone();
        figures.insert(slot, beside);
    }
    // A slot loaded on demand is measured beside the residents alone; the residents with each
    // other.
    let residents = 5 - on_demand.len();
    for (slot, beside) in &figures {
        let expected = if on_demand.contains(slot) {
            residents
        } else {
            residents - 1
        };
        assert_eq!(beside, &json!(expected), "{slot}");
    }

    // Each slot loaded on demand: unloaded once its own actions were done, loaded through the
    // endpoint for its benchmark, unloaded after it; one load at a time, so every load is
    // followed by its unload before the next.
    let loads: Vec<&Value> = journal
        .iter()
        .filter(|line| {
            line["kind"] == "note"
                && (line["outputs"]["code"] == "loaded" || line["outputs"]["code"] == "unloaded")
        })
        .collect();
    let mut loaded: Option<String> = None;
    for line in &loads {
        let slot = line["outputs"]["slot"].as_str().unwrap().to_owned();
        assert!(on_demand.contains(&slot), "{line}");
        assert_eq!(line["outputs"]["ok"], json!(true), "{line}");
        if line["outputs"]["code"] == "loaded" {
            assert_eq!(loaded, None, "two loads overlap: {line}");
            loaded = Some(slot);
        } else if loaded.as_ref() == Some(&slot) {
            loaded = None;
        }
    }
    let unloaded_in_execute = loads
        .iter()
        .filter(|line| line["outputs"]["code"] == "unloaded" && state_of(line) == "EXECUTE")
        .count();
    assert_eq!(unloaded_in_execute, on_demand.len());
    let loaded_in_bench = noted(&journal, "loaded")
        .iter()
        .filter(|line| state_of(line) == "BENCH")
        .count();
    assert_eq!(loaded_in_bench, on_demand.len());

    // `VERIFY` asks each of them once by a request, which loads it.
    let reloaded = noted(&journal, "loaded_by_request");
    assert_eq!(reloaded.len(), on_demand.len(), "{reloaded:?}");
    for line in &reloaded {
        assert_eq!(state_of(line), "VERIFY");
        assert_eq!(line["outputs"]["ok"], json!(true), "{line}");
        assert!(line["outputs"]["load_wait_ms"].is_u64(), "{line}");
    }
    // A check of a slot loaded on demand, asked once it was unloaded, loaded it first.
    let checked_loaded = journal
        .iter()
        .filter(|line| line["kind"] == "result" && line["outputs"]["loaded"] == json!(true))
        .count();
    assert!(checked_loaded >= 1, "no check loaded its instance");

    // `active.json` carries the residency and the budgets.
    let active: Value =
        serde_json::from_slice(&std::fs::read(fixture.root.join("active.json")).unwrap()).unwrap();
    assert_eq!(active["slots"].as_array().unwrap().len(), 5);
    assert!(
        !active["devices"].as_array().unwrap().is_empty(),
        "{active}"
    );
    for slot in active["slots"].as_array().unwrap() {
        let name = slot["slot"].as_str().unwrap().to_owned();
        assert_eq!(
            slot["resident"],
            json!(!on_demand.contains(&name)),
            "{slot}"
        );
    }

    // Nothing of the run is left running.
    let stopped = fire()
        .args(["status", "--json", "--state-dir"])
        .arg(&fixture.root)
        .output()
        .unwrap();
    assert_eq!(code(&stopped), 0, "{}", err(&stopped));
}
