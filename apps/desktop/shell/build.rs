// SPDX-License-Identifier: Apache-2.0
//! The program's build (spec F16, D-F16-9): the configuration and the shell's pages are built in,
//! and the local commands get permissions of their own, so that a capability grants each by name
//! and the framework refuses every command of a page no capability names.
//!
//! It also stamps the version the program says it is (D-F16-33): the one the pipeline stamps
//! into `fire` (`FIRE_BUILD_VERSION`), so that the shell and the `fire` of one release agree and
//! the shell does not take its own release's `fire` for a newer one (D-F16-16).

#![allow(clippy::print_stdout)]

fn main() {
    println!("cargo::rerun-if-env-changed=FIRE_BUILD_VERSION");
    // The same rule as `fire`'s own build (spec F17, D-F17-23, D-F17-56): the stamped version
    // when it is one of this package's, and `-dev` outside the pipeline.
    let package = std::env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.0.0".to_owned());
    let version = std::env::var("FIRE_BUILD_VERSION")
        .ok()
        .map(|stamped| stamped.trim().to_owned())
        .filter(|stamped| {
            stamped.starts_with(&package)
                && stamped
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-'))
        })
        .unwrap_or_else(|| format!("{package}-dev"));
    println!("cargo::rustc-env=EVER_FIRE_DESKTOP_VERSION={version}");

    let commands = &[
        "set_up_fire",
        "start_fire",
        "try_again",
        "open_in_browser",
        "about",
        "initial_state",
        "live_status",
        "live_connect",
        "live_offline",
        "live_continue",
    ];
    tauri_build::try_build(
        tauri_build::Attributes::new()
            .app_manifest(tauri_build::AppManifest::new().commands(commands)),
    )
    .unwrap_or_else(|error| panic!("the desktop app's build failed: {error:#}"));
}
