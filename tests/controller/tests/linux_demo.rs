// SPDX-License-Identifier: Apache-2.0
//! The M8 exit demo on Linux, the fake controller's half (spec F19, D-F19-60).
//!
//! A fake controller installs Fire headless at system scope, sets automatic risky steps,
//! managed updates and delegated restarts, receives `reboot_required`, restarts the machine,
//! sees the run finish, scrapes the metrics and pulls the telemetry cursor, makes a data-plane key
//! and registers the endpoint, updates Fire to a newer release and detaches.
//!
//! `scripts/demo-m8-linux.sh` runs it in phases. The controller's steps are one set of functions
//! here, run four ways:
//!
//! - over the machine's stand-in (spec F17, D-F17-73), on any machine and in every workspace
//!   test: everything but the run that needs a restart, which FC-4 proves over the path's
//!   development release;
//! - `container`: as root on a Linux machine without a service manager (the pipeline's Linux job),
//!   into the real `/var/lib/ever-fire`, the server started as a service would start it;
//! - `before-reboot` and `after-reboot`: as root on a clean Linux machine with systemd, the
//!   machine really restarted between the two.
//!
//! The last three are ignored tests that do nothing unless `FIRE_DEMO_PHASE` names them, so a
//! `cargo test -- --ignored` on any other machine changes nothing there.

// The demo's lines are its transcript (`--nocapture` in the script prints them).
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::print_stdout)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use fire_fake_controller::release::{Placed, TestKey, last_history, manifest_of, release_folder};
use fire_fake_controller::{Ask, Machine, Ran, Serving, ask_tls, request};
use serde_json::{Value, json};

const TLS13: &[&rustls::SupportedProtocolVersion] = &[&rustls::version::TLS13];

/// The system root on Linux (spec F01, D-F01-11).
const SYSTEM_ROOT: &str = "/var/lib/ever-fire";

/// A port nothing listens on at `address` now.
fn free_port(address: &str) -> u16 {
    std::net::TcpListener::bind((address, 0))
        .unwrap()
        .local_addr()
        .unwrap()
        .port()
}

/// The attachment request of the demo: automatic risky steps, managed updates, delegated
/// restarts, telemetry for the controller and, when given, the address its consumers use.
fn demo_request(extra: Option<(&str, u16)>) -> Value {
    let mut document = request(
        "Fake controller",
        &json!({ "risky_steps": "auto", "updates": "managed", "reboot": "delegate" }),
    );
    document["telemetry_to_controller"] = json!(true);
    if let Some((address, port)) = extra {
        document["listen_extra"] = json!({ "address": address, "port": port });
    }
    document
}

/// The headless install at system scope with the request, the token into `work`.
fn installs(
    machine: &Machine,
    release: &Path,
    work: &Path,
    request: &Value,
    service: bool,
) -> PathBuf {
    let file = work.join("request.json");
    std::fs::write(&file, request.to_string()).unwrap();
    let token_file = work.join("controller.token");
    let _ = std::fs::remove_file(&token_file);
    let mut args = vec![
        "install",
        "--scope",
        "system",
        "--method",
        "script",
        "--release",
        release.to_str().unwrap(),
        "--unsigned",
        "--headless",
        "--attach-request",
        file.to_str().unwrap(),
        "--controller-token-out",
        token_file.to_str().unwrap(),
        "--json",
    ];
    if !service {
        args.push("--no-service");
    }
    let installed = machine.fire(&args);
    assert_eq!(installed.code, 0, "install: {}", installed.printed());
    println!("installed: {}", installed.stdout.trim());
    token_file
}

fn token_in(file: &Path) -> String {
    std::fs::read_to_string(file).unwrap().trim().to_owned()
}

/// The machine as the controller reads it: attached, with the demo's policy in force.
fn reads_the_machine(serving: &Serving, token: &str) {
    let status = serving.get("/fire/v1/status", token);
    assert_eq!(status.status, 200, "{}", status.body);
    let view = status.json();
    assert_eq!(view["attachment"]["attached"], true, "{view}");
    for (part, value) in [
        ("risky_steps", "auto"),
        ("updates", "managed"),
        ("reboot", "delegate"),
    ] {
        assert_eq!(
            view["attachment"]["policy"][part]["value"], value,
            "{part}: {view}"
        );
    }
    println!("status: attached, risky_steps auto, updates managed, reboot delegate");
}

