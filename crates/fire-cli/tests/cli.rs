// SPDX-License-Identifier: Apache-2.0
//! Integration tests: run the built `fire` binary against temporary state roots (spec F15,
//! A-F15-1 … A-F15-10). No test reads or writes the real default state root.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::fs;
use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

/// A `fire` command with the variables that could point at a real state root removed.
fn fire() -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_fire"));
    command
        .env_remove("FIRE_STATE_DIR")
        .env_remove("FIRE_SCOPE")
        .stdin(Stdio::null());
    command
}

fn run(args: &[&str], root: &Path) -> Output {
    fire()
        .args(args)
        .arg("--state-dir")
        .arg(root)
        .output()
        .unwrap()
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("the process exited by itself")
}

/// D-F17-73. Exercise the guard with a read-only command even if it regresses.
#[test]
fn require_test_machine_refuses_to_fall_back_to_the_host() {
    let tmp = tempfile::tempdir().unwrap();
    let version = || {
        let mut cmd = fire();
        cmd.env_remove("FIRE_TEST_MACHINE")
            .args(["--require-test-machine", "version", "--json"]);
        cmd
    };
    for folder in [None, Some("")] {
        let mut cmd = version();
        if let Some(value) = folder {
            cmd.env("FIRE_TEST_MACHINE", value);
        }
        let refused = cmd.output().unwrap();
        assert_eq!(code(&refused), 2);
        assert_eq!(json(&refused)["error"]["code"], "usage");
    }
    let configured = version()
        .env("FIRE_TEST_MACHINE", tmp.path())
        .output()
        .unwrap();
    assert_eq!(
        code(&configured),
        if cfg!(debug_assertions) { 0 } else { 2 }
    );
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

/// Standard output as the one JSON document it must be.
fn json(output: &Output) -> Value {
    let text = stdout(output);
    assert_eq!(
        text.trim_end().lines().count(),
        1,
        "one line expected: {text:?}"
    );
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("not JSON ({e}): {text:?}"))
}

fn entries(root: &Path) -> BTreeSet<String> {
    fs::read_dir(root)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect()
}

/// The version the binary under test was stamped with: the pipeline's, or `-dev` (spec F17,
/// D-F17-23).
fn stamped_version() -> String {
    std::env::var("FIRE_BUILD_VERSION")
        .ok()
        .filter(|stamped| stamped.starts_with(env!("CARGO_PKG_VERSION")))
        .unwrap_or_else(|| format!("{}-dev", env!("CARGO_PKG_VERSION")))
}

/// `ever-fire` is the same program under its full name (spec F15, D-F15-1): the same version line
/// and exit codes, and its help names the command that was typed.
#[test]
fn ever_fire_is_the_same_program() {
    let ever_fire = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_ever-fire"))
            .args(args)
            .env_remove("FIRE_STATE_DIR")
            .env_remove("FIRE_SCOPE")
            .stdin(Stdio::null())
            .output()
            .unwrap()
    };

    let version = ever_fire(&["--version"]);
    assert_eq!(code(&version), 0);
    assert_eq!(
        stdout(&version),
        stdout(&fire().arg("--version").output().unwrap())
    );

    let help = ever_fire(&["--help"]);
    assert_eq!(code(&help), 0);
    assert!(stdout(&help).contains("Usage: ever-fire"));

    assert_eq!(code(&ever_fire(&["no-such-command"])), 2);
}

#[test]
fn version_is_one_line_with_version_commit_target_and_profile() {
    let version = stamped_version();
    for args in [&["--version"][..], &["-V"], &["version"]] {
        let output = fire().args(args).output().unwrap();
        assert_eq!(code(&output), 0);
        let text = stdout(&output);
        let line = text.trim_end();
        assert_eq!(line.lines().count(), 1);
        let inside = line
            .strip_prefix(&format!("fire {version} ("))
            .and_then(|rest| rest.strip_suffix(')'))
            .unwrap_or_else(|| panic!("unexpected version line: {line:?}"));
        let parts: Vec<_> = inside.split(", ").collect();
        assert_eq!(parts.len(), 3, "{line:?}");
        assert!(
            !parts[0].is_empty() && parts[0].len() <= 12,
            "commit: {line:?}"
        );
        assert!(parts[1].split('-').count() >= 3, "target triple: {line:?}");
        assert!(matches!(parts[2], "debug" | "release"), "profile: {line:?}");
    }
}

