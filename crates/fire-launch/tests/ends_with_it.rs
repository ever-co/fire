// SPDX-License-Identifier: Apache-2.0
//! The per-user launcher and what it started end together (spec F17, D-F17-83, A-F17-39).
//!
//! The task scheduler ends a task by ending the program the task started — the launcher — and
//! nothing that program started. This test does the same to the built launcher: it is placed in
//! a folder of the test's beside a stand-in `fire.exe` that listens on the loopback address and
//! starts a second program that listens too, as a server starts its engines. The launcher is
//! then ended as the task scheduler ends it, and both listeners must be gone.
//!
//! The stand-in is this test program itself, copied as `fire.exe`: started with the name of
//! [`stand_in`], it plays the part the test's variables name. Windows only — the launcher does
//! nothing on another system.

#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// Which part a stand-in plays: `server`, `engine` or `exits`. Not set: [`stand_in`] is a test
/// like any other, and does nothing.
const PART: &str = "FIRE_LAUNCH_TEST_PART";
/// The folder a stand-in writes its port into.
const FOLDER: &str = "FIRE_LAUNCH_TEST_FOLDER";
/// How long a stand-in listens before it ends by itself, so a failing test leaves nothing
/// running for long.
const STAND_IN_LIFE: Duration = Duration::from_secs(60);

/// The stand-in's own entry: what the copied test program runs as `fire.exe`.
#[test]
fn stand_in() {
    let Ok(playing) = std::env::var(PART) else {
        return;
    };
    if playing == "exits" {
        std::process::exit(7);
    }
    let folder = PathBuf::from(std::env::var(FOLDER).unwrap());
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    // What a server starts: a program of its own, which must end with the launcher too.
    let mut engine = (playing == "server").then(|| {
        Command::new(std::env::current_exe().unwrap())
            .args(["stand_in", "--exact", "--nocapture"])
            .env(PART, "engine")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap()
    });
    // Written whole, then named: the test reads a port, never half of one.
    let written = folder.join(format!("{playing}.port.new"));
    std::fs::write(&written, port.to_string()).unwrap();
    std::fs::rename(&written, folder.join(format!("{playing}.port"))).unwrap();
    let end = Instant::now() + STAND_IN_LIFE;
    while Instant::now() < end {
        let _ = listener.accept();
        std::thread::sleep(Duration::from_millis(20));
    }
    // Reached only when nothing ended this stand-in: a failing test leaves nothing behind.
    if let Some(engine) = engine.as_mut() {
        let _ = engine.kill();
        let _ = engine.wait();
    }
}

/// A folder of the test's with the built launcher and, beside it, this program as `fire.exe`.
fn placed() -> tempfile::TempDir {
    let folder = tempfile::tempdir().unwrap();
    std::fs::copy(
        env!("CARGO_BIN_EXE_fire-launch"),
        folder.path().join("fire-launch.exe"),
    )
    .unwrap();
    std::fs::copy(
        std::env::current_exe().unwrap(),
        folder.path().join("fire.exe"),
    )
    .unwrap();
    folder
}

/// The placed launcher, started with the stand-in's name as the arguments it hands on.
fn launch(folder: &Path, playing: &str) -> Child {
    Command::new(folder.join("fire-launch.exe"))
        .args(["stand_in", "--exact", "--nocapture"])
        .env(PART, playing)
        .env(FOLDER, folder)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap()
}

/// The port a stand-in wrote, once it listens.
fn port_of(folder: &Path, playing: &str) -> u16 {
    let file = folder.join(format!("{playing}.port"));
    let end = Instant::now() + Duration::from_secs(30);
    loop {
        if let Ok(text) = std::fs::read_to_string(&file) {
            return text.trim().parse().unwrap();
        }
        assert!(
            Instant::now() < end,
            "the {playing} stand-in never listened"
        );
        std::thread::sleep(Duration::from_millis(50));
    }
}

fn listens(port: u16) -> bool {
    TcpStream::connect_timeout(
        &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
        Duration::from_millis(500),
    )
    .is_ok()
}

/// D-F17-83 (A-F17-39): ending the launcher — all the task scheduler does to end the task — ends
/// the server it started and what that server started.
#[test]
fn what_the_launcher_started_ends_with_it() {
    let folder = placed();
    let mut launcher = launch(folder.path(), "server");
    let server = port_of(folder.path(), "server");
    let engine = port_of(folder.path(), "engine");
    assert!(listens(server) && listens(engine));

    launcher.kill().unwrap();
    launcher.wait().unwrap();

    let end = Instant::now() + Duration::from_secs(10);
    while (listens(server) || listens(engine)) && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(
        !listens(server),
        "the server the launcher started still listens after the launcher was ended"
    );
    assert!(
        !listens(engine),
        "what the server started still listens after the launcher was ended"
    );
}

/// D-F17-34: the launcher still exits with the code of the program it started, so the task's
/// restart rule sees the server's exit.
#[test]
fn the_launcher_exits_with_the_code_of_what_it_started() {
    let folder = placed();
    let status = launch(folder.path(), "exits").wait().unwrap();
    assert_eq!(status.code(), Some(7));
}