/// The events of the cursor feed after `cursor`.
fn feed(serving: &Serving, token: &str, cursor: Option<u64>) -> Vec<Value> {
    let path = cursor.map_or_else(
        || "/fire/v1/telemetry".to_owned(),
        |cursor| format!("/fire/v1/telemetry?cursor={cursor}"),
    );
    let answer = serving.get(&path, token);
    assert_eq!(answer.status, 200, "{}", answer.body);
    answer
        .body
        .lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| serde_json::from_str(line).unwrap())
        .collect()
}

/// Scrapes the metrics and pulls the cursor feed; the cursor the controller keeps.
fn scrapes(serving: &Serving, token: &str, cursor: Option<u64>) -> u64 {
    let metrics = serving.get("/fire/v1/metrics", token);
    assert_eq!(metrics.status, 200, "{}", metrics.body);
    let events = feed(serving, token, cursor);
    if let Some(cursor) = cursor {
        assert!(
            events
                .iter()
                .filter_map(|event| event["seq"].as_u64())
                .all(|seq| seq > cursor),
            "{events:?}"
        );
    }
    let next = events
        .iter()
        .filter_map(|event| event["seq"].as_u64())
        .max()
        .or(cursor)
        .unwrap_or(0);
    println!(
        "metrics: {} bytes; telemetry: {} events, cursor {next}",
        metrics.body.len(),
        events.len()
    );
    next
}

/// A data-plane key, made once under an idempotency key, and the endpoint answering with it on
/// loopback.
fn makes_a_key(serving: &Serving, token: &str, idempotency: &str) -> String {
    let made = serving.post(
        "/fire/v1/keys",
        token,
        Some(&json!({ "name": "consumers" })),
        Some(idempotency),
    );
    assert_eq!(made.status, 201, "{}", made.body);
    let key = made.json()["key"].as_str().unwrap().to_owned();
    assert_eq!(serving.get("/v1/models", &key).status, 200);
    println!("key: made; /v1/models answers on loopback");
    key
}

/// The extra listener as the attachment says it, once it listens.
fn listening(serving: &Serving, token: &str) -> Value {
    let begun = Instant::now();
    loop {
        let view = serving.get("/fire/v1/attachment", token).json();
        if view["listen_extra"]["state"] == "listening" {
            return view["listen_extra"].clone();
        }
        assert!(
            begun.elapsed() < Duration::from_secs(60),
            "the extra listener never listened: {view}"
        );
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// The endpoint registered as the controller's consumers reach it: the extra address, TLS 1.3
/// with the pinned key, a data-plane key.
fn registers_the_endpoint(serving: &Serving, token: &str, key: &str, address: SocketAddr) {
    let extra = listening(serving, token);
    let pin = extra["tls_spki_sha256"].as_str().unwrap().to_owned();
    let host = address.to_string();
    let models = ask_tls(
        address,
        &host,
        &pin,
        TLS13,
        &Ask {
            method: "GET",
            path: "/v1/models",
            token: Some(key),
            body: None,
            key: None,
            headers: &[],
        },
    )
    .unwrap();
    assert_eq!(models.status, 200, "{}", models.body);
    println!("endpoint: https://{host}/v1 answers with the pinned key {pin}");
}

/// `fire update --from <release>` as the controller, with its token.
fn applies(
    machine: &Machine,
    release: &Path,
    keys: &Path,
    token_file: &Path,
    downgrade: bool,
) -> Ran {
    let mut args = vec![
        "update",
        "--from",
        release.to_str().unwrap(),
        "--update-keys",
        keys.to_str().unwrap(),
        "--controller-token-file",
        token_file.to_str().unwrap(),
        "--json",
    ];
    if downgrade {
        // The same program at a higher sequence (D-F19-57): only a build can make a newer one.
        args.extend(["--downgrade", "--yes"]);
    }
    machine.fire(&args)
}

/// Detaches through the API with the controller's token: its token ends with it.
fn detaches(serving: &Serving, token: &str) {
    let detached = serving.post("/fire/v1/attachment/detach", token, None, None);
    assert_eq!(detached.status, 200, "{}", detached.body);
    assert_eq!(serving.get("/fire/v1/status", token).status, 401);
    println!("detached: the controller's token is refused from now on");
}

/// `fire uninstall --scope system --purge --yes`.
fn uninstalls(machine: &Machine) -> Value {
    let uninstalled = machine.fire(&[
        "uninstall",
        "--scope",
        "system",
        "--headless",
        "--purge",
        "--yes",
        "--json",
    ]);
    assert_eq!(uninstalled.code, 0, "{}", uninstalled.printed());
    println!("uninstalled: {}", uninstalled.stdout.trim());
    uninstalled.json()
}

/// Stops the service the machine's stand-in started, when the demo ends early.
struct Stops<'a>(&'a Machine);

impl Drop for Stops<'_> {
    fn drop(&mut self) {
        let _ = self.0.fire(&["service", "stop", "--scope", "system"]);
    }
}

