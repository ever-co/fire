// SPDX-License-Identifier: Apache-2.0
//! The supervisor, through real processes (spec F10, A-F10-5 to A-F10-18 as far as one
//! machine can show them): every way a start can fail, what a start leaves on disk, a stop,
//! the restart limit, and Fire's own end.
//!
//! Every process started here is the stand-in engine, started by the supervisor and ended by
//! it. A test sees a process end as the closing of a connection that process opened to the
//! test (see `support`); nothing is looked up by name or by id.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, VecDeque};
use std::io;
use std::net::{Ipv4Addr, TcpListener};
use std::rc::Rc;
use std::sync::atomic::AtomicBool;
use std::time::{Duration, Instant};

use fire_engines::net;
use fire_engines::{
    CardProcesses, DeviceMemoryReader, Found, Limits, Purpose, ReleaseFiles, Supervisor,
    SupervisorError,
};
use fire_net::loopback::{self, LoopbackLimits, LoopbackMethod, LoopbackRequest};
use fire_probe::SystemMemory;
use fire_standin_engine::{
    COMPLETE_ROUTE, KEY_ENV, LISTEN_ON, READY_ROUTE, REPORT_ENV, SETTINGS_KEY, read_report,
};
use fire_state::RelPath;
use fire_types::ids::{KbRef, RunId};
use fire_types::service::{
    EndedBy, ExitPhase, ServiceSpec, ServiceState, StartError, UpstreamAuth,
};
use fire_types::{ServiceId, Timestamp};
use serde_json::{Value, json};
use support::{Fixture, Watch, gone};

const GONE: Duration = Duration::from_secs(5);
/// A cancel flag nobody sets.
static NEVER: AtomicBool = AtomicBool::new(false);

/// The files of a release, as this test has them: one body for the proof, and one article
/// whose signal is a line the stand-in engine can be told to print.
struct Release;

const PROOF_BODY: &str = "files/standin/proof.json";
const SIGNAL: &str = "standin: out of everything";
const ARTICLE: &str = "troubleshooting.standin-out-of-everything";

impl ReleaseFiles for Release {
    fn body(&self, _release: u64, path: &str) -> io::Result<Vec<u8>> {
        if path == PROOF_BODY {
            Ok(br#"{"prompt":"say something"}"#.to_vec())
        } else {
            Err(io::Error::new(io::ErrorKind::NotFound, path.to_owned()))
        }
    }

    fn fixes(&self, _release: u64, _exit_code: Option<i64>, output_end: &str) -> Vec<KbRef> {
        if output_end.contains(SIGNAL) {
            vec![KbRef::from(ARTICLE)]
        } else {
            Vec::new()
        }
    }
}

/// Bounds short enough for a test, and otherwise the defaults.
fn limits() -> Limits {
    Limits {
        load_window: Duration::from_millis(520),
        ready_ask: Duration::from_millis(500),
        restart_pause: Duration::from_millis(50),
        restart_pause_max: Duration::from_millis(200),
        ..Limits::default()
    }
}

/// The fixture's stand-in engine as a service: what a recipe would have resolved. `more` are
/// further arguments, and `change` alters the document before it is read as a spec.
fn spec(fixture: &Fixture, more: &[Value], change: impl FnOnce(&mut Value)) -> ServiceSpec {
    let mut args = vec![
        json!("--port"),
        json!({ "late": "{port}" }),
        json!("--lifetime-s"),
        json!("120"),
    ];
    // A stand-in told to hold a connection to the test reaches it on the loopback address: its
    // definition says so, as a real one must (spec F10, D-F10-65).
    let holds = more.iter().any(|argument| argument == "--hold");
    args.extend(more.iter().cloned());
    let mut document = json!({
        "definition": "service.standin",
        "engine": "engine.standin",
        "slot": "text",
        "model": "model.standin",
        "artifact": "artifact.standin-model",
        "exec": {
            "bin": format!("{}/{}", fixture.folder.as_str(), fixture.program),
            "args": args,
            "env": { KEY_ENV: { "late": "{upstream_key}" } }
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
        "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "bearer" }
    });
    if holds {
        document["network"] = json!("loopback");
    }
    change(&mut document);
    serde_json::from_value(document).unwrap()
}

/// Writes the unpacked folder's own account of itself, as an unpack would have.
fn with_manifest(fixture: &Fixture) {
    let path = fixture.unpacked(".fire-manifest.json");
    std::fs::write(path, serde_json::to_vec(&fixture.manifest).unwrap()).unwrap();
}

fn open(fixture: &Fixture, purpose: Purpose) -> Supervisor<'_> {
    Supervisor::open(&fixture.dir, &fixture.lock, &Release, purpose, limits())
}

fn register(supervisor: &mut Supervisor<'_>, spec: ServiceSpec) -> ServiceId {
    supervisor.register(spec, RunId::generate(), 7).unwrap()
}

fn start_error(error: &SupervisorError) -> StartError {
    error
        .start_failure()
        .unwrap_or_else(|| panic!("not a start failure: {error:?}"))
        .code
}

fn service_file(fixture: &Fixture, id: ServiceId, name: &str) -> std::path::PathBuf {
    fixture.path(&format!("services/{id}/{name}"))
}

/// One request to the engine of an instance, as the router would make it.
fn get(port: u16, bearer: Option<&str>) -> Option<u16> {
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
    loopback::ask(port, &request, &limits)
        .ok()
        .map(|answer| answer.status)
}

/// The process of a started instance, as the supervisor reports it.
fn process_of(supervisor: &mut Supervisor<'_>, id: ServiceId) -> u32 {
    supervisor
        .status(id)
        .and_then(|status| status.pid)
        .expect("a started instance has a process")
}

/// What the engine of a ready instance answers to one request made now, with its secret where
/// it takes one: that it answers is the engine being there, shown by something that happens.
fn answer_of(supervisor: &Supervisor<'_>, id: ServiceId) -> Option<u16> {
    let upstream = supervisor
        .upstream(id)
        .expect("a ready instance has an upstream");
    let secret = upstream
        .secret
        .as_ref()
        .map(fire_state::SecretValue::expose);
    get(upstream.port, secret)
}

// One start, followed from its first step to the removal of its folder: the steps are
// one story, and are read as one.
#[allow(clippy::too_many_lines)]
#[test]
fn a_start_goes_through_its_steps_and_a_stop_leaves_nothing() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let watch = Watch::new();
    let report = fixture.path("report");
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[
                json!("--hold"),
                json!(watch.address()),
                json!("--model"),
                json!({ "path": "models/a model.bin" }),
                // Where the store keeps a verified model's file is a path like any other.
                json!("--weights"),
                json!({ "path": "store/models/a model.bin" }),
                json!("--spawn-child"),
            ],
            |document| {
                document["exec"]["env"][REPORT_ENV] = json!(report.to_string_lossy());
            },
        ),
    );
    assert_eq!(
        supervisor.status(id).unwrap().state,
        ServiceState::Registered
    );
    assert!(service_file(&fixture, id, "service.json").is_file());
    assert_eq!(supervisor.upstream(id).map(|upstream| upstream.port), None);

    let started = supervisor.start(id, &NEVER).unwrap();
    let held = watch.accept(2);
    assert_eq!(started.port_attempts, 1);
    assert!(started.proven);

    // The state, the port and the process are the status; the port answers on the loopback
    // address, and only with the secret.
    let status = supervisor.status(id).unwrap();
    assert_eq!(status.state, ServiceState::Ready);
    assert_eq!(status.port, Some(started.port));
    assert_eq!(status.upstream_auth, UpstreamAuth::Bearer);
    assert!(status.pid.is_some());
    assert_eq!(status.log, format!("services/{id}/logs/engine.log"));
    let upstream = supervisor
        .upstream(id)
        .expect("a ready instance has an upstream");
    let secret = upstream
        .secret
        .clone()
        .expect("the definition takes a credential");
    assert_eq!(
        get(upstream.port, None),
        Some(401),
        "a request without the secret"
    );
    assert_eq!(get(upstream.port, Some(secret.expose())), Some(200));

    // What the engine was started with: the array, the port in its place, a path under the
    // state root as this machine's absolute path, and an environment of its own.
    let given = read_report(&report).unwrap();
    let model = fixture.path("models/a model.bin");
    let stored = fixture.path("store/models/a model.bin");
    assert!(
        given
            .arguments
            .contains(&stored.to_string_lossy().into_owned()),
        "a path under `store/` is rendered as any path under the state root is"
    );
    assert_eq!(
        given.arguments[..2],
        ["--port".to_owned(), started.port.to_string()]
    );
    assert!(
        given
            .arguments
            .contains(&model.to_string_lossy().into_owned())
    );
    assert_eq!(given.environment[KEY_ENV], secret.expose());
    assert!(!given.environment.contains_key("CARGO_MANIFEST_DIR"));
    let home = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
    assert!(
        std::path::Path::new(&given.environment[home])
            .starts_with(fixture.path(&format!("services/{id}")))
    );

    // The secret is an environment value and nowhere else: not an argument, not in the
    // record, not in a log.
    assert!(
        !given
            .arguments
            .iter()
            .any(|argument| argument.contains(secret.expose()))
    );
    for file in [
        "service.json",
        "pid.json",
        "logs/engine.log",
        "logs/supervisor.log",
    ] {
        let text = std::fs::read_to_string(service_file(&fixture, id, file)).unwrap();
        assert!(!text.contains(secret.expose()), "the secret is in {file}");
    }
    assert!(!format!("{upstream:?} {started:?}").contains(secret.expose()));
    assert!(
        !service_file(&fixture, id, "upstream.key").exists(),
        "no file was asked for"
    );

    // `pid.json` names the process, and the report has its times and its samples.
    let pid: Value =
        serde_json::from_slice(&std::fs::read(service_file(&fixture, id, "pid.json")).unwrap())
            .unwrap();
    assert_eq!(pid["pid"], json!(status.pid.unwrap()));
    assert_eq!(pid["port"], json!(started.port));
    assert_eq!(pid["fire_pid"], json!(std::process::id()));
    let load = &started.load;
    assert_eq!(load.service_id, id);
    assert!(load.load_ms > 0);
    assert!(load.proof_ms.is_some());
    assert!(load.before.window_ms >= 500, "{}", load.before.window_ms);
    assert_eq!(load.process.unsourced(), Vec::<&str>::new());
    if cfg!(any(windows, target_os = "linux")) {
        assert!(load.process.resident_bytes.is_some_and(|bytes| bytes > 0));
        assert!(load.available_before_bytes.is_some());
        assert!(load.before.cpu_busy_percent.is_some());
    }
    assert_eq!(supervisor.status(id).unwrap().load.as_ref(), Some(load));
    assert!(supervisor.sample(id).is_some());

    // A stop: no process of the instance, the engine's child included, and no record.
    supervisor.stop(id).unwrap();
    assert!(gone(&held["engine"], GONE));
    assert!(
        gone(&held["child"], GONE),
        "the engine's child outlived the stop"
    );
    let status = supervisor.status(id).unwrap();
    assert_eq!(status.state, ServiceState::Stopped);
    assert_eq!((status.pid, status.port), (None, None));
    let exit = status.last_exit.expect("a stop is an end");
    assert_eq!((exit.by, exit.phase), (EndedBy::Fire, ExitPhase::Stopping));
    assert!(!service_file(&fixture, id, "pid.json").exists());
    assert!(
        service_file(&fixture, id, "service.json").is_file(),
        "the record stays"
    );
    assert_eq!(supervisor.upstream(id).map(|upstream| upstream.port), None);

    // Stopping what is stopped changes nothing; unregistering removes the folder whole.
    supervisor.stop(id).unwrap();
    supervisor.unregister(id).unwrap();
    assert!(!fixture.path(&format!("services/{id}")).exists());
    assert!(supervisor.status(id).is_none());
}

#[test]
fn the_secret_can_be_a_file_only_its_owner_reads() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let report = fixture.path("report");
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[
                json!("--key-file"),
                json!({ "late": "{upstream_key_file}" }),
            ],
            |document| {
                document["exec"]["env"] = json!({ REPORT_ENV: report.to_string_lossy() });
                document["api"]["auth"] = json!("none");
            },
        ),
    );
    let started = supervisor.start(id, &NEVER).unwrap();
    let key_file = service_file(&fixture, id, "upstream.key");
    let secret = std::fs::read_to_string(&key_file).unwrap();
    assert_eq!(secret.len(), 64, "256 bits, written as hexadecimal");
    assert!(secret.chars().all(|c| c.is_ascii_hexdigit()));
    // The engine was told where the file is, not what is in it.
    let given = read_report(&report).unwrap();
    assert!(
        given
            .arguments
            .contains(&key_file.to_string_lossy().into_owned())
    );
    assert!(!given.arguments.contains(&secret));
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&key_file).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    // The definition says requests present no credential: the status says so, and the
    // router is given none.
    assert_eq!(
        supervisor.status(id).unwrap().upstream_auth,
        UpstreamAuth::None
    );
    assert!(supervisor.upstream(id).unwrap().secret.is_none());
    assert_eq!(get(started.port, None), Some(200));

    supervisor.stop(id).unwrap();
    assert!(!key_file.exists(), "the secret's file outlived the stop");
}

/// The change that makes the stand-in engine one that reads its key from a settings file only,
/// with `text` before it (spec F10, D-F10-142).
fn with_settings(text: &str) -> impl FnOnce(&mut Value) {
    move |document| {
        document["exec"]["env"] = json!({});
        document["exec"]["key_file"] = json!({ "text_before": text, "name_ends": ".yaml" });
    }
}

/// The arguments that tell it where that file is.
fn settings() -> [Value; 2] {
    [
        json!("--settings"),
        json!({ "late": "{upstream_key_file}" }),
    ]
}

/// A-F10-60 (D-F10-142): a program is handed its key in the settings file its definition
/// describes, a new one at every start, and the file goes when it stops.
#[test]
fn the_secrets_file_can_be_a_settings_file() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(
        &mut supervisor,
        spec(&fixture, &settings(), with_settings(SETTINGS_KEY)),
    );
    let file = service_file(&fixture, id, "upstream.key.yaml");
    let mut keys = Vec::new();
    for _ in 0..2 {
        let started = supervisor.start(id, &NEVER).unwrap();
        let upstream = supervisor.upstream(id).unwrap();
        let key = upstream.secret.unwrap().expose().to_owned();
        assert_eq!(
            std::fs::read_to_string(&file).unwrap(),
            format!("api-key: {key}")
        );
        assert_eq!(get(started.port, Some(&key)), Some(200));
        assert_eq!(get(started.port, None), Some(401));
        supervisor.stop(id).unwrap();
        assert!(!file.exists(), "the secret's file outlived the stop");
        keys.push(key);
    }
    assert_ne!(keys[0], keys[1]);
}

/// D-F10-142: an engine that cannot read its settings file and quotes it does not bring the key
/// into its log.
#[test]
fn an_engine_that_quotes_its_settings_file_does_not_write_the_key_into_its_log() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(
        &mut supervisor,
        spec(&fixture, &settings(), with_settings("another-key ")),
    );
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::ExitedBeforeReady);
    let log = std::fs::read_to_string(service_file(&fixture, id, "logs/engine.log")).unwrap();
    let (_, quoted) = log
        .split_once("no key in: another-key ")
        .unwrap_or_else(|| panic!("{log}"));
    let longest = quoted
        .split(|found: char| !found.is_ascii_hexdigit())
        .map(str::len)
        .max();
    assert!(longest < Some(64), "a key is in the log: {log}");
    assert!(!service_file(&fixture, id, "upstream.key.yaml").exists());
}

