// SPDX-License-Identifier: Apache-2.0
//! Containment, through real processes (spec F10, D-F10-11, D-F10-20, D-F10-21; A-F10-14 and
//! A-F10-15 for the launcher): a child and the child it started are both gone after a stop,
//! after the handle is dropped, and after the process that launched them is killed.
//!
//! A test sees a process end as the closing of a connection that process opened to the test
//! (see `support`). Nothing is looked up by name or by id, and the only process ended by this
//! file outside the launcher is the helper it started itself, through the handle it holds.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::time::Duration;

use fire_types::service::{EndedBy, StopSignal};
use support::{Fixture, Watch, answers, gone, swallowed_an_asking};

/// How long the system has to report a process gone once it was ended.
const GONE: Duration = Duration::from_secs(5);

/// The stand-in engine, loading for ever, with a child of its own; both hold the watch.
fn engine_with_a_child(watch: &Watch, more: &[&str]) -> Vec<String> {
    let mut args = vec![
        // Should a containment ever fail, what it failed to end is gone within the minute.
        "--lifetime-s".to_owned(),
        "60".to_owned(),
        "--never-ready".to_owned(),
        "--spawn-child".to_owned(),
        "--hold".to_owned(),
        watch.address(),
    ];
    args.extend(more.iter().map(|argument| (*argument).to_owned()));
    args
}

fn as_refs(args: &[String]) -> Vec<&str> {
    args.iter().map(String::as_str).collect()
}

#[test]
fn a_child_of_the_child_ends_with_it() {
    let (_root, fixture) = Fixture::new();
    let watch = Watch::new();
    let args = engine_with_a_child(&watch, &[]);
    let mut child = fixture.launch(&fixture.spec("stop", &as_refs(&args)));
    let held = watch.accept(2);
    // Both are there before the stop: each answers a line written to it now.
    assert!(answers(&held["engine"]));
    assert!(answers(&held["child"]));

    let exit = child
        .stop(StopSignal::Term, Duration::from_secs(2))
        .unwrap();
    assert_eq!(exit.by, EndedBy::Fire);
    assert!(gone(&held["engine"], GONE), "the engine outlived its stop");
    assert!(
        gone(&held["child"], GONE),
        "the engine's child outlived its stop"
    );
}

#[test]
fn dropping_the_handle_ends_the_child_and_its_child() {
    let (_root, fixture) = Fixture::new();
    let watch = Watch::new();
    let args = engine_with_a_child(&watch, &[]);
    let child = fixture.launch(&fixture.spec("drop", &as_refs(&args)));
    let held = watch.accept(2);

    drop(child);
    assert!(
        gone(&held["engine"], GONE),
        "the engine outlived its handle"
    );
    assert!(
        gone(&held["child"], GONE),
        "the engine's child outlived its handle"
    );
}

#[test]
fn an_engine_that_ignores_the_request_is_ended_all_the_same() {
    let (_root, fixture) = Fixture::new();
    let watch = Watch::new();
    let args = engine_with_a_child(&watch, &["--ignore-stop"]);
    let mut child = fixture.launch(&fixture.spec("ignore", &as_refs(&args)));
    let held = watch.accept(2);

    // Whether an asking can be delivered depends on the system and on whether this test has
    // a console. Where it was, the stand-in engine ignores it and is still there.
    let asked = child.ask(StopSignal::Term);
    eprintln!("an asking was delivered to the stand-in engine: {asked}");
    if asked {
        // The engine says the asking arrived and that it swallowed it; nothing ended by it:
        // the launcher sees no exit, and both still answer.
        assert!(swallowed_an_asking(&held["engine"]));
        assert_eq!(child.poll().unwrap(), None);
        assert!(answers(&held["engine"]));
        assert!(answers(&held["child"]));
    }

    let exit = child
        .stop(StopSignal::Term, Duration::from_millis(300))
        .unwrap();
    assert_eq!(exit.by, EndedBy::Fire);
    assert_eq!(
        exit.code, None,
        "ended for certain: no code of its own exists"
    );
    assert!(gone(&held["engine"], GONE));
    assert!(gone(&held["child"], GONE));
}