/// The demo's controller steps over the machine's stand-in, on any machine (D-F19-60's `local`):
/// install with the service, read, scrape, a key and the endpoint, an update with the service
/// stopped and started again, the cursor read on across that restart, detach, uninstall.
#[test]
fn the_linux_demo_over_the_machines_standin() {
    let folder = tempfile::tempdir().unwrap();
    let work = folder.path();
    let placed = Placed::for_standin(&work.join("prefix"), 10);
    let root = work.join("root");
    let machine = placed.machine(&root).with_standin(&work.join("machine"));
    let _stops = Stops(&machine);

    let init = machine.fire(&["state", "init", "--scope", "system"]);
    assert_eq!(init.code, 0, "{}", init.printed());
    let port = free_port("127.0.0.1");
    let config_path = root.join("config.json");
    let mut config: Value =
        serde_json::from_str(&std::fs::read_to_string(&config_path).unwrap()).unwrap();
    config["listen"] = json!(format!("127.0.0.1:{port}"));
    std::fs::write(&config_path, config.to_string()).unwrap();
    // macOS answers on 127.0.0.2 only with an alias the test cannot add (spec F19, §5).
    let extra = (!cfg!(target_os = "macos")).then(|| ("127.0.0.2", free_port("127.0.0.2")));

    let token_file = installs(&machine, &placed.release, work, &demo_request(extra), true);
    let token = token_in(&token_file);
    let serving = Serving::at(port);
    reads_the_machine(&serving, &token);
    let cursor = scrapes(&serving, &token, None);
    let key = makes_a_key(&serving, &token, "demo-key-0000000001");
    if let Some((address, port)) = extra {
        registers_the_endpoint(
            &serving,
            &token,
            &key,
            format!("{address}:{port}").parse().unwrap(),
        );
    }

    // The update, with the service stopped while the programs are replaced.
    let stopped = machine.fire(&["service", "stop", "--scope", "system"]);
    assert_eq!(stopped.code, 0, "{}", stopped.printed());
    let signing = TestKey::new(9);
    let keys = work.join("keys");
    signing.write_public(&keys);
    let b = placed.release_folder(&work.join("B"), 11, &signing);
    let applied = applies(&machine, &b, &keys, &token_file, true);
    assert_eq!(applied.code, 0, "{}", applied.printed());
    assert_eq!(manifest_of(&placed)["sequence"], 11);
    assert_eq!(last_history(&machine)["outcome"], "committed");
    let started = machine.fire(&["service", "start", "--scope", "system"]);
    assert_eq!(started.code, 0, "{}", started.printed());
    reads_the_machine(&serving, &token);
    scrapes(&serving, &token, Some(cursor));

    detaches(&serving, &token);
    let report = uninstalls(&machine);
    assert_eq!(report["service_unregistered"], true, "{report}");
    assert_eq!(report["purged"], true, "{report}");
}

/// What a phase run as root reads from its environment.
struct Asked {
    /// The folder the phases keep their files in, across the restart.
    work: PathBuf,
    /// The placed `fire`.
    program: PathBuf,
    /// The `release.json` placed with it.
    release: PathBuf,
}

