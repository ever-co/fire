// SPDX-License-Identifier: Apache-2.0
//! Finds the commit this harness is built from, so that the gate can say which Fire it ran.
//!
//! An expected plan is true of one release read by one Fire (spec F09, D-F09-35). The release
//! numbers itself; this is the other half. The commit comes from `FIRE_GIT_COMMIT` when it is
//! set, otherwise from the repository, otherwise it is `unknown` — a build from a source archive
//! must succeed, and then says that it does not know.

#![allow(clippy::print_stdout)]

use std::env;
use std::path::Path;
use std::process::Command;

/// How many characters of the commit are shown, as `fire --version` shows them.
const COMMIT_LEN: usize = 12;

fn main() {
    println!("cargo::rerun-if-env-changed=FIRE_GIT_COMMIT");
    let commit = env::var("FIRE_GIT_COMMIT")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .or_else(|| git(&["rev-parse", "HEAD"]))
        .map_or_else(
            || "unknown".to_owned(),
            |commit| commit.chars().take(COMMIT_LEN).collect(),
        );
    println!("cargo::rustc-env=FIRE_EVAL_COMMIT={commit}");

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