#[test]
fn a_definition_that_cannot_be_started_is_refused_before_any_process() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);
    let refused = |supervisor: &mut Supervisor<'_>, spec: ServiceSpec| {
        supervisor
            .register(spec, RunId::generate(), 7)
            .expect_err("it is not registered")
    };

    // A reserved environment name.
    let error = refused(
        &mut supervisor,
        spec(&fixture, &[], |document| {
            document["exec"]["env"]["LD_PRELOAD"] = json!("x");
        }),
    );
    assert_eq!(start_error(&error), StartError::EnvReserved);

    // No reference to the port Fire chooses: Fire would not know where it listens.
    let error = refused(
        &mut supervisor,
        spec(&fixture, &[], |document| {
            document["exec"]["args"] = json!(["--port", "8"]);
        }),
    );
    assert_eq!(start_error(&error), StartError::PortNotTaken);

    // An artifact that was never turned into a path; the secret as an argument; a path that
    // leaves the state root; a probe that still names a parameter.
    for (more, change) in [
        (json!({ "stored": "artifact.standin-model" }), None),
        // The folder of a build, which is turned into a path as a stored file is (spec F04,
        // D-F04-175), whole and after a literal.
        (json!({ "stored_folder": "artifact.standin-model" }), None),
        (
            json!({ "prefix": "--weights-dir=", "then": { "stored_folder": "artifact.standin-model" } }),
            None,
        ),
        (json!({ "late": "{upstream_key}" }), None),
        (json!({ "path": "../outside" }), None),
        // The same three after a literal (spec F04, D-F04-172).
        (
            json!({ "prefix": "--weights=", "then": { "stored": "artifact.standin-model" } }),
            None,
        ),
        (
            json!({ "prefix": "--key=", "then": { "late": "{upstream_key}" } }),
            None,
        ),
        (
            json!({ "prefix": "--folder=", "then": { "path": "../outside" } }),
            None,
        ),
        (
            json!("fine"),
            Some(json!({ "path": "ready", "eq": "{sequences}" })),
        ),
    ] {
        let error = refused(
            &mut supervisor,
            spec(&fixture, std::slice::from_ref(&more), |document| {
                if let Some(test) = change {
                    document["ready"][0]["expect"]["json"] = test;
                }
            }),
        );
        assert!(
            matches!(error, SupervisorError::NotRegistrable(_)),
            "{more}: {error:?}"
        );
    }
    // The secret is one whole environment value: after a literal it is refused there too.
    let error = refused(
        &mut supervisor,
        spec(&fixture, &[], |document| {
            document["exec"]["env"]["STANDIN_JOINED"] =
                json!({ "prefix": "key=", "then": { "late": "{upstream_key}" } });
        }),
    );
    assert!(
        matches!(error, SupervisorError::NotRegistrable(_)),
        "{error:?}"
    );
    // The form of the secret's file, and nothing that tells the engine where the file is.
    let error = refused(
        &mut supervisor,
        spec(&fixture, &[], with_settings(SETTINGS_KEY)),
    );
    assert!(
        matches!(error, SupervisorError::NotRegistrable(_)),
        "{error:?}"
    );
    assert_eq!(supervisor.list().len(), 0);
    assert!(!fixture.path("services").exists(), "nothing was made");
}

/// A-F04-81, A-F10-50: a literal and the port, a literal and a path, a literal and the
/// instance's own folder each reach the engine as one argument and as one environment value,
/// joined at the start and at no other moment; and the folder is the instance's own — made
/// before the first start, kept across a restart with what is in it, removed with the instance.
#[test]
fn a_value_after_a_literal_is_one_value_and_the_instances_own_folder_is_kept() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let report = fixture.path("report");
    let mut supervisor = open(&fixture, Purpose::Run);
    let written = json!([
        // The only place the port stands: after an address, as one value.
        { "prefix": format!("{LISTEN_ON}127.0.0.1:"), "then": { "late": "{port}" } },
        "--lifetime-s",
        "120",
        { "prefix": "--folder=", "then": { "path": fixture.folder.as_str() } },
        "--write-in",
        "kept",
        { "late": "{state_dir}" }
    ]);
    let id = register(
        &mut supervisor,
        spec(&fixture, &[], |document| {
            document["exec"]["args"] = written.clone();
            document["exec"]["env"] = json!({
                REPORT_ENV: report.to_string_lossy(),
                "STANDIN_AT": { "prefix": "at=", "then": { "late": "{port}" } },
                "STANDIN_STATE": { "prefix": "state=", "then": { "late": "{state_dir}" } }
            });
            document["api"]["auth"] = json!("none");
        }),
    );
    // Registered, the folder is not there yet, and the record holds each value in its two
    // parts: no port, and no path of this machine.
    let state = service_file(&fixture, id, "state");
    assert!(!state.exists());
    let record: Value =
        serde_json::from_slice(&std::fs::read(service_file(&fixture, id, "service.json")).unwrap())
            .unwrap();
    assert_eq!(record["exec"]["args"], written, "{record}");

    let started = supervisor.start(id, &NEVER).unwrap();
    // It listens where the joined value said: nothing else told it the port.
    assert_eq!(get(started.port, None), Some(200));
    let given = read_report(&report).unwrap();
    let whole = |text: String| {
        assert!(
            given.arguments.contains(&text),
            "{text}: {:?}",
            given.arguments
        );
    };
    whole(format!("{LISTEN_ON}127.0.0.1:{}", started.port));
    whole(format!(
        "--folder={}",
        fixture.path(fixture.folder.as_str()).to_string_lossy()
    ));
    whole(state.to_string_lossy().into_owned());
    assert_eq!(
        given.environment["STANDIN_AT"],
        format!("at={}", started.port)
    );
    assert_eq!(
        given.environment["STANDIN_STATE"],
        format!("state={}", state.to_string_lossy())
    );
    // The folder was there before the program was, and the program wrote in it.
    assert!(state.join("kept").is_file(), "the program wrote nothing");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            std::fs::metadata(&state).unwrap().permissions().mode() & 0o777,
            0o700
        );
    }

    // Kept across a stop and a start, with what is in it.
    supervisor.stop(id).unwrap();
    std::fs::write(state.join("mine"), b"left here").unwrap();
    let again = supervisor.start(id, &NEVER).unwrap();
    assert_eq!(get(again.port, None), Some(200));
    assert_eq!(std::fs::read(state.join("mine")).unwrap(), b"left here");
    assert!(state.join("kept").is_file());

    // Removed with the instance.
    supervisor.stop(id).unwrap();
    supervisor.unregister(id).unwrap();
    assert!(!state.exists());
    assert!(!fixture.path(&format!("services/{id}")).exists());
}

/// A-F10-52 (D-F10-123): a model that is a folder of several files, one of them in a folder of
/// it, reaches the engine as one path — whole, after a literal and as an environment value —
/// under which the engine finds each file by its name; the record holds the folder relative to
/// the state root; and a file that is no longer there is a start that ends before the engine is
/// ready, not an engine that serves without its model.
#[test]
fn a_models_folder_reaches_the_engine_as_one_path_under_which_it_reads_each_file() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let report = fixture.path("report");
    // As the store lays a build out (spec F05, D-F05-34): each file under the path the release
    // states, in a folder named by the build's list of files.
    let folder = "store/folders/9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08";
    let files = ["weights.bin", "settings.json", "words/list.txt"];
    for file in files {
        let place = fixture.path(&format!("{folder}/{file}"));
        std::fs::create_dir_all(place.parent().unwrap()).unwrap();
        std::fs::write(place, file).unwrap();
    }
    let mut more = vec![json!({ "prefix": "--weights-dir=", "then": { "path": folder } })];
    for file in files {
        more.extend([json!("--load-file"), json!(file), json!({ "path": folder })]);
    }
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(
        &mut supervisor,
        spec(&fixture, &more, |document| {
            document["exec"]["env"][REPORT_ENV] = json!(report.to_string_lossy());
            document["exec"]["env"]["STANDIN_MODEL"] = json!({ "path": folder });
        }),
    );
    let record: Value =
        serde_json::from_slice(&std::fs::read(service_file(&fixture, id, "service.json")).unwrap())
            .unwrap();
    assert_eq!(
        record["exec"]["args"][4],
        json!({ "prefix": "--weights-dir=", "then": { "path": folder } }),
        "{record}"
    );
    assert_eq!(
        record["exec"]["env"]["STANDIN_MODEL"],
        json!({ "path": folder })
    );

    // Ready: the engine found every file of its model under the one path it was handed.
    supervisor.start(id, &NEVER).unwrap();
    let given = read_report(&report).unwrap();
    let here = fixture.path(folder).to_string_lossy().into_owned();
    assert!(
        given.arguments.contains(&format!("--weights-dir={here}")),
        "{:?}",
        given.arguments
    );
    assert_eq!(
        given
            .arguments
            .iter()
            .filter(|argument| **argument == here)
            .count(),
        files.len(),
        "{:?}",
        given.arguments
    );
    assert_eq!(given.environment["STANDIN_MODEL"], here);
    supervisor.stop(id).unwrap();

    // One file of the folder gone: the engine ends before it is ready, and the start says so.
    std::fs::remove_file(fixture.path(&format!("{folder}/words/list.txt"))).unwrap();
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::ExitedBeforeReady);
    supervisor.unregister(id).unwrap();
    // The folder is the store's: an instance that goes takes nothing of it.
    assert!(fixture.path(&format!("{folder}/weights.bin")).is_file());
}

#[test]
fn a_changed_program_is_not_started() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    let program = fixture.unpacked(&fixture.program);
    let mut bytes = std::fs::read(&program).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    std::fs::write(&program, bytes).unwrap();

    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::ManifestMismatch);
    // Which file, and how, reach the failure and the instance's log (D-F10-129).
    let detail = error
        .start_failure()
        .and_then(|failure| failure.detail.clone())
        .expect("the failure says which file");
    assert!(detail.contains(&fixture.program), "{detail}");
    let said = supervisor_log(&fixture, id);
    assert!(said.contains(&detail), "{said}");
    let status = supervisor.status(id).unwrap();
    assert_eq!(status.state, ServiceState::Exited);
    assert_eq!(status.pid, None);
    assert!(
        !service_file(&fixture, id, "pid.json").exists(),
        "no process was created"
    );
    assert!(!service_file(&fixture, id, "logs/engine.log").exists());
}

/// A-F10-50 (D-F10-120): a file of the unpacked folder that an instance is handed — as an
/// argument, after a prefix, or as an environment value — is checked against the manifest
/// before every start, as the program is. Changed, each is `MANIFEST_MISMATCH` and no process
/// is made. A file the manifest does not list is refused. A folder, and a file no manifest
/// accounts for, are handed over unchecked.
#[test]
fn a_file_the_instance_is_handed_is_checked_as_its_program_is() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let notes = json!({ "path": format!("{}/notes.txt", fixture.folder.as_str()) });
    let mut supervisor = open(&fixture, Purpose::Run);
    let ids: Vec<ServiceId> = [
        spec(&fixture, &[json!("--model"), notes.clone()], |_| {}),
        spec(
            &fixture,
            &[json!({ "prefix": "--notes=", "then": notes })],
            |_| {},
        ),
        spec(&fixture, &[], |document| {
            document["exec"]["env"]["STANDIN_NOTES"] = notes.clone();
        }),
    ]
    .into_iter()
    .map(|spec| register(&mut supervisor, spec))
    .collect();
    // As unpacked, each starts.
    for id in &ids {
        supervisor.start(*id, &NEVER).unwrap();
        supervisor.stop(*id).unwrap();
    }

    // One byte of the file changed: no start makes a process, and each says which file.
    let path = fixture.unpacked("notes.txt");
    let mut bytes = std::fs::read(&path).unwrap();
    bytes[0] ^= 0xff;
    std::fs::write(&path, bytes).unwrap();
    for id in &ids {
        let error = supervisor.start(*id, &NEVER).unwrap_err();
        assert_eq!(start_error(&error), StartError::ManifestMismatch);
        let detail = error
            .start_failure()
            .and_then(|failure| failure.detail.clone())
            .expect("the failure says which file");
        assert!(detail.contains("notes.txt"), "{detail}");
        // And how it differs (D-F10-129).
        assert!(detail.contains("SHA-256"), "{detail}");
        assert!(supervisor_log(&fixture, *id).contains(&detail));
        assert_eq!(supervisor.status(*id).unwrap().pid, None);
    }

    // A file beside the program that the manifest does not list is refused.
    std::fs::write(fixture.unpacked("extra.txt"), "not of the artifact\n").unwrap();
    let extra = json!({ "path": format!("{}/extra.txt", fixture.folder.as_str()) });
    let id = register(
        &mut supervisor,
        spec(&fixture, &[json!("--model"), extra], |_| {}),
    );
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::ManifestMismatch);

    // A folder, and a file no manifest above it accounts for, are handed over as before.
    std::fs::create_dir_all(fixture.path("store/blobs")).unwrap();
    std::fs::write(fixture.path("store/blobs/kept"), "a stored file\n").unwrap();
    for handed in [
        json!({ "path": fixture.folder.as_str() }),
        json!({ "path": "store/blobs/kept" }),
    ] {
        let id = register(
            &mut supervisor,
            spec(&fixture, &[json!("--model"), handed], |_| {}),
        );
        supervisor.start(id, &NEVER).unwrap();
        supervisor.stop(id).unwrap();
    }
}

/// A-F10-51 (D-F10-121): `PYTHONHOME` set to a folder inside the program's unpacked folder is
/// accepted and reaches the process as this machine's path; set to text, to a folder of another
/// unpack, after a prefix or to the instance's own folder it is `ENV_RESERVED`, and so is
/// `PYTHONSTARTUP` whatever it is set to.
#[test]
fn an_interpreter_the_program_carries_may_be_told_its_own_folder() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let report = fixture.path("report");
    let own = format!("{}/bin", fixture.folder.as_str());
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(
        &mut supervisor,
        spec(&fixture, &[], |document| {
            document["exec"]["env"][REPORT_ENV] = json!(report.to_string_lossy());
            document["exec"]["env"]["PYTHONHOME"] = json!({ "path": own });
            document["exec"]["env"]["PYTHONPATH"] = json!({ "path": own });
        }),
    );
    supervisor.start(id, &NEVER).unwrap();
    let given = read_report(&report).unwrap();
    let here = fixture.path(&own).to_string_lossy().into_owned();
    assert_eq!(given.environment.get("PYTHONHOME"), Some(&here));
    assert_eq!(given.environment.get("PYTHONPATH"), Some(&here));
    supervisor.stop(id).unwrap();

    // Another unpack's folder, with its own manifest.
    std::fs::create_dir_all(fixture.path("engines/other/lib")).unwrap();
    std::fs::write(
        fixture.path("engines/other/.fire-manifest.json"),
        serde_json::to_vec(&fixture.manifest).unwrap(),
    )
    .unwrap();
    for value in [
        json!("engines/standin/bin"),
        json!({ "path": "engines/other/lib" }),
        json!({ "prefix": "x", "then": { "path": own } }),
        json!({ "path": fixture.folder.as_str() }),
        json!({ "late": "{state_dir}" }),
    ] {
        for name in ["PYTHONHOME", "PYTHONPATH"] {
            let error = supervisor
                .register(
                    spec(&fixture, &[], |document| {
                        document["exec"]["env"][name] = value.clone();
                    }),
                    RunId::generate(),
                    7,
                )
                .expect_err("it is not registered");
            assert_eq!(
                start_error(&error),
                StartError::EnvReserved,
                "{name} {value}"
            );
        }
    }
    // A link where the folder should be, or on the way to it, is refused, never followed.
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("bin", fixture.unpacked("linked")).unwrap();
        std::fs::create_dir_all(fixture.unpacked("bin/inner")).unwrap();
        for value in [
            json!({ "path": format!("{}/linked", fixture.folder.as_str()) }),
            json!({ "path": format!("{}/linked/inner", fixture.folder.as_str()) }),
        ] {
            let error = supervisor
                .register(
                    spec(&fixture, &[], |document| {
                        document["exec"]["env"]["PYTHONHOME"] = value.clone();
                    }),
                    RunId::generate(),
                    7,
                )
                .expect_err("it is not registered");
            assert_eq!(start_error(&error), StartError::EnvReserved, "{value}");
        }
    }
    let error = supervisor
        .register(
            spec(&fixture, &[], |document| {
                document["exec"]["env"]["PYTHONSTARTUP"] = json!({ "path": own });
            }),
            RunId::generate(),
            7,
        )
        .expect_err("it is not registered");
    assert_eq!(start_error(&error), StartError::EnvReserved);
}