impl Asked {
    /// The phase's inputs when `FIRE_DEMO_PHASE` names `phase`; `None` otherwise, and the test
    /// does nothing.
    fn phase(phase: &str) -> Option<Self> {
        if std::env::var("FIRE_DEMO_PHASE").ok().as_deref() != Some(phase) {
            println!("FIRE_DEMO_PHASE is not {phase}: nothing is done");
            return None;
        }
        let path = |name: &str, default: &str| {
            PathBuf::from(std::env::var_os(name).unwrap_or_else(|| default.into()))
        };
        Some(Self {
            work: path("FIRE_DEMO_DIR", "/var/lib/ever-fire-demo"),
            program: path("FIRE_DEMO_FIRE", "/usr/local/bin/fire"),
            release: path(
                "FIRE_DEMO_RELEASE",
                "/usr/local/share/ever-fire/release.json",
            ),
        })
    }

    fn machine(&self) -> Machine {
        Machine::at(&self.program, Path::new(SYSTEM_ROOT))
    }

    /// What the phase before kept.
    fn kept(&self) -> Value {
        serde_json::from_str(
            &std::fs::read_to_string(self.work.join("controller.json")).unwrap_or_default(),
        )
        .unwrap_or(Value::Null)
    }

    fn keep(&self, kept: &Value) {
        std::fs::create_dir_all(&self.work).unwrap();
        std::fs::write(self.work.join("controller.json"), kept.to_string()).unwrap();
    }
}

/// The root of the machine is root's alone (spec F01, D-F04-93).
#[cfg(unix)]
fn the_root_is_roots_alone() {
    use std::os::unix::fs::MetadataExt as _;
    let meta = std::fs::metadata(SYSTEM_ROOT).unwrap();
    assert_eq!(meta.uid(), 0, "{SYSTEM_ROOT} is not root's");
    assert_eq!(meta.mode() & 0o777, 0o700, "{SYSTEM_ROOT} is not 0700");
    println!("{SYSTEM_ROOT}: root's, 0700");
}

#[cfg(not(unix))]
fn the_root_is_roots_alone() {}

/// D-F19-60's `container`: as root without a service manager, the real system root, the server
/// started as a service would start it.
#[test]
#[ignore = "the Linux exit demo's container phase: as root, run by scripts/demo-m8-linux.sh \
            container (FIRE_DEMO_PHASE=container)"]
fn in_a_container() {
    let Some(asked) = Asked::phase("container") else {
        return;
    };
    let machine = asked.machine();
    let port = free_port("127.0.0.2");
    let token_file = installs(
        &machine,
        &asked.release,
        &asked.work,
        &demo_request(Some(("127.0.0.2", port))),
        false,
    );
    the_root_is_roots_alone();
    let token = token_in(&token_file);
    let serving = machine.serve_with(&["--scope", "system"]);
    reads_the_machine(&serving, &token);
    let cursor = scrapes(&serving, &token, None);
    let key = makes_a_key(&serving, &token, "demo-key-0000000001");
    registers_the_endpoint(
        &serving,
        &token,
        &key,
        format!("127.0.0.2:{port}").parse().unwrap(),
    );

    // The update, with the server stopped while the program is replaced; B is the same
    // program at a higher sequence (the pipeline's A-F17-28 step updates to a newer build).
    drop(serving);
    let signing = TestKey::new(9);
    let keys = asked.work.join("keys");
    signing.write_public(&keys);
    let sequence = manifest_sequence(&asked.program) + 1;
    let b = release_folder(&asked.program, &asked.work.join("B"), sequence, &signing);
    let applied = applies(&machine, &b, &keys, &token_file, true);
    assert_eq!(applied.code, 0, "{}", applied.printed());
    let serving = machine.serve_with(&["--scope", "system"]);
    reads_the_machine(&serving, &token);
    scrapes(&serving, &token, Some(cursor));
    detaches(&serving, &token);
    drop(serving);
    let report = uninstalls(&machine);
    assert_eq!(report["purged"], true, "{report}");
    assert!(!Path::new(SYSTEM_ROOT).join("fire.json").exists());
}

