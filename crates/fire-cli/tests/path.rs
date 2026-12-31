// SPDX-License-Identifier: Apache-2.0
//! The first path, through the built binary (spec F04, §7): rows E1–E5 and E7, and the
//! failures X2, X5, X10 and X12, each followed by an undo in both forms.
//!
//! What stands in for what, exactly:
//!
//! - *The release* is a copy of the compiled release the evaluation harness carries, built
//!   and signed here by the knowledge-base client's own builder and synced with `--kb-source`
//!   and `--kb-keys`, so it is trusted for development and for nothing else. Five things of
//!   it are changed, and nothing else: the pin of the engine's archive and the pin of every
//!   model file state the size and SHA-256 of bytes this test makes; the threshold above
//!   which a download needs consent is lowered, so that this small path needs the consent the
//!   real one needs; the service definition is handed two more arguments, which the
//!   stand-in engine reads and a real engine never sees; and the engine's adapter is told the
//!   prefix under which the stand-in engine serves what a client of Fire asks.
//! - *The engine's archive* is made here, in the format its pin states. *The program* in it,
//!   at every path the recipes and the service definition name, is the stand-in engine of
//!   this workspace. *The model* is 64 KiB of made-up bytes; no model is loaded.
//! - *The hosts* are a folder, through `--artifact-source`. Nothing asks a host.
//! - *The machine* is a recorded profile of the evaluation set, handed in with `--profile`,
//!   so that the path is the same on whatever machine runs the test.
//! - *What the engine answers* is written beside the program from the release's own data:
//!   every route the definition's probes and the recipes' checks ask, answering — where a
//!   check compares with a parameter — the value the program was **started with**.
//!
//! Because every model file is 64 KiB here, the plan's choice, its context and its estimates
//! are not the real path's. What is checked is that whatever the plan says is what is
//! carried out and what reaches the engine.
//!
//! A row that measures states two more things of its release, each where the row says so:
//! the benchmark profile's requirement of the machine's **load** is left out — the test
//! machine builds other things while it runs, and only a measurement whose requirement held
//! calibrates or wins a tuning — and, for the rows of the tuning, the value a knob of the
//! release's tuning article is tried with, the time box of its policy, and an argument that
//! hands the stand-in engine the knob's value as the gap between two events of a stream, so
//! that a knob makes a difference the benchmark can see.
//!
//! So this shows that `fire setup` plans, asks, fetches, verifies, unpacks, starts, checks,
//! measures, calibrates, tunes and publishes, and that `fire undo` takes all of it back,
//! through the real commands, the real executor, launcher, supervisor and loopback client. It
//! does **not** show that the real engine starts or that a real model answers: neither has
//! ever been run here.
//!
//! Every state root is a folder the test makes and removes. The only programs started are
//! `fire` and the stand-in engine, and the engine keeps a connection to a listener of this
//! test open for as long as it lives: that connection is the handle by which each test sees
//! that nothing it started is left.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::{BufRead, BufReader, Read, Write as _};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use fire_kb::test_support::{BundleBuilder, TestKey, canonical};
use fire_kb::verify::sha256_hex;
use serde_json::{Value, json};

/// A listing of a state root: path, size, SHA-256.
type Listing = BTreeMap<String, (u64, String)>;
/// The files of a bundle.
type Files = BTreeMap<String, Vec<u8>>;

/// The machine of the evaluation set the path is planned for.
const MACHINE: &str = "desktop-16gb";
/// The consent this path needs.
const CONSENT: &str = "large_download";
/// The prefix under which the stand-in engine serves what a client of Fire asks.
const SERVED: &str = "/standin";

/// A `fire` command with the variables that could point at a real state root removed.
fn fire() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fire"));
    command
        .env_remove("FIRE_STATE_DIR")
        .env_remove("FIRE_SCOPE")
        .stdin(Stdio::null());
    command
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("the process exited by itself")
}