#[test]
fn a_claim_above_free_memory_creates_no_process_and_an_unknown_view_goes_on() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let claim = |bytes: u64| {
        move |document: &mut Value| {
            document["claim"] = json!([
                { "device": "ram", "pool": "ram", "bytes": bytes },
                // A card the reader does not list is unknown, however large the claim on it.
                { "device": "gpu0", "pool": "vram", "bytes": u64::MAX / 2 }
            ]);
        }
    };

    // The machine says it has a thousand bytes free.
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.read_card_memory_with(CardsFree(Some(BTreeMap::new())));
    supervisor.read_memory_with(|| SystemMemory {
        total_bytes: Some(4000),
        available_bytes: Some(1000),
    });
    let id = register(&mut supervisor, spec(&fixture, &[], claim(1001)));
    let error = supervisor.start(id, &NEVER).unwrap_err();
    let failure = error.start_failure().unwrap();
    assert_eq!(failure.code, StartError::MemoryNotAvailable);
    assert_eq!(
        (failure.claimed_bytes, failure.available_bytes),
        (Some(1001), Some(1000))
    );
    assert!(
        !service_file(&fixture, id, "logs/engine.log").exists(),
        "a process was created"
    );

    // A claim of exactly what is free fits: the comparison has no margin of Fire's own.
    let id = register(&mut supervisor, spec(&fixture, &[], claim(1000)));
    supervisor.start(id, &NEVER).unwrap();
    supervisor.stop(id).unwrap();

    // The machine does not say: neither enough nor too little. The start goes on, and the
    // report says the view was unknown — absent, not nought.
    supervisor.read_memory_with(SystemMemory::default);
    let id = register(&mut supervisor, spec(&fixture, &[], claim(u64::MAX / 4)));
    let started = supervisor.start(id, &NEVER).unwrap();
    assert_eq!(started.load.available_before_bytes, None);
    assert_eq!(started.load.available_after_bytes, None);
    assert_eq!(started.load.before.memory_available_bytes, None);
}

/// The readiness timeout of the next test: long, so that only the exit can end its wait soon.
const READINESS_S: u64 = 60;

#[test]
fn an_exit_while_loading_ends_the_wait_at_once() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[
                json!("--print"),
                json!(SIGNAL),
                json!("--load-ms"),
                json!("200"),
                json!("--exit-while-loading"),
                json!("7"),
            ],
            // A minute for readiness: what this test proves is that the wait ends at the
            // process's exit, not at this bound, whatever the machine's load.
            |document| document["ready"][0]["timeout_s"] = json!(READINESS_S),
        ),
    );
    let began = Instant::now();
    let error = supervisor.start(id, &NEVER).unwrap_err();
    let failure = error.start_failure().unwrap();
    assert_eq!(failure.code, StartError::ExitedBeforeReady);
    // Well before the readiness timeout: a tenth of it is room for any load this machine is
    // under, and nothing like the wait it would be if the exit were not seen.
    assert!(
        began.elapsed() < Duration::from_secs(READINESS_S / 10),
        "{:?}",
        began.elapsed()
    );
    let exit = failure
        .exit
        .as_ref()
        .expect("it carries how the process ended");
    assert_eq!(exit.code, Some(7));
    assert_eq!(
        (exit.by, exit.phase),
        (EndedBy::Itself, ExitPhase::Starting)
    );
    assert_eq!(
        exit.fixes,
        [KbRef::from(ARTICLE)],
        "the article whose signal it printed"
    );
    assert_eq!(exit.log, format!("services/{id}/logs/engine.log"));

    let status = supervisor.status(id).unwrap();
    assert_eq!(status.state, ServiceState::Exited);
    assert_eq!(status.last_exit.as_ref(), Some(exit));
    assert!(!service_file(&fixture, id, "pid.json").exists());
    // Inside a run nothing is started again.
    std::thread::sleep(Duration::from_millis(300));
    supervisor.tend();
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Exited);
}

#[test]
fn never_ready_ends_at_its_timeout_and_ready_and_unproven_is_ended() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let watch = Watch::new();
    let mut supervisor = open(&fixture, Purpose::Run);

    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[
                json!("--never-ready"),
                json!("--hold"),
                json!(watch.address()),
            ],
            |document| {
                document["ready"][0]["timeout_s"] = json!(1);
            },
        ),
    );
    let began = Instant::now();
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::ReadyTimeout);
    assert!(began.elapsed() >= Duration::from_secs(1));
    assert!(gone(&watch.accept_any(), GONE), "the process was not ended");
    let exit = supervisor.status(id).unwrap().last_exit.unwrap();
    assert_eq!((exit.by, exit.code), (EndedBy::Fire, None));

    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[
                json!("--fail-proof"),
                json!("--hold"),
                json!(watch.address()),
            ],
            |_| {},
        ),
    );
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::ProofFailed);
    assert!(gone(&watch.accept_any(), GONE), "the process was not ended");
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Exited);
    assert!(!service_file(&fixture, id, "pid.json").exists());

    // A definition with no proof is ready after `ready` alone, and says it was never proven.
    let id = register(
        &mut supervisor,
        spec(&fixture, &[json!("--fail-proof")], |document| {
            document["proof"] = json!([]);
        }),
    );
    let started = supervisor.start(id, &NEVER).unwrap();
    assert!(!started.proven);
    assert_eq!(
        started.load.proof_ms, None,
        "absent, and not `it took no time`"
    );
}

#[test]
fn a_cancelled_start_ends_what_it_started() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let watch = Watch::new();
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[
                json!("--never-ready"),
                json!("--hold"),
                json!(watch.address()),
            ],
            |_| {},
        ),
    );
    let cancel = AtomicBool::new(false);
    let error = std::thread::scope(|scope| {
        scope.spawn(|| {
            // Once the engine is there, the caller changes its mind.
            let held = watch.accept(1);
            cancel.store(true, std::sync::atomic::Ordering::Relaxed);
            assert!(gone(&held["engine"], GONE), "the process was not ended");
        });
        supervisor.start(id, &cancel).unwrap_err()
    });
    assert_eq!(start_error(&error), StartError::Cancelled);
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Exited);
}

#[test]
fn a_taken_port_is_tried_again_and_a_crash_is_not() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);

    // The first port Fire is given is one somebody else holds by the time the engine binds.
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let taken_port = taken.local_addr().unwrap().port();
    let calls = Cell::new(0_u32);
    let crash_calls = Cell::new(0_u32);
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.choose_port_with(|| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            Ok(taken_port)
        } else {
            net::free_port()
        }
    });
    let id = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    let started = supervisor.start(id, &NEVER).unwrap();
    assert_eq!(
        started.port_attempts, 2,
        "the start was made again on another port"
    );
    assert_ne!(started.port, taken_port);
    let said = std::fs::read_to_string(service_file(&fixture, id, "logs/supervisor.log")).unwrap();
    assert!(
        said.contains("the port was taken by another program"),
        "{said}"
    );
    supervisor.stop(id).unwrap();

    // Every attempt finds its port taken.
    supervisor.choose_port_with(|| Ok(taken_port));
    let id = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::PortUnavailable);

    // An engine that ends for another reason is not started a second time.
    supervisor.choose_port_with(|| {
        crash_calls.set(crash_calls.get() + 1);
        net::free_port()
    });
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[json!("--exit-while-loading"), json!("9")],
            |_| {},
        ),
    );
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::ExitedBeforeReady);
    assert_eq!(
        crash_calls.get(),
        1,
        "a crash was tried again as if it were a taken port"
    );
    drop(supervisor);
    drop(taken);
}

/// Ends the engine of an instance from outside, as a crash would: through the one request
/// the stand-in engine ends itself on.
fn crash(supervisor: &Supervisor<'_>, id: ServiceId) {
    let upstream = supervisor.upstream(id).expect("it is ready");
    let request = LoopbackRequest {
        method: LoopbackMethod::Post,
        path: fire_standin_engine::CRASH_ROUTE,
        bearer: upstream
            .secret
            .as_ref()
            .map(fire_state::SecretValue::expose),
        content_type: None,
        accept: None,
        body: b"",
    };
    let limits = LoopbackLimits {
        connect: Duration::from_secs(3),
        total: Duration::from_secs(5),
        body_bytes: 4096,
    };
    // The engine ends while answering, so there may be no answer.
    let _ = loopback::ask(upstream.port, &request, &limits);
}

/// Tends the supervisor until the instance is in `state`.
fn until(supervisor: &mut Supervisor<'_>, id: ServiceId, state: ServiceState) {
    let deadline = Instant::now() + support::SOON;
    loop {
        if supervisor.status(id).unwrap().state == state {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "never {state:?}: {:?}",
            supervisor.status(id).unwrap().state
        );
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
fn killed_while_serving_it_comes_back_and_at_its_limit_it_is_degraded() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Serve);
    // The limit of the fixture is two ends in ten minutes.
    let id = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    let first = supervisor.start(id, &NEVER).unwrap();

    // The first end: `exited`, then started again after its pause, on a port of its own.
    crash(&supervisor, id);
    until(&mut supervisor, id, ServiceState::Exited);
    let exit = supervisor.status(id).unwrap().last_exit.unwrap();
    assert_eq!((exit.by, exit.phase), (EndedBy::Itself, ExitPhase::Ready));
    assert_eq!(
        exit.code,
        Some(i64::from(fire_standin_engine::EXIT_CRASHED))
    );
    until(&mut supervisor, id, ServiceState::Ready);
    let status = supervisor.status(id).unwrap();
    assert_eq!(status.restarts, 1);
    assert!(status.port.is_some());
    assert!(supervisor.upstream(id).is_some());
    let _ = first;

    // The second end is as many as the limit allows: `degraded`, and no further process.
    crash(&supervisor, id);
    until(&mut supervisor, id, ServiceState::Degraded);
    std::thread::sleep(Duration::from_millis(500));
    supervisor.tend();
    let status = supervisor.status(id).unwrap();
    assert_eq!(status.state, ServiceState::Degraded);
    assert_eq!((status.pid, status.port), (None, None));
    assert!(supervisor.upstream(id).is_none());

    // Asked explicitly, it is started, and its count begins again.
    supervisor.start(id, &NEVER).unwrap();
    assert_eq!(supervisor.status(id).unwrap().restarts, 0);
    crash(&supervisor, id);
    until(&mut supervisor, id, ServiceState::Exited);
    until(&mut supervisor, id, ServiceState::Ready);
}

/// A-F18-24 (spec F18, D-F18-50; F10, D-F10-109): each move of an instance is one `service`
/// event with the instance, the two states and its reason, `seq` rising — and nothing of the
/// process, its port or a path.
#[test]
fn every_state_move_is_one_service_event_with_its_reason() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Serve);
    let id = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    supervisor.start(id, &NEVER).unwrap();
    crash(&supervisor, id);
    until(&mut supervisor, id, ServiceState::Exited);
    until(&mut supervisor, id, ServiceState::Ready);
    supervisor.stop(id).unwrap();

    let events = fire_telemetry::events::read(&fixture.dir, None, 1_000).unwrap();
    let moves: Vec<(Option<String>, String, String)> = events
        .iter()
        .filter(|event| event.kind == fire_types::telemetry::TelemetryEventKind::Service)
        .map(|event| {
            assert_eq!(event.data["service_id"], json!(id));
            let word = |name: &str| {
                event
                    .data
                    .get(name)
                    .and_then(Value::as_str)
                    .map(str::to_owned)
            };
            (word("from"), word("to").unwrap(), word("reason").unwrap())
        })
        .collect();
    let owned = |from: Option<&str>, to: &str, reason: &str| {
        (from.map(str::to_owned), to.to_owned(), reason.to_owned())
    };
    assert_eq!(
        moves,
        [
            owned(None, "registered", "registered"),
            owned(Some("registered"), "starting", "asked"),
            owned(Some("starting"), "ready", "ready"),
            owned(Some("ready"), "exited", "ended"),
            owned(Some("exited"), "starting", "restart"),
            owned(Some("starting"), "ready", "ready"),
            owned(Some("ready"), "stopping", "asked"),
            owned(Some("stopping"), "stopped", "stopped"),
        ]
    );
    let seqs: Vec<u64> = events.iter().filter_map(|event| event.seq).collect();
    assert!(
        seqs.windows(2).all(|pair| pair[1] == pair[0] + 1),
        "{seqs:?}"
    );
    let written = serde_json::to_string(&events).unwrap();
    for needle in ["pid", "port", "services/", "\\"] {
        assert!(!written.contains(needle), "{needle} in {written}");
    }
}

#[test]
fn inside_a_run_nothing_is_restarted() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    supervisor.start(id, &NEVER).unwrap();
    crash(&supervisor, id);
    until(&mut supervisor, id, ServiceState::Exited);
    std::thread::sleep(Duration::from_millis(500));
    supervisor.tend();
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Exited);
    assert!(!service_file(&fixture, id, "pid.json").exists());
}

#[test]
fn a_move_that_is_not_in_the_table_changes_nothing() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    supervisor.start(id, &NEVER).unwrap();
    let before = supervisor.status(id).unwrap();

    // A second start of a ready instance, and an unknown instance.
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert!(
        matches!(
            error,
            SupervisorError::Move {
                from: ServiceState::Ready,
                to: ServiceState::Starting
            }
        ),
        "{error:?}"
    );
    let after = supervisor.status(id).unwrap();
    assert_eq!(
        (after.state, after.pid, after.port),
        (before.state, before.pid, before.port)
    );
    assert!(matches!(
        supervisor.stop(ServiceId::generate()),
        Err(SupervisorError::Unknown(_))
    ));

    // A restart is a stop and a start: another process, another secret.
    let old = supervisor.upstream(id).unwrap().secret.unwrap();
    supervisor.restart(id, &NEVER).unwrap();
    let new = supervisor.upstream(id).unwrap().secret.unwrap();
    assert_ne!(old.expose(), new.expose(), "a secret is per start");
    assert_ne!(supervisor.status(id).unwrap().pid, before.pid);
}

#[test]
fn when_the_supervisor_ends_its_engines_end() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let watch = Watch::new();
    let hold = [json!("--hold"), json!(watch.address())];
    let (one, two, first, second) = {
        let mut supervisor = open(&fixture, Purpose::Serve);
        let one = register(&mut supervisor, spec(&fixture, &hold, |_| {}));
        let two = register(&mut supervisor, spec(&fixture, &hold, |_| {}));
        supervisor.start(one, &NEVER).unwrap();
        let first = watch.accept_process(process_of(&mut supervisor, one));
        supervisor.start(two, &NEVER).unwrap();
        let second = watch.accept_process(process_of(&mut supervisor, two));
        assert_eq!(supervisor.list().len(), 2);
        // Both serve while the supervisor is there: each answers a request made now.
        assert_eq!(answer_of(&supervisor, one), Some(200));
        assert_eq!(answer_of(&supervisor, two), Some(200));
        (one, two, first, second)
        // Dropped here, as when `fire` ends normally.
    };
    assert!(gone(&first, GONE), "an engine outlived the supervisor");
    assert!(gone(&second, GONE), "an engine outlived the supervisor");
    for id in [one, two] {
        assert!(!service_file(&fixture, id, "pid.json").exists());
        assert!(service_file(&fixture, id, "service.json").is_file());
    }

    // The next supervisor knows both again, as registered, with nothing to reconcile.
    let mut supervisor = open(&fixture, Purpose::Run);
    assert_eq!(supervisor.reconciled(), []);
    let states: BTreeMap<ServiceId, ServiceState> = supervisor
        .list()
        .into_iter()
        .map(|status| (status.service_id, status.state))
        .collect();
    assert_eq!(
        states,
        BTreeMap::from([
            (one, ServiceState::Registered),
            (two, ServiceState::Registered)
        ])
    );
    // And can start one of them: the record on disk is all a start needs.
    supervisor.start(one, &NEVER).unwrap();
}

#[test]
fn a_record_left_behind_is_reconciled_when_the_supervisor_opens() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let id = {
        let mut supervisor = open(&fixture, Purpose::Run);
        register(&mut supervisor, spec(&fixture, &[], |_| {}))
    };
    // A record that names this test's own process, with a creation time that is not its own:
    // an id that was given out again. The process must not be ended — it is this one.
    let stale = json!({
        "pid": std::process::id(),
        "started": { "ticks": 1, "clock": if cfg!(windows) { "windows_filetime" }
                     else if cfg!(target_os = "macos") { "unix_micros" } else { "linux_boot_ticks" } },
        "exe": format!("{}/{}", fixture.folder.as_str(), fixture.program),
        "port": 1,
        "fire_pid": 1,
        "at": Timestamp::now()
    });
    std::fs::write(
        service_file(&fixture, id, "pid.json"),
        serde_json::to_vec(&stale).unwrap(),
    )
    .unwrap();
    // The secret's file, in whatever form the definition that made it stated (D-F10-142).
    for name in ["upstream.key", "upstream.key.yaml"] {
        std::fs::write(service_file(&fixture, id, name), "left behind").unwrap();
    }
    // Keep siblings outside the exact name grammar, including a settings example.
    let siblings = [
        "upstream.keys",
        "upstream.key.yaml.example",
        "upstream.key.UPPER",
    ];
    for name in siblings {
        std::fs::write(service_file(&fixture, id, name), "its own").unwrap();
    }

    let supervisor = open(&fixture, Purpose::Run);
    let found = supervisor.reconciled();
    assert_eq!(found.len(), 1);
    assert_eq!(
        (found[0].service_id, found[0].pid),
        (id, std::process::id())
    );
    assert_eq!(found[0].found, Found::AnotherCreationTime);
    assert!(
        !service_file(&fixture, id, "pid.json").exists(),
        "a stale record is removed"
    );
    for name in ["upstream.key", "upstream.key.yaml"] {
        assert!(!service_file(&fixture, id, name).exists(), "{name}");
    }
    for name in siblings {
        assert_eq!(
            std::fs::read_to_string(service_file(&fixture, id, name)).unwrap(),
            "its own"
        );
    }
    let said = std::fs::read_to_string(service_file(&fixture, id, "logs/supervisor.log")).unwrap();
    assert!(said.contains("was left behind"), "{said}");
}

