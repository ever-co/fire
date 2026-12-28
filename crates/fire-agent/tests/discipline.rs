// SPDX-License-Identifier: Apache-2.0
//! The rules this crate must keep, checked against its own manifest and its own sources
//! (spec F09, D-F09-4 and A-F09-4).
//!
//! The crate's promise for this milestone is that a run ends at a plan and nothing on the
//! machine has changed. Most of that is the shape of the code: the machine's ports cannot change
//! anything, and `Stage` has no member after `REVIEW`. What the shape cannot close is the doors
//! its own dependencies leave open — they are trusted crates that can do more than this crate
//! asks of them. These tests are what notices one of those doors being used by someone who did
//! not read the spec.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::PathBuf;

/// Every `.rs` file under `src/`, with its path relative to it.
fn sources() -> Vec<(String, String)> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    let mut queue = vec![root.clone()];
    while let Some(folder) = queue.pop() {
        let entries = std::fs::read_dir(&folder)
            .unwrap_or_else(|error| panic!("{} cannot be listed: {error}", folder.display()));
        for entry in entries {
            let path = entry.unwrap().path();
            if path.is_dir() {
                queue.push(path);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                let name = path
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push((name, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    assert!(
        files.len() >= 10,
        "the crate has at least ten source files; found {}",
        files.len()
    );
    files
}

/// The files that are compiled only for tests, as a whole.
const TEST_ONLY: [&str; 2] = ["testing.rs", "agent_tests.rs"];

/// The code a build ships: everything before the file's own tests.
fn shipped(name: &str, text: &str) -> String {
    if TEST_ONLY.contains(&name) {
        return String::new();
    }
    text.split_once("#[cfg(test)]")
        .map_or(text, |(production, _)| production)
        .to_owned()
}

/// The one module that may hold the state root's handle and write through it.
const FILES_MODULE: &str = "files.rs";

#[test]
fn nothing_but_the_run_files_module_touches_the_state_root() {
    // F01's handles for the state root. Holding one is the capability to write under it.
    let handles = ["StateDir", "StateLock", "RunStore", "RunHandle", "RelPath"];
    for (name, text) in sources() {
        if name == FILES_MODULE {
            continue;
        }
        let shipped = shipped(&name, &text);
        for handle in handles {
            assert!(
                !shipped.contains(handle),
                "{name} names `{handle}`; only {FILES_MODULE} may hold the state root (D-F09-4)"
            );
        }
    }
}

#[test]
fn no_module_reaches_for_a_file_a_process_a_socket_or_the_environment() {
    let forbidden = [
        "std::fs",
        "std::process",
        "std::net",
        "std::env",
        "std::os",
        "File::",
        "Command::",
        "TcpStream",
        "UdpSocket",
    ];
    for (name, text) in sources() {
        // Not even the run-files module opens a file: it goes through F01's run store.
        let shipped = shipped(&name, &text);
        for needle in forbidden {
            assert!(
                !shipped.contains(needle),
                "{name} uses `{needle}`; this crate reads and writes through its ports only \
                 (D-F09-4)"
            );
        }
    }
}

#[test]
fn the_doors_its_dependencies_leave_open_stay_shut() {
    // The knowledge-base store and its sync write under `kb/`; the local sidecar starts a
    // process; a transport opens a connection. None of them is this crate's to use.
    let forbidden = [
        "KbStore",
        "fire_kb::sync",
        "fire_kb::store",
        "SyncOptions",
        "BundleSource",
        "DirSource",
        "ReleaseAssetSource",
        "LocalBrain",
        "Sidecar",
        "ArtifactSource",
        "LaunchTemplate",
        "Transport",
        "fire_brain::open",
        "fire_brain::registry",
        "SecretStore",
    ];
    for (name, text) in sources() {
        let shipped = shipped(&name, &text);
        for needle in forbidden {
            assert!(
                !shipped.contains(needle),
                "{name} names `{needle}`, which can fetch, start or store something; the machine \
                 has no use for it before execution exists (D-F09-4)"
            );
        }
    }
}

#[test]
fn the_manifest_links_nothing_that_can_probe_fetch_or_sign_in() {
    let manifest =
        std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("Cargo.toml"))
            .unwrap();
    // The comment lines explain the rule and may name what is absent; the dependency lines may
    // not.
    let dependencies: String = manifest
        .lines()
        .filter(|line| !line.trim_start().starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    for forbidden in [
        "fire-probe",
        "fire-net",
        "fire-auth",
        "fire-cli",
        "ureq",
        "rustls",
        "tokio",
    ] {
        assert!(
            !dependencies.contains(forbidden),
            "the manifest depends on `{forbidden}` (D-F09-4)"
        );
    }
    // The knowledge-base client is linked without its network transport, or not at all.
    for line in dependencies.lines().filter(|line| line.contains("fire-kb")) {
        assert!(
            line.contains("default-features = false"),
            "`fire-kb` must be linked without its default features, which carry the network \
             transport: {line}"
        );
    }
}

#[test]
fn the_states_after_review_are_named_only_where_their_rules_are() {
    // M3 carries a plan out (D-F09-50), and this crate still carries nothing out itself: it
    // has no port for a download, a step or a process. The states of execution are named in
    // two places and nowhere else — the function that refuses to read them as a stage of
    // planning, and the module that holds the rules for what follows the review.
    let carried = [
        "RunState::Execute",
        "RunState::Bench",
        "RunState::Tune",
        "RunState::Verify",
        "RunState::Publish",
        "RunState::Done",
    ];
    // The states this milestone still does not have are named only where they are refused.
    let later = [
        "RunState::WaitingApproval",
        "RunState::WaitingReboot",
        "RunState::RollingBack",
    ];
    for (name, text) in sources() {
        if name == "stage.rs" {
            continue;
        }
        let shipped = shipped(&name, &text);
        for state in later {
            assert!(
                !shipped.contains(state),
                "{name} names `{state}`, a state this milestone does not have (D-F09-2)"
            );
        }
        if name == "execute.rs" {
            continue;
        }
        for state in carried {
            assert!(
                !shipped.contains(state),
                "{name} names `{state}`: the rules for what follows the review are in \
                 `execute.rs` and nowhere else (D-F09-50)"
            );
        }
    }
}
