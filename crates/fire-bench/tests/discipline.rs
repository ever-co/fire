// SPDX-License-Identifier: Apache-2.0
//! What the benchmark's crate cannot do (spec F06, D-F06-28): it is a client and a writer of
//! records, and nothing in its sources or its manifest lets it be more.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Every source file of the crate, with its code — a line's comment left out.
fn sources() -> Vec<(String, String)> {
    fn walk(base: &Path, dir: &Path, found: &mut Vec<(String, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(base, &path, found);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                let text = std::fs::read_to_string(&path).unwrap();
                let code: String = text
                    .lines()
                    .map(|line| line.split_once("//").map_or(line, |(code, _)| code))
                    .collect::<Vec<_>>()
                    .join("\n");
                let name = path
                    .strip_prefix(base)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                found.push((name, code));
            }
        }
    }
    let base = folder().join("src");
    let mut found = Vec::new();
    walk(&base, &base, &mut found);
    assert!(found.len() >= 4, "{}", found.len());
    found
}

#[test]
fn it_opens_no_listener_starts_no_process_and_takes_no_lock() {
    for (name, code) in sources() {
        for forbidden in [
            "TcpListener",
            "UdpSocket",
            "TcpStream",
            "std::process",
            "Command::new",
            "StateLock::acquire",
            "Supervisor",
            "std::env",
            "env::var",
            "unsafe",
            "std::fs::write",
            "File::create",
            "OpenOptions",
            "println!",
            "eprintln!",
        ] {
            assert!(!code.contains(forbidden), "src/{name} names `{forbidden}`");
        }
    }
}

#[test]
fn the_manifest_lists_exactly_what_a_client_and_a_recorder_needs() {
    let manifest = std::fs::read_to_string(folder().join("Cargo.toml")).unwrap();
    let section = manifest
        .split("[dependencies]")
        .nth(1)
        .unwrap()
        .split("[dev-dependencies]")
        .next()
        .unwrap();
    let names: BTreeSet<&str> = section
        .lines()
        .filter(|line| !line.trim_start().starts_with('#') && line.contains('='))
        .map(|line| line.split('=').next().unwrap().trim())
        .collect();
    let expected: BTreeSet<&str> = [
        "fire-kb",
        "fire-net",
        "fire-state",
        "fire-types",
        "serde_json",
    ]
    .into_iter()
    .collect();
    assert_eq!(names, expected);
    // The two that could reach a network are taken without the feature that does.
    for line in section
        .lines()
        .filter(|line| line.starts_with("fire-kb") || line.starts_with("fire-net"))
    {
        assert!(line.contains("default-features = false"), "{line}");
    }
}

#[test]
fn the_sources_name_no_engine_no_model_and_decide_nothing_about_a_machine() {
    // The figures a benchmark needs are the profile's, the release's or the caller's. The
    // numbers written in this crate are units and a client's own patience, each in a named
    // constant or a `Default` that says what it is.
    for (name, code) in sources() {
        let lower = code.to_lowercase();
        for word in [
            "is busy",
            "idle machine",
            "quiet",
            "too slow",
            "fast enough",
        ] {
            assert!(!lower.contains(word), "src/{name} judges with `{word}`");
        }
    }
    let record = std::fs::read_to_string(folder().join("src/record.rs")).unwrap();
    assert!(
        record.contains("evaluate(predicate, &facts"),
        "whether a requirement held is the profile's predicate, evaluated by the knowledge \
         base's own evaluator"
    );
}