#[test]
fn an_engines_log_is_redacted_and_rotates() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let line = format!(
        "reading {}{}models with Authorization: Bearer abcdefghijklmnopqrstuvwxyz012345",
        support::HOME,
        std::path::MAIN_SEPARATOR
    );
    let mut small = limits();
    small.log_rotate_bytes = 2048;
    small.log_files = 3;
    let mut supervisor =
        Supervisor::open(&fixture.dir, &fixture.lock, &Release, Purpose::Run, small);
    // A thousand lines of sixty-three bytes: thirty times the size of one file.
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[
                json!("--print"),
                json!(line),
                json!("--flood"),
                json!("1000"),
            ],
            |_| {},
        ),
    );
    supervisor.start(id, &NEVER).unwrap();
    supervisor.stop(id).unwrap();

    let logs = fixture.path(&format!("services/{id}/logs"));
    let mut names: Vec<String> = std::fs::read_dir(&logs)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.starts_with("engine.log"))
        .collect();
    names.sort();
    assert_eq!(
        names,
        ["engine.log", "engine.log.1", "engine.log.2"],
        "three files are kept"
    );
    let mut all = String::new();
    for name in &names {
        let text = std::fs::read_to_string(logs.join(name)).unwrap();
        assert!(text.len() <= 2048, "{name} is {} bytes", text.len());
        all.push_str(&text);
    }
    // The newest lines are the ones kept, and none of them carries what was redacted.
    assert!(
        all.contains("standin line 00000999 "),
        "the last line is gone"
    );
    assert!(
        !all.contains("standin line 00000000 "),
        "the oldest line was kept"
    );
    assert!(!all.contains("someone") && !all.contains("abcdefghijklmnop"));
    let _ = RelPath::new("services").unwrap();
}

/// The check that an engine listens on the loopback address only needs an engine that does
/// not — which means a process listening on every address. On this project's shared Windows
/// machine that raises a firewall prompt, so the test runs on Linux only, which is where the
/// pipeline's runner is. Where the machine has no address but the loopback one there is
/// nothing to try, and the test says so and passes.
#[cfg(target_os = "linux")]
#[test]
fn bound_to_every_address_is_ended() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let watch = Watch::new();
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[json!("--bind-all"), json!("--hold"), json!(watch.address())],
            |_| {},
        ),
    );
    if net::own_address().is_none() {
        eprintln!("this machine has no address but the loopback one: NOT_LOOPBACK is not shown");
        let started = supervisor.start(id, &NEVER).unwrap();
        assert!(!started.loopback_checked);
        return;
    }
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::NotLoopback);
    assert!(gone(&watch.accept_any(), GONE), "the process was not ended");
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Exited);
}

/// The engine of `id` was not ended by its start: the process the supervisor reports answers a
/// request made after the start came back, and it ends when the supervisor stops it. Both are
/// things that happen; neither is a length of time in which nothing did.
///
/// The process is found on the watched address by the id the supervisor reports, not as the
/// first to connect: a start is made again on another port when the first was taken in between
/// (`port_attempts`), and that first attempt's engine connected too before it ended.
fn serves_until_it_is_stopped(supervisor: &mut Supervisor<'_>, id: ServiceId, watch: &Watch) {
    let engine = watch.accept_process(process_of(supervisor, id));
    assert_eq!(answer_of(supervisor, id), Some(200));
    supervisor.stop(id).unwrap();
    assert!(gone(&engine, GONE), "the engine outlived its stop");
}

/// Everywhere: an engine bound to the loopback address passes the check, and the start says
/// whether the check could be made at all.
#[test]
fn bound_to_the_loopback_address_passes_and_says_whether_it_was_checked() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let watch = Watch::new();
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(
        &mut supervisor,
        spec(&fixture, &[json!("--hold"), json!(watch.address())], |_| {}),
    );
    let started = supervisor.start(id, &NEVER).unwrap();
    assert_eq!(started.loopback_checked, net::own_address().is_some());
    serves_until_it_is_stopped(&mut supervisor, id, &watch);
}

/// The same when the start was made twice — the first port taken by another program by the
/// time the engine bound it, which a machine under load does to a test now and then: two
/// engines connected to the watched address, the first of them ended, and the one that passed
/// the check is the one the supervisor reports.
#[test]
fn bound_to_the_loopback_address_passes_when_the_start_was_made_again_on_another_port() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let watch = Watch::new();
    let taken = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let taken_port = taken.local_addr().unwrap().port();
    let calls = Cell::new(0_u32);
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.choose_port_with(|| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            Ok(taken_port)
        } else {
            net::free_port()
        }
    });
    let id = register(
        &mut supervisor,
        spec(&fixture, &[json!("--hold"), json!(watch.address())], |_| {}),
    );
    let started = supervisor.start(id, &NEVER).unwrap();
    assert_eq!(started.port_attempts, 2);
    assert_eq!(started.loopback_checked, net::own_address().is_some());
    serves_until_it_is_stopped(&mut supervisor, id, &watch);
    drop(supervisor);
    drop(taken);
}

/// A port free on the loopback address that a program which is not the engine holds on `other`:
/// what a crowded machine can hold. `None` where `other` cannot be bound (macOS has no second
/// loopback address unless one is made).
fn held_beyond_loopback(other: Ipv4Addr) -> Option<(TcpListener, u16)> {
    for _ in 0..32 {
        let unrelated = TcpListener::bind((other, 0)).ok()?;
        let port = unrelated.local_addr().unwrap().port();
        if TcpListener::bind((Ipv4Addr::LOCALHOST, port)).is_ok() {
            return Some((unrelated, port));
        }
    }
    None
}

/// D-F10-110: the engine is never given a port number that another program already answers on
/// the machine's other address. Its start would succeed and the check of D-F10-16 then read that
/// program as the engine listening beyond the loopback address: `NOT_LOOPBACK` for an engine
/// bound as it should be (seen on a CI pod, whose runner keeps a server on the pod's address).
fn a_port_answered_beyond_loopback_by_another_program_is_passed_over(
    other: Ipv4Addr,
    (_unrelated, held): (TcpListener, u16),
) {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let watch = Watch::new();
    let calls = Cell::new(0_u32);
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.other_address_with(move || Some(other));
    supervisor.choose_port_with(|| {
        calls.set(calls.get() + 1);
        if calls.get() == 1 {
            Ok(held)
        } else {
            net::free_port()
        }
    });
    let id = register(
        &mut supervisor,
        spec(&fixture, &[json!("--hold"), json!(watch.address())], |_| {}),
    );
    let started = supervisor
        .start(id, &NEVER)
        .unwrap_or_else(|error| panic!("the start failed: {error:?}"));
    assert_ne!(started.port, held, "the number another program answers on");
    assert!(started.loopback_checked);
    let said = std::fs::read_to_string(service_file(&fixture, id, "logs/supervisor.log")).unwrap();
    assert!(
        said.contains(&format!(
            "port {held} is answered on the machine's other address"
        )),
        "{said}"
    );
    // The check still ends an engine that does listen there: `bound_to_every_address_is_ended`.
    supervisor.stop(id).unwrap();
}

/// Everywhere: a second loopback address stands in for the machine's other one.
#[test]
fn a_port_another_program_answers_on_a_second_address_is_not_given_to_the_engine() {
    let other = Ipv4Addr::new(127, 0, 0, 2);
    let Some(held) = held_beyond_loopback(other) else {
        eprintln!(
            "{other} cannot be bound here (macOS has no second loopback address): nothing to try"
        );
        return;
    };
    a_port_answered_beyond_loopback_by_another_program_is_passed_over(other, held);
}

/// On Linux, where a listener on the machine's own address raises no prompt: that address, as
/// the CI pod had it.
#[cfg(target_os = "linux")]
#[test]
fn a_port_another_program_answers_on_the_machines_own_address_is_not_given_to_the_engine() {
    let Some(own) = net::own_address() else {
        eprintln!("this machine has no address but the loopback one: there is nothing to try");
        return;
    };
    let Some(held) = held_beyond_loopback(own) else {
        eprintln!("the machine's own address cannot be bound here: nothing to try");
        return;
    };
    a_port_answered_beyond_loopback_by_another_program_is_passed_over(own, held);
}

#[test]
fn an_unstated_restart_limit_means_no_restart() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Serve);
    // `on-failure` with no limit: a release that predates the requirement. An unstated limit
    // is not "unlimited".
    let id = register(
        &mut supervisor,
        spec(&fixture, &[], |document| {
            document["restart"] = json!({ "policy": "on-failure" });
        }),
    );
    supervisor.start(id, &NEVER).unwrap();
    crash(&supervisor, id);
    until(&mut supervisor, id, ServiceState::Exited);
    std::thread::sleep(Duration::from_millis(500));
    supervisor.tend();
    let status = supervisor.status(id).unwrap();
    assert_eq!((status.state, status.restarts), (ServiceState::Exited, 0));
}

#[test]
fn service_json_is_written_once() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    let record = service_file(&fixture, id, "service.json");
    let written = std::fs::read(&record).unwrap();
    // The record is the spec with the instance's id, the run, the release and the time
    // beside it, as one flat document; and it holds neither the port nor the secret.
    let document: Value = serde_json::from_slice(&written).unwrap();
    assert_eq!(document["service_id"], json!(id.to_string()));
    assert_eq!(document["kb_release"], json!(7));
    assert_eq!(document["exec"]["args"][1], json!({ "late": "{port}" }));
    assert_eq!(
        document["exec"]["env"][KEY_ENV],
        json!({ "late": "{upstream_key}" })
    );
    assert_eq!(supervisor.record(id).unwrap().service_id, id);

    supervisor.start(id, &NEVER).unwrap();
    supervisor.restart(id, &NEVER).unwrap();
    supervisor.stop(id).unwrap();
    assert_eq!(
        std::fs::read(&record).unwrap(),
        written,
        "the record was rewritten"
    );

    // The same definition registered again is another instance, with a record of its own.
    let other = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    assert_ne!(other, id);
    assert_eq!(std::fs::read(&record).unwrap(), written);
}

/// What an engine holds beyond its weights is what `private_bytes` is for: a process told
/// to hold a known amount shows at least that much, with the counter it was read from.
#[cfg(any(windows, target_os = "linux"))]
#[test]
fn holding_a_known_amount_shows_in_private_bytes() {
    const HELD: u64 = 64 << 20;

    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);
    let plain = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    let holding = register(
        &mut supervisor,
        spec(
            &fixture,
            &[json!("--memory"), json!(HELD.to_string())],
            |_| {},
        ),
    );
    supervisor.start(plain, &NEVER).unwrap();
    let started = supervisor.start(holding, &NEVER).unwrap();

    let small = supervisor.sample(plain).unwrap().private_bytes.unwrap();
    let sample = supervisor.sample(holding).unwrap();
    let large = sample
        .private_bytes
        .expect("the system states private memory");
    assert!(large >= small + HELD * 9 / 10, "{large} against {small}");
    assert!(sample.resident_bytes.unwrap() >= HELD * 9 / 10);
    assert!(sample.resident_peak_bytes.unwrap() >= sample.resident_bytes.unwrap() * 9 / 10);
    assert!(sample.source.private_bytes.is_some());
    assert_eq!(sample.unsourced(), Vec::<&str>::new());
    // The report of the start saw it too.
    assert!(started.load.process.private_bytes.unwrap() >= HELD * 9 / 10);

    // A window over the machine, naming the instance: its figures are there, and the share
    // that is not the engine's is never above the whole.
    let mark = supervisor.load_begin(Some(holding));
    std::thread::sleep(Duration::from_millis(600));
    let load = supervisor.load_end(&mark, Some(holding));
    assert!(load.window_ms >= 600);
    let busy = load.cpu_busy_percent.expect("the machine's processor time");
    let other = load.cpu_other_percent.expect("the instance was named");
    assert!((0.0..=busy).contains(&other), "{other} of {busy}");
}

// ── an id before its instance (AR-F10-5) ─────────────────────────────────────

#[test]
fn an_id_exists_before_its_instance_and_undoing_what_never_happened_changes_nothing() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);

    // A reserved id is an id and nothing else.
    let id = supervisor.reserve();
    assert!(supervisor.status(id).is_none());
    assert!(!fixture.path(&format!("services/{id}")).exists());
    // The inverse of a registration that never happened succeeds and changes nothing.
    supervisor.unregister(id).unwrap();
    assert!(!fixture.path(&format!("services/{id}")).exists());

    // The id is then the instance's, and the record on disk carries it.
    supervisor
        .register_as(id, spec(&fixture, &[], |_| {}), RunId::generate(), 7)
        .unwrap();
    assert_eq!(
        supervisor.status(id).unwrap().state,
        ServiceState::Registered
    );
    let record: Value =
        serde_json::from_slice(&std::fs::read(service_file(&fixture, id, "service.json")).unwrap())
            .unwrap();
    assert_eq!(record["service_id"], id.to_string());

    // An id that has an instance is not given a second one, and the first is untouched.
    let again = supervisor.register_as(id, spec(&fixture, &[], |_| {}), RunId::generate(), 8);
    assert!(
        matches!(again, Err(SupervisorError::NotRegistrable(_))),
        "{again:?}"
    );
    assert_eq!(supervisor.record(id).unwrap().kb_release, 7);

    // `register` still makes the id itself.
    let other = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    assert_ne!(other, id);

    // Undone, the instance and its folder are gone; undone twice is the same as once.
    supervisor.unregister(id).unwrap();
    assert!(supervisor.status(id).is_none());
    assert!(!fixture.path(&format!("services/{id}")).exists());
    supervisor.unregister(id).unwrap();
    assert!(supervisor.status(other).is_some());
}

/// A tuning (spec F10, D-F10-61): a trial starts the instance once from another configuration
/// of itself, and its record stays what it was; the configuration kept replaces the record,
/// and the next start is from it. A configuration of another model is refused, and changes
/// nothing.
#[test]
fn a_trial_starts_another_configuration_once_and_a_kept_one_replaces_the_record() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let report = fixture.path("report");
    let reported = |document: &mut Value| {
        document["exec"]["env"][REPORT_ENV] = json!(report.to_string_lossy());
    };
    let with = |context: &str| spec(&fixture, &[json!("--context"), json!(context)], reported);
    let given = || read_report(&report).unwrap().arguments;
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(&mut supervisor, with("1024"));
    let registered = std::fs::read(service_file(&fixture, id, "service.json")).unwrap();
    supervisor.start(id, &NEVER).unwrap();
    assert!(given().contains(&"1024".to_owned()));

    // A trial: started from the other configuration, its proof made; the record unchanged.
    let trial = supervisor.restart_as(id, &with("2048"), &NEVER).unwrap();
    assert!(trial.proven);
    assert!(given().contains(&"2048".to_owned()), "{:?}", given());
    assert_eq!(
        std::fs::read(service_file(&fixture, id, "service.json")).unwrap(),
        registered
    );
    // Started again, it is the record's configuration once more.
    supervisor.restart(id, &NEVER).unwrap();
    assert!(given().contains(&"1024".to_owned()));

    // Another model is not a configuration of this instance: refused, and nothing changes.
    let other = spec(&fixture, &[], |document| {
        document["model"] = json!("model.other");
    });
    assert!(matches!(
        supervisor.restart_as(id, &other, &NEVER),
        Err(SupervisorError::NotRegistrable(_))
    ));
    assert!(matches!(
        supervisor.retune(id, other),
        Err(SupervisorError::NotRegistrable(_))
    ));
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Ready);

    // The configuration kept replaces the record: the process is stopped, the file is the
    // new one, and the next start is from it.
    supervisor.retune(id, with("4096")).unwrap();
    assert_eq!(supervisor.upstream(id).map(|upstream| upstream.port), None);
    let record: Value =
        serde_json::from_slice(&std::fs::read(service_file(&fixture, id, "service.json")).unwrap())
            .unwrap();
    assert!(record["exec"]["args"].to_string().contains("4096"));
    assert_eq!(record["service_id"], id.to_string());
    supervisor.start(id, &NEVER).unwrap();
    assert!(given().contains(&"4096".to_owned()));
    // A supervisor opened afresh reads the record as it was replaced.
    supervisor.shutdown();
    drop(supervisor);
    let reopened = open(&fixture, Purpose::Run);
    assert!(
        serde_json::to_string(&reopened.record(id).unwrap().spec)
            .unwrap()
            .contains("4096")
    );
}

