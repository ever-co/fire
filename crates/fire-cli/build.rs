// SPDX-License-Identifier: Apache-2.0
//! Captures what `fire --version` reports: the commit, the target triple, the build profile and
//! the release channel (spec F15, D-F15-5).
//!
//! The commit comes from `FIRE_GIT_COMMIT` when it is set, otherwise from the repository,
//! otherwise it is `unknown` — a build from a source archive without a repository must succeed.

#![allow(clippy::print_stdout)]

use std::env;
use std::path::Path;
use std::process::Command;

/// How many characters of the commit are shown.
const COMMIT_LEN: usize = 12;

fn main() {
    println!("cargo::rerun-if-env-changed=FIRE_GIT_COMMIT");
    println!("cargo::rerun-if-env-changed=FIRE_CHANNEL");
    println!("cargo::rerun-if-env-changed=FIRE_BUILD_VERSION");

    let commit = env_value("FIRE_GIT_COMMIT")
        .or_else(|| git(&["rev-parse", "HEAD"]))
        .map_or_else(
            || "unknown".to_owned(),
            |commit| commit.chars().take(COMMIT_LEN).collect(),
        );
    let channel = env_value("FIRE_CHANNEL")
        .filter(|channel| matches!(channel.as_str(), "stable" | "beta" | "edge"))
        .unwrap_or_else(|| "edge".to_owned());

    // The version the pipeline stamps: the workspace's on `stable`, `-beta.<n>` and `-edge.<n>`
    // after it on the others; a build outside the pipeline is `-dev`, which sorts before every
    // release of the same number (spec F17, D-F17-23).
    let package = env_value("CARGO_PKG_VERSION").unwrap_or_else(|| "0.0.0".to_owned());
    let version = env_value("FIRE_BUILD_VERSION")
        .filter(|stamped| {
            stamped.starts_with(&package)
                && stamped
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        })
        .unwrap_or_else(|| format!("{package}-dev"));
    println!("cargo::rustc-env=FIRE_BUILD_VERSION={version}");
    println!("cargo::rustc-env=FIRE_BUILD_COMMIT={commit}");
    println!("cargo::rustc-env=FIRE_BUILD_CHANNEL={channel}");
    println!(
        "cargo::rustc-env=FIRE_BUILD_TARGET={}",
        env_value("TARGET").unwrap_or_else(|| "unknown".to_owned())
    );
    println!(
        "cargo::rustc-env=FIRE_BUILD_PROFILE={}",
        env_value("PROFILE").unwrap_or_else(|| "unknown".to_owned())
    );

    // Rebuild when the checked-out commit changes. Only paths that exist are named: a missing
    // path would make the script run on every build.
    if let Some(git_dir) = git(&["rev-parse", "--absolute-git-dir"]) {
        for name in ["HEAD", "logs/HEAD"] {
            let path = Path::new(&git_dir).join(name);
            if path.exists() {
                println!("cargo::rerun-if-changed={}", path.display());
            }
        }
    }
}

fn env_value(name: &str) -> Option<String> {
    env::var(name).ok().filter(|value| !value.trim().is_empty())
}

/// Runs `git` in the crate's folder; `None` when there is no `git` or no repository.
fn git(args: &[&str]) -> Option<String> {
    let folder = env::var("CARGO_MANIFEST_DIR").ok()?;
    let output = Command::new("git")
        .args(args)
        .current_dir(folder)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8(output.stdout).ok()?;
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_owned())
}