#[test]
fn version_json_has_the_documented_fields() {
    let output = fire().args(["version", "--json"]).output().unwrap();
    assert_eq!(code(&output), 0);
    let document = json(&output);
    assert_eq!(document["name"], "fire");
    assert_eq!(document["version"], stamped_version());
    assert_eq!(document["schema_version"], 1);
    assert_eq!(document["layout_version"], 1);
    for field in ["commit", "target", "profile", "channel"] {
        assert!(document[field].is_string(), "{field}");
    }
}

#[test]
fn state_of_a_missing_root_is_an_answer_and_creates_nothing() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("not-there");
    for args in [&["state", "--json"][..], &["state", "show", "--json"]] {
        let output = run(args, &root);
        assert_eq!(code(&output), 0);
        let document = json(&output);
        assert_eq!(document["exists"], false);
        assert_eq!(document["initialised"], false);
        assert_eq!(document["root_source"], "flag");
        assert_eq!(document["scope"], "user");
        assert_eq!(document["supported_layout_version"], 1);
        assert_eq!(document["lock"]["state"], "free");
        assert!(document.get("layout_version").is_none());
    }
    assert!(!root.exists());
    assert_eq!(entries(parent.path()).len(), 0);

    let text = stdout(&run(&["state"], &root));
    assert!(text.contains("exists:       no"), "{text}");
    assert!(text.contains("lock:         free"), "{text}");
}

#[test]
fn init_creates_the_layout_and_a_second_init_changes_nothing() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("root");

    let first = run(&["state", "init", "--json"], &root);
    assert_eq!(code(&first), 0);
    let document = json(&first);
    assert_eq!(document["created"], true);
    assert_eq!(document["initialised"], true);
    assert_eq!(document["layout_version"], 1);
    assert_eq!(document["lock"]["state"], "free");
    let machine_id = document["install"]["machine_id"]
        .as_str()
        .unwrap()
        .to_owned();
    assert!(machine_id.starts_with("mch_") && machine_id.len() == 30);

    let expected: BTreeSet<String> = [
        "admin.token",
        "config.json",
        "fire.json",
        "lock",
        "ownership.jsonl",
        "runs",
        "tmp",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(entries(&root), expected);

    let snapshot = |name: &str| fs::read(root.join(name)).unwrap();
    let files = ["fire.json", "config.json", "admin.token", "ownership.jsonl"];
    let before: Vec<_> = files.iter().map(|name| snapshot(name)).collect();

    let second = run(&["state", "init", "--json"], &root);
    assert_eq!(code(&second), 0);
    let document = json(&second);
    assert_eq!(document["created"], false);
    assert_eq!(document["install"]["machine_id"], machine_id.as_str());
    let after: Vec<_> = files.iter().map(|name| snapshot(name)).collect();
    assert_eq!(before, after);
    assert_eq!(entries(&root), expected);

    // The admin token never appears in any output.
    let token = String::from_utf8(snapshot("admin.token")).unwrap();
    for output in [&first, &second, &run(&["state"], &root)] {
        assert!(!stdout(output).contains(token.trim()));
    }
}