#[test]
fn what_an_engine_started_ends_when_the_engine_ends_by_itself() {
    let (_root, fixture) = Fixture::new();
    let watch = Watch::new();
    // The engine starts a child and then ends with a code; the child idles.
    let address = watch.address();
    let spec = fixture.spec(
        "orphan",
        &[
            "--spawn-child",
            "--hold",
            &address,
            "--load-ms",
            "300",
            "--exit-while-loading",
            "9",
        ],
    );
    let mut child = fixture.launch(&spec);
    let held = watch.accept(2);

    let exit = child
        .wait(support::SOON)
        .unwrap()
        .expect("the engine ends by itself");
    assert_eq!(exit.code, Some(9));
    assert_eq!(exit.by, EndedBy::Itself);
    assert!(
        gone(&held["child"], GONE),
        "a containment does not outlive its first process"
    );
}

// ── when the launching process itself is killed ──────────────────────────────

/// Set for the copy of this test program that plays the launching process.
const HELPER_ROOT: &str = "FIRE_ENGINES_TEST_HELPER_ROOT";
const HELPER_HOLD: &str = "FIRE_ENGINES_TEST_HELPER_HOLD";
/// Set when the launching process is to stop what it launched, instead of waiting.
const HELPER_STOPS: &str = "FIRE_ENGINES_TEST_HELPER_STOPS";
/// Two variables the test sets on the launching process, which must not reach its child.
const PROXY: &str = "HTTPS_PROXY";
const MARKER: &str = "FIRE_ENGINES_TEST_MARKER";