/// The sequence the install manifest of `program` names.
fn manifest_sequence(program: &Path) -> u64 {
    let manifest = program
        .parent()
        .and_then(Path::parent)
        .map(|prefix| prefix.join("share").join("ever-fire").join("install.json"))
        .unwrap();
    serde_json::from_str::<Value>(&std::fs::read_to_string(manifest).unwrap()).unwrap()["sequence"]
        .as_u64()
        .unwrap()
}

/// The server's port on the machine: the settings' (3473 unless the demo changed it).
fn served_port() -> u16 {
    std::fs::read_to_string(Path::new(SYSTEM_ROOT).join("config.json"))
        .ok()
        .and_then(|text| serde_json::from_str::<Value>(&text).ok())
        .and_then(|config| {
            config["listen"]
                .as_str()
                .and_then(|listen| listen.rsplit_once(':'))
                .and_then(|(_, port)| port.parse().ok())
        })
        .unwrap_or(3473)
}

/// Waits until the service's server answers on `port`, as it does once the machine has booted.
fn answers(port: u16, within: Duration) -> Serving {
    let begun = Instant::now();
    while std::net::TcpStream::connect(("127.0.0.1", port)).is_err() {
        assert!(
            begun.elapsed() < within,
            "nothing answers on 127.0.0.1:{port} after {within:?}"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
    Serving::at(port)
}

/// A run's record, read until its state is one of `wanted`.
fn run_until(
    serving: &Serving,
    token: &str,
    run: &str,
    wanted: &[&str],
    within: Duration,
) -> Value {
    let begun = Instant::now();
    loop {
        let record = serving.get(&format!("/fire/v1/runs/{run}"), token).json();
        let state = record["state"].as_str().unwrap_or_default().to_owned();
        if wanted.contains(&state.as_str()) {
            return record;
        }
        assert!(
            !matches!(state.as_str(), "FAILED" | "CANCELLED"),
            "the run ended {state}: {record}"
        );
        assert!(
            begun.elapsed() < within,
            "the run is still {state} after {within:?}"
        );
        std::thread::sleep(Duration::from_millis(500));
    }
}

/// D-F19-60's `before-reboot`: on a clean machine with systemd, as root — the install with the
/// system service, the policy, a setup started through the API, `waiting_reboot` with
/// `restart_by: controller`. The script restarts the machine afterwards.
#[test]
#[ignore = "the Linux exit demo before its restart: as root on a machine with systemd, run \
            by scripts/demo-m8-linux.sh before-reboot (FIRE_DEMO_PHASE=before-reboot)"]
fn before_the_reboot() {
    let Some(asked) = Asked::phase("before-reboot") else {
        return;
    };
    let machine = asked.machine();
    let address =
        std::env::var("FIRE_DEMO_ADDRESS").expect("FIRE_DEMO_ADDRESS: the machine's address");
    let extra_port = free_port(&address);
    let token_file = installs(
        &machine,
        &asked.release,
        &asked.work,
        &demo_request(Some((&address, extra_port))),
        true,
    );
    the_root_is_roots_alone();
    let token = token_in(&token_file);
    let port = served_port();
    let serving = answers(port, Duration::from_secs(60));
    reads_the_machine(&serving, &token);
    let cursor = scrapes(&serving, &token, None);

    // The development release the script prepared, synced into the machine's root, and no brain:
    // the run follows the knowledge base's defaults.
    let fixture = PathBuf::from(
        std::env::var_os("FIRE_DEMO_FIXTURE").expect("FIRE_DEMO_FIXTURE: the recorder's folder"),
    );
    let bundle = fixture.join("bundle");
    let keys = fixture.join("keys");
    let synced = machine.fire(&[
        "kb",
        "sync",
        "--channel",
        "edge",
        "--kb-source",
        bundle.to_str().unwrap(),
        "--kb-keys",
        keys.to_str().unwrap(),
        "--scope",
        "system",
    ]);
    assert_eq!(synced.code, 0, "{}", synced.printed());
    let brain = machine.fire(&["brain", "set", "none", "--scope", "system"]);
    assert_eq!(brain.code, 0, "{}", brain.printed());

    // The setup the controller starts; its policy approves it and it waits for a restart the
    // controller makes.
    let started = serving.post(
        "/fire/v1/runs",
        &token,
        Some(&json!({ "kind": "setup", "intent": "balanced" })),
        Some("demo-setup-000000001"),
    );
    assert!(
        matches!(started.status, 200 | 202),
        "{}: {}",
        started.status,
        started.body
    );
    let run = started.json()["run_id"].as_str().unwrap().to_owned();
    run_until(
        &serving,
        &token,
        &run,
        &["WAITING_REBOOT"],
        Duration::from_secs(600),
    );
    let journal = serving.get(&format!("/fire/v1/runs/{run}/journal"), &token);
    assert_eq!(journal.status, 200, "{}", journal.body);
    // The route answers one document whose `records` are the journal's lines (`RunJournal`).
    let records = journal.json()["records"]
        .as_array()
        .cloned()
        .unwrap_or_else(|| panic!("the journal has no records: {}", journal.body));
    let waited = records
        .into_iter()
        .rev()
        .find(|line| line["kind"] == "result" && line["outputs"]["waiting"] == true)
        .unwrap_or_else(|| panic!("no wait in the journal: {}", journal.body));
    assert_eq!(waited["outputs"]["restart_by"], "controller", "{waited}");
    assert_eq!(waited["outputs"]["hook"], "service", "{waited}");
    println!("reboot_required: run {run} waits for a restart the controller makes");
    asked.keep(&json!({
        "run": run,
        "cursor": cursor,
        "token_file": token_file,
        "address": address,
        "extra_port": extra_port,
    }));
}

/// D-F19-60's `after-reboot`: the service started at boot carried the run to `DONE`; then the
/// rest of the demo, and the newer build applied.
#[test]
#[ignore = "the Linux exit demo after its restart: as root on the same machine, run by \
            scripts/demo-m8-linux.sh after-reboot (FIRE_DEMO_PHASE=after-reboot)"]
fn after_the_reboot() {
    let Some(asked) = Asked::phase("after-reboot") else {
        return;
    };
    let machine = asked.machine();
    let kept = asked.kept();
    let run = kept["run"].as_str().expect("the run the phase before kept");
    let token_file = PathBuf::from(kept["token_file"].as_str().unwrap());
    let token = token_in(&token_file);
    let serving = answers(served_port(), Duration::from_secs(300));
    let done = run_until(&serving, &token, run, &["DONE"], Duration::from_secs(600));
    println!("run {run}: {} after the restart", done["state"]);
    reads_the_machine(&serving, &token);
    scrapes(&serving, &token, kept["cursor"].as_u64());
    let key = makes_a_key(&serving, &token, "demo-key-0000000001");
    let address = format!(
        "{}:{}",
        kept["address"].as_str().unwrap(),
        kept["extra_port"].as_u64().unwrap()
    );
    registers_the_endpoint(&serving, &token, &key, address.parse().unwrap());

    // The newer build, applied by the controller with the service stopped.
    let b = PathBuf::from(std::env::var_os("FIRE_DEMO_RELEASE_B").expect("FIRE_DEMO_RELEASE_B"));
    let keys = PathBuf::from(std::env::var_os("FIRE_DEMO_KEYS").expect("FIRE_DEMO_KEYS"));
    let stopped = machine.fire(&["service", "stop", "--scope", "system"]);
    assert_eq!(stopped.code, 0, "{}", stopped.printed());
    let applied = applies(&machine, &b, &keys, &token_file, false);
    assert_eq!(applied.code, 0, "{}", applied.printed());
    let started = machine.fire(&["service", "start", "--scope", "system"]);
    assert_eq!(started.code, 0, "{}", started.printed());
    let version = machine.fire(&["version", "--json"]);
    if let Ok(wanted) = std::env::var("FIRE_DEMO_VERSION_B") {
        assert_eq!(
            version.json()["version"],
            wanted.as_str(),
            "{}",
            version.printed()
        );
    }
    println!("updated: {}", version.stdout.trim());
    reads_the_machine(&serving, &token);
    detaches(&serving, &token);
    let report = uninstalls(&machine);
    assert_eq!(report["service_unregistered"], true, "{report}");
}
