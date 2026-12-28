// SPDX-License-Identifier: Apache-2.0
//! What the helper may link, and where it may call the system directly (spec F04, D-F04-72,
//! A-F04-30).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The crates the elevated binary may never link, directly or through another crate: no
/// network client, no listener, no brain, no supervisor, no store, no run.
const FORBIDDEN: [&str; 9] = [
    "fire-net",
    "fire-brain",
    "fire-auth",
    "fire-server",
    "fire-engines",
    "fire-store",
    "fire-agent",
    "ureq",
    "rustls",
];

/// Every package the helper's build links, as cargo resolves it for this package alone: the
/// normal dependencies, with the features this package turns on and no others.
fn linked() -> Vec<String> {
    let tree = std::process::Command::new(env!("CARGO"))
        .current_dir(manifest_dir())
        .args([
            "tree",
            "--offline",
            "-p",
            "fire-helper",
            "-e",
            "normal",
            "--prefix",
            "none",
            "--format",
            "{p}",
        ])
        .output()
        .unwrap();
    assert!(
        tree.status.success(),
        "{}",
        String::from_utf8_lossy(&tree.stderr)
    );
    let mut names: Vec<String> = String::from_utf8_lossy(&tree.stdout)
        .lines()
        .filter_map(|line| line.split_whitespace().next().map(str::to_owned))
        .collect();
    names.sort();
    names.dedup();
    names
}

#[test]
fn the_helper_links_nothing_that_fetches_listens_or_supervises() {
    let linked = linked();
    assert!(
        linked.contains(&"fire-kb".to_owned()),
        "the walk found the helper's graph"
    );
    for forbidden in FORBIDDEN {
        assert!(
            !linked.contains(&forbidden.to_owned()),
            "fire-helper links `{forbidden}`, which D-F04-72 forbids"
        );
    }
    // The two crates it does use are named without their halves that would bring more: the
    // knowledge-base client without its network, the recipe engine without its executor.
    let manifest = std::fs::read_to_string(manifest_dir().join("Cargo.toml")).unwrap();
    let dependencies = manifest.split("[dev-dependencies]").next().unwrap();
    assert!(dependencies.contains("fire-kb = { path = \"../fire-kb\", default-features = false }"));
    assert!(dependencies.contains("fire-recipe = { workspace = true }"));
    assert!(!dependencies.contains("\"exec\""));
}

fn sources(dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, out);
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            let name = path
                .strip_prefix(manifest_dir())
                .unwrap()
                .to_string_lossy()
                .replace('\\', "/");
            out.push((name, std::fs::read_to_string(&path).unwrap()));
        }
    }
}

#[test]
fn unsafe_code_is_in_the_system_modules_alone() {
    let mut found = Vec::new();
    sources(&manifest_dir().join("src"), &mut found);
    assert_ne!(found.len(), 0);
    for (name, text) in found {
        if name.starts_with("src/sys/") {
            // Every unsafe block says why it is sound.
            for (at, _) in text.match_indices("unsafe {") {
                let before = &text[..at];
                let reason = before
                    .rfind("// SAFETY:")
                    .is_some_and(|safety| !before[safety..].contains("unsafe {"));
                assert!(
                    reason,
                    "{name}: an unsafe block without a `// SAFETY:` reason"
                );
            }
            continue;
        }
        assert!(
            !text.contains("unsafe {") && !text.contains("unsafe fn"),
            "{name} holds unsafe code; only `src/sys/` may"
        );
    }
}

/// The binary accepts nothing but a release signed with a key compiled into it (spec F04,
/// D-F04-76, D-F04-113, A-F04-53): the library's `accept` is pinned in `main.rs`, and only the
/// command's development stand-in of the operating system ever sets it lower.
#[test]
fn the_binary_accepts_only_a_built_in_release() {
    let main = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/main.rs"),
    )
    .unwrap();
    assert_eq!(
        main.matches("accept:").count(),
        1,
        "one helper, one setting"
    );
    assert!(main.contains("accept: fire_types::kb::TrustLevel::BuiltIn"));
    assert!(!main.contains("TrustLevel::Development"));
}