#[test]
fn a_second_lock_holder_is_refused_with_the_first_holders_pid() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(code(&run(&["state", "init"], root.path())), 0);

    let mut holder = fire()
        .args(["state", "hold", "--seconds", "60", "--json", "--state-dir"])
        .arg(root.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let holder_pid = u64::from(holder.id());

    // Wait until the first holder has the lock, however long its start takes on a crowded
    // machine.
    let deadline = Instant::now() + Duration::from_secs(120);
    loop {
        let document = json(&run(&["state", "--json"], root.path()));
        if document["lock"]["state"] == "held" && document["lock"]["holder"]["pid"] == holder_pid {
            assert_eq!(document["lock"]["holder"]["purpose"], "hold");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "the first holder never took the lock"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    // A second holder, with and without --json, and an init are all refused with code 4.
    let refused = run(&["state", "hold", "--seconds", "1", "--json"], root.path());
    assert_eq!(code(&refused), 4);
    let document = json(&refused);
    assert_eq!(document["error"]["code"], "state_locked");
    assert_eq!(document["error"]["exit_code"], 4);
    assert_eq!(document["error"]["holder_pid"], holder_pid);

    let refused = run(&["state", "hold", "--seconds", "1"], root.path());
    assert_eq!(code(&refused), 4);
    assert_eq!(stdout(&refused), "");
    let message = String::from_utf8(refused.stderr).unwrap();
    assert!(message.starts_with("fire: "), "{message}");
    assert!(
        message.contains(&format!("process {holder_pid}")),
        "{message}"
    );

    assert_eq!(code(&run(&["state", "init", "--json"], root.path())), 4);

    // End the first holder (only the process this test started). The system releases the lock;
    // the holder's record stays behind and is reported as stale, not as held.
    holder.kill().unwrap();
    holder.wait().unwrap();
    let document = json(&run(&["state", "--json"], root.path()));
    assert_eq!(document["lock"]["state"], "stale");
    assert_eq!(document["lock"]["holder"]["pid"], holder_pid);

    let next = run(&["state", "hold", "--seconds", "1", "--json"], root.path());
    assert_eq!(code(&next), 0);
    let document = json(&next);
    assert_eq!(document["holding"], true);
    assert_eq!(document["seconds"], 1);
    let document = json(&run(&["state", "--json"], root.path()));
    assert_eq!(document["lock"]["state"], "free");
}

#[test]
fn hold_needs_an_initialised_root() {
    let root = tempfile::tempdir().unwrap();
    let output = run(&["state", "hold", "--seconds", "1", "--json"], root.path());
    assert_eq!(code(&output), 3);
    let document = json(&output);
    assert_eq!(document["error"]["code"], "state_not_initialised");
    assert_eq!(document["error"]["exit_code"], 3);
    assert_eq!(entries(root.path()).len(), 0);
}

#[test]
fn probe_prints_one_machine_profile() {
    let output = fire().args(["probe", "--json"]).output().unwrap();
    assert_eq!(code(&output), 0);
    let document = json(&output);
    assert_eq!(document["schema"], "ever-fire/machine-profile");
    assert_eq!(document["depth"], "fast");
    assert_eq!(document["os"]["arch"], std::env::consts::ARCH);
    assert!(matches!(
        document["os"]["family"].as_str(),
        Some("windows" | "linux" | "macos" | "other")
    ));
    assert_eq!(document["profile_hash"].as_str().unwrap().len(), 64);
    // The block the knowledge base derives is never filled by the probe (spec F02, D-F02-12).
    assert!(document.get("summary").is_none());
    // A fast probe takes no measurement and says so.
    assert!(document.get("measurements").is_none());

    let text = stdout(&fire().arg("probe").output().unwrap());
    for line in ["machine:", "processor:", "memory:", "unknown:", "hash:"] {
        assert!(text.contains(line), "{line} missing from:\n{text}");
    }
}

#[test]
fn probe_full_adds_measurements_and_fast_and_full_together_is_a_usage_error() {
    let output = fire().args(["probe", "--full", "--json"]).output().unwrap();
    assert_eq!(code(&output), 0);
    let document = json(&output);
    assert_eq!(document["depth"], "full");
    let entries = document["measurements"]["entries"].as_array().unwrap();
    assert!(!entries.is_empty(), "a full probe measures something");
    assert!(
        entries
            .iter()
            .all(|entry| entry["kind"].is_string() && entry["duration_ms"].is_number())
    );

    let refused = fire().args(["probe", "--fast", "--full"]).output().unwrap();
    assert_eq!(code(&refused), 2);
}

#[test]
fn probe_out_writes_the_same_document_to_a_file() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("profile.json");
    let output = fire().args(["probe", "--out"]).arg(&path).output().unwrap();
    assert_eq!(code(&output), 0);
    let text = fs::read_to_string(&path).unwrap();
    let document: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(document["schema"], "ever-fire/machine-profile");
    assert!(stdout(&output).contains("written:"));
}

#[test]
fn probe_save_needs_an_initialised_root_and_then_keeps_the_last_twenty() {
    let root = tempfile::tempdir().unwrap();
    let refused = run(&["probe", "--save"], root.path());
    assert_eq!(code(&refused), 3);

    assert_eq!(code(&run(&["state", "init"], root.path())), 0);
    for _ in 0..22 {
        assert_eq!(code(&run(&["probe", "--save"], root.path())), 0);
    }
    let current = root.path().join("machine").join("profile.json");
    assert!(current.is_file());
    let document: Value = serde_json::from_str(&fs::read_to_string(&current).unwrap()).unwrap();
    assert_eq!(document["schema"], "ever-fire/machine-profile");

    let kept = fs::read_dir(root.path().join("machine").join("profiles"))
        .unwrap()
        .count();
    assert_eq!(kept, 20, "the last twenty captures are kept");
}

#[test]
fn probe_save_is_refused_while_another_process_holds_the_lock() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(code(&run(&["state", "init"], root.path())), 0);
    // The holder keeps the lock for longer than this test can take on any machine, and is
    // ended by the test: a hold of a few seconds could run out on a crowded runner before the
    // probe reached the lock, and the probe would then be let through.
    let mut holder = fire()
        .args(["state", "hold", "--seconds", "600", "--state-dir"])
        .arg(root.path())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // Wait until the holder has the lock: its file is there.
    let started = Instant::now();
    while !root.path().join("lock.json").is_file() {
        assert!(
            started.elapsed() < Duration::from_secs(120),
            "the holder never took the lock"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    let refused = run(&["probe", "--save"], root.path());
    let _ = holder.kill();
    let _ = holder.wait();
    assert_eq!(code(&refused), 4);
}

#[test]
fn a_wrong_command_line_exits_2() {
    for args in [
        &[][..],
        &["frobnicate"],
        &["state", "--no-such-flag"],
        &["state", "hold", "--seconds", "0"],
        &["--scope", "everyone", "state"],
    ] {
        let output = fire().args(args).output().unwrap();
        assert_eq!(code(&output), 2, "{args:?}");
        assert_eq!(stdout(&output), "", "{args:?}");
    }

    // With --json the usage error is the one JSON document.
    for args in [
        &["--json"][..],
        &["frobnicate", "--json"],
        &["state", "--json", "--bad"],
    ] {
        let output = fire().args(args).output().unwrap();
        assert_eq!(code(&output), 2, "{args:?}");
        let document = json(&output);
        assert_eq!(document["error"]["code"], "usage");
        assert_eq!(document["error"]["exit_code"], 2);
    }

    let help = fire().arg("--help").output().unwrap();
    assert_eq!(code(&help), 0);
    assert!(stdout(&help).contains("Exit codes"));
}

#[test]
fn the_environment_names_the_root_and_the_scope() {
    let root = tempfile::tempdir().unwrap();
    let output = fire()
        .args(["state", "--json"])
        .env("FIRE_STATE_DIR", root.path())
        .output()
        .unwrap();
    assert_eq!(code(&output), 0);
    let document = json(&output);
    assert_eq!(document["root_source"], "env");
    assert_eq!(document["exists"], true);

    let other = tempfile::tempdir().unwrap();
    let output = fire()
        .args(["state", "--json", "--state-dir"])
        .arg(other.path())
        .env("FIRE_STATE_DIR", root.path())
        .env("FIRE_SCOPE", "system")
        .output()
        .unwrap();
    let document = json(&output);
    assert_eq!(document["root_source"], "flag");
    assert_eq!(document["scope"], "system");

    let output = fire()
        .args(["state", "--json"])
        .env("FIRE_STATE_DIR", root.path())
        .env("FIRE_SCOPE", "everyone")
        .output()
        .unwrap();
    assert_eq!(code(&output), 2);
    assert_eq!(json(&output)["error"]["code"], "usage");
}

#[test]
fn a_root_from_a_newer_fire_or_a_broken_one_exits_5() {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(code(&run(&["state", "init"], root.path())), 0);
    let install = root.path().join("fire.json");
    let original = fs::read_to_string(&install).unwrap();

    fs::write(
        &install,
        original.replace("\"layout_version\": 1", "\"layout_version\": 2"),
    )
    .unwrap();
    // Reading still works and shows the newer layout; writing is refused.
    let shown = json(&run(&["state", "--json"], root.path()));
    assert_eq!(shown["layout_version"], 2);
    for args in [
        &["state", "init", "--json"][..],
        &["state", "hold", "--json"],
    ] {
        let output = run(args, root.path());
        assert_eq!(code(&output), 5, "{args:?}");
        assert_eq!(json(&output)["error"]["code"], "state_unsupported");
    }

    fs::write(&install, "{ not json").unwrap();
    let output = run(&["state", "--json"], root.path());
    assert_eq!(code(&output), 5);
    assert_eq!(json(&output)["error"]["code"], "state_unsupported");
}

/// Spec F01, D-F01-40: on Windows a system root is made only by a process that runs as an
/// administrator; any other is refused with exit 6, says how to go on, and creates nothing.
/// No test touches an access list: run elevated, the Windows half is skipped.
#[test]
fn system_scope_on_windows_needs_an_administrator() {
    let parent = tempfile::tempdir().unwrap();
    let root = parent.path().join("root");
    if cfg!(windows) && fire_helper::launch::administrator() {
        return;
    }
    let output = run(&["state", "init", "--scope", "system", "--json"], &root);
    if cfg!(windows) {
        assert_eq!(code(&output), 6);
        let error = &json(&output)["error"];
        assert_eq!(error["code"], "permission_denied");
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains("Run as administrator"),
            "{error}"
        );
        assert!(!root.exists());
    } else {
        assert_eq!(code(&output), 0);
        assert_eq!(json(&output)["scope"], "system");
    }
}