// ── the plan's device, mapped at the start (D-F10-63, A-F10-23) ─────────────

/// What a recording reader is asked, and what it answers.
struct Listing {
    answer: Result<Vec<Option<String>>, String>,
    asked: std::rc::Rc<Cell<u32>>,
}

impl fire_engines::DeviceReader for Listing {
    fn list(
        &self,
        _identifier: fire_types::service::DeviceIdentifier,
    ) -> Result<Vec<Option<String>>, String> {
        self.asked.set(self.asked.get() + 1);
        self.answer.clone()
    }
}

fn with_device(identifier: &str, key: &str) -> impl FnOnce(&mut Value) {
    let (identifier, key) = (identifier.to_owned(), key.to_owned());
    move |document: &mut Value| {
        document["device"] = json!({
            "device": "gpu:pci:0000:41:00.0", "backend": "cuda13",
            "identifier": identifier, "key": key, "env": "SELECTED_DEVICE"
        });
    }
}

#[test]
fn a_start_hands_the_plans_device_as_the_machine_lists_it_now() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let report = fixture.path("report");
    let asked = std::rc::Rc::new(Cell::new(0));

    // A UUID is handed as it is, after the reader found it.
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.read_devices_with(Listing {
        answer: Ok(vec![
            Some("GPU-other".to_owned()),
            Some("gpu-THE-CARD".to_owned()),
        ]),
        asked: asked.clone(),
    });
    let reporting = |identifier: &str, key: &str| {
        spec(&fixture, &[], |document| {
            document["exec"]["env"][REPORT_ENV] = json!(report.to_string_lossy());
            with_device(identifier, key)(document);
        })
    };
    let id = register(&mut supervisor, reporting("uuid", "GPU-the-card"));
    supervisor.start(id, &NEVER).unwrap();
    let given = read_report(&report).unwrap();
    assert_eq!(given.environment["SELECTED_DEVICE"], "GPU-the-card");
    assert!(!given.environment.contains_key("VK_LOADER_LAYERS_DISABLE"));
    assert_eq!(asked.get(), 1);
    supervisor.stop(id).unwrap();
    drop(supervisor);

    // A Vulkan position is the device's place in the list read now, with the loader variable.
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.read_devices_with(Listing {
        answer: Ok(vec![None, Some("aaaa".to_owned()), Some("bbbb".to_owned())]),
        asked: asked.clone(),
    });
    let id = register(&mut supervisor, reporting("vulkan_index", "BBBB"));
    supervisor.start(id, &NEVER).unwrap();
    let given = read_report(&report).unwrap();
    assert_eq!(given.environment["SELECTED_DEVICE"], "2");
    assert_eq!(given.environment["VK_LOADER_LAYERS_DISABLE"], "~implicit~");
    supervisor.stop(id).unwrap();
}

#[test]
fn a_device_the_machine_does_not_list_now_creates_no_process() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let report = fixture.path("report");
    for answer in [
        Ok(vec![Some("GPU-other".to_owned())]),
        Ok(Vec::new()),
        Err("the library could not be opened".to_owned()),
    ] {
        let mut supervisor = open(&fixture, Purpose::Run);
        supervisor.read_devices_with(Listing {
            answer: answer.clone(),
            asked: std::rc::Rc::new(Cell::new(0)),
        });
        let id = register(
            &mut supervisor,
            spec(&fixture, &[], |document| {
                document["exec"]["env"][REPORT_ENV] = json!(report.to_string_lossy());
                with_device("uuid", "GPU-the-card")(document);
            }),
        );
        let error = supervisor.start(id, &NEVER).unwrap_err();
        assert_eq!(
            start_error(&error),
            StartError::DeviceNotFound,
            "{answer:?}"
        );
        assert!(!report.exists(), "no process was created");
        assert_eq!(supervisor.status(id).unwrap().pid, None);
    }

    // A record that names no device starts as before, and the reader is never asked.
    let asked = std::rc::Rc::new(Cell::new(0));
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.read_devices_with(Listing {
        answer: Err("never read".to_owned()),
        asked: asked.clone(),
    });
    let id = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    supervisor.start(id, &NEVER).unwrap();
    assert_eq!(asked.get(), 0);
    supervisor.stop(id).unwrap();

    // The selector's name is never a reserved one, nor one the definition states too.
    for name in ["PATH", "STANDIN_KEY"] {
        let error = supervisor
            .register(
                spec(&fixture, &[], |document| {
                    with_device("uuid", "GPU-the-card")(document);
                    document["device"]["env"] = json!(name);
                }),
                RunId::generate(),
                7,
            )
            .expect_err("it is not registered");
        assert_eq!(start_error(&error), StartError::EnvReserved, "{name}");
    }
}

/// A recording reader that also reads the list's bus addresses (D-F10-85).
struct Addressed {
    ids: Vec<Option<String>>,
    addresses: Result<Vec<Option<String>>, String>,
    asked: std::rc::Rc<Cell<u32>>,
}

impl fire_engines::DeviceReader for Addressed {
    fn list(
        &self,
        _identifier: fire_types::service::DeviceIdentifier,
    ) -> Result<Vec<Option<String>>, String> {
        Ok(self.ids.clone())
    }

    fn bus_addresses(
        &self,
        _identifier: fire_types::service::DeviceIdentifier,
    ) -> Result<Vec<Option<String>>, String> {
        self.asked.set(self.asked.get() + 1);
        self.addresses.clone()
    }
}

/// A record whose card was named by its bus address, the plan made before the Vulkan loader.
fn by_address(identifier: &str, address: &str) -> impl FnOnce(&mut Value) {
    let (identifier, address) = (identifier.to_owned(), address.to_owned());
    move |document: &mut Value| {
        document["device"] = json!({
            "device": "gpu:pci:0000:41:00.0", "backend": "vulkan",
            "identifier": identifier, "key": address, "key_kind": "bus_address",
            "env": "SELECTED_DEVICE"
        });
    }
}

#[test]
fn a_card_named_by_its_bus_address_is_found_there_in_the_loaders_list() {
    // A-F10-38.
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let report = fixture.path("report");
    let reporting = |change: Box<dyn FnOnce(&mut Value)>| {
        spec(&fixture, &[], |document| {
            document["exec"]["env"][REPORT_ENV] = json!(report.to_string_lossy());
            change(document);
        })
    };

    // The position of the device at that address, in another letter case and with the long
    // form of the domain too, with the loader variable.
    let asked = std::rc::Rc::new(Cell::new(0));
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.read_devices_with(Addressed {
        ids: vec![Some("aaaa".to_owned()), Some("bbbb".to_owned()), None],
        addresses: Ok(vec![
            Some("0000:c1:00.0".to_owned()),
            None,
            Some("00000000:41:00.0".to_owned()),
        ]),
        asked: asked.clone(),
    });
    let id = register(
        &mut supervisor,
        reporting(Box::new(by_address("vulkan_index", "0000:41:00.0"))),
    );
    supervisor.start(id, &NEVER).unwrap();
    let given = read_report(&report).unwrap();
    assert_eq!(given.environment["SELECTED_DEVICE"], "2");
    assert_eq!(given.environment["VK_LOADER_LAYERS_DISABLE"], "~implicit~");
    assert_eq!(asked.get(), 1);
    supervisor.stop(id).unwrap();
    drop(supervisor);
    std::fs::remove_file(&report).unwrap();

    // No device at that address, one that reports none, a list that cannot be read, a reader
    // that does not read addresses, a selector that takes a UUID: no process.
    let cases: Vec<(Box<dyn fire_engines::DeviceReader>, &str)> = vec![
        (
            Box::new(Addressed {
                ids: vec![Some("aaaa".to_owned())],
                addresses: Ok(vec![Some("0000:c1:00.0".to_owned())]),
                asked: asked.clone(),
            }),
            "vulkan_index",
        ),
        (
            Box::new(Addressed {
                ids: vec![Some("aaaa".to_owned())],
                addresses: Ok(vec![None]),
                asked: asked.clone(),
            }),
            "vulkan_index",
        ),
        (
            Box::new(Addressed {
                ids: Vec::new(),
                addresses: Err("the Vulkan loader is not installed".to_owned()),
                asked: asked.clone(),
            }),
            "vulkan_index",
        ),
        (
            Box::new(Listing {
                answer: Ok(vec![Some("0000:41:00.0".to_owned())]),
                asked: asked.clone(),
            }),
            "vulkan_index",
        ),
        (
            Box::new(Addressed {
                ids: vec![Some("GPU-the-card".to_owned())],
                addresses: Ok(vec![Some("0000:41:00.0".to_owned())]),
                asked: asked.clone(),
            }),
            "uuid",
        ),
    ];
    for (reader, identifier) in cases {
        let mut supervisor = open(&fixture, Purpose::Run);
        supervisor.read_devices_with(BoxedReader(reader));
        let id = register(
            &mut supervisor,
            reporting(Box::new(by_address(identifier, "0000:41:00.0"))),
        );
        let error = supervisor.start(id, &NEVER).unwrap_err();
        assert_eq!(start_error(&error), StartError::DeviceNotFound);
        assert!(!report.exists(), "no process was created");
        assert_eq!(supervisor.status(id).unwrap().pid, None);
    }
}

/// A boxed reader handed on as one.
struct BoxedReader(Box<dyn fire_engines::DeviceReader>);

impl fire_engines::DeviceReader for BoxedReader {
    fn list(
        &self,
        identifier: fire_types::service::DeviceIdentifier,
    ) -> Result<Vec<Option<String>>, String> {
        self.0.list(identifier)
    }

    fn bus_addresses(
        &self,
        identifier: fire_types::service::DeviceIdentifier,
    ) -> Result<Vec<Option<String>>, String> {
        self.0.bus_addresses(identifier)
    }
}

/// A-F10-31 and, on Linux, the engine's half of A-F10-27: an engine whose definition states no
/// network is asked to stay off it; what was applied is in `pid.json` and the status, and the
/// engine still serves its start on the loopback address.
#[test]
fn an_engine_is_kept_off_the_network_and_the_record_says_how() {
    use fire_engines::confine::NETWORK_ABI;
    use fire_standin_engine::{CONNECTED, NOT_CONNECTED};
    use fire_types::confine::{ConfineNote, Sandbox};
    use fire_types::service::PidRecord;

    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    let out = listener.local_addr().unwrap().to_string();
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[json!("--connect"), json!("out"), json!(out)],
            |_| {},
        ),
    );
    supervisor.start(id, &NEVER).unwrap();

    let status = supervisor.status(id).unwrap();
    let confinement = status.confinement.clone().expect("a running process says");
    let recorded: PidRecord =
        serde_json::from_slice(&std::fs::read(service_file(&fixture, id, "pid.json")).unwrap())
            .unwrap();
    assert_eq!(recorded.confinement.as_ref(), Some(&confinement));
    assert_eq!(
        confinement.writes,
        Sandbox::None,
        "an engine's writes are not asked"
    );
    assert!(confinement.notes.contains(&ConfineNote::NotAsked));
    assert!(confinement.notes.contains(&ConfineNote::NetworkNotStated));

    let log = std::fs::read_to_string(service_file(&fixture, id, "logs/engine.log")).unwrap();
    let kept_off = if cfg!(target_os = "linux") {
        let abi = confinement.landlock_abi.expect("Linux reads the version");
        abi >= NETWORK_ABI
    } else {
        false
    };
    if kept_off {
        assert_eq!(confinement.network, Sandbox::Landlock);
        assert!(confinement.notes.contains(&ConfineNote::TcpOnly));
        assert!(log.contains(&format!("{NOT_CONNECTED}out")), "{log}");
    } else {
        // Windows reads no rule yet, and a kernel without network rules says so: either way
        // the engine reached the test, and nothing claims otherwise.
        assert_eq!(confinement.network, Sandbox::None);
        assert!(log.contains(&format!("{CONNECTED}out")), "{log}");
    }
    let supervisor_log =
        std::fs::read_to_string(service_file(&fixture, id, "logs/supervisor.log")).unwrap();
    assert!(
        supervisor_log.contains("confinement: network: "),
        "{supervisor_log}"
    );

    supervisor.stop(id).unwrap();
    assert_eq!(supervisor.status(id).unwrap().confinement, None);
}

/// A-F10-30, the supervisor's half (Windows): an engine whose definition states `network:
/// none` is kept off the network by a rule of Fire's, read at its start through the reader —
/// a recording one here, so the machine's firewall is never read by a test. What the reader
/// says is what the status and `pid.json` say.
#[cfg(windows)]
#[test]
fn on_windows_the_firewall_rule_is_read_at_each_start_and_said() {
    use fire_engines::FirewallReader;
    use fire_types::confine::{ConfineNote, Sandbox};

    struct Rules(Result<Option<String>, String>);

    impl FirewallReader for Rules {
        fn rule(&self, _name: &str) -> Result<Option<String>, String> {
            self.0.clone()
        }
    }

    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let program = fixture
        .path(&format!("{}/{}", fixture.folder.as_str(), fixture.program))
        .to_string_lossy()
        .into_owned();
    for (answer, network, note) in [
        (Ok(Some(program.clone())), Sandbox::Firewall, None),
        (
            Ok(None),
            Sandbox::None,
            Some(ConfineNote::FirewallRuleAbsent),
        ),
        (
            Ok(Some(r"C:\elsewhere\other.exe".to_owned())),
            Sandbox::None,
            Some(ConfineNote::FirewallRuleAbsent),
        ),
        (
            Err("the firewall would not say".to_owned()),
            Sandbox::None,
            Some(ConfineNote::FirewallUnknown),
        ),
    ] {
        let mut supervisor = open(&fixture, Purpose::Run);
        supervisor.read_firewall_with(Rules(answer));
        let id = register(
            &mut supervisor,
            spec(&fixture, &[], |document| {
                document["network"] = json!("none");
            }),
        );
        supervisor.start(id, &NEVER).unwrap();
        let confinement = supervisor.status(id).unwrap().confinement.unwrap();
        assert_eq!(confinement.network, network, "{confinement:?}");
        for code in [
            ConfineNote::FirewallRuleAbsent,
            ConfineNote::FirewallUnknown,
        ] {
            assert_eq!(confinement.notes.contains(&code), note == Some(code));
        }
        let recorded: fire_types::service::PidRecord =
            serde_json::from_slice(&std::fs::read(service_file(&fixture, id, "pid.json")).unwrap())
                .unwrap();
        assert_eq!(recorded.confinement, Some(confinement));
        supervisor.stop(id).unwrap();
    }
}

// ── several engines (spec F10, §11; A-F10-32 … A-F10-34, A-F10-40) ───────────

/// The cards' free memory, as the test says it is: a recording fake of the probe's reading.
struct CardsFree(Option<BTreeMap<String, u64>>);

impl DeviceMemoryReader for CardsFree {
    fn free(&self) -> Result<BTreeMap<String, u64>, String> {
        self.0
            .clone()
            .ok_or_else(|| "the test's cards say nothing".to_owned())
    }
}

/// What each card lists, as the test scripts it: each reading takes the next answer, and the
/// last answer stands once the script is spent. `{pid}` in an answer is the process being
/// released, which the test learns only once it runs.
struct CardsList {
    script: RefCell<VecDeque<Option<Vec<u32>>>>,
    pid: Rc<Cell<u32>>,
    reads: Rc<Cell<u32>>,
}

/// The process being released, in a scripted answer.
const RELEASED: u32 = u32::MAX;