fn out(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn err(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn document(output: &Output) -> Value {
    let text = out(output);
    serde_json::from_str(text.trim_end())
        .unwrap_or_else(|error| panic!("not one JSON document ({error}): {text:?}"))
}

/// Every file under `root`, with its size and digest. With `records` false the records that
/// only grow are left out: the runs' folders, the ownership manifest, the lock.
fn walk(root: &Path, records: bool) -> Listing {
    fn inner(root: &Path, folder: &Path, records: bool, out: &mut Listing) {
        for entry in std::fs::read_dir(folder).unwrap() {
            let path = entry.unwrap().path();
            let name = path
                .strip_prefix(root)
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            // `bench` holds the benchmark's records, a file that only grows (D-F06-34);
            // `telemetry` the events of local telemetry, record files too (spec F18, D-F18-8).
            let record = [
                "runs",
                "tmp",
                "ownership.jsonl",
                "lock",
                "lock.json",
                "bench",
                "telemetry",
            ];
            if !records && record.contains(&name.as_str()) {
                continue;
            }
            if path.is_dir() {
                // A folder below a root folder is compared like a file: an undo leaves none
                // that an effect made. A root folder (`engines`, `store`, …) may stay.
                if name.contains('/') {
                    out.insert(format!("{name}/"), (0, "folder".to_owned()));
                }
                inner(root, &path, records, out);
            } else {
                let bytes = std::fs::read(&path).unwrap();
                out.insert(name, (bytes.len() as u64, sha256_hex(&bytes)));
            }
        }
    }
    let mut out = Listing::new();
    inner(root, root, records, &mut out);
    out
}

/// The listing an undo is compared with: everything but the records.
fn listing(root: &Path) -> Listing {
    walk(root, false)
}

/// Asserts that a state root lists what is expected, naming only what differs.
fn listed(root: &Path, expected: &Listing) {
    let now = listing(root);
    let differs: Vec<&String> = now
        .keys()
        .chain(expected.keys())
        .filter(|path| now.get(*path) != expected.get(*path))
        .collect();
    assert!(differs.is_empty(), "the listing differs in {differs:?}");
}

/// The runs of a root, oldest first.
fn runs(root: &Path) -> Vec<String> {
    let mut found: Vec<String> = std::fs::read_dir(root.join("runs"))
        .map(|entries| {
            entries
                .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    found.sort();
    found
}

fn read_json(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap_or_else(|error| {
        panic!("{}: {error}", path.display());
    }))
    .unwrap()
}

/// The lines of a file of JSON lines.
fn read_lines(path: &Path) -> Vec<Value> {
    std::fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

// ── the stand-in engine, held by a connection ────────────────────────────────

/// Every process that said who it is on `listener`, until `count` have. It is asked after the
/// command that started them has ended, so each has connected already; the bound is there so
/// that a process that was never started fails the test instead of holding it.
fn callers(listener: &TcpListener, count: usize) -> Vec<TcpStream> {
    listener.set_nonblocking(true).unwrap();
    let started = Instant::now();
    let mut streams = Vec::new();
    while streams.len() < count && started.elapsed() < Duration::from_secs(60) {
        match listener.accept() {
            Ok((stream, _)) => {
                stream.set_nonblocking(false).unwrap();
                streams.push(stream);
            }
            Err(_) => std::thread::sleep(Duration::from_millis(20)),
        }
    }
    streams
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

/// Whether the process at the other end has ended: its end of the connection is closed.
fn has_ended(mut stream: TcpStream) -> bool {
    stream
        .set_read_timeout(Some(Duration::from_secs(60)))
        .unwrap();
    let mut rest = Vec::new();
    match stream.read_to_end(&mut rest) {
        Ok(_) => true,
        Err(error) => !matches!(
            error.kind(),
            std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
        ),
    }
}

/// The stand-in engine's program, built now if it is not built yet.
///
/// The crate that holds it has this as a function. This crate does not depend on it, not
/// even for its tests, because the binary's own crate names the stand-in engine nowhere in
/// its manifest; so the build tool is asked for the program here, as that function asks it.
/// A build that has nothing to do answers in a fraction of a second.
fn standin_program() -> PathBuf {
    static BUILT: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    BUILT
        .get_or_init(|| {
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
        })
        .clone()
}

/// The package and the program of the stand-in engine.
const STANDIN: &str = "fire-standin-engine";

/// The file a stand-in engine at `program` reads its made-up routes from: the program's own
/// path with `.routes` after it.
fn routes_file(program: &str) -> String {
    format!("{program}.routes")
}

// ── the release, the archive, the routes ─────────────────────────────────────

/// A zip archive of `entries`, each stored as it is, made as a system without file modes
/// makes one.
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
        directory.extend(short(0));
        directory.extend(short(0));
        directory.extend(short(0));
        directory.extend(short(0));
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

/// Every file under `folder` that is an index or a file of the bundle, by its bundle path.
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

/// The argument a definition hands one parameter of a recipe in: the element before the
/// reference to it.
fn argument_of(definition: &Value, param: &str) -> String {
    let args = definition["exec"]["args"].as_array().unwrap();
    let at = args
        .iter()
        .position(|arg| arg == &json!(format!("{{{param}}}")))
        .unwrap_or_else(|| panic!("the definition hands `{param}` to the program"));
    args[at - 1].as_str().unwrap().to_owned()
}

/// The parameter of the engine's recipes a condition holds for.
fn param_where(recipes: &[Value], holds: &dyn Fn(&Value) -> bool) -> String {
    recipes
        .iter()
        .filter_map(|recipe| recipe["params"].as_object())
        .flat_map(|params| params.iter())
        .find(|(_, param)| holds(param))
        .map(|(name, _)| name.clone())
        .expect("the engine's recipes have such a parameter")
}

/// The routes the stand-in engine answers besides its own, written from the release's own
/// data: every route the definition's probes and the recipes' checks ask, each with the
/// status that is expected and a body in which the member that is compared holds — where the
/// check compares with a parameter — the value the program was started with.
fn made_up_routes(definition: &Value, recipes: &[Value]) -> String {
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
            (Some(param), _) => {
                let argument = argument_of(definition, param);
                let number = params.is_some_and(|params| params[param]["type"] == "int");
                let marker = format!("@@{argument}@@");
                given.push(if number {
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
    made_up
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
    // On Live media the boot service prepares staging on the persistent store
    // before Fire starts. Include it in the baseline so undo must preserve the
    // directory and still remove every file the recipe created inside it.
    if fire_store::DOWNLOADS.starts_with("store/") {
        std::fs::create_dir_all(root.join(fire_store::DOWNLOADS)).unwrap();
    }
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

/// One made-up file, by the place of its pin in the index: 64 KiB, different for each.
fn made_up_bytes(seed: usize) -> Vec<u8> {
    (0..64 * 1024_usize)
        .map(|at| u8::try_from((at * 31 + seed * 7 + 3) % 251).unwrap())
        .collect()
}

/// One pinned file the test makes: the pin's id, its bytes, and the name it is fetched by.
struct Pinned {
    id: String,
    bytes: Vec<u8>,
    name: String,
}

/// Everything the rows work with.
struct Fixture {
    _work: tempfile::TempDir,
    root: PathBuf,
    profile: PathBuf,
    source: PathBuf,
    /// The listing after `fire state init` and `fire kb sync`.
    s0: Listing,
    /// The engine's processes say who they are here, and hold on for as long as they live.
    listener: TcpListener,
    archive: Pinned,
    model: Pinned,
    /// Where the archive is unpacked, and the programs in it, relative to the state root.
    programs: Vec<String>,
    context: u64,
    definition: Value,
    recipes: Vec<Value>,
}

/// Sets the pin `id` of an artifacts index to `bytes`, and gives back the name it is fetched
/// by: the last segment of its address.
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

/// The fixture. `switches` are handed to the stand-in engine beside what the definition
/// hands it: how a row tells it to fail.
#[allow(clippy::too_many_lines)]
fn fixture_with(switches: &[&str], prefix: &str) -> Fixture {
    fixture_edited(switches, prefix, &|_| {})
}

/// The fixture, with `edit` applied to the release's files last: after the routes the
/// stand-in engine answers were written from them.
#[allow(clippy::too_many_lines)]
fn fixture_edited(switches: &[&str], prefix: &str, edit: &dyn Fn(&mut Files)) -> Fixture {
    // Windows can return an 8.3 alias for the temporary directory. The helper
    // rejects short names even with a simulated OS. Give the fixture a resolved
    // parent so it exercises the requested action with the normal checks intact.
    #[cfg(windows)]
    let work = tempfile::tempdir_in(std::env::temp_dir().canonicalize().unwrap()).unwrap();
    #[cfg(not(windows))]
    let work = tempfile::tempdir().unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();

    // The compiled release, read out of a root the harness synced it into.
    let harness = fire_eval::fixtures::sync_release(
        &fire_eval::fixtures::release_dir(fire_eval::fixtures::RELEASE),
        &work.path().join("read"),
    )
    .unwrap();
    let compiled = harness.kb.release().unwrap();
    let (number, hosts) = (compiled.release(), compiled.manifest().hosts.clone());
    let unpacked = harness.kb.store().release_dir(number).unwrap();
    let mut files = Files::new();
    bundle_files(&unpacked, &unpacked, &mut files);
    drop(harness);

    // The model files: every pin states made-up bytes of its own, so that whichever the plan
    // chooses is one this test can serve.
    let model_kind = serde_json::to_value(fire_types::kb::PinKind::ModelFile).unwrap();
    let mut artifacts = index(&files, "artifacts");
    let models: Vec<String> = artifacts["items"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|item| item["pin"]["kind"] == model_kind)
        .map(|item| item["pin"]["id"].as_str().unwrap().to_owned())
        .collect();
    let mut model_names = BTreeMap::new();
    for (seed, id) in models.iter().enumerate() {
        let name = pin_to(&mut artifacts, id, &made_up_bytes(seed));
        model_names.insert(id.clone(), (seed, name));
    }
    put(&mut files, "artifacts", &artifacts);
    // The consent a real download of this path needs is asked of this small one too.
    let mut policy = index(&files, "policy");
    policy["thresholds"]["large_download_bytes"] = json!(1024);
    put(&mut files, "policy", &policy);
    // The stand-in engine is told to say who it is, and whatever the row adds.
    let mut services = index(&files, "services");
    let held = listener.local_addr().unwrap().to_string();
    for item in services["items"].as_array_mut().unwrap() {
        let args = item["service"]["exec"]["args"].as_array_mut().unwrap();
        args.extend(["--hold", held.as_str()].iter().map(|arg| json!(arg)));
        args.extend(switches.iter().map(|arg| json!(arg)));
        // It reaches the test on the loopback address, and its definition says so (spec F10,
        // D-F10-65).
        item["service"]["hardening"]["network"] = json!("loopback");
    }
    put(&mut files, "services", &services);
    // The adapter is told where the engine serves what a client of Fire asks.
    let mut adapters = index(&files, "adapters");
    for item in adapters["items"].as_array_mut().unwrap() {
        item["adapter"]["path_prefix"] = json!(prefix);
    }
    put(&mut files, "adapters", &adapters);

    let recorded = fire_eval::fixtures::machines(&fire_eval::fixtures::eval_dir())
        .unwrap()
        .into_iter()
        .find(|found| found.name == MACHINE)
        .unwrap();
    let profile = work.path().join("profile.json");
    std::fs::write(&profile, serde_json::to_vec(&recorded.profile).unwrap()).unwrap();

    // What the plan asks for, read from a plan: the archive, the folder, the programs, the
    // model, the service.
    let first = synced(work.path(), "read-plan", &files, &hosts, number);
    let planned = fire()
        .args(["plan", "--intent", "balanced", "--brain", "none", "--json"])
        .arg("--profile")
        .arg(&profile)
        .arg("--state-dir")
        .arg(&first)
        .output()
        .unwrap();
    assert_eq!(code(&planned), 0, "{}{}", out(&planned), err(&planned));
    let review = document(&planned);
    let actions = review["actions"].as_array().unwrap();
    let builtin = fire_types::BuiltinAction::StoreModel.as_str();
    let engine_pin = actions
        .iter()
        .find(|action| action["kind"] == "fetch" && action["step"]["recipe"] != builtin)
        .unwrap()["downloads"][0]["artifact"]
        .as_str()
        .unwrap()
        .to_owned();
    let dest = actions
        .iter()
        .find(|action| action["kind"] == "unpack")
        .unwrap()["writes"][0]
        .as_str()
        .unwrap()
        .to_owned();
    let mut programs: Vec<String> = actions
        .iter()
        .filter_map(|action| action["launches"]["bin"].as_str())
        .map(str::to_owned)
        .collect();
    programs.sort();
    programs.dedup();
    let slot = &review["plan"]["slots"][0];
    let model_id = slot["artifact"].as_str().unwrap().to_owned();
    let definition_id = actions
        .iter()
        .find(|action| action["kind"] == "service")
        .unwrap()["service"]
        .clone();
    let definition = services["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["service"].clone())
        .find(|service| service["id"] == definition_id)
        .unwrap();
    let recipes: Vec<Value> = index(&files, "recipes")["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["recipe"].clone())
        .filter(|recipe| recipe["subject"] == slot["engine"])
        .collect();

    // The archive: the stand-in engine at every path a program is started from, with the
    // routes it answers beside it.
    let made_up = made_up_routes(&definition, &recipes);
    let standin = std::fs::read(standin_program()).unwrap();
    let mut entries = Vec::new();
    for program in &programs {
        let inside = program.strip_prefix(&format!("{dest}/")).unwrap();
        entries.push((inside.to_owned(), standin.clone()));
        entries.push((routes_file(inside), made_up.clone().into_bytes()));
    }
    let format = artifacts["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["pin"]["id"] == json!(engine_pin))
        .unwrap()["pin"]["format"]
        .clone();
    assert_eq!(format, "zip", "the test packs no other archive");
    let archive = zip_stored(&entries);
    let archive_name = pin_to(&mut artifacts, &engine_pin, &archive);
    put(&mut files, "artifacts", &artifacts);

    edit(&mut files);
    let root = synced(work.path(), "path", &files, &hosts, number);
    let source = work.path().join("source");
    std::fs::create_dir_all(&source).unwrap();
    let (seed, model_name) = model_names[&model_id].clone();
    let model = made_up_bytes(seed);
    std::fs::write(source.join(&archive_name), &archive).unwrap();
    std::fs::write(source.join(&model_name), &model).unwrap();
    Fixture {
        s0: listing(&root),
        root,
        profile,
        source,
        listener,
        archive: Pinned {
            id: engine_pin,
            bytes: archive,
            name: archive_name,
        },
        model: Pinned {
            id: model_id,
            bytes: model,
            name: model_name,
        },
        programs,
        context: slot["context"].as_u64().unwrap(),
        definition,
        recipes,
        _work: work,
    }
}

/// The fixture, with the adapter naming the prefix the stand-in engine serves under.
fn fixture(switches: &[&str]) -> Fixture {
    fixture_with(switches, SERVED)
}

/// The release's benchmark profiles without what they require of the machine's **load**: the
/// test machine builds other things while it runs, and a measurement whose requirement did not
/// hold calibrates nothing and wins no tuning. What else a profile requires stays.
fn without_the_load_requirement(files: &mut Files) {
    let mut bench = index(files, "bench");
    for item in bench["items"].as_array_mut().unwrap() {
        if let Some(all) = item["require"]["all"].as_array_mut() {
            all.retain(|term| {
                !term["fact"]
                    .as_str()
                    .unwrap_or_default()
                    .starts_with("load.")
            });
        }
    }
    put(files, "bench", &bench);
}

/// Every recipe of a release's files.
fn recipes_of(files: &Files) -> Vec<Value> {
    index(files, "recipes")["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["recipe"].clone())
        .collect()
}

/// The parameter of the engine's recipes that the release's tuning article varies and that a
/// count of the machine's cores gives: the knob these rows try.
fn tuned_knob(files: &Files) -> String {
    param_where(&recipes_of(files), &|param| {
        param["fact"]
            .as_str()
            .is_some_and(|fact| fact.starts_with("cpu.cores."))
    })
}

/// The release's tuning data as a row states it: the knob tried with `values` besides the
/// plan's own, a time box of `box_seconds` in the policy (absent: none), and — with `gap` — the
/// knob's value handed to the stand-in engine as the gap between two events of a stream, in
/// milliseconds, so that the knob makes a difference the benchmark sees.
fn tuning_stated(files: &mut Files, values: &[u64], box_seconds: Option<u64>, gap: bool) {
    without_the_load_requirement(files);
    let knob = tuned_knob(files);
    let mut articles = index(files, "articles");
    let mut tuned = 0;
    for item in articles["items"].as_array_mut().unwrap() {
        if item["meta"]["type"] != "tuning" {
            continue;
        }
        for stated in item["meta"]["knobs"].as_array_mut().unwrap() {
            if stated["id"] == json!(knob) {
                let stated = stated.as_object_mut().unwrap();
                stated.remove("values_from");
                stated.remove("range");
                stated.insert("values".to_owned(), json!(values));
                tuned += 1;
            }
        }
    }
    assert_eq!(
        tuned, 1,
        "one tuning article of the release varies `{knob}`"
    );
    put(files, "articles", &articles);
    let mut policy = index(files, "policy");
    match box_seconds {
        Some(seconds) => policy["thresholds"]["tuning"]["budget_seconds"] = json!(seconds),
        None => {
            policy["thresholds"]["tuning"]
                .as_object_mut()
                .unwrap()
                .remove("budget_seconds");
        }
    }
    put(files, "policy", &policy);
    if gap {
        let mut services = index(files, "services");
        for item in services["items"].as_array_mut().unwrap() {
            let args = item["service"]["exec"]["args"].as_array_mut().unwrap();
            args.extend([json!("--stream-gap-ms"), json!(format!("{{{knob}}}"))]);
        }
        put(files, "services", &services);
    }
}

/// A second knob for the release's tuning, `gap_percent` (spec F06, A-F06-67): a parameter of
/// the recipe the threads are, with a default of 100, handed to the stand-in engine as the share
/// of the gap between two tokens it keeps, tried with `values`. It is stated as a knob that may
/// change the answer, with the definition's own proof as its check, so that the record kept
/// carries the check (D-F06-109). The name is the test's own: nothing in Fire knows it.
fn second_knob(files: &mut Files, values: &[u64]) {
    const SECOND: &str = "gap_percent";
    let knob = tuned_knob(files);
    let mut recipes = index(files, "recipes");
    for item in recipes["items"].as_array_mut().unwrap() {
        let params = item["recipe"]["params"].as_object_mut().unwrap();
        if params.contains_key(&knob) {
            params.insert(
                SECOND.to_owned(),
                json!({ "type": "int", "range": { "min": 1, "max": 100 }, "default": 100,
                        "from": "user", "describe": "The share of the gap the stand-in keeps." }),
            );
        }
    }
    put(files, "recipes", &recipes);
    let mut services = index(files, "services");
    let mut proof = None;
    for item in services["items"].as_array_mut().unwrap() {
        proof = proof.or_else(|| item["service"]["proof"].get(0).cloned());
        let args = item["service"]["exec"]["args"].as_array_mut().unwrap();
        args.extend([
            json!("--stream-gap-percent"),
            json!(format!("{{{SECOND}}}")),
        ]);
    }
    put(files, "services", &services);
    let mut articles = index(files, "articles");
    for item in articles["items"].as_array_mut().unwrap() {
        if item["meta"]["type"] == "tuning" {
            item["meta"]["knobs"].as_array_mut().unwrap().push(json!({
                "id": SECOND, "values": values, "basis": "proposal",
                "note": "The test's own.", "answer": "may_change",
                "memory": "none", "check": [proof.clone().unwrap()]
            }));
        }
    }
    put(files, "articles", &articles);
}

/// One request to a server on the loopback address, with a key, answered whole.
struct Answer {
    status: u16,
    head: String,
    body: String,
}

fn completion(port: u16, key: &str, body: &Value) -> Answer {
    completion_of(port, key, body.to_string().as_bytes())
}

/// One chat request to the model endpoint with a key, of exactly `body`'s bytes, answered whole.
fn completion_of(port: u16, key: &str, body: &[u8]) -> Answer {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(120)))
        .unwrap();
    write!(
        stream,
        "POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer \
         {key}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n",
        body.len()
    )
    .unwrap();
    stream.write_all(body).unwrap();
    let mut text = String::new();
    let _ = stream.read_to_string(&mut text);
    let (head, body) = text.split_once("\r\n\r\n").expect("an HTTP response");
    Answer {
        status: head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        head: head.to_owned(),
        body: body.to_owned(),
    }
}

/// A process a test started, ended and waited for when the test lets go of it — however the
/// test ends, so that a failed assertion leaves nothing running.
struct Started(std::process::Child);

impl Drop for Started {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The first line a child prints on its standard output, waited for: the line is the event.
fn first_line(child: &mut std::process::Child) -> String {
    let output = child.stdout.take().unwrap();
    let (said, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut line = String::new();
        let _ = BufReader::new(output).read_line(&mut line);
        let _ = said.send(line);
    });
    match heard.recv_timeout(Duration::from_secs(300)) {
        Ok(line) if !line.is_empty() => line,
        _ => {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the command never printed its first line");
        }
    }
}

impl Fixture {
    /// `fire <command…> --state-dir <root>`.
    fn fire(&self, args: &[&str]) -> Output {
        fire()
            .args(args)
            .arg("--state-dir")
            .arg(&self.root)
            .output()
            .unwrap()
    }

    /// `fire setup --intent balanced` for the recorded machine, from the folder.
    fn setup(&self, more: &[&str]) -> Output {
        fire()
            .args(["setup", "--intent", "balanced", "--brain", "none"])
            .arg("--profile")
            .arg(&self.profile)
            .arg("--artifact-source")
            .arg(&self.source)
            .args(more)
            .arg("--state-dir")
            .arg(&self.root)
            .output()
            .unwrap()
    }

    /// The plan approved and its consent given.
    fn setup_agreed(&self, more: &[&str]) -> Output {
        let mut args = vec!["--yes", "--consent", CONSENT];
        args.extend(more);
        self.setup(&args)
    }

    fn run_file(&self, run: &str, name: &str) -> PathBuf {
        self.root.join("runs").join(run).join(name)
    }

    /// `S0`, and exactly the files that hold the kept model, with the folders they are in.
    fn s0_with(&self, kept: &[String]) -> Listing {
        let now = listing(&self.root);
        let mut expected = self.s0.clone();
        for path in kept {
            expected.insert(path.clone(), now[path].clone());
            // Every folder above it, below its root folder.
            let parts: Vec<&str> = path.split('/').collect();
            for depth in 2..parts.len() {
                let folder = format!("{}/", parts[..depth].join("/"));
                expected.insert(folder, (0, "folder".to_owned()));
            }
        }
        expected
    }

    /// Undoes everything, in both forms, and compares the listing after each (spec F04, §7):
    /// `S0` and exactly the files of `kept_models` models, then `S0` alone.
    fn undone_in_both_forms(&self, kept_models: usize) {
        let first = self.fire(&["undo", "--all", "--json"]);
        assert_eq!(code(&first), 0, "{}{}", out(&first), err(&first));
        let kept: Vec<String> = document(&first)["runs"]
            .as_array()
            .unwrap()
            .iter()
            .flat_map(|run| run["kept"].as_array().unwrap().clone())
            .flat_map(|kept| kept["files"].as_array().unwrap().clone())
            .map(|file| file.as_str().unwrap().to_owned())
            .collect();
        assert_eq!(kept.len(), kept_models * 2, "{kept:?}");
        listed(&self.root, &self.s0_with(&kept));
        let second = self.fire(&["undo", "--all", "--models"]);
        assert_eq!(code(&second), 0, "{}{}", out(&second), err(&second));
        listed(&self.root, &self.s0);
        assert_eq!(callers_now(&self.listener), 0, "an undo started a process");
    }
}

/// Writes one transcript for the pull request's report, when a folder is named for them.
fn transcript(name: &str, text: &str) {
    // Only into a folder that is named in full and is there. A variable that is set and
    // empty once wrote these files beside the crate, where they were taken for its own.
    let folder = std::env::var_os("FIRE_PATH_TRANSCRIPT")
        .map(PathBuf::from)
        .filter(|folder| folder.is_absolute() && folder.is_dir());
    if let Some(folder) = folder {
        std::fs::write(folder.join(name), text).unwrap();
    }
}

// ── E1–E5, E7 ────────────────────────────────────────────────────────────────

/// E1: the plan lists every action in order, with its class, its downloads, its consent and
/// how it is undone; the root gains one run folder and nothing else.
fn e1_the_plan_lists_every_action(fixture: &Fixture) {
    let before = walk(&fixture.root, true);
    let planned = fire()
        .args(["plan", "--intent", "balanced", "--brain", "none", "--json"])
        .arg("--profile")
        .arg(&fixture.profile)
        .arg("--state-dir")
        .arg(&fixture.root)
        .output()
        .unwrap();
    assert_eq!(code(&planned), 0, "{}", err(&planned));
    let review = document(&planned);
    let actions = review["actions"].as_array().unwrap();
    let kinds: Vec<&str> = actions
        .iter()
        .map(|action| action["kind"].as_str().unwrap())
        .collect();
    let check = "http_check";
    assert_eq!(
        kinds,
        [
            "fetch", "unpack", "run", "run", "fetch", "service", "service", check, check, check,
            check, check, check
        ]
    );
    for (action, n) in actions.iter().zip(1_u64..) {
        assert_eq!(action["n"], json!(n));
        assert!(
            ["S0", "S1"].contains(&action["safety"].as_str().unwrap()),
            "no action of this path is above S1: {action}"
        );
        assert!(action["undo"].is_string());
    }
    for (at, pinned, undo) in [(0, &fixture.archive, "auto"), (4, &fixture.model, "kept")] {
        let download = &actions[at]["downloads"][0];
        assert_eq!(download["artifact"], json!(pinned.id));
        assert_eq!(download["bytes"], json!(pinned.bytes.len()));
        assert_eq!(actions[at]["consent"], json!([CONSENT]));
        assert_eq!(actions[at]["undo"], json!(undo));
    }
    assert!(review["plan"]["actions_sha256"].is_string());

    let after = walk(&fixture.root, true);
    let run = runs(&fixture.root).pop().unwrap();
    let new: Vec<&String> = after
        .keys()
        .filter(|path| !before.contains_key(*path))
        .collect();
    assert_ne!(new.len(), 0);
    for path in new {
        assert!(
            path.starts_with(&format!("runs/{run}/")),
            "a plan wrote {path}"
        );
    }
    assert_eq!(listing(&fixture.root), fixture.s0);
}

/// E2 and E3: a setup that is not approved, and one whose consent was not given, exit 16
/// with the reason, and write nothing but their plan.
fn e2_e3_nothing_is_done_without_approval_or_consent(fixture: &Fixture) {
    for (flags, named) in [
        (&["--json"][..], "not approved"),
        (&["--yes", "--json"], CONSENT),
    ] {
        let known = runs(&fixture.root);
        let refused = fixture.setup(flags);
        assert_eq!(code(&refused), 16, "{}{}", out(&refused), err(&refused));
        let error = &document(&refused)["error"];
        assert_eq!(error["code"], "approval_needed");
        assert_eq!(error["reason"], "CONSENT_MISSING");
        assert!(
            error["message"].as_str().unwrap().contains(named),
            "{error}"
        );
        // No stored artifact, no partial download, and no engine: nothing but the plan.
        assert_eq!(listing(&fixture.root), fixture.s0);
        assert_eq!(callers_now(&fixture.listener), 0);
        let now = runs(&fixture.root);
        assert_eq!(now.len(), known.len() + 1);
        let run = now.last().unwrap();
        let plan = read_json(&fixture.run_file(run, "plan.json"));
        assert!(plan.get("approval").is_none(), "{plan}");
        assert_eq!(
            read_json(&fixture.run_file(run, "run.json"))["state"],
            "REVIEW"
        );
        assert!(!fixture.run_file(run, "undo.jsonl").exists());
    }
    // A consent the plan does not need is a usage error, before anything is asked.
    let unneeded = fixture.setup(&["--yes", "--consent", "licence"]);
    assert_eq!(code(&unneeded), 2, "{}", err(&unneeded));
}

/// E4: the plan is carried out, and its events say so in order.
#[allow(clippy::too_many_lines)]
fn e4_the_plan_is_carried_out(fixture: &Fixture) -> String {
    let done = fixture.setup_agreed(&["--events", "ndjson"]);
    assert_eq!(code(&done), 0, "{}{}", out(&done), err(&done));
    transcript("events.ndjson", &out(&done));
    let events: Vec<Value> = out(&done)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    let run = runs(&fixture.root).pop().unwrap();
    assert!(events.iter().all(|event| event["run_id"] == json!(run)));
    let of = |kind: &str| -> Vec<&Value> {
        events
            .iter()
            .filter(|event| event["type"] == kind)
            .collect()
    };
    // The states after the review, in order, each entered once.
    let states: Vec<&str> = of("state_entered")
        .iter()
        .map(|event| event["state"].as_str().unwrap())
        .skip_while(|state| *state != "EXECUTE")
        .collect();
    assert_eq!(
        states,
        ["EXECUTE", "BENCH", "TUNE", "VERIFY", "PUBLISH", "DONE"]
    );
    // Thirteen actions started, in order; eleven ended as steps and two as a service's state.
    let started: Vec<u64> = of("step_started")
        .iter()
        .map(|event| event["n"].as_u64().unwrap())
        .collect();
    assert_eq!(started, (1..=13).collect::<Vec<u64>>());
    let finished = of("step_finished");
    assert_eq!(finished.len(), 11);
    assert!(finished.iter().all(|event| event["result"] == "ok"));
    let service: Vec<(u64, &str)> = of("service_state")
        .iter()
        .map(|event| {
            (
                event["n"].as_u64().unwrap(),
                event["state"].as_str().unwrap(),
            )
        })
        .collect();
    assert_eq!(service, [(6, "registered"), (7, "ready")]);
    // The approval is said before anything is carried out (spec F09, D-F09-111).
    assert_eq!(of("approved").len(), 1);
    // How far each download is (spec F09, A-F09-67): between its action's start and its end,
    // with the `seq` of the line that started it, and whole at the last; the journal holds no
    // line for it.
    let progress = of("progress");
    assert!(!progress.is_empty(), "a download says how far it is");
    let mut whole = std::collections::BTreeMap::new();
    for event in &progress {
        let started = of("step_started")
            .into_iter()
            .find(|step| step["n"] == event["n"])
            .unwrap();
        assert_eq!(event["seq"], started["seq"], "{event}");
        whole.insert(
            event["n"].as_u64().unwrap(),
            event["done"] == event["total"],
        );
    }
    assert!(whole.values().all(|whole| *whole), "{progress:?}");
    let seqs: Vec<u64> = events
        .iter()
        .filter(|event| event["type"] != "progress")
        .map(|event| event["seq"].as_u64().unwrap())
        .collect();
    assert!(seqs.windows(2).all(|pair| pair[0] < pair[1]), "{seqs:?}");

    // What is stored is what the pins state, and no partial file is left.
    let now = listing(&fixture.root);
    for pinned in [&fixture.archive, &fixture.model] {
        let holds = (pinned.bytes.len() as u64, sha256_hex(&pinned.bytes));
        assert_eq!(
            now.values().filter(|file| **file == holds).count(),
            1,
            "{} is stored once, as pinned",
            pinned.name
        );
    }
    assert!(now.keys().all(|path| !path.contains("partial")), "{now:?}");
    for program in &fixture.programs {
        assert!(now.contains_key(program), "{program} was unpacked");
    }

    // No state was passed through: `BENCH` measured, and `TUNE` said what it tuned.
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let passed: Vec<&str> = journal
        .iter()
        .filter(|line| line["kind"] == "note" && line["outputs"]["code"] == "no_recipe")
        .map(|line| line["state"].as_str().unwrap())
        .collect();
    assert_eq!(passed, Vec::<&str>::new());
    // The benchmark of the release's profile for the slot, through the run's own endpoint:
    // begun and recorded, in `BENCH`, and its record appended.
    let noted = |code: &str| -> Vec<&Value> {
        journal
            .iter()
            .filter(|line| line["kind"] == "note" && line["outputs"]["code"] == code)
            .collect()
    };
    let (begins, added) = (noted("benchmark"), noted("bench_record"));
    assert_eq!((begins.len(), added.len()), (1, 1), "{journal:?}");
    assert_eq!(begins[0]["state"], "BENCH");
    assert_eq!(added[0]["state"], "BENCH");
    let records = read_lines(&fixture.root.join("bench").join("results.jsonl"));
    assert_eq!(records.len(), 1);
    let record = &records[0];
    assert_eq!(record["run_id"], json!(run));
    let install = read_json(&fixture.root.join("fire.json"));
    assert!(install["machine_id"].is_string());
    assert_eq!(record["machine_id"], install["machine_id"]);
    assert_eq!(record["profile"], added[0]["outputs"]["profile"]);
    assert_eq!(record["service_id"], added[0]["outputs"]["service_id"]);
    assert_eq!(
        record["require"]["held"],
        added[0]["outputs"]["require_held"]
    );
    // A row, or why there is none; the journal says the same as the record.
    if record["row"].is_null() {
        assert_eq!(
            added[0]["outputs"]["no_row"], record["no_row"]["code"],
            "{record}"
        );
    } else {
        assert_eq!(
            added[0]["outputs"]["row_id"], record["row"]["row_id"],
            "{record}"
        );
        assert!(record["row"]["row_id"].is_string(), "{record}");
    }
    // One record per test of the profile, in its order.
    assert_eq!(record["tests"].as_array().unwrap().len(), 4, "{record}");
    // The row says what the plan expected beside what was measured.
    if !record["row"].is_null() {
        let expected = &record["row"]["estimate_at_time"];
        assert!(expected["tg_d0"].as_f64().unwrap() > 0.0, "{record}");
        assert_eq!(expected["level"], "prior", "{record}");
    }
    transcript(
        "bench-record.json",
        &serde_json::to_string_pretty(record).unwrap(),
    );
    calibrated_in_bench(fixture, &run, &journal, record);
    nothing_to_tune(fixture, &run, &journal, &added[0]["outputs"]);
    // The generation of the verify state was asked of the run's own endpoint, as a client
    // of Fire asks it; every other check was asked of the instance.
    let through: Vec<u64> = journal
        .iter()
        .filter(|line| line["kind"] == "result" && line["outputs"]["through"] == "endpoint")
        .map(|line| line["outputs"]["action"].as_u64().unwrap())
        .collect();
    assert_eq!(through, [13]);

    // The run's record, its plan's approval, and what was published.
    let record = read_json(&fixture.run_file(&run, "run.json"));
    assert_eq!(record["state"], "DONE");
    assert_eq!(record["status"], "succeeded");
    let plan = read_json(&fixture.run_file(&run, "plan.json"));
    assert_eq!(plan["approval"]["by"], "user");
    let active = read_json(&fixture.root.join("active.json"));
    assert_eq!(active["run_id"], json!(run));
    let slot = &active["slots"][0];
    assert_eq!(slot["artifact"], json!(fixture.model.id));
    assert_eq!(slot["context"], json!(fixture.context));
    assert_eq!(slot["sequences"], json!(1));
    assert_eq!(slot["service_id"], of("service_state")[0]["service"]);
    // The configuration the engine runs with: nothing was tuned, so the plan's own.
    let tuning = read_json(&fixture.run_file(&run, "tuning.json"));
    assert_eq!(slot["knobs"], tuning["base"], "{active}");
    run
}

/// The lines of a run's journal about a built-in effect: its `step` and its `result`.
fn effect_lines<'a>(journal: &'a [Value], builtin: &str) -> (&'a Value, &'a Value) {
    let of = |kind: &str| {
        let found: Vec<&Value> = journal
            .iter()
            .filter(|line| line["kind"] == kind && line["step"]["recipe"] == builtin)
            .collect();
        assert_eq!(
            found.len(),
            1,
            "one `{kind}` line of `{builtin}`: {found:?}"
        );
        found[0]
    };
    (of("step"), of("result"))
}

/// The undo record a result line names, which must come after its own step line and before
/// the result: written down before the effect was made.
fn undo_record_of(fixture: &Fixture, run: &str, step: &Value, result: &Value) -> Value {
    let undo = read_lines(&fixture.run_file(run, "undo.jsonl"));
    let record = undo
        .iter()
        .find(|record| record["seq"] == result["undo_ref"])
        .unwrap_or_else(|| panic!("no undo record for {result}"))
        .clone();
    assert_eq!(record["journal_seq"], step["seq"], "{record}");
    assert!(step["seq"].as_u64() < result["seq"].as_u64());
    assert_eq!(record["action"]["op"], "restore_file", "{record}");
    record
}

/// E4, `BENCH`: what the record measured is added to the machine's calibration, and
/// `machine/calibration.json` is written as an effect, its undo record before it.
fn calibrated_in_bench(fixture: &Fixture, run: &str, journal: &[Value], record: &Value) {
    let noted: Vec<&Value> = journal
        .iter()
        .filter(|line| line["kind"] == "note" && line["outputs"]["code"] == "calibration")
        .collect();
    assert_eq!(noted.len(), 1, "{journal:?}");
    assert_eq!(noted[0]["state"], "BENCH");
    // The speed was observed: the requirement held, the engine counted, the plan's was a prior.
    assert_eq!(noted[0]["outputs"]["speed"], "OK", "{}", noted[0]);
    assert!(noted[0]["outputs"]["buffers"].is_string());
    let builtin = fire_types::BuiltinAction::CalibrateMachine.as_str();
    let (step, result) = effect_lines(journal, builtin);
    assert_eq!(
        (&step["state"], &result["state"]),
        (&json!("BENCH"), &json!("BENCH"))
    );
    assert_eq!(result["result"], "ok");
    let undo = undo_record_of(fixture, run, step, result);
    assert_eq!(undo["action"]["path"], "machine/calibration.json");
    // Nothing was there before: the undo removes it.
    assert_eq!(undo["before"]["existed"], false, "{undo}");
    let profile = read_json(&fixture.profile);
    let calibration = read_json(&fixture.root.join("machine").join("calibration.json"));
    assert_eq!(calibration["fingerprint"], profile["profile_hash"]);
    let observed = &calibration["speeds"][0]["observations"];
    assert_eq!(observed.as_array().unwrap().len(), 1, "{calibration}");
    assert_eq!(observed[0]["record_id"], record["record_id"]);
    transcript(
        "calibration.json",
        &serde_json::to_string_pretty(&calibration).unwrap(),
    );
}

/// E4, `TUNE`: the recorded machine has one count of physical cores, so the release's tuning
/// data leaves nothing to try besides the plan's own configuration. That is said, and written
/// in `tuning.json`; the engine is not touched.
fn nothing_to_tune(fixture: &Fixture, run: &str, journal: &[Value], measured: &Value) {
    let in_tune = |code: &str| -> Vec<&Value> {
        journal
            .iter()
            .filter(|line| line["kind"] == "note" && line["outputs"]["code"] == code)
            .inspect(|line| assert_eq!(line["state"], "TUNE", "{line}"))
            .collect()
    };
    let (begins, ended) = (in_tune("tuning"), in_tune("tuning_end"));
    assert_eq!((begins.len(), ended.len()), (1, 1), "{journal:?}");
    assert_eq!(in_tune("tuning_trial"), Vec::<&Value>::new());
    let tuning = read_json(&fixture.run_file(run, "tuning.json"));
    transcript(
        "tuning-nothing.json",
        &serde_json::to_string_pretty(&tuning).unwrap(),
    );
    assert_eq!(tuning["status"], "NOTHING_TO_TUNE", "{tuning}");
    assert_eq!(tuning["rows"], json!([]));
    assert!(tuning.get("kept").is_none());
    // The base is the plan's own value of the knob, and what it measured in `BENCH`.
    let knob = param_where(&fixture.recipes, &|param| {
        param["fact"]
            .as_str()
            .is_some_and(|fact| fact.starts_with("cpu.cores."))
    });
    assert!(tuning["base"][&knob].is_u64(), "{tuning}");
    assert_eq!(tuning["base_value"], measured["tg_tps"], "{tuning}");
    assert_eq!(ended[0]["outputs"]["knobs"], tuning["base"]);
}

/// E5: after the setup has ended no process it started is alive; every action with an effect
/// has its undo record before its result; and the service's record shows what the engine was
/// started with.
fn e5_nothing_runs_and_the_records_agree(fixture: &Fixture, run: &str) {
    // The engine said who it was once, and its connection is closed: it has ended.
    let held = callers(&fixture.listener, 1);
    assert_eq!(held.len(), 1, "the engine was started once");
    assert!(held.into_iter().all(has_ended), "the engine is still alive");
    assert_eq!(callers_now(&fixture.listener), 0);

    let journal = read_lines(&fixture.run_file(run, "journal.jsonl"));
    let undo = read_lines(&fixture.run_file(run, "undo.jsonl"));
    let mut effects = 0;
    for result in journal.iter().filter(|line| line["kind"] == "result") {
        let Some(reference) = result.get("undo_ref") else {
            continue;
        };
        effects += 1;
        let record = undo
            .iter()
            .find(|record| record["seq"] == *reference)
            .unwrap_or_else(|| panic!("no undo record {reference}"));
        let step = journal
            .iter()
            .find(|line| line["seq"] == record["journal_seq"])
            .unwrap();
        assert_eq!(step["kind"], "step");
        assert!(step["seq"].as_u64() < result["seq"].as_u64());
    }
    // The archive, its folder, the model, the instance registered, the instance started, the
    // calibration, and `active.json`.
    assert_eq!((effects, undo.len()), (7, 7), "{undo:?}");

    let active = read_json(&fixture.root.join("active.json"));
    let id = active["slots"][0]["service_id"].as_str().unwrap();
    let service = fixture.root.join("services").join(id);
    assert!(!service.join("pid.json").exists());
    let record = read_json(&service.join("service.json"));
    let args = record["exec"]["args"].as_array().unwrap();
    let after = |param: &str| -> Value {
        let argument = argument_of(&fixture.definition, param);
        let at = args.iter().position(|arg| *arg == json!(argument)).unwrap();
        args[at + 1].clone()
    };
    let context = param_where(&fixture.recipes, &|param| param["fact"] == "plan.context");
    let sequences = param_where(&fixture.recipes, &|param| param["fact"] == "plan.sequences");
    assert_eq!(after(&context), json!(fixture.context.to_string()));
    assert_eq!(after(&sequences), json!("1"));
    assert_eq!(
        record["serve"],
        json!({ "context": fixture.context, "sequences": 1 })
    );

    // `fire status` says the same from the files: one instance, the one that is set up, not
    // running; and no setup waiting to be carried on.
    let status = document(&fixture.fire(&["status", "--json"]));
    let instances = status["instances"].as_array().unwrap();
    assert_eq!(instances.len(), 1, "{status}");
    assert_eq!(instances[0]["service_id"], json!(id));
    assert_eq!(instances[0]["configured"], true);
    assert_eq!(instances[0]["running"], false);
    assert!(instances[0].get("port").is_none());
    assert!(status.get("interrupted_run").is_none(), "{status}");
    transcript("status.txt", &out(&fixture.fire(&["status"])));
}

/// X4's second half, then E6: `fire serve` on the root the setup left. A port that is taken
/// is refused with 46 and no engine is started. Then the engine is started by the server; a
/// completion answers with a key made **before** the server starts; it streams; the engine's
/// own port is in no answer; stopping the server stops the engine.
fn e6_the_server_serves_what_was_set_up(fixture: &Fixture) -> TcpStream {
    // X4, its second half: a port another program holds is refused before any engine is
    // started. The port is held by this test for as long as the command runs.
    let taken = TcpListener::bind("127.0.0.1:0").unwrap();
    let held = taken.local_addr().unwrap().port().to_string();
    let refused = fixture.fire(&["serve", "--port", &held, "--json"]);
    assert_eq!(code(&refused), 46, "{}{}", out(&refused), err(&refused));
    let error = &document(&refused)["error"];
    assert_eq!(error["code"], "listen_failed");
    assert_eq!(error["reason"], "ADDRESS_IN_USE");
    assert_eq!(callers_now(&fixture.listener), 0, "an engine was started");
    drop(taken);

    let made = document(&fixture.fire(&["keys", "create", "path", "--json"]));
    let key = made["key"].as_str().unwrap().to_owned();
    let mut serving = Started(
        fire()
            .args(["serve", "--port", "0", "--json", "--state-dir"])
            .arg(&fixture.root)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    // Printed once the socket is bound and every configured start has ended.
    let report: Value = serde_json::from_str(&first_line(&mut serving.0)).unwrap();
    let port = u16::try_from(report["port"].as_u64().unwrap()).unwrap();
    assert_eq!(report["engines"][0]["serving"], true, "{report}");
    let mut engine = callers(&fixture.listener, 1);
    assert_eq!(engine.len(), 1, "the server started the engine");

    // While it serves: the lock is the server's, and `fire status` asks it, there.
    let asked = fixture.fire(&["status", "--json"]);
    assert_eq!(code(&asked), 0, "{}", out(&asked));
    // No token of the state root's is in anything the command prints.
    assert!(!out(&asked).contains("fire_adm_"));
    let status = document(&asked);
    assert_eq!(status["lock"]["purpose"], "serve", "{status}");
    assert_eq!(status["server"]["port"], json!(port), "{status}");
    assert_eq!(status["server"]["models"][0]["serving"], true, "{status}");
    assert_eq!(status["server"]["state"], "ready", "{status}");
    let instance = &status["instances"][0];
    assert_eq!(instance["running"], true, "{status}");
    assert_eq!(instance["state"], "ready", "{status}");
    transcript("status-serving.txt", &out(&fixture.fire(&["status"])));
    let engine_port = format!(":{}", instance["port"].as_u64().unwrap());
    let model = read_json(&fixture.root.join("active.json"))["slots"][0]["model"].clone();
    let ask = |stream: bool, key: &str| {
        let hello = json!([{ "role": "user", "content": "hello" }]);
        completion(
            port,
            key,
            &json!({ "model": model, "stream": stream, "messages": hello }),
        )
    };
    let plain = ask(false, &key);
    assert_eq!(plain.status, 200, "{}", plain.head);
    assert!(plain.body.contains("one two three"), "{}", plain.body);
    // What Windows PowerShell pipes into `curl.exe`: a byte order mark, the text and a line's end.
    // It is answered as the text alone is (spec F12, A-F12-48).
    let text = json!({ "model": model, "messages": [{ "role": "user", "content": "hello" }] });
    let piped = [&b"\xEF\xBB\xBF"[..], text.to_string().as_bytes(), b"\r\n"].concat();
    let answered = completion_of(port, &key, &piped);
    assert_eq!(answered.status, 200, "{} {}", answered.head, answered.body);
    assert!(answered.body.contains("one two three"), "{}", answered.body);
    let streamed = ask(true, &key);
    assert_eq!(streamed.status, 200, "{}", streamed.head);
    assert!(
        streamed.head.to_lowercase().contains("text/event-stream"),
        "{}",
        streamed.head
    );
    assert!(
        streamed.body.matches("data:").count() >= 3,
        "{}",
        streamed.body
    );
    // The engine's own port is the machine's business and is in no answer.
    for answer in [&plain, &streamed] {
        assert!(!answer.head.contains(&engine_port), "{}", answer.head);
        assert!(!answer.body.contains(&engine_port), "{}", answer.body);
    }
    // What is no key opens nothing.
    assert_eq!(ask(false, "fire_key_made_up").status, 401);

    // The server is ended by the handle this test holds; its engine ends with it.
    drop(serving);
    engine.pop().unwrap()
}

/// E7: an undo keeps the model and says where it is and what removes it; `--models` removes
/// it; a third finds nothing to undo. No process after any of the three.
fn e7_undo_keeps_the_model_then_removes_it(fixture: &Fixture, run: &str) {
    let first = fixture.fire(&["undo"]);
    assert_eq!(code(&first), 0, "{}{}", out(&first), err(&first));
    let said = out(&first);
    transcript("undo.txt", &said);
    assert!(
        said.contains(&format!("kept the model file {}", fixture.model.id)),
        "{said}"
    );
    assert!(
        said.contains(&format!("`fire undo {run} --models` removes it")),
        "{said}"
    );
    let kept: Vec<String> = said
        .lines()
        .filter_map(|line| line.strip_prefix("    "))
        .map(str::to_owned)
        .collect();
    assert_eq!(kept.len(), 2, "{said}");
    // The key store is no run's effect: the key made for the server stays, beside `S0`.
    let keys = vec!["keys.json".to_owned()];
    let mut beside = kept.clone();
    beside.extend(keys.clone());
    listed(&fixture.root, &fixture.s0_with(&beside));
    assert!(!fixture.root.join("active.json").exists());
    // The calibration the run wrote is taken back with it.
    assert!(
        !fixture
            .root
            .join("machine")
            .join("calibration.json")
            .exists()
    );
    // The model's undo record is journalled once as kept, and its ownership line stands.
    let journal = read_lines(&fixture.run_file(run, "journal.jsonl"));
    let kept_lines = journal
        .iter()
        .filter(|line| line["kind"] == "undo" && line["outputs"]["kept"] == true)
        .count();
    assert_eq!(kept_lines, 1);
    let owned = std::fs::read_to_string(fixture.root.join("ownership.jsonl")).unwrap();
    assert!(
        kept.iter().any(|path| owned.contains(path.as_str())),
        "{owned}"
    );
    assert_eq!(
        read_json(&fixture.run_file(run, "run.json"))["state"],
        "DONE"
    );

    let second = fixture.fire(&["undo", "--models"]);
    assert_eq!(code(&second), 0, "{}{}", out(&second), err(&second));
    transcript("undo-models.txt", &out(&second));
    listed(&fixture.root, &fixture.s0_with(&keys));

    let third = fixture.fire(&["undo"]);
    assert_eq!(code(&third), 0, "{}", err(&third));
    assert!(out(&third).contains("Nothing to undo"), "{}", out(&third));
    listed(&fixture.root, &fixture.s0_with(&keys));
    assert_eq!(
        callers_now(&fixture.listener),
        0,
        "an undo started a process"
    );
}

/// After a setup, a plan for the same machine reads the calibration it wrote: the chosen
/// candidate's speed is at the level `calibrated`, and the plan says on what it rests.
fn the_next_plan_is_calibrated(fixture: &Fixture) {
    let plan = |json: bool| {
        let mut command = fire();
        command
            .args(["plan", "--intent", "balanced", "--brain", "none"])
            .arg("--profile")
            .arg(&fixture.profile)
            .arg("--state-dir")
            .arg(&fixture.root);
        if json {
            command.arg("--json");
        }
        command.output().unwrap()
    };
    let shown = plan(false);
    assert_eq!(code(&shown), 0, "{}{}", out(&shown), err(&shown));
    transcript("plan-after-setup.txt", &out(&shown));
    assert!(
        out(&shown).contains("evidence: calibrated"),
        "{}",
        out(&shown)
    );
    // The chosen model's calibrated figure is not described as one never measured.
    let chosen_speed = out(&shown)
        .lines()
        .find(|line| line.starts_with("  speed:"))
        .map(str::to_owned)
        .unwrap_or_default();
    assert!(
        chosen_speed.contains("evidence: calibrated")
            && !chosen_speed.contains("not yet measured on any machine"),
        "{chosen_speed}"
    );
    let review = document(&plan(true));
    let ranked = &review["slots"][0]["chosen"];
    assert_eq!(ranked["speed"]["level"], "calibrated", "{ranked}");
    let notes = ranked["notes"].as_array().unwrap();
    assert!(
        notes.iter().any(|note| note["code"] == "SPEED_CALIBRATED"),
        "{notes:?}"
    );
}

#[test]
fn the_first_path_is_set_up_and_taken_back_through_the_built_binary() {
    // The stand-in engine waits a little between two events of a stream, so that the time a
    // generation takes is more than nought and the benchmark has a figure to calibrate with.
    let fixture = fixture_edited(
        &["--stream-gap-ms", "5"],
        SERVED,
        &without_the_load_requirement,
    );
    e1_the_plan_lists_every_action(&fixture);
    e2_e3_nothing_is_done_without_approval_or_consent(&fixture);
    let run = e4_the_plan_is_carried_out(&fixture);
    e5_nothing_runs_and_the_records_agree(&fixture, &run);
    the_next_plan_is_calibrated(&fixture);
    let engine = e6_the_server_serves_what_was_set_up(&fixture);
    // Where a child does not end with its parent, the engine a killed server left is ended
    // by the next command that opens the supervisor: the undo below (spec F10, §5).
    #[cfg(not(target_os = "macos"))]
    assert!(has_ended(engine), "the engine outlived the server");
    e7_undo_keeps_the_model_then_removes_it(&fixture, &run);
    #[cfg(target_os = "macos")]
    assert!(has_ended(engine), "the engine outlived the undo");
}

// ── the tuning (spec F06, D-F06-41) ──────────────────────────────────────────

/// The knob these rows try, as `fixture.recipes` names it.
fn knob_of(fixture: &Fixture) -> String {
    param_where(&fixture.recipes, &|param| {
        param["fact"]
            .as_str()
            .is_some_and(|fact| fact.starts_with("cpu.cores."))
    })
}

/// A configuration of one knob, as `tuning.json` and `active.json` write it.
fn one_knob(knob: &str, value: &Value) -> Value {
    let mut configuration = serde_json::Map::new();
    configuration.insert(knob.to_owned(), value.clone());
    Value::Object(configuration)
}

/// The value the instance's record hands the engine after `argument`.
fn started_with(fixture: &Fixture, service: &str, argument: &str) -> Value {
    let record = read_json(
        &fixture
            .root
            .join("services")
            .join(service)
            .join("service.json"),
    );
    let args = record["exec"]["args"].as_array().unwrap().clone();
    let at = args
        .iter()
        .position(|arg| *arg == json!(argument))
        .unwrap_or_else(|| panic!("the record hands the engine `{argument}`: {args:?}"));
    args[at + 1].clone()
}

/// The engine's processes a setup started, each ended by now.
fn started_and_ended(fixture: &Fixture, count: usize) {
    let held = callers(&fixture.listener, count);
    assert_eq!(held.len(), count, "the engine was started {count} times");
    assert!(held.into_iter().all(has_ended), "an engine is still alive");
    assert_eq!(
        callers_now(&fixture.listener),
        0,
        "it was started more often"
    );
}

/// `TUNE` tries the value the release states besides the plan's own, as one start of the
/// instance in that configuration, its proof and a benchmark. Fewer of the knob is faster here,
/// so that configuration is kept: the instance's record is replaced with it — its undo record
/// before it — the engine is started from it, `VERIFY` checks it, and `active.json` names it.
/// An undo takes all of it back.
#[test]
fn a_knob_that_makes_a_difference_is_kept_and_published() {
    // A generation writes every token it is asked for, one gap apart, and the gap is the
    // knob's value: the benchmark's figure is the knob's doing.
    let fixture = fixture_edited(&["--to-the-bound"], SERVED, &|files| {
        tuning_stated(files, &[1], Some(300), true);
    });
    let done = fixture.setup_agreed(&[]);
    assert_eq!(code(&done), 0, "{}{}", out(&done), err(&done));
    transcript("setup-tuned.txt", &out(&done));
    let run = runs(&fixture.root).pop().unwrap();
    let knob = knob_of(&fixture);

    let tuning = read_json(&fixture.run_file(&run, "tuning.json"));
    transcript(
        "tuning-kept.json",
        &serde_json::to_string_pretty(&tuning).unwrap(),
    );
    assert_eq!(tuning["status"], "DONE", "{tuning}");
    assert_ne!(tuning["base"][&knob], json!(1), "{tuning}");
    let rows = tuning["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{tuning}");
    assert_eq!(rows[0]["knobs"], one_knob(&knob, &json!(1)));
    assert_eq!(rows[0]["outcome"], "kept", "{tuning}");
    assert_eq!(rows[0]["require_held"], true, "{tuning}");
    assert_eq!(tuning["kept"], 0);
    let (value, base) = (rows[0]["value"].as_f64(), tuning["base_value"].as_f64());
    assert!(value.unwrap() > base.unwrap(), "{tuning}");

    // The plan's own configuration was measured in `BENCH`, the one tried in `TUNE`: two
    // records, the second the row's.
    let records = read_lines(&fixture.root.join("bench").join("results.jsonl"));
    assert_eq!(records.len(), 2);
    assert_eq!(records[1]["record_id"], rows[0]["record_id"]);
    let install = read_json(&fixture.root.join("fire.json"));
    assert!(install["machine_id"].is_string());
    assert!(
        records
            .iter()
            .all(|r| r["machine_id"] == install["machine_id"])
    );

    // The record of the instance is replaced in `TUNE`, as an effect: its undo record before
    // it, which puts back what the record held.
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let builtin = fire_types::BuiltinAction::TuneKeep.as_str();
    let (step, result) = effect_lines(&journal, builtin);
    assert_eq!(
        (&step["state"], &result["result"]),
        (&json!("TUNE"), &json!("ok"))
    );
    let active = read_json(&fixture.root.join("active.json"));
    let slot = &active["slots"][0];
    let service = slot["service_id"].as_str().unwrap();
    let undo = undo_record_of(&fixture, &run, step, result);
    assert_eq!(
        undo["action"]["path"],
        json!(format!("services/{service}/service.json"))
    );
    assert_eq!(undo["before"]["existed"], true, "{undo}");

    // What is published, what the record holds and what was started agree: the configuration
    // kept, on the same instance.
    assert_eq!(slot["knobs"], one_knob(&knob, &json!(1)), "{active}");
    let argument = argument_of(&fixture.definition, &knob);
    assert_eq!(started_with(&fixture, service, &argument), json!("1"));
    assert_eq!(
        started_with(&fixture, service, "--stream-gap-ms"),
        json!("1")
    );
    // Started for the plan, for the trial, and again from the record that was kept.
    started_and_ended(&fixture, 3);
    // `VERIFY` checked the engine in the configuration kept, and the run is done.
    assert_eq!(
        read_json(&fixture.run_file(&run, "run.json"))["state"],
        "DONE"
    );

    fixture.undone_in_both_forms(1);
}

/// Two knobs (spec F06, D-F06-107 … D-F06-110; A-F06-65 … A-F06-67): the threads, handed to
/// the stand-in as the gap between two tokens, and a second setting it takes as the share of
/// that gap it keeps. Each value is tried on top of the best so far, the two changes that helped
/// are kept together and published, the record kept carries the second knob's check after the
/// definition's proof, and `machine/tuned.json` remembers them. A second setup with the same
/// key tries only those two changes, one start each; an undo takes all of it back.
#[test]
fn two_knobs_are_walked_kept_together_and_reused_by_the_next_setup() {
    // Fewer threads are a shorter gap, a smaller share a shorter one still: one thread and a
    // quarter of its gap is the fastest; nine threads and nine tenths are each slower.
    let fixture = fixture_edited(&["--to-the-bound"], SERVED, &|files| {
        tuning_stated(files, &[1, 9], Some(600), true);
        second_knob(files, &[25, 90]);
    });
    let done = fixture.setup_agreed(&[]);
    assert_eq!(code(&done), 0, "{}{}", out(&done), err(&done));
    transcript("setup-two-knobs.txt", &out(&done));
    let run = runs(&fixture.root).pop().unwrap();
    let knob = knob_of(&fixture);
    let tuning = read_json(&fixture.run_file(&run, "tuning.json"));
    transcript(
        "tuning-two-knobs.json",
        &serde_json::to_string_pretty(&tuning).unwrap(),
    );
    let base = tuning["base"][&knob].clone();
    assert!(base != json!(1) && base != json!(9), "{tuning}");
    assert_eq!(tuning["base"]["gap_percent"], 100, "{tuning}");
    let both = |threads: u64, share: u64| {
        let mut configuration = one_knob(&knob, &json!(threads));
        configuration["gap_percent"] = json!(share);
        configuration
    };
    let tried: Vec<Value> = tuning["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["knobs"].clone())
        .collect();
    // The threads off the plan's own; then the share on top of one thread, the best so far.
    let mut at_base = one_knob(&knob, &json!(9));
    at_base["gap_percent"] = json!(100);
    assert_eq!(
        tried,
        [both(1, 100), at_base, both(1, 25), both(1, 90)],
        "{tuning}"
    );
    assert_eq!(tuning["kept"], 2, "{tuning}");
    assert_eq!(tuning["rows"][2]["outcome"], "kept", "{tuning}");

    // Published, recorded and started with both; the record carries the check of the knob
    // that may change the answer, after the definition's own proof.
    let active = read_json(&fixture.root.join("active.json"));
    let slot = &active["slots"][0];
    assert_eq!(slot["knobs"], both(1, 25), "{active}");
    let service = slot["service_id"].as_str().unwrap();
    assert_eq!(
        started_with(&fixture, service, "--stream-gap-percent"),
        json!("25")
    );
    let record = read_json(
        &fixture
            .root
            .join("services")
            .join(service)
            .join("service.json"),
    );
    let proofs = record["proof"].as_array().unwrap();
    let own = fixture.definition["proof"].as_array().unwrap();
    assert_eq!(proofs.len(), own.len() + 1, "{record}");
    assert_eq!(proofs[own.len()]["http"], own[0]["http"], "{record}");

    // Remembered, by this machine and the run's key, as an effect of the run.
    let tuned = read_json(&fixture.root.join("machine").join("tuned.json"));
    let entries = tuned["entries"].as_array().unwrap();
    assert_eq!(entries.len(), 1, "{tuned}");
    assert_eq!(entries[0]["run_id"], json!(run), "{tuned}");
    assert_eq!(entries[0]["kept"], both(1, 25), "{tuned}");
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let builtin = fire_types::BuiltinAction::TuneRemember.as_str();
    let (step, result) = effect_lines(&journal, builtin);
    assert_eq!(
        (&step["state"], &result["result"]),
        (&json!("TUNE"), &json!("ok"))
    );

    // The next setup with the same key measures only the two changes kept, one start each.
    let again = fixture.setup_agreed(&["--new"]);
    assert_eq!(code(&again), 0, "{}{}", out(&again), err(&again));
    transcript("setup-two-knobs-reused.txt", &out(&again));
    let later = runs(&fixture.root).pop().unwrap();
    assert_ne!(later, run);
    let reused = read_json(&fixture.run_file(&later, "tuning.json"));
    let tried: Vec<Value> = reused["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["knobs"].clone())
        .collect();
    assert_eq!(tried, [both(1, 100), both(1, 25)], "{reused}");
    assert!(
        reused["why"]
            .as_str()
            .unwrap()
            .starts_with(&format!("Reused from run {run}")),
        "{reused}"
    );
    let journal = read_lines(&fixture.run_file(&later, "journal.jsonl"));
    let begins = journal
        .iter()
        .find(|line| line["kind"] == "note" && line["outputs"]["code"] == "tuning")
        .unwrap();
    assert_eq!(begins["outputs"]["reused_from"], json!(run), "{begins}");
    // A reuse is not remembered again: the entry stands as the walk wrote it.
    assert!(
        journal.iter().all(|line| line["step"]["recipe"] != builtin),
        "the reuse wrote `machine/tuned.json`"
    );

    // Started for the first plan, its four trials and the record kept; then for the second
    // setup's own instance, its two trials and its record kept: ten, each ended by now.
    started_and_ended(&fixture, 10);
    fixture.undone_in_both_forms(1);
}

/// The time box is the release's, and a trial that is still going when it ends is cut: a
/// box of one second, and an engine that takes longer than that to be ready. Nothing is
/// kept, the engine is started again as the plan has it, and its record was never replaced.
#[test]
fn the_time_box_ends_a_tuning_where_it_is() {
    let fixture = fixture_edited(&["--load-ms", "1500"], SERVED, &|files| {
        tuning_stated(files, &[1], Some(1), false);
    });
    let done = fixture.setup_agreed(&[]);
    assert_eq!(code(&done), 0, "{}{}", out(&done), err(&done));
    transcript("setup-box.txt", &out(&done));
    let run = runs(&fixture.root).pop().unwrap();
    let knob = knob_of(&fixture);
    let tuning = read_json(&fixture.run_file(&run, "tuning.json"));
    assert_eq!(tuning["status"], "BUDGET_ENDED", "{tuning}");
    assert_eq!(tuning["budget_seconds"], 1);
    let rows = tuning["rows"].as_array().unwrap();
    assert_eq!(rows.len(), 1, "{tuning}");
    assert_eq!(rows[0]["outcome"], "cut", "{tuning}");
    assert_eq!(rows[0]["code"], "BUDGET_ENDED");
    assert!(
        rows[0].get("value").is_none(),
        "a cut row has no figure: {tuning}"
    );
    assert!(tuning.get("kept").is_none());

    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let builtin = fire_types::BuiltinAction::TuneKeep.as_str();
    assert!(
        journal.iter().all(|line| line["step"]["recipe"] != builtin),
        "the record was replaced"
    );
    let active = read_json(&fixture.root.join("active.json"));
    let slot = &active["slots"][0];
    assert_eq!(slot["knobs"], tuning["base"], "{active}");
    let service = slot["service_id"].as_str().unwrap();
    let argument = argument_of(&fixture.definition, &knob);
    assert_eq!(
        started_with(&fixture, service, &argument),
        json!(tuning["base"][&knob].to_string())
    );
    started_and_ended(&fixture, 3);
    fixture.undone_in_both_forms(1);
}

/// With no time stated for a tuning — by the tuning article or by the policy — nothing is
/// tuned: `NO_BUDGET` is written and said, and the engine is not touched.
#[test]
fn with_no_time_box_nothing_is_tuned() {
    let fixture = fixture_edited(&[], SERVED, &|files| {
        tuning_stated(files, &[1], None, false);
    });
    let done = fixture.setup_agreed(&[]);
    assert_eq!(code(&done), 0, "{}{}", out(&done), err(&done));
    transcript("setup-no-box.txt", &out(&done));
    assert!(out(&done).contains("no time is stated"), "{}", out(&done));
    let run = runs(&fixture.root).pop().unwrap();
    let tuning = read_json(&fixture.run_file(&run, "tuning.json"));
    assert_eq!(tuning["status"], "NO_BUDGET", "{tuning}");
    assert_eq!(tuning["rows"], json!([]));
    assert!(tuning.get("budget_seconds").is_none());
    let active = read_json(&fixture.root.join("active.json"));
    assert_eq!(active["slots"][0]["knobs"], tuning["base"], "{active}");
    started_and_ended(&fixture, 1);
}

/// The generation of the verify state goes through Fire's own endpoint and the engine's
/// adapter, and not straight to the instance: when the adapter names a prefix the engine
/// does not serve, that one check fails, and every check of the instance has passed.
#[test]
fn the_generation_of_the_verify_state_is_asked_of_the_runs_own_endpoint() {
    let fixture = fixture_with(&[], "/nowhere");
    let failed = fixture.setup_agreed(&["--json"]);
    assert_eq!(
        failure(&failed),
        (14, "step_failed".to_owned(), "CHECK_FAILED".to_owned()),
        "{}{}",
        out(&failed),
        err(&failed)
    );
    let run = runs(&fixture.root).pop().unwrap();
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let results: Vec<(u64, &str, bool)> = journal
        .iter()
        .filter(|line| line["kind"] == "result" && line["outputs"]["action"].is_u64())
        .map(|line| {
            (
                line["outputs"]["action"].as_u64().unwrap(),
                line["result"].as_str().unwrap(),
                line["outputs"]["through"] == "endpoint",
            )
        })
        .collect();
    let mut expected: Vec<(u64, &str, bool)> = (1..=12).map(|n| (n, "ok", false)).collect();
    expected.push((13, "failed", true));
    assert_eq!(results, expected);
    assert!(callers(&fixture.listener, 1).into_iter().all(has_ended));
    fixture.undone_in_both_forms(1);
}

// ── the failures ─────────────────────────────────────────────────────────────

/// What a failed setup exits with and names, read from its one document.
fn failure(output: &Output) -> (i32, String, String) {
    let error = &document(output)["error"];
    (
        code(output),
        error["code"].as_str().unwrap_or_default().to_owned(),
        error["reason"].as_str().unwrap_or_default().to_owned(),
    )
}

/// X2: the bytes served are not the pin's — another digest, then one byte more.
#[test]
fn bytes_that_are_not_the_pins_are_refused_and_nothing_is_kept() {
    let fixture = fixture(&[]);
    let served = fixture.source.join(&fixture.archive.name);
    let mut other = fixture.archive.bytes.clone();
    other[100] ^= 0xff;
    let mut longer = fixture.archive.bytes.clone();
    longer.push(0);
    for (bytes, reason) in [(other, "DIGEST_MISMATCH"), (longer, "SIZE_MISMATCH")] {
        std::fs::write(&served, bytes).unwrap();
        let failed = fixture.setup_agreed(&["--json"]);
        assert_eq!(
            failure(&failed),
            (23, "artifact_integrity".to_owned(), reason.to_owned()),
            "{}{}",
            out(&failed),
            err(&failed)
        );
        // No stored artifact, no partial file kept, nothing unpacked, no program started.
        assert_eq!(listing(&fixture.root), fixture.s0);
        assert_eq!(callers_now(&fixture.listener), 0);
        fixture.undone_in_both_forms(0);
    }
}

/// A setup that failed is carried on by the next, and no finished action runs twice (spec
/// F09, D-F09-52). The model that is served is not the pin's, so the run stops at the model
/// with the engine installed; then the right file is there, and the same run goes on.
#[test]
fn a_failed_setup_is_carried_on_and_no_finished_action_runs_twice() {
    let fixture = fixture(&[]);
    let served = fixture.source.join(&fixture.model.name);
    let mut other = fixture.model.bytes.clone();
    other[100] ^= 0xff;
    std::fs::write(&served, other).unwrap();
    let failed = fixture.setup_agreed(&["--json"]);
    assert_eq!(
        failure(&failed),
        (
            23,
            "artifact_integrity".to_owned(),
            "DIGEST_MISMATCH".to_owned()
        ),
        "{}{}",
        out(&failed),
        err(&failed)
    );
    let run = runs(&fixture.root).pop().unwrap();
    let record = read_json(&fixture.run_file(&run, "run.json"));
    assert_eq!(record["state"], "FAILED");

    // The consent was given with the approval and is kept with it (spec F09, D-F09-76): the
    // run is carried on without it being given again, and stops at the model again.
    let unasked = fixture.setup(&["--json"]);
    assert_eq!(failure(&unasked).0, 23, "{}", out(&unasked));

    std::fs::write(&served, &fixture.model.bytes).unwrap();
    let carried = fixture.setup_agreed(&["--events", "ndjson"]);
    assert_eq!(code(&carried), 0, "{}{}", out(&carried), err(&carried));
    transcript("carried-on.ndjson", &out(&carried));
    assert_eq!(
        runs(&fixture.root).pop().unwrap(),
        run,
        "another run was made"
    );
    let events: Vec<Value> = out(&carried)
        .lines()
        .map(|line| serde_json::from_str(line).unwrap())
        .collect();
    // This call began at the model: the four actions of the install were not started again.
    let started: Vec<u64> = events
        .iter()
        .filter(|event| event["type"] == "step_started")
        .map(|event| event["n"].as_u64().unwrap())
        .collect();
    assert_eq!(started, (5..=13).collect::<Vec<u64>>());
    // In the run's journal every action has one good result, and the model the two that
    // failed before it.
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    for n in 1..=13_u64 {
        let results: Vec<&str> = journal
            .iter()
            .filter(|line| line["kind"] == "result" && line["outputs"]["action"] == json!(n))
            .map(|line| line["result"].as_str().unwrap())
            .collect();
        let expected: &[&str] = if n == 5 {
            &["failed", "failed", "ok"]
        } else {
            &["ok"]
        };
        assert_eq!(results, expected, "action {n}");
    }
    let record = read_json(&fixture.run_file(&run, "run.json"));
    assert_eq!(
        (&record["state"], &record["status"]),
        (&json!("DONE"), &json!("succeeded"))
    );
    assert!(callers(&fixture.listener, 1).into_iter().all(has_ended));
    fixture.undone_in_both_forms(1);
}

/// X5: the engine exits while loading.
#[test]
fn an_engine_that_exits_while_loading_fails_the_setup_and_is_taken_back() {
    let fixture = fixture(&["--exit-while-loading", "7"]);
    let failed = fixture.setup_agreed(&["--json"]);
    // The reason is that the process ended, not that the time for readiness ran out: the
    // wait ended when the process did.
    assert_eq!(
        failure(&failed),
        (
            50,
            "engine_start_failed".to_owned(),
            "EXITED_BEFORE_READY".to_owned()
        ),
        "{}{}",
        out(&failed),
        err(&failed)
    );
    let held = callers(&fixture.listener, 1);
    assert!(!held.is_empty(), "the engine was started");
    assert!(held.into_iter().all(has_ended));
    let run = runs(&fixture.root).pop().unwrap();
    let record = read_json(&fixture.run_file(&run, "run.json"));
    assert_eq!(
        (&record["state"], &record["status"]),
        (&json!("FAILED"), &json!("failed"))
    );
    assert!(!fixture.root.join("active.json").exists());
    // The model was verified before the engine was started: the first undo keeps it.
    fixture.undone_in_both_forms(1);
}

/// X10: one byte of the unpacked program is changed, and the next launch is refused.
///
/// The run that is carried on is one whose engine exited while loading, so that it stopped
/// with its folder unpacked and something still to start. Carried on over the changed
/// program, it is refused before anything is started: a run that goes on from its files
/// compares every folder it unpacked with what it recorded of it.
#[test]
fn a_changed_program_is_not_started_again() {
    let fixture = fixture(&["--exit-while-loading", "7"]);
    let failed = fixture.setup_agreed(&["--json"]);
    assert_eq!(failure(&failed).0, 50, "{}{}", out(&failed), err(&failed));
    assert!(callers(&fixture.listener, 1).into_iter().all(has_ended));
    let run = runs(&fixture.root).pop().unwrap();

    let program = fixture.root.join(&fixture.programs[0]);
    let mut bytes = std::fs::read(&program).unwrap();
    bytes[200] ^= 0xff;
    std::fs::write(&program, bytes).unwrap();
    let refused = fixture.setup_agreed(&["--json"]);
    assert_eq!(
        failure(&refused),
        (
            23,
            "artifact_integrity".to_owned(),
            "MANIFEST_MISMATCH".to_owned()
        ),
        "{}{}",
        out(&refused),
        err(&refused)
    );
    // It was the same run that was carried on, and nothing was started for it.
    assert_eq!(runs(&fixture.root).pop().unwrap(), run);
    assert_eq!(
        callers_now(&fixture.listener),
        0,
        "the changed program was started"
    );
    fixture.undone_in_both_forms(1);
}

/// X12: an earlier run is not undone while a later one has effects; and undoing the later one
/// puts the earlier `active.json` back.
#[test]
fn an_earlier_run_is_not_undone_while_a_later_one_has_effects() {
    let fixture = fixture(&[]);
    let first = fixture.setup_agreed(&[]);
    assert_eq!(code(&first), 0, "{}{}", out(&first), err(&first));
    transcript("setup.txt", &out(&first));
    let earlier = runs(&fixture.root).pop().unwrap();
    let published = std::fs::read(fixture.root.join("active.json")).unwrap();

    // A second setup finds what the first made in place, and makes an instance of its own.
    let second = fixture.setup_agreed(&["--new"]);
    assert_eq!(code(&second), 0, "{}{}", out(&second), err(&second));
    transcript("setup-again.txt", &out(&second));
    let later = runs(&fixture.root).pop().unwrap();
    assert_ne!(earlier, later);
    assert_ne!(
        std::fs::read(fixture.root.join("active.json")).unwrap(),
        published
    );
    assert!(callers(&fixture.listener, 2).into_iter().all(has_ended));

    let refused = fixture.fire(&["undo", &earlier, "--json"]);
    assert_eq!(code(&refused), 15, "{}{}", out(&refused), err(&refused));
    let error = &document(&refused)["error"];
    assert_eq!(error["code"], "undo_incomplete");
    assert_eq!(error["reason"], "UNDO_OUT_OF_ORDER");
    assert!(
        error["message"].as_str().unwrap().contains(&later),
        "{error}"
    );

    // The later run alone: the earlier configuration is back, byte for byte.
    let newest = fixture.fire(&["undo"]);
    assert_eq!(code(&newest), 0, "{}{}", out(&newest), err(&newest));
    assert!(
        out(&newest).contains(&format!("Undid runs/{later}")),
        "{}",
        out(&newest)
    );
    assert_eq!(
        std::fs::read(fixture.root.join("active.json")).unwrap(),
        published
    );
    fixture.undone_in_both_forms(1);
}

/// While another process holds the state root, a setup and an undo do not wait and do not go
/// round the lock (spec F04, D-F04-41): each exits 4, names the holder and says what to do.
#[test]
fn a_held_state_root_refuses_a_setup_and_an_undo() {
    let work = tempfile::tempdir().unwrap();
    let root = synced(
        work.path(),
        "held",
        &fire_kb::test_support::sample_files(),
        &["example.org".to_owned()],
        7,
    );
    let holder = Started(
        fire()
            .args([
                "state",
                "hold",
                "--seconds",
                "3600",
                "--json",
                "--state-dir",
            ])
            .arg(&root)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let pid = u64::from(holder.0.id());
    // Wait for the lock to be held by that process, however long its start takes.
    let asked = Instant::now();
    loop {
        let state = fire()
            .args(["state", "--json", "--state-dir"])
            .arg(&root)
            .output()
            .unwrap();
        let lock = &document(&state)["lock"];
        if lock["state"] == "held" && lock["holder"]["pid"] == pid {
            break;
        }
        assert!(
            asked.elapsed() < Duration::from_secs(120),
            "the holder never took the lock"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
    let setup = ["setup", "--intent", "balanced", "--brain", "none", "--fast"];
    for args in [&setup[..], &["undo"]] {
        let refused = fire()
            .args(args)
            .args(["--json", "--state-dir"])
            .arg(&root)
            .output()
            .unwrap();
        assert_eq!(code(&refused), 4, "{}{}", out(&refused), err(&refused));
        let error = &document(&refused)["error"];
        assert_eq!(error["code"], "state_locked");
        assert_eq!(error["holder_pid"], pid);
        assert!(
            error["message"].as_str().unwrap().contains("does not"),
            "{error}"
        );
    }
    // Ended by the handle this test holds, and waited for.
    drop(holder);
}

/// X9, as it can be made on this path: the run is stopped while it is carried out, and stops
/// clean. The cancel arrives while the run waits for an engine that never becomes ready —
/// the one action of this path that can be held for as long as a test needs; a download
/// from a folder cannot be held slow. The command is asked to end the way the system asks:
/// a break event to the process group it leads on Windows, the termination signal elsewhere,
/// through the handle this test holds.
#[test]
fn an_interrupt_stops_the_run_clean_and_exits_13() {
    let fixture = fixture(&["--never-ready"]);
    let mut command = fire();
    // The leader of a process group of its own, so that it can be asked to end alone.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(CREATE_NEW_PROCESS_GROUP);
    }
    command
        .args(["setup", "--intent", "balanced", "--brain", "none"])
        .arg("--profile")
        .arg(&fixture.profile)
        .arg("--artifact-source")
        .arg(&fixture.source)
        .args(["--yes", "--consent", CONSENT, "--events", "ndjson"])
        .arg("--state-dir")
        .arg(&fixture.root)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut running = Started(command.spawn().unwrap());
    let output = running.0.stdout.take().unwrap();
    let (said, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if said.send(line).is_err() {
                break;
            }
        }
    });
    // Wait for the events themselves: the start of the engine has begun, and its process
    // is there — it said who it is on the connection it holds.
    let mut events: Vec<Value> = Vec::new();
    loop {
        let line = heard
            .recv_timeout(Duration::from_secs(300))
            .expect("the run reached the start of its engine");
        let event: Value = serde_json::from_str(&line).unwrap();
        let begun = event["type"] == "step_started" && event["step"] == "start";
        events.push(event);
        if begun {
            break;
        }
    }
    let engine = callers(&fixture.listener, 1);
    assert_eq!(engine.len(), 1, "the engine was started");

    fire_engines::interrupt::ask(&running.0).unwrap();
    // Counted from the request to end, and generous: the readiness it waits for has minutes.
    let asked = Instant::now();
    let status = loop {
        if let Some(status) = running.0.try_wait().unwrap() {
            break status;
        }
        assert!(
            asked.elapsed() < Duration::from_secs(300),
            "the command did not end when it was asked to"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(13));
    events.extend(
        heard
            .iter()
            .map(|line| serde_json::from_str::<Value>(&line).unwrap()),
    );
    // The start ended as cancelled, the run is `CANCELLED`, and no process is left.
    let last = events.last().unwrap();
    assert_eq!(
        (&last["type"], &last["state"]),
        (&json!("state_entered"), &json!("CANCELLED"))
    );
    assert!(
        events
            .iter()
            .any(|event| event["type"] == "step_finished" && event["result"] == "cancelled"),
        "{events:?}"
    );
    assert!(
        engine.into_iter().all(has_ended),
        "the engine was left running"
    );
    let run = runs(&fixture.root).pop().unwrap();
    let record = read_json(&fixture.run_file(&run, "run.json"));
    assert_eq!(
        (&record["state"], &record["status"]),
        (&json!("CANCELLED"), &json!("cancelled"))
    );
    assert!(!fixture.root.join("active.json").exists());
    // The lock is free: the next command takes it. The model was verified before the start.
    fixture.undone_in_both_forms(1);
}

// ── what follows a failure (spec F04, D-F04-29; spec F09, D-F09-67) ─────────

/// Edits the engine's `serve` recipe of the release, and the definition it registers.
fn edit_serve(files: &mut Files, change: &dyn Fn(&mut Value, &mut Value)) {
    let mut recipes = index(files, "recipes");
    let mut services = index(files, "services");
    let recipe = recipes["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .map(|item| &mut item["recipe"])
        .find(|recipe| recipe["verb"] == "serve")
        .expect("the release has a serve recipe");
    let registered = recipe["variants"][0]["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["op"] == "register")
        .unwrap()["service"]
        .clone();
    let definition = services["items"]
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .map(|item| &mut item["service"])
        .find(|service| service["id"] == registered)
        .unwrap();
    change(recipe, definition);
    put(files, "recipes", &recipes);
    put(files, "services", &services);
}

/// Every variant's `on_failure` for one step.
fn declare(recipe: &mut Value, step: &str, alternatives: &Value) {
    for variant in recipe["variants"].as_array_mut().unwrap() {
        variant["on_failure"][step] = alternatives.clone();
    }
}

/// The serve recipe's own `generates` check asks a path the engine does not serve, and fails.
fn generation_fails(recipe: &mut Value) {
    for variant in recipe["variants"].as_array_mut().unwrap() {
        for check in variant["verify"].as_array_mut().unwrap() {
            if check["id"] == "generates" {
                check["request"]["path"] = json!("/nowhere-to-be-found");
            }
        }
    }
}

/// The journal's notes of what followed a failure, in order.
fn followed(journal: &[Value]) -> Vec<&Value> {
    journal
        .iter()
        .filter(|line| line["kind"] == "note" && line["outputs"]["code"] == "alternative")
        .collect()
}

/// The results of one action, in order.
fn results_of(journal: &[Value], n: u64) -> Vec<String> {
    journal
        .iter()
        .filter(|line| line["kind"] == "result" && line["outputs"]["action"] == json!(n))
        .map(|line| line["result"].as_str().unwrap().to_owned())
        .collect()
}

/// A start fails, the recipe declares a retry that changes one parameter, and the retry
/// works: the register the change makes another is taken back and carried out again, the
/// start is run again, and the run ends `DONE`. The journal says which alternative, who chose
/// it, and the value before and after.
#[test]
fn a_declared_retry_changes_one_parameter_and_the_run_ends_done() {
    let fixture = fixture_edited(&[], SERVED, &|files| {
        edit_serve(files, &|recipe, definition| {
            recipe["params"]["first_try"] =
                json!({ "type": "bool", "from": "user", "default": true });
            declare(
                recipe,
                "start",
                &json!([
                    { "alt": "without-the-switch", "do": "retry", "with": { "first_try": false } },
                    { "alt": "stop", "do": "abort" }
                ]),
            );
            let args = definition["exec"]["args"].as_array_mut().unwrap();
            args.push(json!({ "if": "first_try", "then": "--exit-while-loading" }));
            args.push(json!({ "if": "first_try", "then": "7" }));
        });
    });
    let done = fixture.setup_agreed(&[]);
    assert_eq!(code(&done), 0, "{}{}", out(&done), err(&done));
    transcript("retry.txt", &out(&done));
    let run = runs(&fixture.root).pop().unwrap();
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let notes = followed(&journal);
    assert_eq!(notes.len(), 1, "{notes:?}");
    let note = &notes[0]["outputs"];
    assert_eq!(note["do"], "retry");
    assert_eq!(note["by"], "default");
    assert_eq!(note["alt"], "without-the-switch");
    assert_eq!(note["failed"], "EXITED_BEFORE_READY");
    assert_eq!(note["param"], "first_try");
    assert_eq!(note["before"], json!({ "kind": "bool", "value": true }));
    assert_eq!(note["after"], json!({ "kind": "bool", "value": false }));
    assert!(note["actions_sha256"].is_string());
    // The register was taken back and opened again; the start failed once.
    let start = notes[0]["outputs"]["action"].as_u64().unwrap();
    let register = start - 1;
    assert!(journal.iter().any(|line| line["kind"] == "note"
        && line["outputs"]["reopened"] == true
        && line["outputs"]["action"] == json!(register)));
    assert_eq!(results_of(&journal, register), ["ok", "ok"]);
    assert_eq!(results_of(&journal, start), ["failed", "ok"]);
    let excerpt: Vec<String> = journal
        .iter()
        .filter(|line| {
            let n = line["outputs"]["action"].as_u64();
            n == Some(register) || n == Some(start)
        })
        .map(Value::to_string)
        .collect();
    transcript("retry-journal.jsonl", &excerpt.join("\n"));

    // Two processes: the one that ended while loading, and the one that serves. Both ended.
    let engines = callers(&fixture.listener, 2);
    assert_eq!(engines.len(), 2);
    assert!(engines.into_iter().all(has_ended));
    // One instance is registered, the one `active.json` names, started without the switch.
    let status = document(&fixture.fire(&["status", "--json"]));
    let instances = status["instances"].as_array().unwrap();
    assert_eq!(instances.len(), 1, "{status}");
    let active = read_json(&fixture.root.join("active.json"));
    assert_eq!(active["slots"][0]["service_id"], instances[0]["service_id"]);
    let id = instances[0]["service_id"].as_str().unwrap();
    let record = read_json(&fixture.root.join("services").join(id).join("service.json"));
    assert!(
        !record["exec"]["args"]
            .as_array()
            .unwrap()
            .contains(&json!("--exit-while-loading")),
        "{record}"
    );
    fixture.undone_in_both_forms(1);
}

/// A step is retried at most twice: the third failure has nothing eligible left, and the run
/// stops as the recipe's default says, with the engine's own exit.
#[test]
fn a_step_is_retried_at_most_twice() {
    let fixture = fixture_edited(&["--exit-while-loading", "7"], SERVED, &|files| {
        edit_serve(files, &|recipe, _| {
            declare(recipe, "start", &json!([{ "alt": "again", "do": "retry" }]));
        });
    });
    let failed = fixture.setup_agreed(&["--json"]);
    assert_eq!(
        failure(&failed),
        (
            50,
            "engine_start_failed".to_owned(),
            "EXITED_BEFORE_READY".to_owned()
        ),
        "{}{}",
        out(&failed),
        err(&failed)
    );
    let run = runs(&fixture.root).pop().unwrap();
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let done: Vec<&str> = followed(&journal)
        .iter()
        .map(|note| note["outputs"]["do"].as_str().unwrap())
        .collect();
    assert_eq!(done, ["retry", "retry", "abort"]);
    let start = followed(&journal)[0]["outputs"]["action"].as_u64().unwrap();
    assert_eq!(results_of(&journal, start), ["failed", "failed", "failed"]);
    let engines = callers(&fixture.listener, 3);
    assert_eq!(engines.len(), 3, "one start and two retries");
    assert!(engines.into_iter().all(has_ended));
    fixture.undone_in_both_forms(1);
}

/// A check of a `verify` list that fails, with a declared `skip`, is recorded as skipped and
/// the run goes on to `DONE`.
#[test]
fn a_declared_skip_lets_the_run_go_on() {
    let fixture = fixture_edited(&[], SERVED, &|files| {
        edit_serve(files, &|recipe, _| {
            generation_fails(recipe);
            declare(
                recipe,
                "generates",
                &json!([{ "alt": "go-on", "do": "skip" }]),
            );
        });
    });
    let done = fixture.setup_agreed(&["--events", "ndjson"]);
    assert_eq!(code(&done), 0, "{}{}", out(&done), err(&done));
    let run = runs(&fixture.root).pop().unwrap();
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let note = followed(&journal)[0]["outputs"].clone();
    assert_eq!(
        (note["do"].clone(), note["alt"].clone()),
        (json!("skip"), json!("go-on"))
    );
    let skipped = note["action"].as_u64().unwrap();
    assert_eq!(results_of(&journal, skipped), ["failed", "skipped"]);
    // The events say both.
    let finished: Vec<String> = out(&done)
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|event| event["type"] == "step_finished" && event["n"] == json!(skipped))
        .map(|event| event["result"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(finished, ["failed", "skipped"]);
    assert_eq!(
        read_json(&fixture.run_file(&run, "run.json"))["state"],
        "DONE"
    );
    // The engine of the pass that failed ended with it; the next pass started it again for
    // the checks that were left (D-F04-60). Both have ended, and there is no third.
    let engines = callers(&fixture.listener, 2);
    let more = waiting(&fixture.listener);
    assert_eq!((engines.len(), more.len()), (2, 0));
    assert!(engines.into_iter().all(has_ended));
    fixture.undone_in_both_forms(1);
}

/// Every process waiting on `listener` now, without waiting for one.
fn waiting(listener: &TcpListener) -> Vec<TcpStream> {
    listener.set_nonblocking(true).unwrap();
    std::iter::from_fn(|| listener.accept().ok().map(|(stream, _)| stream)).collect()
}

/// An alternative that asks for the plan to be looked at again returns the run to `REVIEW`,
/// with the failure's own exit; such a run is not carried on, and the next setup makes a plan.
#[test]
fn a_declared_amend_plan_returns_the_run_to_review() {
    let fixture = fixture_edited(&[], SERVED, &|files| {
        edit_serve(files, &|recipe, _| {
            generation_fails(recipe);
            declare(
                recipe,
                "generates",
                &json!([{ "alt": "look-again", "do": "amend_plan" }]),
            );
        });
    });
    let failed = fixture.setup_agreed(&["--json"]);
    assert_eq!(
        failure(&failed),
        (14, "step_failed".to_owned(), "CHECK_FAILED".to_owned()),
        "{}{}",
        out(&failed),
        err(&failed)
    );
    let run = runs(&fixture.root).pop().unwrap();
    assert_eq!(
        read_json(&fixture.run_file(&run, "run.json"))["state"],
        "REVIEW"
    );
    let note =
        followed(&read_lines(&fixture.run_file(&run, "journal.jsonl")))[0]["outputs"].clone();
    assert_eq!(note["do"], "amend_plan");
    let status = document(&fixture.fire(&["status", "--json"]));
    assert!(status.get("interrupted_run").is_none(), "{status}");
    assert!(callers(&fixture.listener, 1).into_iter().all(has_ended));
    // Not carried on: the next setup makes another run.
    let again = fixture.setup_agreed(&["--json"]);
    assert_eq!(code(&again), 14);
    assert_eq!(runs(&fixture.root).len(), 2, "{:?}", runs(&fixture.root));
    assert!(callers(&fixture.listener, 1).into_iter().all(has_ended));
    fixture.undone_in_both_forms(1);
}

// ── X7: a setup killed in the act, carried on ────────────────────────────────

/// The listing of a root that a run's own ids do not change: the instance's folder and
/// `active.json` name the run and its instance, which two runs never share.
fn without_ids(listing: &Listing) -> Listing {
    listing
        .iter()
        .filter(|(path, _)| !path.starts_with("services/") && path.as_str() != "active.json")
        .map(|(path, held)| (path.clone(), held.clone()))
        .collect()
}

/// X7, the download half: `fire setup` is killed by the handle the test holds while the
/// engine's archive is downloading, held slow by a rate only a development release may ask
/// for. The lock is free, nothing of the run is running, and the next `fire setup` carries
/// the same run on and asks only for the rest. What the root holds then is what an
/// uninterrupted setup leaves.
///
/// The unpack half is not made here: the test's archive unpacks in milliseconds, and no
/// event can say the command is inside it before it is over. The executor's own test kills a
/// process in each of the five writes of an action and resumes it
/// (`a_stop_after_each_of_the_five_writes_resumes_to_the_same_end`, and
/// `a_run_resumes_after_its_process_was_killed`).
#[test]
fn a_setup_killed_during_a_download_is_carried_on_to_what_an_uninterrupted_one_leaves() {
    let fixture = fixture(&[]);
    // A rate that holds the archive for about half a minute: long enough to be caught in.
    let rate = (fixture.archive.bytes.len() / 30).max(1024).to_string();
    let mut command = fire();
    command
        .args(["setup", "--intent", "balanced", "--brain", "none"])
        .arg("--profile")
        .arg(&fixture.profile)
        .arg("--artifact-source")
        .arg(&fixture.source)
        .args(["--yes", "--consent", CONSENT, "--events", "ndjson"])
        .args(["--download-rate", &rate])
        .arg("--state-dir")
        .arg(&fixture.root)
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    let mut running = Started(command.spawn().unwrap());
    let output = running.0.stdout.take().unwrap();
    let (said, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(output).lines().map_while(Result::ok) {
            if said.send(line).is_err() {
                break;
            }
        }
    });
    // The event: the archive's fetch has begun.
    loop {
        let line = heard
            .recv_timeout(Duration::from_secs(300))
            .expect("the run reached the archive's download");
        let event: Value = serde_json::from_str(&line).unwrap();
        if event["type"] == "step_started" && event["n"] == 1 {
            break;
        }
    }
    // Killed, by the handle this test holds, inside the archive's download: the rate holds it
    // for about half a minute, and nothing of it is written until a block is whole.
    running.0.kill().unwrap();
    running.0.wait().unwrap();
    assert_eq!(
        read_json(&fixture.run_file(&runs(&fixture.root).pop().unwrap(), "run.json"))["state"],
        "EXECUTE"
    );

    // The lock is free, and nothing of the run is running.
    let state = document(&fixture.fire(&["state", "--json"]));
    assert_ne!(state["lock"]["state"], "held", "{state}");
    assert_eq!(callers_now(&fixture.listener), 0);
    let run = runs(&fixture.root).pop().unwrap();

    // Carried on, at full speed: the same run, and the archive's download asked only for the
    // rest — its fetch finished once, after the one that was killed.
    let carried = fixture.setup_agreed(&[]);
    assert_eq!(code(&carried), 0, "{}{}", out(&carried), err(&carried));
    assert_eq!(runs(&fixture.root), std::slice::from_ref(&run));
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    assert_eq!(results_of(&journal, 1), ["ok"]);
    let resumed = journal
        .iter()
        .filter(|line| line["kind"] == "result" && line["outputs"]["action"] == 1)
        .find_map(|line| line["outputs"]["resumed_from"].as_u64());
    assert!(resumed.is_none_or(|from| from > 0), "{journal:?}");
    assert!(callers(&fixture.listener, 1).into_iter().all(has_ended));
    let interrupted = without_ids(&listing(&fixture.root));

    // What an uninterrupted setup leaves, on the same root after an undo of everything.
    let undone = fixture.fire(&["undo", "--all", "--models"]);
    assert_eq!(code(&undone), 0, "{}", out(&undone));
    assert_eq!(listing(&fixture.root), fixture.s0);
    let again = fixture.setup_agreed(&["--new"]);
    assert_eq!(code(&again), 0, "{}{}", out(&again), err(&again));
    assert!(callers(&fixture.listener, 1).into_iter().all(has_ended));
    assert_eq!(without_ids(&listing(&fixture.root)), interrupted);
    fixture.undone_in_both_forms(1);
}

/// A rate of nothing is no rate. (That a release trusted against the built-in keys refuses
/// the flag is not made here: no test can sign such a release, as for `--artifact-source`.)
#[test]
fn a_download_rate_of_nothing_is_refused() {
    let work = tempfile::tempdir().unwrap();
    let root = work.path().join("state");
    assert_eq!(
        code(
            &fire()
                .args(["state", "init", "--state-dir"])
                .arg(&root)
                .output()
                .unwrap()
        ),
        0
    );
    let zero = fire()
        .args([
            "setup",
            "--intent",
            "balanced",
            "--download-rate",
            "0",
            "--state-dir",
        ])
        .arg(&root)
        .output()
        .unwrap();
    assert_eq!(code(&zero), 2, "a rate of nothing is no rate");
}

// ── an install that needs an administrator and a restart (spec F09, §12) ──────

/// The variant every engine install recipe gains: the same steps, then a system package and a
/// restart, at a higher priority — so a grant of S4 selects it and S2 does not.
const ELEVATED: &str = "with-runtime";

/// The package the elevated variant installs, as the stand-in's system spells it.
const RUNTIME: &str = "Example.Runtime";

/// Every engine install recipe gains, beside each variant, one that also installs a system
/// package and then restarts, stated at class S4 in the index.
fn with_a_runtime_and_a_restart(files: &mut Files) {
    runtime_and_restart(files, true);
}

/// [`with_a_runtime_and_a_restart`] with the elevated variants as derived as the ones they copy:
/// a system change nobody has verified (spec F19, D-F19-78).
fn with_a_derived_runtime_and_a_restart(files: &mut Files) {
    runtime_and_restart(files, false);
}

/// Each install variant again, elevated: a system package and a restart, at S4. `verified`:
/// the elevated variants state that this project ran them, so that a policy may approve them
/// (spec F19, D-F19-78); otherwise they keep the provenance of the variant they copy.
fn runtime_and_restart(files: &mut Files, verified: bool) {
    let mut recipes = index(files, "recipes");
    for item in recipes["items"].as_array_mut().unwrap() {
        if item["recipe"]["verb"] != "install" {
            continue;
        }
        let variants = item["recipe"]["variants"].as_array().unwrap().clone();
        let entries = item["variants"].as_array().unwrap().clone();
        for variant in &variants {
            let mut elevated = variant.clone();
            let id = format!("{}-{ELEVATED}", variant["id"].as_str().unwrap());
            elevated["id"] = json!(id);
            elevated["priority"] = json!(variant["priority"].as_i64().unwrap() + 10);
            let steps = elevated["steps"].as_array_mut().unwrap();
            steps.push(json!({ "id": "runtime", "kind": "pkg", "manager": "winget",
                               "packages": [{ "name": RUNTIME, "version": "1.2.3" }] }));
            steps.push(json!({ "id": "restart", "kind": "reboot", "reason": "reason.runtime" }));
            if verified {
                elevated["provenance"] = json!({
                    "status": "verified",
                    "verified_on": [{ "class": "cpu.m", "os": "windows",
                                      "date": "2026-11-20", "evidence": "run:example-1" }]
                });
            }
            item["recipe"]["variants"]
                .as_array_mut()
                .unwrap()
                .push(elevated);
            let mut entry = entries
                .iter()
                .find(|entry| entry["id"] == variant["id"])
                .unwrap()
                .clone();
            entry["id"] = json!(id);
            entry["safety"] = json!("S4");
            item["variants"].as_array_mut().unwrap().push(entry);
        }
        item["safety"] = json!("S4");
    }
    put(files, "recipes", &recipes);
}

/// A folder standing in for the operating system (spec F15, D-F15-30), with the keys the
/// release was synced with.
fn os_standin(fixture: &Fixture) -> PathBuf {
    let work = fixture.root.parent().unwrap();
    let folder = work.join("os");
    std::fs::create_dir_all(folder.join("keys")).unwrap();
    std::fs::copy(
        work.join("keys").join("dev-local.pub"),
        folder.join("keys").join("dev-local.pub"),
    )
    .unwrap();
    folder
}

/// `fire setup --resume <run>` as a resume hook runs it — no consent, no grant, no intent —
/// over the stand-in.
fn resumed(fixture: &Fixture, run: &str, standin: &Path) -> Output {
    fire()
        .args(["setup", "--resume", run, "--brain", "none"])
        .arg("--profile")
        .arg(&fixture.profile)
        .arg("--artifact-source")
        .arg(&fixture.source)
        .arg("--os-standin")
        .arg(standin)
        .arg("--state-dir")
        .arg(&fixture.root)
        .output()
        .unwrap()
}

fn stood(standin: &Path) -> Value {
    std::fs::read(standin.join("system.json")).map_or_else(
        |_| json!({}),
        |bytes| serde_json::from_slice(&bytes).unwrap(),
    )
}

/// Spec F09 A-F09-43 and A-F09-44; spec F15 A-F15-15, in part: an install that needs a
/// system package and a restart, through the built binary, over the stand-in of the
/// operating system — nothing is elevated, installed or restarted on the machine the test
/// runs on.
#[test]
#[allow(clippy::too_many_lines)]
fn an_elevated_install_waits_for_a_restart_and_is_carried_on_through_the_stand_in() {
    let fixture = fixture_edited(&[], SERVED, &with_a_runtime_and_a_restart);
    let standin = os_standin(&fixture);

    // At S2 the variant that needs no administrator is planned, and the review names the one
    // a grant would select instead.
    let at_s2 = fixture.fire(&[
        "plan",
        "--intent",
        "balanced",
        "--brain",
        "none",
        "--json",
        "--profile",
        fixture.profile.to_str().unwrap(),
    ]);
    assert_eq!(code(&at_s2), 0, "{}{}", out(&at_s2), err(&at_s2));
    let review = document(&at_s2);
    let install = review["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["recipe"].as_str().unwrap().ends_with("/install"))
        .unwrap()
        .clone();
    assert!(!install["variant"].as_str().unwrap().ends_with(ELEVATED));
    assert_eq!(install["with_grant"]["class"], "S4", "{install}");
    assert!(
        install["with_grant"]["variant"]
            .as_str()
            .unwrap()
            .ends_with(ELEVATED)
    );
    assert!(install.get("elevated_because").is_none());
    assert_eq!(review["totals"]["reboots"], 0);

    // A grant above S2 is a flag, and one below it is no value.
    let below = fixture.setup_agreed(&["--max-class", "S1"]);
    assert_eq!(code(&below), 2, "{}", err(&below));
    let reboot_now = fixture.setup_agreed(&["--reboot", "now"]);
    assert_eq!(code(&reboot_now), 2, "{}", err(&reboot_now));
    assert!(err(&reboot_now).contains("--max-class S4"));

    // At S4, without the stand-in: a release trusted for development never reaches the real
    // helper, so the list is refused before its first effect.
    let unreachable = fixture.setup_agreed(&["--max-class", "S4"]);
    assert_eq!(
        code(&unreachable),
        17,
        "{}{}",
        out(&unreachable),
        err(&unreachable)
    );
    assert!(
        err(&unreachable).contains("administrator"),
        "{}",
        err(&unreachable)
    );
    let run = runs(&fixture.root).pop().unwrap();
    let plan = read_json(&fixture.run_file(&run, "plan.json"));
    assert_eq!(plan["approval"]["max_class"], "S4", "the grant is kept");
    assert_eq!(plan["approval"]["consent"], json!([CONSENT]));
    let step = plan["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["recipe"].as_str().unwrap().ends_with("/install"))
        .unwrap()
        .clone();
    assert!(step["variant"].as_str().unwrap().ends_with(ELEVATED));
    let because = step["elevated_because"].as_str().unwrap();
    assert!(because.contains("give less"), "{step}");
    // The recipe states no reason, and the review itself says so (spec F04, D-F04-140).
    assert!(
        because.ends_with("; why no way without one fits: the recipe does not say"),
        "{step}"
    );
    assert_eq!(plan["totals"]["reboots"], 1);
    assert_eq!(read_lines(&fixture.run_file(&run, "undo.jsonl")).len(), 0);

    // The person declines the system's prompt: 17, nothing of the package, and the run is
    // carried on by the next setup.
    std::fs::write(standin.join("prompt"), "decline").unwrap();
    let declined = resumed(&fixture, &run, &standin);
    assert_eq!(code(&declined), 17, "{}{}", out(&declined), err(&declined));
    assert!(
        stood(&standin)["packages"]
            .as_array()
            .is_none_or(Vec::is_empty)
    );

    // Approved: the package through the helper's own checks, then the restart's hook, and
    // the run waits.
    std::fs::write(standin.join("prompt"), "approve").unwrap();
    let waits = resumed(&fixture, &run, &standin);
    assert_eq!(code(&waits), 12, "{}{}", out(&waits), err(&waits));
    let system = stood(&standin);
    assert_eq!(system["packages"][0]["name"], RUNTIME, "{system}");
    assert_eq!(
        system["calls"].as_array().unwrap().len(),
        1,
        "one call: {system}"
    );
    let hooks: Vec<String> =
        serde_json::from_slice(&std::fs::read(standin.join("hooks.json")).unwrap()).unwrap();
    assert_eq!(hooks, std::slice::from_ref(&run));
    let state = read_json(&fixture.run_file(&run, "run.json"));
    assert_eq!(state["state"], "WAITING_REBOOT");
    assert_eq!(state["status"], "waiting_reboot");

    // The same boot: it still waits, and nothing is written.
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl")).len();
    let again = resumed(&fixture, &run, &standin);
    assert_eq!(code(&again), 12, "{}{}", out(&again), err(&again));
    assert_eq!(
        read_lines(&fixture.run_file(&run, "journal.jsonl")).len(),
        journal
    );

    // Another boot: the hook is cleared and the run ends done.
    std::fs::write(standin.join("boot"), "boot-2").unwrap();
    let done = resumed(&fixture, &run, &standin);
    assert_eq!(code(&done), 0, "{}{}", out(&done), err(&done));
    assert_eq!(
        read_json(&fixture.run_file(&run, "run.json"))["state"],
        "DONE"
    );
    // What a view is told, each the reading of one line (spec F09, A-F09-66; F04, A-F04-68):
    // the approval with its grant; the word before each prompt — the declined one and the
    // approved one — which the stand-in's helper says is the system's; and the wait, with its
    // hook.
    let lines = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let noted = |code: &str| -> Vec<&Value> {
        lines
            .iter()
            .filter(|line| line["kind"] == "note" && line["outputs"]["code"] == code)
            .collect()
    };
    let approved = noted("approved");
    assert_eq!(approved.len(), 1, "{approved:?}");
    assert_eq!(approved[0]["outputs"]["max_class"], "S4");
    let asked = noted("elevation_requested");
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(
        asked
            .iter()
            .all(|line| line["outputs"]["prompt"] == "system")
    );
    assert!(lines.iter().any(|line| {
        line["kind"] == "result"
            && line["outputs"]["waiting"] == true
            && line["outputs"]["hook"] == "set"
    }));
    // The engine was started by the run that went on, and ended with it.
    let held = callers(&fixture.listener, 1);
    assert_eq!(held.len(), 1, "the engine was started");
    assert!(held.into_iter().all(has_ended), "the engine is still alive");
    let _ = callers_now(&fixture.listener);
    let hooks: Vec<String> =
        serde_json::from_slice(&std::fs::read(standin.join("hooks.json")).unwrap()).unwrap();
    assert_eq!(hooks.len(), 0, "{hooks:?}");

    // A run that is done is no run to resume.
    let over = resumed(&fixture, &run, &standin);
    assert_eq!(code(&over), 2, "{}", err(&over));

    // The undo takes the package back through the helper, and the machine is as it was.
    let undone = fire()
        .args(["undo", "--all", "--models", "--os-standin"])
        .arg(&standin)
        .arg("--state-dir")
        .arg(&fixture.root)
        .output()
        .unwrap();
    assert_eq!(code(&undone), 0, "{}{}", out(&undone), err(&undone));
    let system = stood(&standin);
    assert!(
        system["packages"].as_array().unwrap().is_empty(),
        "{system}"
    );
    listed(&fixture.root, &fixture.s0);
    assert_eq!(callers_now(&fixture.listener), 0);
}

// ── a variant's own way back (spec F04, D-F04-132) ────────────────────────────

/// The variant every engine install recipe gains: the same steps, then the power plan set to
/// one a step says cannot be taken back, and the variant's own `rollback` step that sets the
/// plan an undo leaves — at a higher priority, so a grant of S3 selects it.
const WAY_BACK: &str = "with-way-back";

fn with_its_own_way_back(files: &mut Files) {
    let mut recipes = index(files, "recipes");
    for item in recipes["items"].as_array_mut().unwrap() {
        if item["recipe"]["verb"] != "install" {
            continue;
        }
        let variants = item["recipe"]["variants"].as_array().unwrap().clone();
        let entries = item["variants"].as_array().unwrap().clone();
        for variant in &variants {
            let mut tuned = variant.clone();
            let id = format!("{}-{WAY_BACK}", variant["id"].as_str().unwrap());
            tuned["id"] = json!(id);
            tuned["priority"] = json!(variant["priority"].as_i64().unwrap() + 10);
            tuned["steps"].as_array_mut().unwrap().push(
                json!({ "id": "power", "kind": "os_setting", "setting": "power_plan",
                        "key": "performance", "irreversible": true }),
            );
            tuned["rollback"] = json!([
                { "id": "power-back", "kind": "os_setting", "setting": "power_plan",
                  "key": "balanced" }
            ]);
            item["recipe"]["variants"]
                .as_array_mut()
                .unwrap()
                .push(tuned);
            let mut entry = entries
                .iter()
                .find(|entry| entry["id"] == variant["id"])
                .unwrap()
                .clone();
            entry["id"] = json!(id);
            entry["safety"] = json!("S3");
            item["variants"].as_array_mut().unwrap().push(entry);
        }
        item["safety"] = json!("S3");
    }
    put(files, "recipes", &recipes);
}

/// The power plan the stand-in's system holds now, if any.
fn power_plan(standin: &Path) -> Option<String> {
    stood(standin)["settings"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|setting| setting["setting"] == "power_plan")
        .and_then(|setting| setting["value"].as_str().map(str::to_owned))
}

/// Spec F04 A-F04-60, through the built binary over the stand-in of the operating system: the
/// plan shows the variant's way back apart, the setup does not carry it out and writes its
/// record, and `fire undo` derives the approved list again for the recorded machine, compares
/// it with the plan's digest and carries the way back out through the helper's own checks.
#[test]
fn a_variants_own_way_back_is_carried_out_by_fire_undo_through_the_stand_in() {
    let fixture = fixture_edited(&[], SERVED, &with_its_own_way_back);
    let standin = os_standin(&fixture);

    let set_up = fixture.setup_agreed(&[
        "--max-class",
        "S3",
        "--os-standin",
        standin.to_str().unwrap(),
    ]);
    assert_eq!(code(&set_up), 0, "{}{}", out(&set_up), err(&set_up));
    assert!(
        out(&set_up).contains("how this is undone"),
        "{}",
        out(&set_up)
    );
    assert_eq!(power_plan(&standin).as_deref(), Some("performance"));
    // The engine the run started ended with it.
    let held = callers(&fixture.listener, 1);
    assert_eq!(held.len(), 1, "the engine was started");
    assert!(held.into_iter().all(has_ended), "the engine is still alive");
    let run = runs(&fixture.root).pop().unwrap();
    let records = read_lines(&fixture.run_file(&run, "undo.jsonl"));
    let way_back: Vec<&Value> = records
        .iter()
        .filter(|record| record["action"]["op"] == "rollback")
        .collect();
    assert_eq!(way_back.len(), 1, "{records:?}");
    assert!(
        way_back[0]["action"]["variant"]
            .as_str()
            .unwrap()
            .ends_with(WAY_BACK)
    );
    let rolled_back = |line: &&Value| line["step"]["phase"] == "rollback";
    assert_eq!(
        read_lines(&fixture.run_file(&run, "journal.jsonl"))
            .iter()
            .filter(rolled_back)
            .count(),
        0,
        "the run does not carry its way back out"
    );

    let undone = fire()
        .args(["undo", "--all", "--models", "--os-standin"])
        .arg(&standin)
        .arg("--profile")
        .arg(&fixture.profile)
        .arg("--state-dir")
        .arg(&fixture.root)
        .output()
        .unwrap();
    assert_eq!(code(&undone), 0, "{}{}", out(&undone), err(&undone));
    assert!(
        out(&undone).contains("carried out the rollback steps of"),
        "{}",
        out(&undone)
    );
    // The setting the run made was put back, and then the way back set the plan it names.
    assert_eq!(power_plan(&standin).as_deref(), Some("balanced"));
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let lines: Vec<(&str, Option<&str>)> = journal
        .iter()
        .filter(rolled_back)
        .map(|line| (line["kind"].as_str().unwrap(), line["result"].as_str()))
        .collect();
    assert_eq!(lines, [("step", None), ("result", Some("ok"))]);
    assert_eq!(
        read_lines(&fixture.run_file(&run, "undo.jsonl")).len(),
        records.len(),
        "a rollback step has no undo record of its own"
    );
    listed(&fixture.root, &fixture.s0);
    assert_eq!(callers_now(&fixture.listener), 0);
}

// ── what an undo cannot take back (spec F15, D-F15-40) ────────────────────────────

/// Appends to the run's undo log a record that cannot be undone, for the step of the review's
/// first action, as the record of an installer with no way back is written; and gives back
/// its number. With `approved`, the review shows that action as irreversible before approval,
/// as it shows every such installer.
fn an_irreversible_record(fixture: &Fixture, run: &str, approved: bool) -> u64 {
    let review_file = fixture.run_file(run, "review.json");
    let mut review = read_json(&review_file);
    let step = review["actions"][0]["step"].clone();
    assert!(step.is_object(), "the review lists actions: {review}");
    if approved {
        review["actions"][0]["undo"] = json!("irreversible");
        std::fs::write(&review_file, serde_json::to_vec(&review).unwrap()).unwrap();
    }
    let log = fixture.run_file(run, "undo.jsonl");
    let records = read_lines(&log);
    let last = records.last().unwrap();
    let seq = last["seq"].as_u64().unwrap() + 1;
    let mut record = last.clone();
    record["seq"] = json!(seq);
    record["step"] = step;
    record["action"] = json!({
        "op": "irreversible",
        "reason": "an installer whose variant declares no steps to undo it"
    });
    record.as_object_mut().unwrap().remove("before");
    let mut text = std::fs::read_to_string(&log).unwrap();
    text.push_str(&serde_json::to_string(&record).unwrap());
    text.push('\n');
    std::fs::write(&log, text).unwrap();
    seq
}

/// Spec F15 A-F15-18, through the built binary and the stand-in engine: an undo that reaches a
/// record that cannot be undone and that the approved plan showed as such reports it and
/// exits 0; one the plan did not show so is left, named under `left` with `reason:
/// UNDO_IRREVERSIBLE`, and the command exits 15 — after taking back everything else.
#[test]
fn an_undo_exits_15_for_what_it_left_and_the_plan_did_not_say() {
    let fixture = fixture(&[]);

    // Approved as irreversible: reported, and no failure.
    let first = fixture.setup_agreed(&[]);
    assert_eq!(code(&first), 0, "{}{}", out(&first), err(&first));
    let run = runs(&fixture.root).pop().unwrap();
    let seq = an_irreversible_record(&fixture, &run, true);
    let undone = fixture.fire(&["undo", "--json"]);
    assert_eq!(code(&undone), 0, "{}{}", out(&undone), err(&undone));
    let said = document(&undone);
    assert!(said.get("reason").is_none(), "{said}");
    assert_eq!(said["runs"][0]["irreversible"], json!([seq]), "{said}");
    assert_eq!(said["runs"][0]["left"], json!([]), "{said}");
    assert!(callers(&fixture.listener, 1).into_iter().all(has_ended));

    // Not shown as irreversible: left, named, and exit 15 — the rest still taken back.
    let second = fixture.setup_agreed(&["--new"]);
    assert_eq!(code(&second), 0, "{}{}", out(&second), err(&second));
    let run = runs(&fixture.root).pop().unwrap();
    let seq = an_irreversible_record(&fixture, &run, false);
    let undone = fixture.fire(&["undo", "--json"]);
    assert_eq!(code(&undone), 15, "{}{}", out(&undone), err(&undone));
    let said = document(&undone);
    assert_eq!(said["reason"], "UNDO_IRREVERSIBLE", "{said}");
    let left = &said["runs"][0]["left"];
    assert_eq!(left.as_array().unwrap().len(), 1, "{said}");
    assert_eq!(left[0]["undo_ref"], seq);
    assert_eq!(
        left[0]["reason"],
        "an installer whose variant declares no steps to undo it"
    );
    assert!(left[0]["step"]["recipe"].is_string(), "{said}");
    assert!(said["runs"][0].get("failed").is_none(), "{said}");
    assert_ne!(said["runs"][0]["undone"], json!([]));
    assert!(!fixture.root.join("active.json").exists());

    // The text says the same, and a later undo of that run names it again.
    let again = fixture.fire(&["undo", &run]);
    assert_eq!(code(&again), 15, "{}{}", out(&again), err(&again));
    assert!(
        out(&again).contains(&format!("not taken back: undo record {seq}")),
        "{}",
        out(&again)
    );
    assert!(callers(&fixture.listener, 1).into_iter().all(has_ended));
    assert_eq!(callers_now(&fixture.listener), 0);
}

// ── another variant after a failure, without a new review (spec F04, D-F04-133) ───

/// The variant every engine install recipe gains: the same steps and a check that fails on
/// every machine, at a higher priority — so it is selected — with the original variant declared
/// as what follows the check's failure.
const FAILS_FIRST: &str = "fails-first";

fn with_a_variant_to_fall_back_to(files: &mut Files) {
    let mut recipes = index(files, "recipes");
    for item in recipes["items"].as_array_mut().unwrap() {
        if item["recipe"]["verb"] != "install" {
            continue;
        }
        let variants = item["recipe"]["variants"].as_array().unwrap().clone();
        let entries = item["variants"].as_array().unwrap().clone();
        for variant in &variants {
            let original = variant["id"].as_str().unwrap();
            let mut failing = variant.clone();
            let id = format!("{original}-{FAILS_FIRST}");
            failing["id"] = json!(id);
            failing["priority"] = json!(variant["priority"].as_i64().unwrap() + 10);
            failing["steps"].as_array_mut().unwrap().push(json!({
                "id": "check", "kind": "probe", "facet": "os",
                "expect": { "fact": "os.family", "eq": "plan9" }
            }));
            failing["on_failure"] = json!({
                "check": [{ "alt": "fall-back", "do": "switch_variant", "to": original }]
            });
            item["recipe"]["variants"]
                .as_array_mut()
                .unwrap()
                .push(failing);
            let mut entry = entries
                .iter()
                .find(|entry| entry["id"] == variant["id"])
                .unwrap()
                .clone();
            entry["id"] = json!(id);
            item["variants"].as_array_mut().unwrap().push(entry);
        }
    }
    put(files, "recipes", &recipes);
}

/// Spec F04 A-F04-61 through the built binary: the review lists the variant a failed check
/// switches to; the setup carries the failing variant out until its check fails, takes back what
/// it made, carries the listed variant out under numbers of its own and ends `DONE`; an undo
/// leaves the state root as it was.
#[test]
fn a_failed_check_switches_to_the_variant_the_review_listed_and_the_run_is_done() {
    let fixture = fixture_edited(&[], SERVED, &with_a_variant_to_fall_back_to);

    let set_up = fixture.setup_agreed(&[]);
    assert_eq!(code(&set_up), 0, "{}{}", out(&set_up), err(&set_up));
    assert!(
        out(&set_up).contains("#check fails: variant"),
        "{}",
        out(&set_up)
    );
    let run = runs(&fixture.root).pop().unwrap();
    assert_eq!(
        read_json(&fixture.run_file(&run, "run.json"))["state"],
        "DONE"
    );
    let plan = read_json(&fixture.run_file(&run, "plan.json"));
    let alternates = plan["alternates"].as_array().unwrap();
    assert_eq!(alternates.len(), 1, "{plan}");
    assert!(plan["alternates_sha256"].is_string());
    let to = alternates[0]["variant"].as_str().unwrap().to_owned();
    assert!(!to.ends_with(FAILS_FIRST));

    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let switch = journal
        .iter()
        .find(|line| line["outputs"]["switched_to"].is_string())
        .unwrap_or_else(|| panic!("no switch was written: {journal:?}"));
    assert_eq!(switch["outputs"]["switched_to"], json!(to));
    let first = switch["outputs"]["first"].as_u64().unwrap();
    let listed_actions = read_json(&fixture.run_file(&run, "review.json"))["actions"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(
        usize::try_from(first).unwrap(),
        listed_actions + 1,
        "numbered after the list"
    );
    // What the failed variant made was taken back before the other one ran.
    let switched_at = switch["seq"].as_u64().unwrap();
    assert!(
        journal.iter().any(|line| line["kind"] == "undo"
            && line["result"] == "ok"
            && line["seq"].as_u64().unwrap() > switched_at),
        "{journal:?}"
    );
    // The variant switched to carried its actions out under numbers after the list's.
    assert!(
        journal.iter().any(|line| line["kind"] == "result"
            && line["result"] == "ok"
            && line["step"]["variant"] == json!(to)
            && line["outputs"]["action"].as_u64().unwrap_or_default() >= first),
        "{journal:?}"
    );
    let held = callers(&fixture.listener, 1);
    assert!(!held.is_empty(), "the engine was started");
    assert!(held.into_iter().all(has_ended), "the engine is still alive");

    let undone = fixture.fire(&["undo", "--all", "--models"]);
    assert_eq!(code(&undone), 0, "{}{}", out(&undone), err(&undone));
    listed(&fixture.root, &fixture.s0);
    assert_eq!(callers_now(&fixture.listener), 0);
}

// ── The same path through the server, by requests alone (spec F12, A-F12-36) ─────────────────

/// One answer of the server: its status and its body as JSON.
struct Reply {
    status: u16,
    json: Value,
}

/// One request to the server with a bearer token.
fn request(
    port: u16,
    method: &str,
    path: &str,
    token: &str,
    body: &str,
    extra: &[(&str, &str)],
) -> Reply {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    stream
        .set_read_timeout(Some(Duration::from_secs(120)))
        .unwrap();
    let mut text = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n"
    );
    if method == "POST" {
        let _ = write!(text, "Content-Length: {}\r\n", body.len());
        if !body.is_empty() {
            text.push_str("Content-Type: application/json\r\n");
        }
    }
    for (name, value) in extra {
        let _ = write!(text, "{name}: {value}\r\n");
    }
    text.push_str("\r\n");
    text.push_str(body);
    stream.write_all(text.as_bytes()).unwrap();
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    let (head, rest) = answer.split_once("\r\n\r\n").expect("an HTTP answer");
    Reply {
        status: head.split_whitespace().nth(1).unwrap().parse().unwrap(),
        json: serde_json::from_str(rest.trim()).unwrap_or(Value::Null),
    }
}

/// The server's event stream, read event by event.
struct Events(BufReader<TcpStream>);

/// How long one wait on the stream may last, as a whole. The stream's heartbeat comes sooner
/// than any read timeout, so a read timeout alone would let a wait for an event never told last
/// the stream's fifteen-minute lifetime.
const EVENTS_WAIT: Duration = Duration::from_mins(10);

impl Events {
    fn open(port: u16, token: &str) -> Self {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            stream,
            "GET /fire/v1/events HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\r\n"
        )
        .unwrap();
        let mut events = Self(BufReader::new(stream));
        let deadline = std::time::Instant::now() + EVENTS_WAIT;
        let mut line = String::new();
        while !line.starts_with("event: hello") {
            line = events.line(deadline, "hello");
        }
        events
    }

    /// The next line, which must come before `deadline`.
    fn line(&mut self, deadline: std::time::Instant, waiting_for: &str) -> String {
        let left = deadline.saturating_duration_since(std::time::Instant::now());
        assert!(
            !left.is_zero(),
            "no `{waiting_for}` event as wanted within {EVENTS_WAIT:?}"
        );
        self.0.get_ref().set_read_timeout(Some(left)).unwrap();
        let mut line = String::new();
        let read = self.0.read_line(&mut line).unwrap_or_else(|error| {
            panic!("no `{waiting_for}` event as wanted within {EVENTS_WAIT:?}: {error}")
        });
        assert_ne!(
            read, 0,
            "the stream ended while waiting for `{waiting_for}`"
        );
        line
    }

    /// The data of the next event named `name` for which `wanted` holds; every event read on
    /// the way is kept in `seen`.
    fn until(
        &mut self,
        seen: &mut Vec<(String, Value)>,
        name: &str,
        wanted: &dyn Fn(&Value) -> bool,
    ) -> Value {
        let deadline = std::time::Instant::now() + EVENTS_WAIT;
        let mut event = String::new();
        loop {
            let line = self.line(deadline, name);
            let line = line.trim_end();
            if let Some(found) = line.strip_prefix("event: ") {
                found.clone_into(&mut event);
            } else if let Some(data) = line.strip_prefix("data: ") {
                let value: Value = serde_json::from_str(data).unwrap();
                seen.push((event.clone(), value.clone()));
                if event == name && wanted(&value) {
                    return value;
                }
            }
        }
    }
}

/// Spec F12 A-F12-36, as far as this build carries it: the first path set up through `fire
/// serve` by requests alone — the recorded machine saved as the profile, a run planned to its
/// review, approved with the digest and the consent its review asks for, carried out to `DONE`,
/// the model served through `/v1` with a key made by a request, and an undo that leaves the
/// state root as it was but for the kept model. Every event of the run is on the stream, in the
/// order of its journal, and `Status.setup.offers` holds, at each point, the command the next
/// request is.
#[test]
#[allow(clippy::too_many_lines)]
fn the_first_path_is_set_up_through_the_server_by_requests_alone() {
    let fixture = fixture(&[]);
    let token = std::fs::read_to_string(fixture.root.join("admin.token"))
        .unwrap()
        .trim()
        .to_owned();
    let mut serving = Started(
        fire()
            .args(["serve", "--port", "0", "--json", "--profile"])
            .arg(&fixture.profile)
            .arg("--artifact-source")
            .arg(&fixture.source)
            .arg("--state-dir")
            .arg(&fixture.root)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );
    let report: Value = serde_json::from_str(&first_line(&mut serving.0)).unwrap();
    let port = u16::try_from(report["port"].as_u64().unwrap()).unwrap();
    let mut events = Events::open(port, &token);
    let mut seen = Vec::new();
    let offers = |port: u16| -> Vec<String> {
        request(port, "GET", "/fire/v1/status", &token, "", &[]).json["setup"]["offers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|offer| offer.as_str().unwrap().to_owned())
            .collect()
    };
    // A release is synced: a plan is offered.
    assert!(offers(port).contains(&"plan".to_owned()));

    // The profile: the recorded machine, saved as `fire probe --save` would save a measured one.
    let saved = request(port, "POST", "/fire/v1/machine/profile", &token, "", &[]);
    assert_eq!(saved.status, 202, "{}", saved.json);
    let op = saved.json["op_id"].as_str().unwrap().to_owned();
    let ended = events.until(&mut seen, "operation", &|op_now| {
        op_now["op_id"] == op.as_str() && op_now["state"] != "running"
    });
    assert_eq!(ended["state"], "succeeded", "{ended}");
    let recorded = read_json(&fixture.profile);
    let stored = read_json(&fixture.root.join("machine").join("profile.json"));
    assert_eq!(stored["profile_hash"], recorded["profile_hash"]);

    // What a choice of each brain is, as the server says it (D-F12-86), and the command line too.
    let brains = request(port, "GET", "/fire/v1/brain", &token, "", &[]).json;
    let row = |id: &str| {
        brains["brains"]
            .as_array()
            .unwrap()
            .iter()
            .find(|row| row["id"] == id)
            .unwrap_or_else(|| panic!("no brain {id}: {brains}"))
            .clone()
    };
    let hosted = row("brain.ever-api");
    assert_eq!(
        (&hosted["choice"], &hosted["needs"]),
        (&json!("ever"), &json!("sign_in"))
    );
    let own = row("brain.own-key");
    assert_eq!(
        (&own["choice"], &own["needs"]),
        (&json!("byok"), &json!("terminal"))
    );
    assert_eq!(own["command"], "fire brain set byok");
    for local in brains["brains"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|row| row["kind"] == "local")
    {
        assert_eq!(local["choice"], "local", "{local}");
        assert!(local.get("needs").is_none(), "{local}");
    }
    let printed = document(&fixture.fire(&["brain", "list", "--json"]));
    assert_eq!(printed["brains"], brains["brains"]);
    let mismatched = request(
        port,
        "POST",
        "/fire/v1/brain/selection",
        &token,
        r#"{"kind":"local","id":"brain.own-key"}"#,
        &[],
    );
    assert_eq!(mismatched.status, 400, "{}", mismatched.json);
    assert_eq!(mismatched.json["error"]["reason"], "BODY_INVALID");

    // The run, planned to its review.
    let made = request(
        port,
        "POST",
        "/fire/v1/runs",
        &token,
        r#"{"kind":"setup","intent":"balanced"}"#,
        &[("Idempotency-Key", "first-path-through-the-server")],
    );
    assert_eq!(made.status, 202, "{}", made.json);
    let run = made.json["run_id"].as_str().unwrap().to_owned();
    let setup = events.until(&mut seen, "setup", &|setup| {
        // A run waits for its approval only once its review can be read (D-F12-87).
        if setup["waiting"] == "approval" {
            let waits = setup["run_id"].as_str().unwrap();
            assert!(
                fixture.run_file(waits, "review.json").exists(),
                "{setup} before its review was written"
            );
        }
        setup["run_id"] == run.as_str()
            && setup["offers"]
                .as_array()
                .is_some_and(|offers| offers.iter().any(|offer| offer == "approve"))
    });
    assert_eq!(setup["waiting"], "approval", "{setup}");
    let review = request(
        port,
        "GET",
        &format!("/fire/v1/runs/{run}/review"),
        &token,
        "",
        &[],
    )
    .json;
    assert_eq!(review["outcome"], "planned", "{review}");
    let plan = request(
        port,
        "GET",
        &format!("/fire/v1/runs/{run}/plan"),
        &token,
        "",
        &[],
    )
    .json;
    let digest = plan["actions_sha256"].as_str().unwrap().to_owned();
    let consents: Vec<String> = review["consents"]
        .as_array()
        .map(|needs| {
            needs
                .iter()
                .map(|need| need["flag"].as_str().unwrap().to_owned())
                .collect()
        })
        .unwrap_or_default();
    assert_eq!(consents, [CONSENT]);

    // Approved without the consent: refused, and nothing written.
    let without = format!(r#"{{"actions_sha256":"{digest}","consent":[]}}"#);
    let refused = request(
        port,
        "POST",
        &format!("/fire/v1/runs/{run}/approval"),
        &token,
        &without,
        &[],
    );
    assert_eq!(refused.status, 409, "{}", refused.json);
    assert_eq!(refused.json["error"]["reason"], "CONSENT_MISSING");
    assert!(plan.get("approval").is_none());

    // Approved: carried out to `DONE`.
    let approval = format!(r#"{{"actions_sha256":"{digest}","consent":["{CONSENT}"]}}"#);
    let carried = request(
        port,
        "POST",
        &format!("/fire/v1/runs/{run}/approval"),
        &token,
        &approval,
        &[],
    );
    assert_eq!(carried.status, 202, "{}", carried.json);
    let done = events.until(&mut seen, "state_entered", &|event| {
        event["run_id"] == run.as_str()
            && matches!(
                event["state"].as_str(),
                Some("DONE" | "FAILED" | "CANCELLED")
            )
    });
    assert_eq!(done["state"], "DONE", "{seen:?}");
    // The carrying is over once the page may plan again; the engines were read again before.
    events.until(&mut seen, "setup", &|setup| {
        setup["offers"]
            .as_array()
            .is_some_and(|offers| offers.iter().any(|offer| offer == "plan"))
    });
    let states: Vec<&str> = seen
        .iter()
        .filter(|(name, event)| name == "state_entered" && event["run_id"] == run.as_str())
        .filter_map(|(_, event)| event["state"].as_str())
        .skip_while(|state| *state != "EXECUTE")
        .collect();
    assert_eq!(
        states,
        ["EXECUTE", "BENCH", "TUNE", "VERIFY", "PUBLISH", "DONE"]
    );
    // The stream's events of the run come in the order of its journal, and each download's
    // `progress` after the start of its action.
    in_the_journals_order(&seen, &run);
    assert!(fixture.root.join("active.json").exists());

    // The model is served through `/v1`, with a key made by a request.
    let served = request(port, "GET", "/fire/v1/status", &token, "", &[]).json;
    assert_eq!(served["endpoint"]["models"][0]["serving"], true, "{served}");
    assert_ne!(served["endpoint"]["examples"].as_array().unwrap().len(), 0);
    let key = request(
        port,
        "POST",
        "/fire/v1/keys",
        &token,
        r#"{"name":"path"}"#,
        &[("Idempotency-Key", "first-path-key-through-server")],
    );
    assert_eq!(key.status, 201, "{}", key.json);
    let model = read_json(&fixture.root.join("active.json"))["slots"][0]["model"].clone();
    let hello = json!([{ "role": "user", "content": "hello" }]);
    let answered = completion(
        port,
        key.json["key"].as_str().unwrap(),
        &json!({ "model": model, "stream": false, "messages": hello }),
    );
    assert_eq!(answered.status, 200, "{}", answered.head);
    assert!(answered.body.contains("one two three"), "{}", answered.body);
    assert!(offers(port).contains(&"undo".to_owned()));

    // The undo, as an operation: the state root is as it was, but for the kept model.
    let undo = request(
        port,
        "POST",
        &format!("/fire/v1/runs/{run}/undo"),
        &token,
        r#"{"models":false}"#,
        &[],
    );
    assert_eq!(undo.status, 202, "{}", undo.json);
    let op = undo.json["op_id"].as_str().unwrap().to_owned();
    let ended = events.until(&mut seen, "operation", &|op_now| {
        op_now["op_id"] == op.as_str() && op_now["state"] != "running"
    });
    assert_eq!(ended["state"], "succeeded", "{ended}");
    let kept: Vec<String> = ended["result"]["runs"][0]["kept"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|kept| kept["files"].as_array().unwrap().clone())
        .map(|file| file.as_str().unwrap().to_owned())
        .collect();
    assert_eq!(kept.len(), 2, "{ended}");
    // Every engine that was started said so on the test's listener: the run's own, and the
    // server's, started again from `active.json` when the run ended (D-F12-68). Each ends.
    let started = callers(&fixture.listener, 2);
    assert_eq!(started.len(), 2, "the run's engine and the server's");
    drop(events);
    drop(serving);
    assert!(
        started.into_iter().all(has_ended),
        "an engine outlived the server"
    );
    assert_eq!(
        callers_now(&fixture.listener),
        0,
        "an engine was started after"
    );
    // The server's own files: the lock it held is gone with it, the key it made stays.
    let mut expected = fixture.s0_with(&kept);
    let now = listing(&fixture.root);
    for (path, entry) in &now {
        if path.starts_with("keys.json") || path.starts_with("machine/") {
            expected.insert(path.clone(), entry.clone());
        }
    }
    listed(&fixture.root, &expected);
}

// ── The rest of the setup through the server (spec F12, A-F12-36 … A-F12-38, A-F12-42 … A-F12-44) ──

/// A `fire serve` of a fixture's root on the stand-in, its token, and its stream with every
/// event read so far.
struct Through {
    port: u16,
    token: String,
    events: Events,
    seen: Vec<(String, Value)>,
    serving: Started,
}

impl Through {
    /// `fire serve --profile --artifact-source [more…]`, the leader of a process group of its own
    /// so that it can be asked to end alone.
    fn serve(fixture: &Fixture, more: &[&std::ffi::OsStr]) -> Self {
        let token = std::fs::read_to_string(fixture.root.join("admin.token"))
            .unwrap()
            .trim()
            .to_owned();
        let mut command = fire();
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
            command.creation_flags(CREATE_NEW_PROCESS_GROUP);
        }
        command
            .args(["serve", "--port", "0", "--json", "--profile"])
            .arg(&fixture.profile)
            .arg("--artifact-source")
            .arg(&fixture.source)
            .args(more)
            .arg("--state-dir")
            .arg(&fixture.root)
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        let mut serving = Started(command.spawn().unwrap());
        let report: Value = serde_json::from_str(&first_line(&mut serving.0)).unwrap();
        let port = u16::try_from(report["port"].as_u64().unwrap()).unwrap();
        let events = Events::open(port, &token);
        Self {
            port,
            token,
            events,
            seen: Vec::new(),
            serving,
        }
    }

    fn get(&self, path: &str) -> Value {
        request(self.port, "GET", path, &self.token, "", &[]).json
    }

    fn post(&self, path: &str, body: &str) -> Reply {
        request(self.port, "POST", path, &self.token, body, &[])
    }

    fn post_keyed(&self, path: &str, body: &str, key: &str) -> Reply {
        request(
            self.port,
            "POST",
            path,
            &self.token,
            body,
            &[("Idempotency-Key", key)],
        )
    }

    fn until(&mut self, name: &str, wanted: &dyn Fn(&Value) -> bool) -> Value {
        self.events.until(&mut self.seen, name, wanted)
    }

    /// The commands the server would accept now.
    fn offers(&self) -> Vec<String> {
        self.get("/fire/v1/status")["setup"]["offers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|offer| offer.as_str().unwrap().to_owned())
            .collect()
    }

    /// Waits for the server to say it would plan again: nothing is planned or carried now. An
    /// event that said so before the last request was accepted is passed over: the status, read
    /// when the event arrives, says whether it is still so.
    fn settled(&mut self) -> Value {
        loop {
            let setup = self.until("setup", &|setup| {
                setup["offers"]
                    .as_array()
                    .is_some_and(|offers| offers.iter().any(|offer| offer == "plan"))
            });
            if self.offers().iter().any(|offer| offer == "plan") {
                return setup;
            }
        }
    }

    /// Follows the operation an answer started to its end.
    fn ended(&mut self, started: &Reply) -> Value {
        assert_eq!(started.status, 202, "{}", started.json);
        let op = started.json["op_id"].as_str().unwrap().to_owned();
        self.until("operation", &|now| {
            now["op_id"] == op.as_str() && now["state"] != "running"
        })
    }

    /// A run planned to its review from `body`, under `key`: its id.
    fn planned(&mut self, body: &str, key: &str) -> String {
        let made = self.post_keyed("/fire/v1/runs", body, key);
        assert_eq!(made.status, 202, "{}", made.json);
        let run = made.json["run_id"].as_str().unwrap().to_owned();
        self.settled();
        run
    }

    fn run(&self, run: &str) -> Value {
        self.get(&format!("/fire/v1/runs/{run}"))
    }

    /// The digest of the run's action list, and the consents its review asks for.
    fn to_approve(&self, run: &str) -> (String, Vec<String>) {
        let plan = self.get(&format!("/fire/v1/runs/{run}/plan"));
        let review = self.get(&format!("/fire/v1/runs/{run}/review"));
        let consents = review["consents"]
            .as_array()
            .map(|needs| {
                needs
                    .iter()
                    .map(|need| need["flag"].as_str().unwrap().to_owned())
                    .collect()
            })
            .unwrap_or_default();
        (
            plan["actions_sha256"].as_str().unwrap().to_owned(),
            consents,
        )
    }

    fn approval(digest: &str, consents: &[String]) -> String {
        json!({ "actions_sha256": digest, "consent": consents }).to_string()
    }

    /// The events of `run` seen so far, by name.
    fn of_run(&self, run: &str, name: &str) -> Vec<Value> {
        self.seen
            .iter()
            .filter(|(event, data)| event == name && data["run_id"] == run)
            .map(|(_, data)| data.clone())
            .collect()
    }
}

/// The stream carries a run's events in the order of its journal, and each `progress` of a
/// download after the `step_started` of its action (D-F12-64, D-F12-85).
fn in_the_journals_order(seen: &[(String, Value)], run: &str) {
    let lines: Vec<u64> = seen
        .iter()
        .filter(|(name, event)| name != "progress" && event["run_id"] == run)
        .filter_map(|(_, event)| event["seq"].as_u64())
        .collect();
    assert!(lines.windows(2).all(|pair| pair[0] < pair[1]), "{lines:?}");
    let mut started = BTreeMap::new();
    let mut progressed = 0;
    for (name, event) in seen.iter().filter(|(_, event)| event["run_id"] == run) {
        match name.as_str() {
            "step_started" => {
                started.insert(event["n"].as_u64().unwrap(), event["seq"].as_u64().unwrap());
            }
            "progress" => {
                let n = event["n"].as_u64().unwrap();
                let step = started
                    .get(&n)
                    .unwrap_or_else(|| panic!("a progress of action {n} before it started"));
                assert!(event["seq"].as_u64().unwrap() >= *step, "{event}");
                assert!(event["done"].as_u64().unwrap() <= event["total"].as_u64().unwrap());
                progressed += 1;
            }
            _ => {}
        }
    }
    assert_ne!(progressed, 0, "no download said how far it was");
}

// ── A model found on the machine, through the server (spec F05, D-F05-46) ───────────────────

/// The store kind the found file is listed under.
const FOUND_STORE: &str = "store.example-found";

/// A copy of the fixture's model file in a folder of its own, listed as the one model of a plain
/// store in the profile `fire serve` saves: a file found on this machine. Its path.
fn with_a_found_model(fixture: &Fixture) -> PathBuf {
    let folder = fixture.root.parent().unwrap().join("found-models");
    std::fs::create_dir_all(&folder).unwrap();
    let file = folder.join("model.gguf");
    std::fs::write(&file, &fixture.model.bytes).unwrap();
    let mut profile = read_json(&fixture.profile);
    let store = json!({
        "kind": FOUND_STORE, "path": folder.to_string_lossy(), "exists": true, "readable": true,
        "layout": "flat_files", "truncated": false,
        "models": [{ "path": file.to_string_lossy(), "format": "gguf",
                     "size_bytes": fixture.model.bytes.len(), "inspected": false,
                     "architecture": null, "name": null, "file_type": null,
                     "bits_per_weight": null, "context_length": null, "block_count": null,
                     "embedding_length": null, "head_count": null, "head_count_kv": null,
                     "tensor_count": null }]
    });
    match profile["model_stores"].as_array_mut() {
        Some(stores) => stores.push(store),
        None => profile["model_stores"] = json!([store]),
    }
    std::fs::write(&fixture.profile, serde_json::to_vec(&profile).unwrap()).unwrap();
    file
}

/// The review's download row of the fixture's model.
fn model_row(review: &Value, fixture: &Fixture) -> Value {
    review["downloads"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["artifact"] == fixture.model.id.as_str())
        .unwrap_or_else(|| panic!("no download row of the model: {review}"))
        .clone()
}

/// Approves `run` as its review asks, and waits until the server carries nothing: the state the
/// run is left in. A run that stopped before its first effect is left where it stood, so this
/// waits for the server and not for a final state.
fn approved_to_its_end(through: &mut Through, run: &str) -> String {
    let (digest, consents) = through.to_approve(run);
    let approved = through.post(
        &format!("/fire/v1/runs/{run}/approval"),
        &Through::approval(&digest, &consents),
    );
    assert_eq!(approved.status, 202, "{}", approved.json);
    through.settled();
    through.run(run)["state"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// A-F05-28 over the path's fixture (spec F05, D-F05-46): a file of the model's pin found
/// on the machine, through `fire serve`. While nothing has read it, the plan the local API makes
/// offers the download and reads no file; the approved run reads the file and still carries out
/// the download it was approved for, never `ACTIONS_CHANGED`, and the file is remembered then.
/// Once it is remembered, with the model taken back out of the store, the plan offers the found
/// file in place of the download, asks no `large_download` for it, and the run adopts it.
#[test]
#[allow(clippy::too_many_lines)]
fn through_the_server_a_found_model_is_offered_once_remembered_and_a_run_keeps_to_its_approval() {
    let fixture = fixture(&[]);
    let found = with_a_found_model(&fixture);
    let remembered_at = fixture.root.join("store/found.json");
    let stored_ref = fixture
        .root
        .join("store/refs")
        .join(format!("{}.json", sha256_hex(&fixture.model.bytes)));

    // First seen: the plan offers the download and reads nothing; the run keeps to it.
    let mut through = Through::serve(&fixture, &[]);
    let saved = through.post("/fire/v1/machine/profile", "");
    assert_eq!(through.ended(&saved)["state"], "succeeded");
    let run = through.planned(
        r#"{"kind":"setup","intent":"balanced"}"#,
        "found-model-first-seen-0001",
    );
    let review = through.get(&format!("/fire/v1/runs/{run}/review"));
    let row = model_row(&review, &fixture);
    assert!(
        row.get("found").is_none(),
        "offered before it was read: {row}"
    );
    assert!(
        !remembered_at.exists(),
        "a plan the page asks for reads no file"
    );
    let ended = approved_to_its_end(&mut through, &run);
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    assert_eq!(ended, "DONE", "{journal:?}");
    assert!(
        !journal
            .iter()
            .any(|line| line.to_string().contains("ACTIONS_CHANGED")),
        "{journal:?}"
    );
    assert_eq!(read_json(&stored_ref)["source"], "development");
    let remembered = read_json(&remembered_at);
    let shown = found.to_string_lossy().into_owned();
    assert!(
        remembered["files"]
            .as_array()
            .unwrap()
            .iter()
            .any(|file| file["path"] == shown.as_str() && file["store"] == FOUND_STORE),
        "the run did not remember the found file: {remembered}"
    );
    drop(through);

    // The model is taken back out of the store; the found file stays remembered.
    let undone = fixture.fire(&["undo", "--all", "--models"]);
    assert_eq!(code(&undone), 0, "{}{}", out(&undone), err(&undone));
    assert!(!stored_ref.exists(), "the model is still stored");
    assert!(remembered_at.exists());

    // Remembered: the plan offers the found file, and the run adopts it.
    let mut through = Through::serve(&fixture, &[]);
    let run = through.planned(
        r#"{"kind":"setup","intent":"balanced"}"#,
        "found-model-remembered-0001",
    );
    let review = through.get(&format!("/fire/v1/runs/{run}/review"));
    let row = model_row(&review, &fixture);
    assert_eq!(
        row["found"],
        json!({ "store": FOUND_STORE, "link": false }),
        "{row}"
    );
    assert!(
        !row["consent"]
            .as_array()
            .is_some_and(|flags| flags.iter().any(|flag| flag == "large_download")),
        "{row}"
    );
    let ended = approved_to_its_end(&mut through, &run);
    assert_eq!(
        ended,
        "DONE",
        "{:?}",
        read_lines(&fixture.run_file(&run, "journal.jsonl"))
    );
    drop(through);
    assert_eq!(read_json(&stored_ref)["source"], "found", "{run}");
    // The found file is as it was: copied, never moved or changed.
    assert_eq!(std::fs::read(&found).unwrap(), fixture.model.bytes);
}

/// Spec F12 A-F12-36, the elevated half, and A-F12-37's declined prompt, A-F12-42's restart and
/// A-F12-43's `rerun`, by requests alone over the stand-in of the operating system: a plan at S2
/// names the S4 variant a grant would select; planned again at S4, an approval with another
/// digest is refused; the system's prompt declined fails the action and the run, which then
/// offers to carry on and to undo; carried on with the prompt approved, the package is installed
/// and the run waits for a restart; carried on again on the same boot it still waits and writes
/// nothing; a restart asked of the server gives the stand-in a new boot; carried on, the run is
/// `DONE` and its model served; another machine swapped in is said to be one, and a run then
/// started saves its profile first; and the undo takes the package back.
#[test]
#[allow(clippy::too_many_lines)]
fn an_elevated_install_and_its_restart_are_carried_through_the_server_by_requests_alone() {
    let fixture = fixture_edited(&[], SERVED, &with_a_runtime_and_a_restart);
    let standin = os_standin(&fixture);
    let mut through = Through::serve(&fixture, &["--os-standin".as_ref(), standin.as_os_str()]);
    let saved = through.post("/fire/v1/machine/profile", "");
    assert_eq!(through.ended(&saved)["state"], "succeeded");

    // At S2, the variant that needs no administrator, and the one a grant would select.
    let at_s2 = through.planned(
        r#"{"kind":"setup","intent":"balanced"}"#,
        "elevated-plan-at-s2-0001",
    );
    let review = through.get(&format!("/fire/v1/runs/{at_s2}/review"));
    let install = review["steps"]
        .as_array()
        .unwrap()
        .iter()
        .find(|step| step["recipe"].as_str().unwrap().ends_with("/install"))
        .unwrap()
        .clone();
    assert_eq!(install["with_grant"]["class"], "S4", "{install}");
    // A restart is asked only of a run that waits for one.
    let refused = through.post(&format!("/fire/v1/runs/{at_s2}/restart"), "");
    assert_eq!(refused.status, 409, "{}", refused.json);
    assert_eq!(refused.json["error"]["reason"], "RUN_NOT_IN_STATE");

    // Planned again at S4: the review states the grant, and the approval is what is offered.
    let run = through.planned(
        r#"{"kind":"setup","intent":"balanced","max_class":"S4"}"#,
        "elevated-plan-at-s4-0001",
    );
    assert_eq!(
        through.get(&format!("/fire/v1/runs/{run}/review"))["grant"],
        "S4"
    );
    // The plan at S2 was superseded by it (D-F12-92): the demo's page went back to it after DONE.
    superseded_by(&through, &fixture, &at_s2, &run);
    let offers = through.offers();
    assert!(
        ["plan", "pick", "approve"]
            .iter()
            .all(|offer| offers.contains(&(*offer).to_owned())),
        "{offers:?}"
    );
    let (digest, consents) = through.to_approve(&run);
    let other = through.post(
        &format!("/fire/v1/runs/{run}/approval"),
        &Through::approval(&"0".repeat(64), &consents),
    );
    assert_eq!(other.status, 409, "{}", other.json);
    assert_eq!(other.json["error"]["code"], "approval_needed");
    assert_eq!(other.json["error"]["reason"], "ACTIONS_CHANGED");

    // The system's prompt declined: the action and the run fail, nothing of the package is
    // there, and the run may be carried on or undone.
    std::fs::write(standin.join("prompt"), "decline").unwrap();
    let approved = through.post(
        &format!("/fire/v1/runs/{run}/approval"),
        &Through::approval(&digest, &consents),
    );
    assert_eq!(approved.status, 202, "{}", approved.json);
    let setup = through.settled();
    assert_eq!(through.run(&run)["state"], "FAILED");
    assert!(
        through
            .of_run(&run, "step_finished")
            .iter()
            .any(|event| event["code"] == "ELEVATION_DECLINED"),
        "{:?}",
        through.of_run(&run, "step_finished")
    );
    assert_eq!(setup["run_id"], run.as_str(), "{setup}");
    assert!(
        ["resume", "undo"].iter().all(|offer| setup["offers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o == offer)),
        "{setup}"
    );
    assert!(
        stood(&standin)["packages"]
            .as_array()
            .is_none_or(Vec::is_empty)
    );

    // Approved: the package, then the restart's hook, and the run waits.
    std::fs::write(standin.join("prompt"), "approve").unwrap();
    let resumed = through.post(&format!("/fire/v1/runs/{run}/resume"), "");
    assert_eq!(resumed.status, 202, "{}", resumed.json);
    let setup = through.settled();
    assert_eq!(through.run(&run)["state"], "WAITING_REBOOT");
    assert_eq!(setup["waiting"], "reboot", "{setup}");
    assert!(
        ["resume", "restart"].iter().all(|offer| setup["offers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|o| o == offer)),
        "{setup}"
    );
    assert_eq!(stood(&standin)["packages"][0]["name"], RUNTIME);
    // What the page is told, each the reading of one line: the approval with its grant, the
    // word before each prompt, and the wait with its hook and what it waits for.
    let approvals = through.of_run(&run, "approved");
    assert_eq!(approvals.len(), 1, "{approvals:?}");
    assert_eq!(approvals[0]["max_class"], "S4");
    let asked = through.of_run(&run, "elevation_requested");
    assert_eq!(asked.len(), 2, "{asked:?}");
    assert!(asked.iter().all(|event| event["prompt"] == "system"));
    let waits = through.of_run(&run, "waiting_reboot");
    assert_eq!(waits.len(), 1, "{waits:?}");
    assert_eq!(
        (&waits[0]["hook"], &waits[0]["until"]),
        (&json!("set"), &json!("boot"))
    );

    // The same boot: it still waits, and nothing is written.
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl")).len();
    let again = through.post(&format!("/fire/v1/runs/{run}/resume"), "");
    assert_eq!(again.status, 202, "{}", again.json);
    through.settled();
    assert_eq!(through.run(&run)["state"], "WAITING_REBOOT");
    assert_eq!(
        read_lines(&fixture.run_file(&run, "journal.jsonl")).len(),
        journal
    );

    // A restart asked of the server: the helper restarts the stand-in, which is a new boot.
    let boot = std::fs::read_to_string(standin.join("boot")).unwrap_or_default();
    let restarted = through.post(&format!("/fire/v1/runs/{run}/restart"), "");
    assert_eq!(restarted.status, 202, "{}", restarted.json);
    through.settled();
    let now = std::fs::read_to_string(standin.join("boot")).unwrap();
    assert!(now.ends_with("-restarted") && now != boot, "{boot} → {now}");
    assert_eq!(through.run(&run)["state"], "WAITING_REBOOT");

    // Carried on after the restart: `DONE`, and the model is served.
    let resumed = through.post(&format!("/fire/v1/runs/{run}/resume"), "");
    assert_eq!(resumed.status, 202, "{}", resumed.json);
    let done = through.until("state_entered", &|event| {
        event["run_id"] == run.as_str()
            && matches!(
                event["state"].as_str(),
                Some("DONE" | "FAILED" | "CANCELLED")
            )
    });
    assert_eq!(done["state"], "DONE", "{:?}", through.seen);
    let setup = through.settled();
    in_the_journals_order(&through.seen, &run);
    let served = through.get("/fire/v1/status");
    assert_eq!(served["endpoint"]["models"][0]["serving"], true, "{served}");
    assert!(setup.get("rerun").is_none(), "{setup}");
    // The page is about the run that is `DONE`, and waits for nothing (D-F12-93); the server
    // carries nothing and serves what it set up (D-F12-90).
    assert_eq!(setup["run_id"], run.as_str(), "{setup}");
    assert!(setup.get("waiting").is_none(), "{setup}");
    assert_eq!(served["state"], "ready", "{served}");
    let hooks: Vec<String> =
        serde_json::from_slice(&std::fs::read(standin.join("hooks.json")).unwrap()).unwrap();
    assert_eq!(hooks.len(), 0, "{hooks:?}");

    // Another machine: the server says so, and a run started now saves its profile first.
    let planned_for = read_json(&fixture.profile)["profile_hash"].clone();
    let another = fire_eval::fixtures::machines(&fire_eval::fixtures::eval_dir())
        .unwrap()
        .into_iter()
        .find(|found| found.name != MACHINE && json!(found.profile.profile_hash) != planned_for)
        .unwrap();
    std::fs::write(
        &fixture.profile,
        serde_json::to_vec(&another.profile).unwrap(),
    )
    .unwrap();
    let rerun = through.get("/fire/v1/status")["setup"]["rerun"].clone();
    assert_eq!(rerun["reason"], "PROFILE_CHANGED", "{rerun}");
    assert_eq!(rerun["planned_for"], planned_for);
    assert_eq!(rerun["now"], json!(another.profile.profile_hash));
    let made = through.post_keyed(
        "/fire/v1/runs",
        r#"{"kind":"setup","intent":"balanced"}"#,
        "elevated-plan-again-0001",
    );
    assert_eq!(made.status, 202, "{}", made.json);
    through.settled();
    assert_eq!(
        read_json(&fixture.root.join("machine").join("profile.json"))["profile_hash"],
        json!(another.profile.profile_hash)
    );

    // The undo, with the models: the package is taken back through the helper.
    let undo = through.post(&format!("/fire/v1/runs/{run}/undo"), r#"{"models":true}"#);
    assert_eq!(through.ended(&undo)["state"], "succeeded");
    // The run planned since is the newest: the page is about it, and never about the run at S2
    // (D-F12-93).
    let named = through.get("/fire/v1/status")["setup"]["run_id"].clone();
    assert_ne!(named, at_s2.as_str());
    let system = stood(&standin);
    assert!(
        system["packages"].as_array().unwrap().is_empty(),
        "{system}"
    );
    // The run's engine, and the server's started again from `active.json`; each ends.
    let started = callers(&fixture.listener, 2);
    assert_eq!(started.len(), 2, "the run's engine and the server's");
    drop(through);
    assert!(
        started.into_iter().all(has_ended),
        "an engine outlived the server"
    );
    assert_eq!(callers_now(&fixture.listener), 0);
    let mut expected = fixture.s0.clone();
    for (path, entry) in &listing(&fixture.root) {
        if path.starts_with("machine/") {
            expected.insert(path.clone(), entry.clone());
        }
    }
    listed(&fixture.root, &expected);
}

/// Spec F12 A-F12-42's pick and cancel, and A-F12-44, over a stand-in engine that never becomes
/// ready: a pick of another candidate rewrites the review, and one of a model the release lacks
/// is refused; a cancel of a run in review is refused; a run held at its engine's start is
/// cancelled by a request, its engine ends, and the server would plan again; another run held
/// there ends `CANCELLED` when the server itself is asked to end, which it then does by itself.
#[test]
#[allow(clippy::too_many_lines)]
fn a_pick_a_cancel_and_an_interrupt_through_the_server() {
    let fixture = fixture(&["--never-ready"]);
    let mut through = Through::serve(&fixture, &[]);
    let saved = through.post("/fire/v1/machine/profile", "");
    assert_eq!(through.ended(&saved)["state"], "succeeded");

    // A pick of another candidate: the review is written again.
    let picked = through.planned(
        r#"{"kind":"setup","intent":"balanced"}"#,
        "pick-plan-through-0001",
    );
    let review = through.get(&format!("/fire/v1/runs/{picked}/review"));
    let chosen = review["slots"][0]["chosen"]["candidate"]["model"].clone();
    let other = review["slots"][0]["others"]
        .as_array()
        .unwrap()
        .iter()
        .map(|ranked| ranked["candidate"]["model"].clone())
        .find(|model| *model != chosen)
        .and_then(|model| model.as_str().map(str::to_owned))
        .expect("the review names a candidate of another model");
    let (before, _) = through.to_approve(&picked);
    let pick = through.post(
        &format!("/fire/v1/runs/{picked}/picks"),
        &json!({ "slot": "text", "model": other }).to_string(),
    );
    assert_eq!(pick.status, 202, "{}", pick.json);
    through.settled();
    let review = through.get(&format!("/fire/v1/runs/{picked}/review"));
    let (after, _) = through.to_approve(&picked);
    if review
        .get("refused_pick")
        .is_some_and(|refused| !refused.is_null())
    {
        assert_eq!(after, before, "a refused pick changed the plan");
    } else {
        assert_eq!(
            review["slots"][0]["chosen"]["candidate"]["model"],
            other.as_str()
        );
        assert_ne!(after, before, "a pick that passed left the plan as it was");
    }
    let lacking = through.post(
        &format!("/fire/v1/runs/{picked}/picks"),
        r#"{"slot":"text","model":"nobody.no-such-model"}"#,
    );
    assert_eq!(lacking.status, 400, "{}", lacking.json);
    assert_eq!(lacking.json["error"]["reason"], "BODY_INVALID");
    // A plan in review has nothing to stop.
    let in_review = through.post(&format!("/fire/v1/runs/{picked}/cancel"), "");
    assert_eq!(in_review.status, 409, "{}", in_review.json);
    assert_eq!(in_review.json["error"]["reason"], "RUN_NOT_IN_STATE");

    // A run held at its engine's start, cancelled by a request. Planning it closed the plan
    // before it, which nobody approved (D-F12-92), and the page is about the new one.
    let run = through.planned(
        r#"{"kind":"setup","intent":"balanced"}"#,
        "cancel-plan-through-0001",
    );
    superseded_by(&through, &fixture, &picked, &run);
    assert_eq!(
        through.get("/fire/v1/status")["setup"]["run_id"],
        run.as_str()
    );
    let (digest, consents) = through.to_approve(&run);
    let approved = through.post(
        &format!("/fire/v1/runs/{run}/approval"),
        &Through::approval(&digest, &consents),
    );
    assert_eq!(approved.status, 202, "{}", approved.json);
    through.until("step_started", &|event| {
        event["run_id"] == run.as_str() && event["step"] == "start"
    });
    let engine = callers(&fixture.listener, 1);
    assert_eq!(engine.len(), 1, "the engine was started");
    assert!(through.offers().contains(&"cancel".to_owned()));
    // The server carries the run from `EXECUTE` on: it says it is setting up, and so does `fire
    // status`, which asks it (D-F12-90).
    assert_eq!(through.get("/fire/v1/status")["state"], "setting_up");
    let status = document(&fixture.fire(&["status", "--json"]));
    assert_eq!(status["server"]["state"], "setting_up", "{status}");
    let cancelled = through.post(&format!("/fire/v1/runs/{run}/cancel"), "");
    assert_eq!(cancelled.status, 202, "{}", cancelled.json);
    let ended = through.until("state_entered", &|event| {
        event["run_id"] == run.as_str()
            && matches!(
                event["state"].as_str(),
                Some("DONE" | "FAILED" | "CANCELLED")
            )
    });
    assert_eq!(ended["state"], "CANCELLED", "{:?}", through.seen);
    let setup = through.settled();
    assert!(
        !setup["offers"]
            .as_array()
            .unwrap()
            .iter()
            .any(|offer| offer == "cancel"),
        "{setup}"
    );
    // Nothing is carried and nothing set up; the page is about the run that was cancelled, never
    // the older plan (D-F12-93).
    assert_eq!(through.get("/fire/v1/status")["state"], "new");
    assert_eq!(setup["run_id"], run.as_str(), "{setup}");
    let status = document(&fixture.fire(&["status", "--json"]));
    assert_eq!(status["server"]["state"], "new", "{status}");
    assert!(
        engine.into_iter().all(has_ended),
        "the engine was left running"
    );
    assert!(
        through
            .of_run(&run, "step_finished")
            .iter()
            .any(|event| event["result"] == "cancelled")
    );
    // A run that ended is as it is.
    let again = through.post(&format!("/fire/v1/runs/{run}/cancel"), "");
    assert_eq!(again.status, 200, "{}", again.json);
    assert_eq!(again.json["state"], "CANCELLED");

    // Another run held there, and the server asked to end: the run is cancelled, the server
    // ends by itself, and nothing it started is left.
    let held = through.planned(
        r#"{"kind":"setup","intent":"balanced"}"#,
        "interrupt-plan-through-0001",
    );
    let (digest, consents) = through.to_approve(&held);
    let approved = through.post(
        &format!("/fire/v1/runs/{held}/approval"),
        &Through::approval(&digest, &consents),
    );
    assert_eq!(approved.status, 202, "{}", approved.json);
    through.until("step_started", &|event| {
        event["run_id"] == held.as_str() && event["step"] == "start"
    });
    let engine = callers(&fixture.listener, 1);
    assert_eq!(engine.len(), 1, "the engine was started");
    fire_engines::interrupt::ask(&through.serving.0).unwrap();
    let asked = Instant::now();
    let status = loop {
        if let Some(status) = through.serving.0.try_wait().unwrap() {
            break status;
        }
        assert!(
            asked.elapsed() < Duration::from_secs(300),
            "the server did not end when it was asked to"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(status.code(), Some(0));
    assert!(
        engine.into_iter().all(has_ended),
        "the engine was left running"
    );
    assert_eq!(
        callers_now(&fixture.listener),
        0,
        "an engine was started after"
    );
    let record = read_json(&fixture.run_file(&held, "run.json"));
    assert_eq!(
        (&record["state"], &record["status"]),
        (&json!("CANCELLED"), &json!("cancelled"))
    );
    let state = document(&fixture.fire(&["state", "--json"]));
    assert_ne!(state["lock"]["state"], "held", "{state}");
}

/// Every service's stand-in engine told never to become ready when the tuned knob is `value`
/// (`--never-ready-when`): the trial configuration of a tuning that tries that value is held,
/// and the plan's own starts as ever.
fn held_when(files: &mut Files, value: &str) {
    let knob = tuned_knob(files);
    let mut services = index(files, "services");
    for item in services["items"].as_array_mut().unwrap() {
        let args = item["service"]["exec"]["args"].as_array_mut().unwrap();
        args.extend([
            json!("--never-ready-when"),
            json!(format!("{{{knob}}}")),
            json!(value),
        ]);
    }
    put(files, "services", &services);
}

/// Spec F12 A-F12-46 (D-F12-90): while the server carries a run in `TUNE`, the status says
/// `tuning`, and so does `fire status`, which asks it. The tuning's one trial configuration is
/// started on an engine that never becomes ready, so the run stays in `TUNE` until it is
/// cancelled; then nothing is carried or set up, and the status says `new`.
#[test]
fn the_status_says_tuning_while_the_server_carries_a_run_in_tune() {
    let fixture = fixture_edited(&[], SERVED, &|files| {
        tuning_stated(files, &[1], Some(300), false);
        held_when(files, "1");
    });
    let mut through = Through::serve(&fixture, &[]);
    let saved = through.post("/fire/v1/machine/profile", "");
    assert_eq!(through.ended(&saved)["state"], "succeeded");
    let run = through.planned(
        r#"{"kind":"setup","intent":"balanced"}"#,
        "tune-plan-through-0001",
    );
    let (digest, consents) = through.to_approve(&run);
    let approved = through.post(
        &format!("/fire/v1/runs/{run}/approval"),
        &Through::approval(&digest, &consents),
    );
    assert_eq!(approved.status, 202, "{}", approved.json);
    through.until("state_entered", &|event| {
        event["run_id"] == run.as_str() && event["state"] == "TUNE"
    });
    // The plan's engine, then the trial's, which never becomes ready: the run stays in `TUNE`.
    let engines = callers(&fixture.listener, 2);
    assert_eq!(engines.len(), 2, "the plan's engine and the trial's");
    assert_eq!(through.run(&run)["state"], "TUNE");
    assert_eq!(through.get("/fire/v1/status")["state"], "tuning");
    let status = document(&fixture.fire(&["status", "--json"]));
    assert_eq!(status["server"]["state"], "tuning", "{status}");

    let cancelled = through.post(&format!("/fire/v1/runs/{run}/cancel"), "");
    assert_eq!(cancelled.status, 202, "{}", cancelled.json);
    let ended = through.until("state_entered", &|event| {
        event["run_id"] == run.as_str()
            && matches!(
                event["state"].as_str(),
                Some("DONE" | "FAILED" | "CANCELLED")
            )
    });
    assert_eq!(ended["state"], "CANCELLED", "{:?}", through.seen);
    through.settled();
    assert_eq!(through.get("/fire/v1/status")["state"], "new");
    assert!(
        engines.into_iter().all(has_ended),
        "an engine was left running"
    );
}

/// Spec F12 A-F12-47 (D-F12-92): `older`, a plan nobody approved, was closed when `newer` was
/// planned — one `superseded` line naming `newer`, then `CANCELLED` — and is offered nothing.
fn superseded_by(through: &Through, fixture: &Fixture, older: &str, newer: &str) {
    let record = through.run(older);
    assert_eq!(
        (&record["state"], &record["status"]),
        (&json!("CANCELLED"), &json!("cancelled")),
        "{record}"
    );
    let journal = read_lines(&fixture.run_file(older, "journal.jsonl"));
    let notes: Vec<&Value> = journal
        .iter()
        .filter(|line| line["kind"] == "note" && line["outputs"]["code"] == "superseded")
        .collect();
    assert_eq!(notes.len(), 1, "{journal:?}");
    assert_eq!(notes[0]["outputs"]["by"], newer);
    let last = journal.last().unwrap();
    assert_eq!(last["transition"]["to"], "CANCELLED", "{last}");
    assert_ne!(
        through.get("/fire/v1/status")["setup"]["run_id"],
        older,
        "the page is about a plan that was superseded"
    );
}

/// Spec F15 A-F15-22 and A-F15-23 (D-F15-45, D-F15-46): beside `fire serve` on the stand-in, once
/// the page has written and the server holds the root, `fire keys create`, `fire setup` and `fire
/// undo` ask the server instead of exiting 4 — the run is carried by the server, the command says
/// what it would have said and exits as it would have — while a flag that is the server's is
/// refused as usage and `fire plan`, which asks nobody, is still refused; and `fire status` reads
/// the server once it has proven itself.
#[test]
#[allow(clippy::too_many_lines)]
fn a_command_asks_the_server_that_holds_the_root() {
    let fixture = fixture(&[]);
    let mut through = Through::serve(&fixture, &[]);
    let saved = through.post("/fire/v1/machine/profile", "");
    assert_eq!(through.ended(&saved)["state"], "succeeded");
    let state = document(&fixture.fire(&["state", "--json"]));
    assert_eq!(state["lock"]["state"], "held", "{state}");

    // A plan asks nobody, and a flag that is the server's is refused before anything is asked.
    let plan = fixture.fire(&["plan", "--intent", "balanced", "--brain", "none"]);
    assert_eq!(code(&plan), 4, "{}{}", out(&plan), err(&plan));
    let standin = fixture.root.parent().unwrap().join("os");
    let flagged = fire()
        .args(["setup", "--intent", "balanced", "--yes", "--os-standin"])
        .arg(&standin)
        .arg("--state-dir")
        .arg(&fixture.root)
        .output()
        .unwrap();
    assert_eq!(code(&flagged), 2, "{}{}", out(&flagged), err(&flagged));
    assert!(err(&flagged).contains("server"), "{}", err(&flagged));

    // A key, made by the server.
    let made = fixture.fire(&["keys", "create", "from-a-terminal", "--json"]);
    assert_eq!(code(&made), 0, "{}{}", out(&made), err(&made));
    let key = document(&made);
    assert!(
        key["key"].as_str().unwrap().starts_with("fire_key_"),
        "{key}"
    );
    let keys = through.get("/fire/v1/keys");
    assert!(
        keys["keys"]
            .as_array()
            .unwrap()
            .iter()
            .any(|one| one["name"] == "from-a-terminal"),
        "{keys}"
    );

    // A setup, planned and carried by the server, through to `DONE`.
    let setup = fire()
        .args([
            "setup",
            "--intent",
            "balanced",
            "--yes",
            "--consent",
            CONSENT,
            "--json",
        ])
        .arg("--state-dir")
        .arg(&fixture.root)
        .output()
        .unwrap();
    assert_eq!(code(&setup), 0, "{}{}", out(&setup), err(&setup));
    let record = document(&setup);
    assert_eq!(record["state"], "DONE", "{record}");
    let run = record["run_id"].as_str().unwrap().to_owned();
    // The server carried it: the stream told of it, and the server serves it.
    through.until("state_entered", &|event| {
        event["run_id"] == run.as_str() && event["state"] == "DONE"
    });
    through.settled();
    let served = through.get("/fire/v1/status");
    assert_eq!(served["endpoint"]["models"][0]["serving"], true, "{served}");
    // `fire status` reads the server, which proved itself first.
    let status = document(&fixture.fire(&["status", "--json"]));
    assert_eq!(status["server"]["port"], through.port, "{status}");

    // The undo, by the server: what the command prints is its own document.
    let undone = fixture.fire(&["undo", "--all", "--models", "--json"]);
    assert_eq!(code(&undone), 0, "{}{}", out(&undone), err(&undone));
    let report = document(&undone);
    assert_eq!(report["runs"].as_array().unwrap().len(), 1, "{report}");
    assert_eq!(report["runs"][0]["run_id"], run.as_str());

    // The run's engine, and the server's started again from `active.json`; each ends.
    let started = callers(&fixture.listener, 2);
    assert_eq!(started.len(), 2, "the run's engine and the server's");
    drop(through);
    assert!(
        started.into_iter().all(has_ended),
        "an engine outlived the server"
    );
    let mut expected = fixture.s0.clone();
    for (path, entry) in &listing(&fixture.root) {
        if path.starts_with("machine/") || path.starts_with("keys.json") {
            expected.insert(path.clone(), entry.clone());
        }
    }
    listed(&fixture.root, &expected);
}

// ── The fixture the view's recorder records from (spec F12; F13, D-F13-52) ───────────────────

/// Not a test: the first path's fixture, kept for the view's recorder. Run with
/// `FIRE_RECORD_FIXTURE=<an empty folder> cargo test -p fire-cli --test path
/// the_recorders_fixture -- --ignored --nocapture`. It writes into that folder a new state root
/// (`state`, initialised and not synced), the release (`bundle`), its key (`keys`), the
/// artifacts (`source`), the recorded machine (`profile.json`) and another one to swap in for it
/// (`profile-another.json`, F12 D-F12-82), and the stand-in's folder (`os`), prints one line
/// `FIXTURE {json}` naming them with the `fire serve` arguments that use them and a download
/// rate that holds the engine's archive about half a minute, and then holds the listener the
/// stand-in engine reports to until a file `stop` appears in the folder. With
/// `FIRE_RECORD_ELEVATED=1` the release's install recipes gain the variant that installs a
/// system package and restarts (`with_a_runtime_and_a_restart`), for the elevated flows. With
/// `FIRE_RECORD_GENERATES=1` the stand-in engine answers a streamed request with as many tokens
/// as it asks for, two milliseconds apart, so that a demo's benchmark has a generation figure
/// (F13 D-F13-96); without it the engine answers three tokens at once, as the five recorded sets
/// were made, and the benchmark's test of generation is `TOO_SHORT`.
#[test]
#[ignore = "a tool for recording the view's fixtures, run by hand"]
fn the_recorders_fixture() {
    let Some(folder) = std::env::var_os("FIRE_RECORD_FIXTURE").map(PathBuf::from) else {
        return;
    };
    let wanted = |name: &str| std::env::var_os(name).is_some_and(|set| set == "1");
    let elevated = wanted("FIRE_RECORD_ELEVATED");
    let switches: &[&str] = if wanted("FIRE_RECORD_GENERATES") {
        &["--to-the-bound", "--stream-gap-ms", "2"]
    } else {
        &[]
    };
    let fixture = if elevated {
        fixture_edited(switches, SERVED, &with_a_runtime_and_a_restart)
    } else {
        fixture(switches)
    };
    std::fs::create_dir_all(&folder).unwrap();
    let work = fixture.root.parent().unwrap();
    let copy = |from: &Path, to: &Path| {
        fn walk(from: &Path, to: &Path) {
            std::fs::create_dir_all(to).unwrap();
            for entry in std::fs::read_dir(from).unwrap() {
                let entry = entry.unwrap();
                let target = to.join(entry.file_name());
                if entry.path().is_dir() {
                    walk(&entry.path(), &target);
                } else {
                    std::fs::copy(entry.path(), target).unwrap();
                }
            }
        }
        walk(from, to);
    };
    copy(&work.join("bundle-path"), &folder.join("bundle"));
    copy(&work.join("keys"), &folder.join("keys"));
    copy(&fixture.source, &folder.join("source"));
    std::fs::copy(&fixture.profile, folder.join("profile.json")).unwrap();
    let planned_for = read_json(&fixture.profile)["profile_hash"].clone();
    let another = fire_eval::fixtures::machines(&fire_eval::fixtures::eval_dir())
        .unwrap()
        .into_iter()
        .find(|found| found.name != MACHINE && json!(found.profile.profile_hash) != planned_for)
        .unwrap();
    std::fs::write(
        folder.join("profile-another.json"),
        serde_json::to_vec(&another.profile).unwrap(),
    )
    .unwrap();
    let standin = os_standin(&fixture);
    copy(&standin, &folder.join("os"));
    let state = folder.join("state");
    let init = fire()
        .args(["state", "init", "--state-dir"])
        .arg(&state)
        .output()
        .unwrap();
    assert_eq!(code(&init), 0, "{}", err(&init));
    let serve: Vec<String> = [
        "serve",
        "--kb-source",
        &folder.join("bundle").display().to_string(),
        "--kb-keys",
        &folder.join("keys").display().to_string(),
        "--artifact-source",
        &folder.join("source").display().to_string(),
        "--os-standin",
        &folder.join("os").display().to_string(),
        "--profile",
        &folder.join("profile.json").display().to_string(),
        "--state-dir",
        &state.display().to_string(),
    ]
    .iter()
    .map(|part| (*part).to_owned())
    .collect();
    let rate = (fixture.archive.bytes.len() / 30).max(1024);
    println!(
        "FIXTURE {}",
        json!({ "folder": folder, "state": state, "serve": serve, "binary": env!("CARGO_BIN_EXE_fire"),
                "rate": rate, "consent": CONSENT })
    );
    // The stand-in engines report to this listener for as long as they live; it is held, and
    // what reports is held too, until the person recording says they are done.
    fixture.listener.set_nonblocking(true).unwrap();
    let mut held = Vec::new();
    while !folder.join("stop").exists() {
        while let Ok((stream, _)) = fixture.listener.accept() {
            held.push(stream);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// FC-3 over the path's fixture (spec F19, D-F19-11, D-F19-14, D-F19-15; A-F19-8,
/// A-F19-11): a machine whose attachment says `risky_steps: auto` is set up headless without `--yes` and without a consent
/// flag — the plan approved by the policy at its grant, with the consents it gives and the
/// attachment it came from, and the run recording the policy it was started under. With the
/// part given back to the person's `ask`, nothing is approved without a click: 16.
#[test]
fn an_attached_machine_whose_policy_says_auto_is_set_up_without_a_click() {
    let fixture = fixture(&[]);
    let outside = tempfile::tempdir().unwrap();
    let token_file = outside.path().join("controller.token");
    let attached = fire()
        .args([
            "attach",
            "--name",
            "Fake controller",
            "--risky-steps",
            "auto",
            "--headless",
            "--yes",
            "--json",
            "--controller-token-out",
        ])
        .arg(&token_file)
        .arg("--state-dir")
        .arg(&fixture.root)
        .output()
        .unwrap();
    assert_eq!(code(&attached), 0, "{}{}", out(&attached), err(&attached));
    let attachment_id = document(&attached)["attachment"]["attachment_id"]
        .as_str()
        .unwrap()
        .to_owned();

    let key = "fc3-setup-0000000001";
    let done = fixture.setup(&["--headless", "--json", "--idempotency-key", key]);
    assert_eq!(code(&done), 0, "{}{}", out(&done), err(&done));
    let run = runs(&fixture.root).pop().unwrap();
    // A retry with the key starts nothing twice (D-F19-15); another request with it is 47.
    let known = runs(&fixture.root).len();
    let again = fixture.setup(&["--headless", "--json", "--idempotency-key", key]);
    assert_eq!(code(&again), 0, "{}{}", out(&again), err(&again));
    assert_eq!(
        runs(&fixture.root).len(),
        known,
        "a key starts nothing twice"
    );
    let other = fixture.setup(&[
        "--headless",
        "--json",
        "--idempotency-key",
        key,
        "--max-class",
        "S3",
    ]);
    assert_eq!(code(&other), 47, "{}{}", out(&other), err(&other));
    assert_eq!(
        document(&other)["error"]["reason"],
        "IDEMPOTENCY_KEY_REUSED"
    );
    let plan = read_json(&fixture.run_file(&run, "plan.json"));
    let approval = &plan["approval"];
    assert_eq!(approval["by"], "policy", "{plan}");
    assert_eq!(approval["max_class"], "S3");
    assert_eq!(approval["policy"]["attachment_id"], attachment_id.as_str());
    assert_eq!(approval["policy"]["revision"], 1);
    assert!(
        approval["consent"]
            .as_array()
            .unwrap()
            .iter()
            .any(|flag| flag == CONSENT),
        "{approval}"
    );
    let record = read_json(&fixture.run_file(&run, "run.json"));
    assert_eq!(record["policy"]["risky_steps"], "auto");
    assert_eq!(record["policy"]["attachment_id"], attachment_id.as_str());
    assert_eq!(record["policy"]["revision"], 1);

    // Given back to the person's `ask`: a review is approved by a person, and headless nobody is
    // asked.
    let back = fire()
        .args(["attach", "--change", "--unset", "risky-steps"])
        .arg("--state-dir")
        .arg(&fixture.root)
        .output()
        .unwrap();
    assert_eq!(code(&back), 0, "{}", err(&back));
    let refused = fixture.setup(&["--new", "--headless", "--json"]);
    assert_eq!(code(&refused), 16, "{}{}", out(&refused), err(&refused));
    assert_eq!(document(&refused)["error"]["reason"], "CONSENT_MISSING");
}

/// A-F19-41 over the path's fixture (spec F19, D-F19-78, D-F19-83): under `risky_steps: auto`, a
/// plan whose S4 action comes from a variant the release states `derived` is not approved by the
/// policy. The run stops at its review with 16 and `CONSENT_MISSING`, the reason names the action's
/// variant, its recipe and `derived`, and nothing is carried out. The same plan with the variant
/// `verified` is approved `by: policy`: FC-4's test below.
#[test]
fn under_an_automatic_policy_a_derived_system_change_waits_for_a_person() {
    let fixture = fixture_edited(&[], SERVED, &with_a_derived_runtime_and_a_restart);
    let standin = os_standin(&fixture);
    std::fs::write(standin.join("prompt"), "approve").unwrap();
    let attached = fixture.fire(&[
        "attach",
        "--name",
        "Fake controller",
        "--risky-steps",
        "auto",
        "--reboot",
        "delegate",
        "--headless",
        "--yes",
        "--json",
    ]);
    assert_eq!(code(&attached), 0, "{}{}", out(&attached), err(&attached));

    let refused = fixture.setup(&[
        "--headless",
        "--json",
        "--os-standin",
        standin.to_str().unwrap(),
    ]);
    assert_eq!(code(&refused), 16, "{}{}", out(&refused), err(&refused));
    let error = &document(&refused)["error"];
    assert_eq!(error["reason"], "CONSENT_MISSING", "{error}");
    let said = error["message"].as_str().unwrap();
    for word in ["derived", "/install", ELEVATED, "a person approves it"] {
        assert!(said.contains(word), "{said}");
    }
    // Nothing was carried out: the stand-in holds no package.
    assert!(
        stood(&standin)["packages"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "{}",
        stood(&standin)
    );
}

/// A-F19-48 over the path's fixture (spec F19, D-F19-85): under `risky_steps: auto` and `reboot:
/// delegate`, a run asked for through `fire serve` whose S4 step comes from a `derived` variant is
/// not approved by the policy. The run stays at its review and nothing is carried out. Its review
/// holds `policy_refusal`: `CONSENT_MISSING`, a sentence that counts steps and names the variant,
/// its recipe and `derived`, and each step it left with that step's recipe, variant and
/// provenance. The page's test data `apps/web/testdata/policy-refusal.review.json` is that very
/// document (spec F13, A-F13-39 draws it). This test holds what the page draws of the file, the
/// refusal and each step's number, recipe, variant and class, to what the host wrote, and writes the
/// whole file again when `FIRE_UPDATE_TESTDATA` is set.
#[test]
fn through_the_server_a_derived_system_change_waits_with_the_policys_reason_in_its_review() {
    let fixture = fixture_edited(&[], SERVED, &with_a_derived_runtime_and_a_restart);
    let standin = os_standin(&fixture);
    std::fs::write(standin.join("prompt"), "approve").unwrap();
    let attached = fixture.fire(&[
        "attach",
        "--name",
        "Fake controller",
        "--risky-steps",
        "auto",
        "--reboot",
        "delegate",
        "--headless",
        "--yes",
        "--json",
    ]);
    assert_eq!(code(&attached), 0, "{}{}", out(&attached), err(&attached));

    let mut through = Through::serve(&fixture, &["--os-standin".as_ref(), standin.as_os_str()]);
    let saved = through.post("/fire/v1/machine/profile", "");
    assert_eq!(through.ended(&saved)["state"], "succeeded");
    let run = through.planned(
        r#"{"kind":"setup","intent":"balanced"}"#,
        "derived-left-to-a-person-0001",
    );
    assert_eq!(through.run(&run)["state"], "REVIEW");
    let review = through.get(&format!("/fire/v1/runs/{run}/review"));
    assert_eq!(review["grant"], "S4", "planned at the policy's grant");
    let refusal = &review["policy_refusal"];
    assert_eq!(refusal["code"], "CONSENT_MISSING", "{review}");
    let left = refusal["unverified"].as_array().unwrap();
    assert!(!left.is_empty(), "{refusal}");
    let steps = review["steps"].as_array().unwrap();
    for one in left {
        let step = steps.iter().find(|step| step["n"] == one["n"]).unwrap();
        assert_eq!(
            (&step["recipe"], &step["variant"]),
            (&one["recipe"], &one["variant"])
        );
        assert!(step["safety"] == "S3" || step["safety"] == "S4", "{step}");
        assert!(
            one["recipe"].as_str().unwrap().ends_with("/install"),
            "{one}"
        );
        assert!(
            one["variant"].as_str().unwrap().ends_with(ELEVATED),
            "{one}"
        );
        assert_eq!(one["provenance"], "derived", "{one}");
    }
    // The sentence counts the plan's steps, as the host asked the policy of them.
    let said = refusal["detail"].as_str().unwrap();
    assert!(
        said.starts_with(&format!("step {} comes from the variant", left[0]["n"])),
        "{said}"
    );
    for word in ["derived", "/install", ELEVATED, "a person approves it"] {
        assert!(said.contains(word), "{said}");
    }
    // Nobody approved it and nothing was carried out.
    assert!(
        through.get(&format!("/fire/v1/runs/{run}/plan"))["approval"].is_null(),
        "approved by the policy"
    );
    assert!(
        stood(&standin)["packages"]
            .as_array()
            .is_none_or(Vec::is_empty),
        "{}",
        stood(&standin)
    );
    let written = read_json(&fixture.run_file(&run, "review.json"));
    assert_eq!(written["policy_refusal"], *refusal);
    drop(through);

    kept_as_the_pages_test_data(&fixture, &run, &review);
}

/// The page's test data, `apps/web/testdata/policy-refusal.review.json` (spec F13, A-F13-39): the
/// review the host wrote for `run`, written again when `FIRE_UPDATE_TESTDATA` is set, and held to
/// what the page draws of `review` otherwise.
fn kept_as_the_pages_test_data(fixture: &Fixture, run: &str, review: &Value) {
    // The page's test data is the document the host wrote, byte for byte.
    let kept = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../apps/web/testdata/policy-refusal.review.json");
    if std::env::var_os("FIRE_UPDATE_TESTDATA").is_some() {
        let text = std::fs::read_to_string(fixture.run_file(run, "review.json")).unwrap();
        // A committed file never holds a path of this machine: the root's, or a profile's, in
        // any of the ways a document may spell it.
        let homes = ["USERPROFILE", "HOME"]
            .into_iter()
            .filter_map(std::env::var_os)
            .filter(|home| home.len() > 3);
        for path in std::iter::once(fixture.root.clone().into_os_string()).chain(homes) {
            let path = path.to_string_lossy().into_owned();
            for spelt in [
                path.clone(),
                path.replace('\\', "/"),
                path.replace('\\', "\\\\"),
            ] {
                assert!(!text.contains(&spelt), "the review holds {spelt}");
            }
        }
        std::fs::write(&kept, text).unwrap();
    }
    // The file is held to what the page draws of it: the refusal, and each step's number, recipe,
    // variant and class. Not byte for byte: the engine's archive this fixture packs holds the
    // stand-in engine built for the machine that runs the test, so a download's size and digest
    // differ from one platform to another (CI's Linux against the Windows machine that wrote the
    // file), and so do the run's ids and times. None of those is what the page test reads.
    let page = read_json(&kept);
    let again = "write it again: FIRE_UPDATE_TESTDATA=1 cargo test -p fire-cli --test path \
                 through_the_server_a_derived";
    assert_eq!(page["policy_refusal"], review["policy_refusal"], "{again}");
    let drawn = |document: &Value| -> Vec<Value> {
        document["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|step| json!([step["n"], step["recipe"], step["variant"], step["safety"]]))
            .collect()
    };
    assert_eq!(drawn(&page), drawn(review), "{again}");
}

/// The resume hooks the stand-in holds in a person's profile: none when it holds no file.
fn standin_hooks(standin: &Path) -> Vec<String> {
    std::fs::read(standin.join("hooks.json"))
        .map(|bytes| serde_json::from_slice(&bytes).unwrap())
        .unwrap_or_default()
}

/// FC-4 over the path's fixture (spec F19, D-F19-16; A-F19-12): a machine whose attachment says
/// `risky_steps: auto` and `reboot: delegate` is set up headless over the stand-in — planned at
/// S4, approved by the policy — and its run waits with `hook: service` and `restart_by:
/// controller`, no entry in the stand-in's profile hooks, and exit 12. On the same boot a resume
/// still waits and writes nothing; once the stand-in's boot changes, `fire serve` carries the run
/// to `DONE` at its start, and a resume asked afterwards is 409.
#[test]
#[allow(clippy::too_many_lines)]
fn a_restart_the_controller_makes_is_carried_on_by_the_server_at_its_start() {
    let fixture = fixture_edited(&[], SERVED, &with_a_runtime_and_a_restart);
    let standin = os_standin(&fixture);
    std::fs::write(standin.join("prompt"), "approve").unwrap();
    let attached = fixture.fire(&[
        "attach",
        "--name",
        "Fake controller",
        "--risky-steps",
        "auto",
        "--reboot",
        "delegate",
        "--headless",
        "--yes",
        "--json",
    ]);
    assert_eq!(code(&attached), 0, "{}{}", out(&attached), err(&attached));

    let waits = fixture.setup(&[
        "--headless",
        "--json",
        "--os-standin",
        standin.to_str().unwrap(),
    ]);
    assert_eq!(code(&waits), 12, "{}{}", out(&waits), err(&waits));
    let run = runs(&fixture.root).pop().unwrap();
    let plan = read_json(&fixture.run_file(&run, "plan.json"));
    assert_eq!(plan["approval"]["by"], "policy", "{plan}");
    assert_eq!(plan["approval"]["max_class"], "S4");
    assert_eq!(stood(&standin)["packages"][0]["name"], RUNTIME);
    assert_eq!(
        standin_hooks(&standin),
        Vec::<String>::new(),
        "no entry in a profile"
    );
    let lines = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let waited = lines
        .iter()
        .rev()
        .find(|line| line["kind"] == "result" && line["outputs"]["waiting"] == true)
        .unwrap();
    assert_eq!(waited["outputs"]["hook"], "service", "{waited}");
    assert_eq!(waited["outputs"]["restart_by"], "controller");
    assert_eq!(
        read_json(&fixture.run_file(&run, "run.json"))["state"],
        "WAITING_REBOOT"
    );

    // The same boot: it still waits, and nothing is written.
    let journal = lines.len();
    let again = resumed(&fixture, &run, &standin);
    assert_eq!(code(&again), 12, "{}{}", out(&again), err(&again));
    assert_eq!(
        read_lines(&fixture.run_file(&run, "journal.jsonl")).len(),
        journal
    );
    // The server started on the same boot leaves it waiting.
    {
        let through = Through::serve(&fixture, &["--os-standin".as_ref(), standin.as_os_str()]);
        assert_eq!(through.run(&run)["state"], "WAITING_REBOOT");
        assert_eq!(through.get("/fire/v1/status")["setup"]["waiting"], "reboot");
    }
    assert_eq!(
        read_lines(&fixture.run_file(&run, "journal.jsonl")).len(),
        journal
    );

    // The controller restarted the machine: the server carries the run on at its start.
    std::fs::write(standin.join("boot"), "boot-2").unwrap();
    let through = Through::serve(&fixture, &["--os-standin".as_ref(), standin.as_os_str()]);
    let begun = Instant::now();
    let state = loop {
        let state = through.run(&run)["state"].as_str().unwrap_or("").to_owned();
        if matches!(state.as_str(), "DONE" | "FAILED" | "CANCELLED") {
            break state;
        }
        assert!(
            begun.elapsed() < Duration::from_secs(300),
            "the run is still {state}"
        );
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(state, "DONE");
    assert_eq!(standin_hooks(&standin), Vec::<String>::new());
    // Whoever asks next is told the run has ended.
    let late = through.post(&format!("/fire/v1/runs/{run}/resume"), "");
    assert_eq!(late.status, 409, "{}", late.json);
    assert_eq!(late.json["error"]["reason"], "RUN_NOT_IN_STATE");
    drop(through);
    let _ = callers_now(&fixture.listener);
}

// ── F09 §23: the re-estimate checkpoint, and a start refused for memory ─────────────────────

/// The notes of one code in a run's journal.
fn noted<'a>(journal: &'a [Value], code: &str) -> Vec<&'a Value> {
    journal
        .iter()
        .filter(|line| line["kind"] == "note" && line["outputs"]["code"] == code)
        .collect()
}

/// A calibration of the fixture's machine that takes the speed of the engine of the run's text
/// choice on its devices `ratio` times (spec F06, D-F06-40), written where a setup reads it.
fn calibrated_by(fixture: &Fixture, run: &str, ratio: f64) {
    let review = read_json(&fixture.run_file(run, "review.json"));
    let chosen = &review["slots"][0]["chosen"];
    let speed = &chosen["speed"];
    let mid = speed["tg_tps"]["mid"].as_f64().unwrap();
    let devices: Vec<Value> = speed["basis"]
        .as_array()
        .unwrap()
        .iter()
        .map(|basis| basis["device"].clone())
        .collect();
    let mut entry = json!({
        "engine": chosen["candidate"]["engine"],
        "devices": devices,
        "ratio": ratio,
        "observations": [{ "record_id": "made-up", "measured_tps": mid * ratio, "prior_tps": mid }],
    });
    if let Some(backend) = chosen["candidate"].get("backend") {
        entry["backend"] = backend.clone();
    }
    let calibration = json!({
        "schema_version": 1,
        "fingerprint": review["profile_hash"],
        "updated": "2026-11-21T00:00:00Z",
        "speeds": [entry],
        "buffers": [],
    });
    // The document reads as the type a setup reads.
    serde_json::from_value::<fire_types::calibration::Calibration>(calibration.clone()).unwrap();
    let machine = fixture.root.join("machine");
    std::fs::create_dir_all(&machine).unwrap();
    std::fs::write(
        machine.join("calibration.json"),
        serde_json::to_vec_pretty(&calibration).unwrap(),
    )
    .unwrap();
}

/// Spec F09 A-F09-86 (D-F09-162, D-F09-163): a plan made, the machine's calibration then
/// changed so that the engine is a tenth as fast, and the plan approved and carried — the run is
/// sent back to its review before anything is done, says the figures, exits 16
/// `ESTIMATE_MOVED`, and is not carried on; the next plan shows the new figure.
#[test]
fn a_plan_whose_estimate_moved_since_it_was_made_goes_back_to_its_review() {
    const KEY: &str = "reestimate-0000000001";
    let fixture = fixture(&[]);
    // Planned, and not approved: nobody is at a terminal.
    let planned = fixture.setup(&["--idempotency-key", KEY, "--json"]);
    assert_eq!(
        failure(&planned),
        (
            16,
            "approval_needed".to_owned(),
            "CONSENT_MISSING".to_owned()
        ),
        "{}{}",
        out(&planned),
        err(&planned)
    );
    let run = runs(&fixture.root).pop().unwrap();
    calibrated_by(&fixture, &run, 0.1);

    // Approved now, and carried: the checkpoint finds the figure below what was shown.
    let carried = fixture.setup_agreed(&["--idempotency-key", KEY, "--json"]);
    assert_eq!(
        failure(&carried),
        (
            16,
            "approval_needed".to_owned(),
            "ESTIMATE_MOVED".to_owned()
        ),
        "{}{}",
        out(&carried),
        err(&carried)
    );
    let message = document(&carried)["error"]["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(message.contains("was shown"), "{message}");
    assert_eq!(
        runs(&fixture.root),
        std::slice::from_ref(&run),
        "another run was made"
    );
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let notes = noted(&journal, "reestimate");
    assert_eq!(notes.len(), 1, "{notes:?}");
    let note = &notes[0]["outputs"];
    assert_eq!(note["within"], false);
    assert_eq!(note["moved"], json!(["FIGURE_WORSE"]));
    let (before, after) = (
        note["before"]["mid"].as_f64().unwrap(),
        note["after"]["mid"].as_f64().unwrap(),
    );
    assert!((after - before * 0.1).abs() < 1e-6, "{note}");
    // Nothing of the list was carried, and no engine was started.
    assert!(
        journal.iter().all(|line| line["kind"] != "step"),
        "an action was carried"
    );
    assert_eq!(callers_now(&fixture.listener), 0);
    assert_eq!(
        read_json(&fixture.run_file(&run, "run.json"))["state"],
        "REVIEW"
    );
    // Not carried on: the same request again is answered as it was, and writes nothing.
    let status = document(&fixture.fire(&["status", "--json"]));
    assert!(status.get("interrupted_run").is_none(), "{status}");
    let replayed = fixture.setup_agreed(&["--idempotency-key", KEY, "--json"]);
    assert_eq!(
        failure(&replayed),
        (
            16,
            "approval_needed".to_owned(),
            "ESTIMATE_MOVED".to_owned()
        ),
        "{}{}",
        out(&replayed),
        err(&replayed)
    );
    assert_eq!(
        read_lines(&fixture.run_file(&run, "journal.jsonl")),
        journal,
        "the replay wrote to the run's journal"
    );

    // The next plan ranks with what is known now: the figure it shows is the calibrated one.
    let again = fire()
        .args(["plan", "--intent", "balanced", "--brain", "none", "--json"])
        .arg("--profile")
        .arg(&fixture.profile)
        .arg("--state-dir")
        .arg(&fixture.root)
        .output()
        .unwrap();
    assert_eq!(code(&again), 0, "{}{}", out(&again), err(&again));
    let shown = &document(&again)["slots"][0]["chosen"]["speed"];
    assert_eq!(shown["level"], "calibrated", "{shown}");
}

/// Spec F09 A-F09-87 (D-F09-164; F10 D-F10-140): over the stand-in of the operating system,
/// less memory is free than the plan claims — the start is refused before any process exists,
/// the run says what was claimed, what was free and what fits, and fails with exit 50; with the
/// memory free again, the next setup carries the run on and it is done.
#[test]
fn a_start_refused_for_memory_says_what_fits_and_is_carried_on_once_memory_is_free() {
    let fixture = fixture(&[]);
    let standin = os_standin(&fixture);
    // What the plan will claim, read from a plan of the same machine: every device of it has
    // next to nothing free.
    let planned = fire()
        .args(["plan", "--intent", "balanced", "--brain", "none", "--json"])
        .arg("--profile")
        .arg(&fixture.profile)
        .arg("--state-dir")
        .arg(&fixture.root)
        .output()
        .unwrap();
    assert_eq!(code(&planned), 0, "{}{}", out(&planned), err(&planned));
    let devices = document(&planned)["slots"][0]["chosen"]["memory"]["devices"].clone();
    let cards: BTreeMap<String, u64> = devices
        .as_array()
        .unwrap()
        .iter()
        .filter(|device| device["pool"] == "vram")
        .map(|device| (device["device"].as_str().unwrap().to_owned(), 1))
        .collect();
    let scarce = json!({ "total_bytes": 1_u64 << 40, "available_bytes": 1, "cards": cards });
    std::fs::write(
        standin.join("memory.json"),
        serde_json::to_vec(&scarce).unwrap(),
    )
    .unwrap();
    let standin_arg = standin.to_string_lossy().into_owned();

    let refused = fixture.setup_agreed(&["--new", "--os-standin", &standin_arg, "--json"]);
    assert_eq!(
        failure(&refused),
        (
            50,
            "engine_start_failed".to_owned(),
            "MEMORY_NOT_AVAILABLE".to_owned()
        ),
        "{}{}",
        out(&refused),
        err(&refused)
    );
    let message = document(&refused)["error"]["message"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(message.contains("refused for memory"), "{message}");
    assert!(message.contains("fire setup"), "{message}");
    // No process was made: the stand-in engine never reached the test.
    assert_eq!(callers_now(&fixture.listener), 0);
    let run = runs(&fixture.root).pop().unwrap();
    let journal = read_lines(&fixture.run_file(&run, "journal.jsonl"));
    let start = journal
        .iter()
        .find(|line| line["kind"] == "result" && line["outputs"]["start"].is_object())
        .expect("the start's result says why");
    assert_eq!(start["outputs"]["code"], "MEMORY_NOT_AVAILABLE");
    assert_eq!(start["outputs"]["start"]["available_bytes"], 1);
    let notes = noted(&journal, "placement");
    assert_eq!(notes.len(), 1, "{notes:?}");
    let note = &notes[0]["outputs"];
    assert_eq!(note["within"], false, "{note}");
    assert_eq!(note["available_bytes"], 1);
    assert_eq!(
        note["claimed_bytes"],
        start["outputs"]["start"]["claimed_bytes"]
    );
    assert!(note["before"]["claim"].is_array(), "{note}");
    assert_eq!(
        read_json(&fixture.run_file(&run, "run.json"))["state"],
        "FAILED"
    );

    // The memory is free again: the run is carried on, and the start is made.
    let free: BTreeMap<String, u64> = cards
        .keys()
        .map(|card| (card.clone(), 1_u64 << 40))
        .collect();
    let plenty =
        json!({ "total_bytes": 1_u64 << 40, "available_bytes": 1_u64 << 40, "cards": free });
    std::fs::write(
        standin.join("memory.json"),
        serde_json::to_vec(&plenty).unwrap(),
    )
    .unwrap();
    let carried = fixture.setup_agreed(&["--os-standin", &standin_arg, "--json"]);
    assert_eq!(code(&carried), 0, "{}{}", out(&carried), err(&carried));
    assert_eq!(
        runs(&fixture.root).pop().unwrap(),
        run,
        "another run was made"
    );
    assert_eq!(
        read_json(&fixture.run_file(&run, "run.json"))["state"],
        "DONE"
    );
    assert!(callers(&fixture.listener, 1).into_iter().all(has_ended));
}
