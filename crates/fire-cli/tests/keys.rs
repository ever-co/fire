// SPDX-License-Identifier: Apache-2.0
//! `fire keys` and `fire status` against a temporary state root (spec F15, D-F15-16 and
//! D-F15-17).
//!
//! A key's text is in one place, the output of the `create` that made it. These tests hold it
//! in a variable to look for it where it must not be, and never put it into a message a
//! failing test would print.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

/// A `fire` command with the variables that could point at a real state root removed.
fn fire(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fire"))
        .env_remove("FIRE_STATE_DIR")
        .env_remove("FIRE_SCOPE")
        .stdin(Stdio::null())
        .args(args)
        .arg("--state-dir")
        .arg(root)
        .output()
        .unwrap()
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("the process exited by itself")
}

fn out(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn document(output: &Output) -> Value {
    serde_json::from_str(out(output).trim_end()).expect("one JSON document")
}

/// Whether any file under `folder` holds `text`.
fn held_anywhere(folder: &Path, text: &str) -> bool {
    std::fs::read_dir(folder).unwrap().any(|entry| {
        let path = entry.unwrap().path();
        if path.is_dir() {
            held_anywhere(&path, text)
        } else {
            String::from_utf8_lossy(&std::fs::read(&path).unwrap()).contains(text)
        }
    })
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

fn initialised() -> tempfile::TempDir {
    let root = tempfile::tempdir().unwrap();
    assert_eq!(code(&fire(root.path(), &["state", "init"])), 0);
    root
}

#[test]
fn a_key_is_shown_once_and_is_nowhere_else() {
    let root = initialised();
    let root = root.path();
    let none = fire(root, &["keys", "list", "--json"]);
    assert_eq!(code(&none), 0);
    assert_eq!(document(&none)["keys"], serde_json::json!([]));

    let made = fire(root, &["keys", "create", "laptop", "--json"]);
    assert_eq!(code(&made), 0);
    let made = document(&made);
    let (id, key) = (
        made["key_id"].as_str().unwrap().to_owned(),
        made["key"].as_str().unwrap().to_owned(),
    );
    assert_eq!(made["name"], "laptop");
    assert!(key.len() > 40, "a key is long enough to be one");
    // Fire keeps a digest: the key's text is in no file of the state root.
    assert!(!held_anywhere(root, &key), "the key's text was written");

    // Listed by its id and its name, as text and as a document, and never by its text.
    for flags in [&["keys", "list"][..], &["keys", "list", "--json"]] {
        let listed = fire(root, flags);
        assert_eq!(code(&listed), 0);
        let said = out(&listed);
        assert!(said.contains(&id) && said.contains("laptop"));
        assert!(!said.contains(&key), "a list showed a key's text");
        assert!(!said.contains("sha256"), "a list showed a key's digest");
    }

    // A second key is another key; the text way prints it on a line of its own.
    let second = fire(root, &["keys", "create", "phone"]);
    assert_eq!(code(&second), 0);
    let said = out(&second);
    let other = said.lines().next().unwrap().to_owned();
    assert!(other != key && other.len() == key.len());
    assert!(said.contains("the only time it is shown"));
    assert!(!held_anywhere(root, &other), "the key's text was written");

    // Revoked: it stays listed, as revoked; revoking it again changes nothing.
    let revoked = fire(root, &["keys", "revoke", &id, "--json"]);
    assert_eq!(code(&revoked), 0);
    let at = document(&revoked)["revoked"].clone();
    assert!(at.is_string());
    assert!(!out(&revoked).contains(&key));
    let again = fire(root, &["keys", "revoke", &id, "--json"]);
    assert_eq!(code(&again), 0);
    assert_eq!(document(&again)["revoked"], at);
    let listed = document(&fire(root, &["keys", "list", "--json"]));
    let keys = listed["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 2);
    assert_eq!(keys[0]["revoked"], at);
    assert!(keys[1].get("revoked").is_none());

    // What is no key, and what is no name.
    assert_eq!(code(&fire(root, &["keys", "revoke", "nothing"])), 2);
    let unknown = id.replace(|c: char| c.is_ascii_digit(), "0");
    assert_eq!(code(&fire(root, &["keys", "revoke", &unknown])), 2);
    assert_eq!(code(&fire(root, &["keys", "create", ""])), 2);
    assert_eq!(code(&fire(root, &["keys", "create"])), 2);
}

#[test]
fn a_root_that_is_not_there_has_no_keys_and_no_status() {
    let work = tempfile::tempdir().unwrap();
    let root = work.path().join("state");
    for args in [
        &["keys", "list", "--json"][..],
        &["keys", "create", "a", "--json"],
        &["status", "--json"],
    ] {
        let refused = fire(&root, args);
        assert_eq!(code(&refused), 3);
        assert_eq!(document(&refused)["error"]["code"], "state_not_initialised");
    }
    assert!(!root.exists(), "the state root was created");
}

#[test]
fn while_another_process_holds_the_state_root_a_key_is_neither_made_nor_revoked() {
    let root = initialised();
    let root = root.path();
    let made = document(&fire(root, &["keys", "create", "before", "--json"]));
    let id = made["key_id"].as_str().unwrap().to_owned();

    let holder = Started(
        Command::new(env!("CARGO_BIN_EXE_fire"))
            .env_remove("FIRE_STATE_DIR")
            .env_remove("FIRE_SCOPE")
            .args([
                "state",
                "hold",
                "--seconds",
                "3600",
                "--json",
                "--state-dir",
            ])
            .arg(root)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let pid = u64::from(holder.0.id());
    // Wait for the lock to be held by that process, however long its start takes.
    let asked = Instant::now();
    loop {
        let status = document(&fire(root, &["status", "--json"]));
        if status["lock"]["state"] == "held" && status["lock"]["holder_pid"] == pid {
            assert_eq!(status["lock"]["purpose"], "hold");
            break;
        }
        assert!(
            asked.elapsed() < Duration::from_secs(120),
            "the holder never took the lock"
        );
        std::thread::sleep(Duration::from_millis(50));
    }

    for args in [
        &["keys", "create", "during", "--json"][..],
        &["keys", "revoke", &id, "--json"],
    ] {
        let refused = fire(root, args);
        assert_eq!(code(&refused), 4);
        let error = &document(&refused)["error"];
        assert_eq!(error["code"], "state_locked");
        assert_eq!(error["holder_pid"], pid);
        let said = error["message"].as_str().unwrap();
        assert!(said.contains("before the server starts or after it stops"));
    }
    // A list reads, takes no lock, and shows that nothing was made or revoked meanwhile.
    let listed = document(&fire(root, &["keys", "list", "--json"]));
    let keys = listed["keys"].as_array().unwrap();
    assert_eq!(keys.len(), 1);
    assert!(keys[0].get("revoked").is_none());

    // Ended by the handle this test holds, and waited for.
    drop(holder);
    assert_eq!(code(&fire(root, &["keys", "revoke", &id])), 0);
}

#[test]
fn status_of_a_root_with_nothing_set_up_says_so_and_writes_nothing() {
    let root = initialised();
    let root = root.path();
    let names = |folder: &Path| -> Vec<String> {
        let mut names: Vec<String> = std::fs::read_dir(folder)
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
    };
    let before = names(root);
    let status = fire(root, &["status", "--json"]);
    assert_eq!(code(&status), 0);
    let status = document(&status);
    assert_eq!(status["lock"]["state"], "free");
    assert_eq!(status["instances"], serde_json::json!([]));
    assert!(status.get("active").is_none());
    assert!(status.get("interrupted_run").is_none());
    let said = out(&fire(root, &["status"]));
    assert!(said.contains("set up:      nothing"), "{said}");
    assert!(said.contains("none is registered"), "{said}");
    assert_eq!(names(root), before, "a status wrote something");
}