impl CardsList {
    fn new(script: &[Option<&[u32]>]) -> (Self, Rc<Cell<u32>>, Rc<Cell<u32>>) {
        let pid = Rc::new(Cell::new(0));
        let reads = Rc::new(Cell::new(0));
        let list = Self {
            script: RefCell::new(
                script
                    .iter()
                    .map(|answer| answer.map(<[u32]>::to_vec))
                    .collect(),
            ),
            pid: Rc::clone(&pid),
            reads: Rc::clone(&reads),
        };
        (list, pid, reads)
    }
}

impl CardProcesses for CardsList {
    fn listed(&self, _device: &str) -> Option<Vec<u32>> {
        self.reads.set(self.reads.get() + 1);
        let mut script = self.script.borrow_mut();
        let answer = if script.len() > 1 {
            script.pop_front().flatten()
        } else {
            script.front().cloned().flatten()
        };
        answer.map(|pids| {
            pids.into_iter()
                .map(|pid| if pid == RELEASED { self.pid.get() } else { pid })
                .collect()
        })
    }
}

const CARD: &str = "gpu:pci:0000:01:00.0";

fn claiming(parts: Value) -> impl FnOnce(&mut Value) {
    move |document: &mut Value| document["claim"] = parts
}

/// A-F10-32: a claim on a card is checked against that card's free memory before a process
/// exists; a card the reader cannot read is unknown and the start goes on; unified memory is
/// main memory.
#[test]
fn a_claim_on_a_card_above_its_free_memory_is_refused_before_a_process() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.read_card_memory_with(CardsFree(Some(BTreeMap::from([(CARD.to_owned(), 1000)]))));
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[],
            claiming(json!([
                { "device": "ram", "pool": "ram", "bytes": 1 },
                { "device": CARD, "pool": "vram", "bytes": 600 },
                { "device": CARD, "pool": "vram", "bytes": 401 }
            ])),
        ),
    );
    let error = supervisor.start(id, &NEVER).unwrap_err();
    let failure = error.start_failure().unwrap();
    assert_eq!(failure.code, StartError::MemoryNotAvailable);
    assert_eq!(failure.device.as_deref(), Some(CARD));
    // Both parts on the card are counted together.
    assert_eq!(
        (failure.claimed_bytes, failure.available_bytes),
        (Some(1001), Some(1000))
    );
    assert!(
        !service_file(&fixture, id, "logs/engine.log").exists(),
        "a process was created"
    );

    // Exactly what the card has free fits, and the report says what was read.
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[],
            claiming(json!([{ "device": CARD, "pool": "vram", "bytes": 1000 }])),
        ),
    );
    let started = supervisor.start(id, &NEVER).unwrap();
    assert_eq!(started.load.cards_before.len(), 1);
    assert_eq!(started.load.cards_before[0].device, CARD);
    assert_eq!(started.load.cards_before[0].free_bytes, Some(1000));
    supervisor.stop(id).unwrap();
}

#[test]
fn an_unreadable_card_proceeds_and_says_so() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);
    // A reader that gives nothing, and a card the reader does not list: both unknown.
    supervisor.read_card_memory_with(CardsFree(None));
    let huge = claiming(json!([{ "device": CARD, "pool": "vram", "bytes": u64::MAX / 2 }]));
    let id = register(&mut supervisor, spec(&fixture, &[], huge));
    let started = supervisor.start(id, &NEVER).unwrap();
    assert_eq!(started.load.cards_before[0].free_bytes, None);
    supervisor.stop(id).unwrap();
    let log = std::fs::read_to_string(service_file(&fixture, id, "logs/supervisor.log")).unwrap();
    assert!(log.contains("is unknown: the start goes on"), "{log}");

    supervisor.read_card_memory_with(CardsFree(Some(BTreeMap::from([(
        "gpu:pci:0000:02:00.0".to_owned(),
        1,
    )]))));
    let huge = claiming(json!([{ "device": CARD, "pool": "vram", "bytes": u64::MAX / 2 }]));
    let id = register(&mut supervisor, spec(&fixture, &[], huge));
    supervisor.start(id, &NEVER).unwrap();
    supervisor.stop(id).unwrap();
}

#[test]
fn a_unified_claim_is_compared_with_main_memory() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.read_memory_with(|| SystemMemory {
        total_bytes: Some(4000),
        available_bytes: Some(1000),
    });
    // A card reader that would pass anything: unified memory is not asked of it.
    supervisor.read_card_memory_with(CardsFree(Some(BTreeMap::from([(
        "ram".to_owned(),
        u64::MAX,
    )]))));
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[],
            claiming(json!([{ "device": "ram", "pool": "unified", "bytes": 1001 }])),
        ),
    );
    let failure = supervisor.start(id, &NEVER).unwrap_err();
    let failure = failure.start_failure().unwrap();
    assert_eq!(failure.code, StartError::MemoryNotAvailable);
    // Main memory's refusal names no device, as every start before M6 did.
    assert_eq!(failure.device, None);
    assert_eq!(
        (failure.claimed_bytes, failure.available_bytes),
        (Some(1001), Some(1000))
    );
}

/// A-F10-59 (D-F10-141): a claim on shared memory that states what has to stay available is
/// refused a byte below that floor and started at it; the floor is worked out from what is
/// available at that moment, and the refusal says what to free.
#[test]
fn a_claim_with_a_floor_starts_at_it_and_is_refused_below_it() {
    const MIB: u64 = 1 << 20;
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let available = std::cell::Cell::new(1000 * MIB);
    let mut supervisor = open(&fixture, Purpose::Serve);
    supervisor.read_memory_with(|| SystemMemory {
        total_bytes: Some(4000 * MIB),
        available_bytes: Some(available.get()),
    });
    // The larger of 80 MiB and 15 per cent of what is available.
    let shared = |bytes: u64| {
        claiming(json!([{
            "device": CARD, "pool": "unified", "bytes": bytes,
            "floor": { "bytes": 80 * MIB, "share_per_10000": 1500 }
        }]))
    };

    // Of 1000 MiB, 150 stay: 850 can be taken and not a byte more.
    let above = register(&mut supervisor, spec(&fixture, &[], shared(850 * MIB + 1)));
    let error = supervisor.start(above, &NEVER).unwrap_err();
    let failure = error.start_failure().unwrap();
    assert_eq!(failure.code, StartError::MemoryNotAvailable);
    assert_eq!(failure.device, None);
    assert_eq!(
        (
            failure.claimed_bytes,
            failure.available_bytes,
            failure.kept_bytes,
            failure.held_bytes
        ),
        (
            Some(850 * MIB + 1),
            Some(1000 * MIB),
            Some(150 * MIB),
            Some(0)
        )
    );
    assert!(
        !service_file(&fixture, above, "logs/engine.log").exists(),
        "a process was created"
    );
    let said = failure.what_to_free().unwrap();
    assert!(said.contains("Close programs that use memory"), "{said}");
    let log =
        std::fs::read_to_string(service_file(&fixture, above, "logs/supervisor.log")).unwrap();
    assert!(log.contains(&said), "{log}");

    let at = register(&mut supervisor, spec(&fixture, &[], shared(850 * MIB)));
    supervisor.start(at, &NEVER).unwrap();

    // Read again at the next start: what is available fell, the fixed part is the larger one
    // now, and the engine that already runs is named as one to stop.
    available.set(500 * MIB);
    let beside = register(&mut supervisor, spec(&fixture, &[], shared(421 * MIB)));
    let error = supervisor.start(beside, &NEVER).unwrap_err();
    let failure = error.start_failure().unwrap();
    assert_eq!(
        (failure.kept_bytes, failure.short_bytes, failure.held_bytes),
        (Some(80 * MIB), Some(MIB), Some(850 * MIB))
    );
    assert!(
        failure
            .what_to_free()
            .unwrap()
            .contains("Stop another engine Fire runs"),
        "{failure:?}"
    );
    // What it asked for is freed: the same instance starts.
    available.set(501 * MIB);
    supervisor.start(beside, &NEVER).unwrap();
    supervisor.stop(beside).unwrap();
    supervisor.stop(at).unwrap();

    // An unknown view is neither enough nor too little, as without a floor.
    supervisor.read_memory_with(SystemMemory::default);
    supervisor.start(above, &NEVER).unwrap();
    supervisor.stop(above).unwrap();
}

/// A-F10-33: what is held is the sum of the claims of the instances starting, ready or
/// stopping, per device; one instance's end leaves the other ready; a load beside another
/// names it.
#[test]
fn held_is_the_sum_of_the_claims_held_and_a_load_beside_another_names_it() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Serve);
    supervisor.read_card_memory_with(CardsFree(Some(BTreeMap::new())));
    let first = register(
        &mut supervisor,
        spec(
            &fixture,
            &[],
            claiming(json!([
                { "device": "ram", "pool": "ram", "bytes": 300 },
                { "device": CARD, "pool": "vram", "bytes": 700 }
            ])),
        ),
    );
    let second = register(
        &mut supervisor,
        spec(
            &fixture,
            &[],
            claiming(json!([{ "device": "ram", "pool": "ram", "bytes": 200 }])),
        ),
    );
    let unclaimed = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    assert_eq!(
        supervisor.held(),
        fire_types::service::HeldMemory::default()
    );

    let alone = supervisor.load(first, &NEVER).unwrap();
    assert!(alone.load.beside.is_empty(), "nothing else ran");
    let beside = supervisor.load(second, &NEVER).unwrap();
    assert_eq!(beside.load.beside, vec![first]);
    supervisor.load(unclaimed, &NEVER).unwrap();

    let held = supervisor.held();
    let ram = held
        .devices
        .iter()
        .find(|device| device.device == "ram")
        .unwrap();
    assert_eq!(ram.held_bytes, 500);
    assert_eq!(
        ram.claims
            .iter()
            .map(|claim| (claim.service_id, claim.bytes))
            .collect::<Vec<_>>(),
        vec![(first, 300), (second, 200)]
    );
    let card = held
        .devices
        .iter()
        .find(|device| device.device == CARD)
        .unwrap();
    assert_eq!(card.held_bytes, 700);
    assert_eq!(held.unclaimed, vec![unclaimed]);

    // One engine's end leaves the other ready, and its claim is no longer held.
    crash(&supervisor, first);
    until(&mut supervisor, first, ServiceState::Exited);
    assert_eq!(
        supervisor.status(second).unwrap().state,
        ServiceState::Ready
    );
    let held = supervisor.held();
    assert!(held.devices.iter().all(|device| device.device != CARD));
    assert_eq!(
        held.devices
            .iter()
            .find(|device| device.device == "ram")
            .unwrap()
            .held_bytes,
        200
    );
    supervisor.shutdown();
    assert_eq!(
        supervisor.held(),
        fire_types::service::HeldMemory::default()
    );
}

/// A-F10-34: the release completes when the card no longer lists the process, not before.
#[test]
fn a_release_completes_when_the_card_no_longer_lists_the_process() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Serve);
    supervisor.read_card_memory_with(CardsFree(Some(BTreeMap::new())));
    // Listed twice after the process is gone, then not.
    let (cards, pid, reads) =
        CardsList::new(&[Some(&[RELEASED, 77]), Some(&[RELEASED]), Some(&[77])]);
    supervisor.read_card_processes_with(cards);
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[],
            claiming(json!([{ "device": CARD, "pool": "vram", "bytes": 1 }])),
        ),
    );
    supervisor.load(id, &NEVER).unwrap();
    pid.set(supervisor.status(id).unwrap().pid.unwrap());
    let released = supervisor.unload(id).unwrap();
    assert!(released.observed);
    assert_eq!(
        reads.get(),
        3,
        "the card was read until it no longer listed the process"
    );
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Stopped);
    assert_eq!(
        supervisor.held(),
        fire_types::service::HeldMemory::default()
    );

    // A claim that names no card is released at the process's end, with nothing read.
    let (cards, _, reads) = CardsList::new(&[None]);
    supervisor.read_card_processes_with(cards);
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[],
            claiming(json!([{ "device": "ram", "pool": "ram", "bytes": 1 }])),
        ),
    );
    supervisor.load(id, &NEVER).unwrap();
    assert!(supervisor.unload(id).unwrap().observed);
    assert_eq!(reads.get(), 0);
}

#[test]
fn an_unreadable_list_releases_at_the_process_end_and_says_so() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Serve);
    supervisor.read_card_memory_with(CardsFree(Some(BTreeMap::new())));
    let (cards, _, reads) = CardsList::new(&[None]);
    supervisor.read_card_processes_with(cards);
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[],
            claiming(json!([{ "device": CARD, "pool": "vram", "bytes": 1 }])),
        ),
    );
    supervisor.load(id, &NEVER).unwrap();
    let released = supervisor.unload(id).unwrap();
    assert!(!released.observed);
    assert_eq!(reads.get(), 1, "an unreadable list is not waited on");
    let log = std::fs::read_to_string(service_file(&fixture, id, "logs/supervisor.log")).unwrap();
    assert!(log.contains("RELEASE_UNOBSERVED"), "{log}");
}

#[test]
fn a_process_still_listed_after_the_wait_releases_and_says_so() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = Supervisor::open(
        &fixture.dir,
        &fixture.lock,
        &Release,
        Purpose::Serve,
        Limits {
            release_poll: Duration::from_millis(20),
            release_wait: Duration::from_millis(200),
            ..limits()
        },
    );
    supervisor.read_card_memory_with(CardsFree(Some(BTreeMap::new())));
    let (cards, pid, reads) = CardsList::new(&[Some(&[RELEASED])]);
    supervisor.read_card_processes_with(cards);
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[],
            claiming(json!([{ "device": CARD, "pool": "vram", "bytes": 1 }])),
        ),
    );
    supervisor.load(id, &NEVER).unwrap();
    pid.set(supervisor.status(id).unwrap().pid.unwrap());
    let began = Instant::now();
    let released = supervisor.unload(id).unwrap();
    assert!(!released.observed);
    assert!(began.elapsed() >= Duration::from_millis(200));
    assert!(reads.get() >= 2);
    let log = std::fs::read_to_string(service_file(&fixture, id, "logs/supervisor.log")).unwrap();
    assert!(log.contains("RELEASE_UNOBSERVED"), "{log}");
}

/// A-F10-40: an on-demand load that fails counts one end and is not started again by `tend`;
/// at its limit the instance is `degraded`, and a load asked explicitly clears the count.
#[test]
fn a_failed_load_counts_one_end_and_at_its_limit_is_degraded() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Serve);
    // The fixture's limit is two ends in ten minutes.
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[json!("--exit-while-loading"), json!("3")],
            |_| {},
        ),
    );
    supervisor.load(id, &NEVER).unwrap_err();
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Exited);
    assert!(
        !supervisor.restart_pending(id),
        "a failed load is not started again"
    );
    std::thread::sleep(Duration::from_millis(300));
    supervisor.tend();
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Exited);
    supervisor.load(id, &NEVER).unwrap_err();
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Degraded);

    // Without a stated limit, one failed load is the limit.
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[json!("--exit-while-loading"), json!("3")],
            |document| {
                document["restart"] = json!({ "policy": "never" });
            },
        ),
    );
    supervisor.load(id, &NEVER).unwrap_err();
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Degraded);
}

// ── a form, and an answer that is not JSON (spec F10, D-F10-97; A-F10-41) ────

/// The release of these tests, with one artifact shipped in its bundle.
struct Shipping;

/// The artifact [`Shipping`] ships, and its bytes.
const SHIPPED: &str = "bench-input.speech";
const SHIPPED_BYTES: usize = 4096;

/// A file [`Shipping`] carries that a form sends as a plain field, and its text: braces, quotes
/// and a line break, all lower case (D-F10-107).
const PROMPT_FILE: &str = "files/standin/prompt.txt";
const PROMPT: &str = "make the square green <args>{\"steps\":{\"n\":1}}</args>
{context}";
/// A file [`Shipping`] carries that is not UTF-8 text.
const NOT_TEXT_FILE: &str = "files/standin/not-text.txt";

impl ReleaseFiles for Shipping {
    fn body(&self, release: u64, path: &str) -> io::Result<Vec<u8>> {
        match path {
            PROMPT_FILE => Ok(PROMPT.as_bytes().to_vec()),
            NOT_TEXT_FILE => Ok(vec![0x66, 0xff, 0xfe, 0x67]),
            _ => Release.body(release, path),
        }
    }

