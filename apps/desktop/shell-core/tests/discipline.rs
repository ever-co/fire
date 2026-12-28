// SPDX-License-Identifier: Apache-2.0
//! What the desktop app's sources and manifests may hold (spec F16, D-F16-1, D-F16-2, D-F16-23;
//! A-F16-1, A-F16-15).

#![allow(clippy::unwrap_used, missing_docs)]

use std::path::{Path, PathBuf};

fn desktop() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .to_path_buf()
}

fn read(path: &Path) -> String {
    std::fs::read_to_string(path).unwrap().replace("\r\n", "\n")
}

/// The code of a Rust source, before its tests.
fn code(path: &Path) -> String {
    read(path).split("#[cfg(test)]").next().unwrap().to_owned()
}

fn sources(folder: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(sources(&path));
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            found.push(path);
        }
    }
    found
}

#[test]
fn the_manifests_name_only_fire_types_and_fire_net_without_defaults() {
    let root = desktop();
    for manifest in ["Cargo.toml", "shell-core/Cargo.toml", "shell/Cargo.toml"] {
        let text = read(&root.join(manifest));
        for line in text
            .lines()
            .filter(|line| line.trim_start().starts_with("fire-"))
        {
            let name = line.trim_start().split([' ', '=']).next().unwrap();
            assert!(
                ["fire-types", "fire-net"].contains(&name),
                "{manifest}: {line}"
            );
            if name == "fire-net" && !line.contains("features = [\"test-support\"]") {
                assert!(
                    line.contains("workspace = true") || line.contains("default-features = false"),
                    "{manifest}: {line}"
                );
            }
        }
    }
    let workspace = read(&root.join("Cargo.toml"));
    assert!(
        workspace
            .contains("fire-net = { path = \"../../crates/fire-net\", default-features = false }")
    );
}

#[test]
fn the_root_workspace_excludes_apps_desktop() {
    let root = read(&desktop().join("../../Cargo.toml"));
    assert!(
        root.contains("exclude = [\"apps/desktop\"]"),
        "the root workspace does not exclude apps/desktop"
    );
}

#[test]
fn shell_core_forbids_unsafe_code() {
    let lib = read(&desktop().join("shell-core/src/lib.rs"));
    assert!(lib.contains("#![forbid(unsafe_code)]"));
}

#[test]
fn every_sentence_is_in_the_catalogue() {
    // A sentence is a string that starts with a capital and holds a space; outside `words.rs`, the
    // shell-core sources hold none of their own (the tests, after `#[cfg(test)]`, aside).
    let core = desktop().join("shell-core/src");
    for path in sources(&core) {
        if path.ends_with("words.rs") {
            continue;
        }
        let source = code(&path);
        for literal in source.split('"').skip(1).step_by(2) {
            let sentence =
                literal.chars().next().is_some_and(char::is_uppercase) && literal.contains(' ');
            assert!(!sentence, "{}: {literal:?}", path.display());
        }
    }
}