/// Not a test of its own: when the variables above are set, this is the launching process of
/// `the_child_ends_when_its_parent_is_killed`. It launches the stand-in engine and then waits
/// to be killed. Without them it does nothing.
#[test]
fn helper_that_launches_and_waits() {
    let (Some(root), Some(hold)) = (
        std::env::var_os(HELPER_ROOT),
        std::env::var(HELPER_HOLD).ok(),
    ) else {
        return;
    };
    assert!(std::env::var_os(PROXY).is_some() && std::env::var_os(MARKER).is_some());
    let fixture = Fixture::at(std::path::Path::new(&root));
    let mut args = vec!["--lifetime-s", "60", "--never-ready", "--hold", &hold];
    // On Linux the kernel ends the engine itself when its parent is killed, and not what the
    // engine started (spec F10, D-F10-11); a child of the engine would outlive this test.
    if cfg!(windows) {
        args.push("--spawn-child");
    }
    let mut spec = fixture.spec("killed", &args);
    spec.env.insert(
        fire_standin_engine::REPORT_ENV.to_owned(),
        fixture.path("report").to_string_lossy().into_owned(),
    );
    let mut child = fixture.launch(&spec);
    if std::env::var_os(HELPER_STOPS).is_none() {
        loop {
            std::thread::sleep(Duration::from_secs(3600));
        }
    }

    // The other part this process can play: it has no console, and stops what it launched
    // once the test says that both processes are there.
    let go = std::path::Path::new(&root).join("go");
    let deadline = std::time::Instant::now() + support::SOON;
    while !go.exists() {
        assert!(
            std::time::Instant::now() < deadline,
            "the test never said go"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
    let asked = child.ask(StopSignal::Term);
    let began = std::time::Instant::now();
    let exit = child
        .stop(StopSignal::Term, Duration::from_secs(30))
        .unwrap();
    assert!(
        !asked,
        "an asking was delivered with no console to send it through"
    );
    assert_eq!(exit.by, EndedBy::Fire);
    assert_eq!(exit.code, None);
    assert!(
        began.elapsed() < Duration::from_secs(5),
        "a grace was waited that nobody was asked to use: {:?}",
        began.elapsed()
    );
}

/// This test program again, as the launching process of a test.
#[cfg(any(windows, target_os = "linux"))]
fn helper(root: &std::path::Path, watch: &Watch) -> std::process::Command {
    let mut command = std::process::Command::new(std::env::current_exe().unwrap());
    command
        .args(["--exact", "helper_that_launches_and_waits", "--nocapture"])
        .env(HELPER_ROOT, root)
        .env(HELPER_HOLD, watch.address())
        .env(PROXY, "http://proxy.invalid:1")
        .env(MARKER, "set by the test")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null());
    command
}

/// A process of this test, ended through its handle when the test ends, however it ends.
#[cfg(any(windows, target_os = "linux"))]
struct Helper(std::process::Child);

#[cfg(any(windows, target_os = "linux"))]
impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// On macOS nothing ends a child when its parent is killed hard (spec F10, Q-F10-1): there
/// the next Fire ends it, which is the supervisor's reconciliation and not the launcher's.
#[cfg(any(windows, target_os = "linux"))]
#[test]
fn the_child_ends_when_its_parent_is_killed() {
    use std::time::Instant;

    let root = tempfile::tempdir().unwrap();
    let watch = Watch::new();
    let mut helper = Helper(helper(root.path(), &watch).spawn().unwrap());
    let expected = if cfg!(windows) { 2 } else { 1 };
    let held = watch.accept(expected);

    // What the launching process had of its own did not reach what it launched.
    let report = fire_standin_engine::read_report(&root.path().join("report")).unwrap();
    assert!(
        !report.environment.contains_key(PROXY),
        "the proxy setting was passed on"
    );
    assert!(
        !report.environment.contains_key(MARKER),
        "the marker was passed on"
    );
    for (role, stream) in &held {
        assert!(answers(stream), "the {role} is not there before the kill");
    }

    // A hard kill: the launching process runs no code of its own after this.
    helper.0.kill().unwrap();
    helper.0.wait().unwrap();
    let killed = Instant::now();
    for (role, stream) in &held {
        assert!(
            gone(stream, GONE),
            "the {role} outlived the process that launched it"
        );
    }
    // Spec F10, A-F10-15: no process of any instance exists one second later.
    assert!(
        killed.elapsed() < Duration::from_secs(1),
        "gone, but only after {:?}",
        killed.elapsed()
    );
}

/// The desktop app has no console. There the break event cannot be sent, so nothing is asked,
/// no grace is waited (spec F10, D-F10-35), and the child gets no console window of its own.
#[cfg(windows)]
#[test]
fn without_a_console_nothing_is_asked_and_a_stop_is_still_certain() {
    use std::os::windows::process::CommandExt;
    use std::time::Instant;

    /// The system's flag for a process that has no console at all.
    const DETACHED_PROCESS: u32 = 0x0000_0008;

    let root = tempfile::tempdir().unwrap();
    let watch = Watch::new();
    let said = root.path().join("helper.err");
    let mut helper = Helper(
        helper(root.path(), &watch)
            .env(HELPER_STOPS, "1")
            .creation_flags(DETACHED_PROCESS)
            .stderr(std::fs::File::create(&said).unwrap())
            .spawn()
            .unwrap(),
    );
    let held = watch.accept(2);
    std::fs::write(root.path().join("go"), "").unwrap();

    let deadline = Instant::now() + support::SOON;
    let status = loop {
        if let Some(status) = helper.0.try_wait().unwrap() {
            break status;
        }
        assert!(
            Instant::now() < deadline,
            "the launching process did not finish"
        );
        std::thread::sleep(Duration::from_millis(20));
    };
    assert!(
        status.success(),
        "the launching process failed: {}",
        std::fs::read_to_string(&said).unwrap_or_default()
    );
    for (role, stream) in &held {
        assert!(gone(stream, GONE), "the {role} outlived its stop");
    }
}