    fn artifact(&self, _release: u64, artifact: &str) -> io::Result<Vec<u8>> {
        if artifact == SHIPPED {
            // Bytes a parser of the form would trip on if it read them: a line break and dashes.
            let mut bytes = b"RIFF\r\n--".to_vec();
            bytes.resize(SHIPPED_BYTES, 7);
            Ok(bytes)
        } else {
            Err(io::Error::new(io::ErrorKind::NotFound, artifact.to_owned()))
        }
    }
}

/// The fixture's stand-in engine, proven by `proof` in place of the completion.
fn proven_by(fixture: &Fixture, proof: &Value) -> ServiceSpec {
    spec(fixture, &[], |document| document["proof"] = json!([proof]))
}

#[test]
fn a_proof_sends_a_form_with_a_shipped_artifact_whole() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = Supervisor::open(
        &fixture.dir,
        &fixture.lock,
        &Shipping,
        Purpose::Run,
        limits(),
    );
    let form = json!({
        "http": { "method": "POST", "path": fire_standin_engine::FORM_ROUTE,
                  "multipart": { "file": { "artifact": SHIPPED }, "response_format": "json" } },
        // The engine says how long each part it received was: the file arrived whole.
        "expect": { "status": 200, "json": { "path": "parts.file", "eq": SHIPPED_BYTES } },
        "timeout_s": 10
    });
    let id = register(&mut supervisor, proven_by(&fixture, &form));
    let started = supervisor.start(id, &NEVER).unwrap();
    assert!(started.proven);
    supervisor.stop(id).unwrap();

    // The other part arrived too, as the text it was written as.
    let mut both = form.clone();
    both["expect"]["json"] = json!({ "path": "parts.response_format", "eq": 4 });
    let id = register(&mut supervisor, proven_by(&fixture, &both));
    supervisor.start(id, &NEVER).unwrap();
    supervisor.stop(id).unwrap();

    // An artifact the release does not ship: the start does not go on, and no process exists.
    let mut missing = form;
    missing["http"]["multipart"]["file"] = json!({ "artifact": "bench-input.absent" });
    let id = register(&mut supervisor, proven_by(&fixture, &missing));
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert!(matches!(error, SupervisorError::Release(_)), "{error:?}");
    assert!(supervisor.upstream(id).is_none());
}

/// Spec F10 A-F10-42 (D-F10-107): a proof's form sends the text of a file of the release as a
/// plain field, byte for byte, beside an artifact sent as a file; a file the release does not
/// carry, or that is not text, ends the start with nothing left running.
#[test]
fn a_proof_sends_the_text_of_a_file_of_the_release_as_a_plain_field() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = Supervisor::open(
        &fixture.dir,
        &fixture.lock,
        &Shipping,
        Purpose::Run,
        limits(),
    );
    let proof = |expect: Value| {
        json!({
            "http": { "method": "POST", "path": fire_standin_engine::FORM_ROUTE,
                      "multipart": { "image": { "artifact": SHIPPED },
                                     "prompt": { "text_ref": PROMPT_FILE } } },
            "expect": { "status": 200, "json": expect },
            "timeout_s": 10
        })
    };
    // The engine says how long each part was and what each plain field held: the whole text,
    // of the file's length, arrived; the artifact came as a file, not a field.
    for expect in [
        json!({ "path": "parts.prompt", "eq": PROMPT.len() }),
        json!({ "path": "fields.prompt", "contains_any": [PROMPT] }),
        json!({ "path": "parts.image", "eq": SHIPPED_BYTES }),
    ] {
        let id = register(&mut supervisor, proven_by(&fixture, &proof(expect.clone())));
        let started = supervisor.start(id, &NEVER).unwrap();
        assert!(started.proven, "{expect}");
        supervisor.stop(id).unwrap();
    }
    let mut not_a_field = proof(json!({ "path": "fields.image", "non_empty": true }));
    not_a_field["timeout_s"] = json!(1);
    let id = register(&mut supervisor, proven_by(&fixture, &not_a_field));
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::ProofFailed);

    // A file the release does not carry, or one that is not text: the release's error, and no
    // process exists.
    for file in ["files/standin/absent.txt", NOT_TEXT_FILE] {
        let mut form = proof(json!({ "path": "parts.prompt", "non_empty": true }));
        form["http"]["multipart"]["prompt"] = json!({ "text_ref": file });
        let id = register(&mut supervisor, proven_by(&fixture, &form));
        let error = supervisor.start(id, &NEVER).unwrap_err();
        assert!(
            matches!(error, SupervisorError::Release(_)),
            "{file}: {error:?}"
        );
        assert!(supervisor.upstream(id).is_none());
    }
}

#[test]
fn a_proof_that_expects_audio_compares_its_type_and_length() {
    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let mut supervisor = open(&fixture, Purpose::Run);
    let audio = |content_type: &str, min_bytes: usize| {
        json!({
            "http": { "method": "POST", "path": fire_standin_engine::AUDIO_ROUTE },
            "expect": { "status": 200,
                        "body": { "content_type": content_type, "min_bytes": min_bytes } },
            "timeout_s": 10
        })
    };
    let wav = fire_standin_engine::AUDIO_BYTES;
    let id = register(
        &mut supervisor,
        proven_by(&fixture, &audio("audio/wav", wav)),
    );
    assert!(supervisor.start(id, &NEVER).unwrap().proven);
    supervisor.stop(id).unwrap();
    let id = register(&mut supervisor, proven_by(&fixture, &audio("Audio/WAV", 1)));
    assert!(supervisor.start(id, &NEVER).unwrap().proven);
    supervisor.stop(id).unwrap();
    for (kind, least) in [("audio/wav", wav + 1), ("audio/mpeg", 1)] {
        let id = register(&mut supervisor, proven_by(&fixture, &audio(kind, least)));
        let error = supervisor.start(id, &NEVER).unwrap_err();
        assert_eq!(
            start_error(&error),
            StartError::ProofFailed,
            "{kind} {least}"
        );
    }
}

// ── at system scope, engines under an account of their own (spec F19, D-F19-62) ──────────

/// The account a recording test hands: on Linux and macOS the test's own user and group, which
/// a child may be given without an administrator, so the change of user is really made; on
/// Windows none, because a start as another account there is a logon that only the service may
/// make, and nothing logs on here (D-F19-68).
fn the_tests_own(
    fixture: &Fixture,
) -> (fire_engines::account::Account, Option<fire_engines::RunAs>) {
    #[cfg(unix)]
    let (uid, gid) = {
        use std::os::unix::fs::MetadataExt;
        let made = fixture.path("services");
        std::fs::create_dir_all(&made).unwrap();
        let metadata = std::fs::metadata(&made).unwrap();
        (metadata.uid(), metadata.gid())
    };
    #[cfg(not(unix))]
    let (uid, gid) = {
        let _ = fixture;
        (0, 0)
    };
    let account = fire_engines::account::Account {
        name: "engines".to_owned(),
        uid,
        gid,
        sid: None,
    };
    let run_as = cfg!(unix).then_some(fire_engines::RunAs {
        uid,
        gid,
        name: "engines",
        groups: [None; 2],
    });
    (account, run_as)
}

/// The instance's `pid.json`.
fn pid_json(fixture: &Fixture, id: ServiceId) -> Value {
    serde_json::from_str(&std::fs::read_to_string(service_file(fixture, id, "pid.json")).unwrap())
        .unwrap()
}

/// The supervisor's log of an instance.
fn supervisor_log(fixture: &Fixture, id: ServiceId) -> String {
    std::fs::read_to_string(service_file(fixture, id, "logs/supervisor.log")).unwrap()
}

/// A-F19-24: over a recording account, a start carries out the plan for the instance's folder,
/// in order, and hands the launcher the account's user and group; `pid.json` says which account
/// the process runs as, and the supervisor's log says it once.
#[test]
fn at_system_scope_an_engine_starts_as_the_account_once_its_folders_are_given() {
    use fire_engines::RecordingAccount;
    use fire_engines::account::plan;
    use fire_engines::env::System;

    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let (account, run_as) = the_tests_own(&fixture);
    let recording = RecordingAccount {
        account: Some(account),
        starts: run_as,
        ..RecordingAccount::default()
    };
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.run_engines_as(&recording);
    let id = register(
        &mut supervisor,
        spec(
            &fixture,
            &[
                json!("--key-file"),
                json!({ "late": "{upstream_key_file}" }),
                json!("--write-in"),
                json!("kept"),
                json!({ "late": "{state_dir}" }),
            ],
            |_| {},
        ),
    );
    supervisor.start(id, &NEVER).unwrap();

    // The secret's file and the folder its program may write (spec F10, D-F10-122) are the
    // account's own, with the environment's folders.
    let instance = RelPath::new(&format!("services/{id}")).unwrap();
    let key = RelPath::new(&format!("services/{id}/upstream.key")).unwrap();
    let state = RelPath::new(&format!("services/{id}/state")).unwrap();
    assert_eq!(
        recording.acts(),
        plan(
            fixture.dir.root(),
            &instance,
            System::HOST,
            Some(&key),
            Some(&state)
        )
    );
    assert_eq!(recording.lookups(), 1);
    let record = pid_json(&fixture, id);
    let said = supervisor_log(&fixture, id);
    // The status says it too (spec F19, D-F19-71).
    let status = supervisor.status(id).unwrap();
    if run_as.is_some() {
        assert_eq!(record["account"], "engines", "{record}");
        assert!(said.contains("runs as engines"), "{said}");
        assert_eq!(status.account.as_deref(), Some("engines"));
    } else {
        assert_eq!(status.account, None);
        assert!(record.get("account").is_none(), "{record}");
        assert!(said.contains("is not taken on this machine"), "{said}");
    }
    supervisor.stop(id).unwrap();
}

/// D-F10-142: at system scope a settings file that holds the secret is given to the engines'
/// account as the secret's file is, or the engine could not open it.
#[test]
fn at_system_scope_a_settings_file_is_given_to_the_account() {
    use fire_engines::RecordingAccount;
    use fire_engines::account::plan;
    use fire_engines::env::System;

    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let (account, run_as) = the_tests_own(&fixture);
    let recording = RecordingAccount {
        account: Some(account),
        starts: run_as,
        ..RecordingAccount::default()
    };
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.run_engines_as(&recording);
    let id = register(
        &mut supervisor,
        spec(&fixture, &settings(), with_settings(SETTINGS_KEY)),
    );
    supervisor.start(id, &NEVER).unwrap();
    let instance = RelPath::new(&format!("services/{id}")).unwrap();
    let key = RelPath::new(&format!("services/{id}/upstream.key.yaml")).unwrap();
    assert_eq!(
        recording.acts(),
        plan(
            fixture.dir.root(),
            &instance,
            System::HOST,
            Some(&key),
            None
        )
    );
    supervisor.stop(id).unwrap();
}

/// A-F19-49 (D-F19-86): without the account, an engine of the whole machine is not started:
/// nothing is done to the root, no process exists, and the log names the command that makes it.
#[test]
fn without_the_account_an_engine_of_the_whole_machine_is_not_started() {
    use fire_engines::RecordingAccount;

    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let recording = RecordingAccount::default();
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.run_engines_as(&recording);
    let id = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::SpawnRefused);
    assert_eq!(recording.acts(), vec![]);
    assert_eq!(recording.lookups(), 1);
    assert!(!service_file(&fixture, id, "pid.json").exists());
    let said = supervisor_log(&fixture, id);
    assert!(
        said.contains("the engines' account is not on this machine"),
        "{said}"
    );
    assert!(said.contains("fire install --scope system"), "{said}");
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Exited);
}

/// An unreadable record gives no authority to run as either account (D-F19-87).
#[test]
fn an_unreadable_scope_refuses_even_an_available_engine_account() {
    let (root, fixture) = Fixture::new();
    with_manifest(&fixture);
    std::fs::write(root.path().join(fire_state::layout::files::INSTALL), b"{").unwrap();
    let (account, run_as) = the_tests_own(&fixture);
    let recording = fire_engines::RecordingAccount {
        account: Some(account),
        starts: run_as,
        ..Default::default()
    };
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.run_engines_as(&recording);
    let id = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::SpawnRefused);
    assert_eq!(recording.lookups(), 0);
    assert_eq!(recording.acts(), vec![]);
    assert!(!service_file(&fixture, id, "pid.json").exists());
    assert!(supervisor_log(&fixture, id).contains("install record could not be read"));
}

/// A-F19-24: an act the system refuses refuses the start as `SPAWN_REFUSED`, with the system's
/// code, before any process exists: an engine never starts as the administrator once the
/// account was found.
#[test]
fn an_act_the_system_refuses_refuses_the_start_before_any_process() {
    use fire_engines::RecordingAccount;

    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let (account, run_as) = the_tests_own(&fixture);
    let recording = RecordingAccount {
        account: Some(account),
        starts: run_as,
        refuse_at: Some(3),
        ..RecordingAccount::default()
    };
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.run_engines_as(&recording);
    let id = register(&mut supervisor, spec(&fixture, &[], |_| {}));
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::SpawnRefused);
    assert_eq!(error.start_failure().unwrap().system_code, Some(1));
    assert_eq!(recording.acts().len(), 4, "the plan stopped at the refusal");
    assert!(!service_file(&fixture, id, "pid.json").exists());
    assert!(!service_file(&fixture, id, "logs/engine.log").exists());
    assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Exited);
}

/// What the stand-in engine of `id` said of the files it was told to read or write, once it has
/// said `lines` things of them.
fn said_of_its_files(fixture: &Fixture, id: ServiceId, lines: usize) -> String {
    let log = service_file(fixture, id, "logs/engine.log");
    let deadline = Instant::now() + support::SOON;
    loop {
        let said = std::fs::read_to_string(&log).unwrap_or_default();
        if said.matches("standin: ").count() >= lines {
            return said;
        }
        assert!(Instant::now() < deadline, "the engine said only: {said}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// A-F19-42 (D-F19-79): over a recording account, a start carries out the instance's plan and
/// then the plan for what it hands the engine to read — a model's blob in the store, named
/// whole and after a literal — and the engine opens the file it was handed. What lies in a tree
/// the instance's plan shares gets no act; a path that is not there is said in the log, and the
/// start goes on.
#[test]
fn what_a_start_hands_the_engine_is_shared_with_the_account_and_the_engine_opens_it() {
    use std::path::{Path, PathBuf};

    use fire_engines::account::{Account, FolderAct, plan, reads_plan};
    use fire_engines::env::System;
    use fire_engines::{EngineAccount, RecordingAccount, RunAs};
    use fire_standin_engine::{NOT_READ, READ, READ_AT};

    /// A recording account on a machine where nothing is at `absent`: passing it finds nothing.
    struct NothingAt<'a> {
        recording: &'a RecordingAccount,
        absent: PathBuf,
    }

    impl EngineAccount for NothingAt<'_> {
        fn find(&self) -> std::io::Result<Option<Account>> {
            self.recording.find()
        }

        fn apply(&self, root: &Path, act: &FolderAct, account: &Account) -> std::io::Result<()> {
            self.recording.apply(root, act, account)?;
            if matches!(act, FolderAct::Pass { path, .. } if *path == self.absent) {
                return Err(std::io::ErrorKind::NotFound.into());
            }
            Ok(())
        }

        fn starts_as(&self, account: &Account) -> Option<RunAs> {
            self.recording.starts_as(account)
        }
    }

    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    // A model as the store keeps one.
    std::fs::create_dir_all(fixture.path("store/blobs")).unwrap();
    std::fs::write(fixture.path("store/blobs/aa11"), "a model\n").unwrap();
    let (account, run_as) = the_tests_own(&fixture);
    let recording = RecordingAccount {
        account: Some(account),
        starts: run_as,
        ..RecordingAccount::default()
    };
    let engines = NothingAt {
        recording: &recording,
        absent: fixture.path("envs"),
    };
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.run_engines_as(&engines);
    let handed = [
        json!("--read"),
        json!("whole"),
        json!({ "path": "store/blobs/aa11" }),
        json!({ "prefix": format!("{READ_AT}joined="), "then": { "path": "store/blobs/aa11" } }),
        json!("--read"),
        json!("notes"),
        json!({ "path": "engines/standin/notes.txt" }),
        json!("--read"),
        json!("absent"),
        json!({ "path": "envs/cc33" }),
    ];
    let id = register(&mut supervisor, spec(&fixture, &handed, |_| {}));
    supervisor.start(id, &NEVER).unwrap();

    let root = fixture.dir.root();
    let instance = RelPath::new(&format!("services/{id}")).unwrap();
    let reads = ["store/blobs/aa11", "engines/standin/notes.txt", "envs/cc33"]
        .map(|rel| RelPath::new(rel).unwrap());
    let for_what_is_handed = reads_plan(root, &reads).unwrap();
    // The blob and the two folders above it, the folder that is not there and what it would
    // hold; nothing for the engine's own tree, and the blob once though two values name it.
    assert_eq!(
        for_what_is_handed
            .iter()
            .map(|act| (act.word(), act.path().strip_prefix(root).unwrap()))
            .collect::<Vec<_>>(),
        [
            ("seal", Path::new("store")),
            ("seal", Path::new("store/blobs")),
            ("seal", Path::new("envs")),
            ("pass", Path::new("store")),
            ("pass", Path::new("store/blobs")),
            ("pass", Path::new("envs")),
            ("share", Path::new("store/blobs/aa11")),
            ("share", Path::new("envs/cc33")),
        ]
    );
    let mut expected = plan(root, &instance, System::HOST, None, None);
    expected.extend(for_what_is_handed);
    assert_eq!(recording.acts(), expected);

    // The engine opened the file it was handed, whole and after a literal.
    let said = said_of_its_files(&fixture, id, 4);
    for line in [
        format!("{READ}whole"),
        format!("{READ}joined"),
        format!("{READ}notes"),
        format!("{NOT_READ}absent"),
    ] {
        assert!(said.contains(&line), "{line}: {said}");
    }
    let log = supervisor_log(&fixture, id);
    assert!(
        log.contains("envs is not there: nothing of it is shared"),
        "{log}"
    );
    supervisor.stop(id).unwrap();
}

/// A-F19-42 (D-F19-79): an act for what a start hands the engine that the system refuses
/// refuses the start as `SPAWN_REFUSED`, before any process exists, as an act of the instance's
/// plan does.
#[test]
fn an_act_refused_for_what_a_start_hands_the_engine_refuses_the_start() {
    use fire_engines::RecordingAccount;
    use fire_engines::account::plan;
    use fire_engines::env::System;

    let (_root, fixture) = Fixture::new();
    with_manifest(&fixture);
    let (account, run_as) = the_tests_own(&fixture);
    let any = RelPath::new("services/0").unwrap();
    let instance_acts = plan(fixture.dir.root(), &any, System::HOST, None, None).len();
    let recording = RecordingAccount {
        account: Some(account),
        starts: run_as,
        // The first folder above the blob is sealed, and passing it is refused.
        refuse_at: Some(instance_acts + 2),
        ..RecordingAccount::default()
    };
    let mut supervisor = open(&fixture, Purpose::Run);
    supervisor.run_engines_as(&recording);
    let handed = [json!("--model"), json!({ "path": "store/blobs/aa11" })];
    let id = register(&mut supervisor, spec(&fixture, &handed, |_| {}));
    let error = supervisor.start(id, &NEVER).unwrap_err();
    assert_eq!(start_error(&error), StartError::SpawnRefused);
    assert_eq!(error.start_failure().unwrap().system_code, Some(1));
    assert_eq!(recording.acts().len(), instance_acts + 3);
    assert!(!service_file(&fixture, id, "pid.json").exists());
    assert!(!service_file(&fixture, id, "logs/engine.log").exists());
    let log = supervisor_log(&fixture, id);
    assert!(
        log.contains("could not be given what the start hands the engine"),
        "{log}"
    );
}

/// A-F19-42 (D-F19-79): a value that names a place Fire hands an engine nothing from — the
/// settings, the admin token, a run's record, another part of the store — refuses the start as
/// `SPAWN_REFUSED` before anything is done for the account, and the log names it. Whatever wrote
/// the value, the account is never handed such a file.
#[test]
fn a_start_that_names_what_fire_hands_no_engine_is_refused_before_anything_is_done() {
    use fire_engines::RecordingAccount;

    for named in [
        "config.json",
        "admin.token",
        "secrets.json",
        "runs/run_1/log",
        "store/other/aa11",
        "store/blobs",
    ] {
        let (_root, fixture) = Fixture::new();
        with_manifest(&fixture);
        let (account, run_as) = the_tests_own(&fixture);
        let recording = RecordingAccount {
            account: Some(account),
            starts: run_as,
            ..RecordingAccount::default()
        };
        let mut supervisor = open(&fixture, Purpose::Run);
        supervisor.run_engines_as(&recording);
        // Beside a blob that would be handed over: one such value refuses the whole start.
        let handed = [
            json!("--model"),
            json!({ "path": "store/blobs/aa11" }),
            json!({ "prefix": "--also=", "then": { "path": named } }),
        ];
        let id = register(&mut supervisor, spec(&fixture, &handed, |_| {}));
        let error = supervisor.start(id, &NEVER).unwrap_err();
        assert_eq!(start_error(&error), StartError::SpawnRefused, "{named}");
        assert_eq!(recording.acts(), vec![], "{named}: nothing was done");
        assert!(!service_file(&fixture, id, "pid.json").exists());
        assert!(!service_file(&fixture, id, "logs/engine.log").exists());
        let log = supervisor_log(&fixture, id);
        assert!(
            log.contains(&format!(
                "the start names {named}, which lies where Fire hands an engine nothing"
            )),
            "{named}: {log}"
        );
        assert_eq!(supervisor.status(id).unwrap().state, ServiceState::Exited);
    }
}

/// D-F19-62: a supervisor reads an account only for a root whose install record says `system`;
/// at user scope nothing is read and nothing is said.
#[test]
fn only_a_system_root_reads_the_engines_account() {
    use fire_engines::EngineAccount;

    for scope in [
        fire_types::InstallScope::User,
        fire_types::InstallScope::System,
    ] {
        let root = tempfile::tempdir().unwrap();
        // The access a system root is given is recorded, never set, on a folder of the test's.
        let guard = fire_state::FakeGuard::default();
        fire_state::layout::init_guarded(
            root.path(),
            &fire_state::InitOptions {
                scope,
                version: "0.0.0".to_owned(),
                channel: fire_types::Channel::Edge,
            },
            Some(&guard),
        )
        .unwrap();
        let fixture = Fixture::at(root.path());
        with_manifest(&fixture);
        let mut supervisor = open(&fixture, Purpose::Run);
        let id = register(&mut supervisor, spec(&fixture, &[], |_| {}));
        let started = supervisor.start(id, &NEVER);
        let said = supervisor_log(&fixture, id);
        if scope == fire_types::InstallScope::User {
            started.unwrap();
            assert!(!said.contains("account"), "{said}");
        } else if fire_engines::SystemAccount.find().unwrap().is_none() {
            // The system's own account, which no build machine has: nothing starts (D-F19-86).
            assert!(started.is_err());
            assert!(
                said.contains("the engines' account is not on this machine"),
                "{said}"
            );
        } else {
            println!("this machine has the engines' account: {said}");
        }
        supervisor.shutdown();
    }
}

/// A-F19-27, as root in the pipeline's Linux container (`scripts/demo-m8-linux.sh container`,
/// after `fire install --scope system` made the account): an engine of a system root runs as
/// `ever-fire`, writes in its home, reads its model and its secret, and can write neither the
/// root's settings, nor `models/`, nor `engines/`, nor its working folder, nor read the root's
/// settings, its admin token or Fire's record of it. A-F19-42 (D-F19-79): it reads the model's
/// blob the start hands it out of the store — whole, and after a literal — and no other blob,
/// and cannot write the one it reads.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "as root, after the system install made the engines' account: run by scripts/demo-m8-linux.sh container (FIRE_DEMO_PHASE=container)"]
#[allow(clippy::too_many_lines)]
fn in_a_container_an_engine_runs_as_its_account_and_reaches_its_own_folders_only() {
    use std::os::unix::fs::MetadataExt;
    use std::path::Path;

    use fire_engines::EngineAccount;
    use fire_standin_engine::{NOT_READ, NOT_WRITTEN, READ, READ_AT, WROTE};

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
    println!("the account: {account:?}");

    let root = Path::new("/var/lib/ever-fire-engine-test");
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
    let fixture = Fixture::at(root);
    with_manifest(&fixture);
    std::fs::create_dir_all(fixture.path("models")).unwrap();
    std::fs::write(fixture.path("models/m.gguf"), "a model\n").unwrap();
    let settings = fixture.path("config.json");
    let admin = fixture.path("admin.token");
    assert!(settings.is_file() && admin.is_file());

    // The supervisor of a system root takes the system's own account by itself.
    let mut supervisor = open(&fixture, Purpose::Run);
    let id = supervisor.reserve();
    let instance = fixture.path(&format!("services/{id}"));
    let labelled = |flag: &str, label: &str, at: &Path| {
        vec![json!(flag), json!(label), json!(at.to_string_lossy())]
    };
    let mut more = vec![
        json!("--key-file"),
        json!({ "late": "{upstream_key_file}" }),
    ];
    more.extend(labelled("--write", "home", &instance.join("home/written")));
    more.extend(labelled("--write", "settings", &settings));
    more.extend(labelled("--write", "models", &fixture.path("models/new")));
    more.extend(labelled("--write", "engines", &fixture.path("engines/new")));
    more.extend(labelled("--write", "workdir", &instance.join("written")));
    more.extend(labelled("--read", "model", &fixture.path("models/m.gguf")));
    more.extend(labelled("--read", "key", &instance.join("upstream.key")));
    more.extend(labelled("--read", "settings", &settings));
    more.extend(labelled("--read", "admin", &admin));
    more.extend(labelled("--read", "record", &instance.join("service.json")));
    // A model as the store keeps one (F05): the administrator's alone, in two folders that are
    // the administrator's alone, with another beside it that no start hands over. The start
    // names the first as a path under the root, whole and after a literal (D-F19-79).
    let blobs = fixture.path("store/blobs");
    std::fs::create_dir_all(&blobs).unwrap();
    {
        use std::os::unix::fs::PermissionsExt;
        let owners_alone = |path: &Path, mode: u32| {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode)).unwrap();
        };
        owners_alone(&fixture.path("store"), 0o700);
        owners_alone(&blobs, 0o700);
        for blob in ["aa11", "bb22"] {
            std::fs::write(blobs.join(blob), "a model\n").unwrap();
            owners_alone(&blobs.join(blob), 0o600);
        }
    }
    more.extend([
        json!("--read"),
        json!("blob"),
        json!({ "path": "store/blobs/aa11" }),
        json!({ "prefix": format!("{READ_AT}joined="), "then": { "path": "store/blobs/aa11" } }),
    ]);
    more.extend(labelled("--read", "other-blob", &blobs.join("bb22")));
    more.extend(labelled("--write", "blob-written", &blobs.join("aa11")));
    // A card's device file stands here as a file only `render` may read, beside one only root
    // may: the account is in the card's device groups, which the phase made before the install
    // (spec F19, D-F19-74, A-F19-38).
    let devices = fire_engines::account::device_groups_of(&account);
    println!("the account's device groups: {devices:?}");
    assert_eq!(
        devices.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        ["render", "video"],
        "the phase makes both groups before the install"
    );
    let device = Path::new("/var/lib/ever-fire-engine-test-device");
    let closed = Path::new("/var/lib/ever-fire-engine-test-closed");
    for (file, group) in [(device, devices[0].1), (closed, 0)] {
        use std::os::unix::fs::PermissionsExt;
        std::fs::write(file, "a card\n").unwrap();
        std::os::unix::fs::chown(file, Some(0), Some(group)).unwrap();
        std::fs::set_permissions(file, std::fs::Permissions::from_mode(0o640)).unwrap();
    }
    more.extend(labelled("--read", "device", device));
    more.extend(labelled("--read", "closed", closed));
    supervisor
        .register_as(id, spec(&fixture, &more, |_| {}), RunId::generate(), 7)
        .unwrap();
    supervisor.start(id, &NEVER).unwrap();

    let record = pid_json(&fixture, id);
    assert_eq!(record["account"], "ever-fire", "{record}");
    // What the API and the view are handed (spec F19, D-F19-71, A-F19-34).
    assert_eq!(
        supervisor.status(id).unwrap().account.as_deref(),
        Some("ever-fire")
    );
    let pid = record["pid"].as_u64().unwrap();
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).unwrap();
    let ids = |name: &str| -> Vec<u32> {
        status
            .lines()
            .find_map(|line| line.strip_prefix(name))
            .unwrap_or_default()
            .split_whitespace()
            .map(|id| id.parse().unwrap())
            .collect()
    };
    println!(
        "the engine's process {pid}: Uid {:?}, Gid {:?}, Groups {:?}",
        ids("Uid:"),
        ids("Gid:"),
        ids("Groups:")
    );
    assert_ne!(ids("Uid:"), Vec::<u32>::new());
    assert!(ids("Uid:").iter().all(|uid| *uid == account.uid));
    assert!(ids("Gid:").iter().all(|gid| *gid == account.gid));
    // Exactly the card's device groups beside its own, and no other.
    let mut groups = ids("Groups:");
    groups.sort_unstable();
    let mut expected: Vec<u32> = devices.iter().map(|(_, gid)| *gid).collect();
    expected.sort_unstable();
    assert_eq!(groups, expected);

    // What the engine said of each, once it has said all of it.
    let log = service_file(&fixture, id, "logs/engine.log");
    let deadline = Instant::now() + Duration::from_secs(20);
    let said = loop {
        let said = std::fs::read_to_string(&log).unwrap_or_default();
        if said.matches("standin: ").count() >= 16 || Instant::now() > deadline {
            break said;
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    println!("{said}");
    for (line, label) in [
        (WROTE, "home"),
        (NOT_WRITTEN, "settings"),
        (NOT_WRITTEN, "models"),
        (NOT_WRITTEN, "engines"),
        (NOT_WRITTEN, "workdir"),
        (READ, "model"),
        (READ, "key"),
        (NOT_READ, "settings"),
        (NOT_READ, "admin"),
        (NOT_READ, "record"),
        (READ, "device"),
        (NOT_READ, "closed"),
        (READ, "blob"),
        (READ, "joined"),
        (NOT_READ, "other-blob"),
        (NOT_WRITTEN, "blob-written"),
    ] {
        assert!(
            said.contains(&format!("{line}{label}")),
            "{line}{label}: {said}"
        );
    }
    // What the start did to the store for it: the two folders passed through for the account's
    // group and never listed by it, the blob it handed over readable by that group, and the
    // blob beside it the administrator's alone, as it was.
    {
        let of = |path: &Path| {
            let metadata = std::fs::metadata(path).unwrap();
            (metadata.mode() & 0o7777, metadata.uid(), metadata.gid())
        };
        assert_eq!(of(&fixture.path("store")), (0o710, 0, account.gid));
        assert_eq!(of(&blobs), (0o710, 0, account.gid));
        assert_eq!(of(&blobs.join("aa11")), (0o640, 0, account.gid));
        assert_eq!(of(&blobs.join("bb22")), (0o600, 0, 0));
        assert_eq!(
            std::fs::read_to_string(blobs.join("aa11")).unwrap(),
            "a model\n",
            "the blob is as it was"
        );
    }
    assert_eq!(
        std::fs::metadata(instance.join("home/written"))
            .unwrap()
            .uid(),
        account.uid
    );
    for file in [device, closed] {
        std::fs::remove_file(file).unwrap();
    }

    supervisor.stop(id).unwrap();
    supervisor.unregister(id).unwrap();
    drop(supervisor);
    // What the start shared out of the store is taken away when the root is given back, as an
    // uninstall gives it back (D-F19-63, D-F19-79): the two folders and the blob are the
    // administrator's alone again, so that a group id that is free once the account is removed
    // keeps no way to the store.
    {
        use fire_engines::account::FolderAct;
        let given_back = FolderAct::GiveBack {
            path: root.to_path_buf(),
        };
        fire_engines::SystemAccount
            .apply(root, &given_back, &account)
            .unwrap();
        let of = |path: &Path| {
            let metadata = std::fs::metadata(path).unwrap();
            (metadata.mode() & 0o7777, metadata.uid(), metadata.gid())
        };
        assert_eq!(of(&fixture.path("store")), (0o700, 0, 0));
        assert_eq!(of(&blobs), (0o700, 0, 0));
        assert_eq!(of(&blobs.join("aa11")), (0o600, 0, 0));
        assert_eq!(of(&blobs.join("bb22")), (0o600, 0, 0));
    }
    drop(fixture);
    std::fs::remove_dir_all(root).unwrap();
}
