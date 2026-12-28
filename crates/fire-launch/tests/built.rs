// SPDX-License-Identifier: Apache-2.0
//! The launcher is built with the workspace's tests (spec F17, D-F17-73).
//!
//! The fake controller's scenarios at system scope place the built `fire` as an installer does,
//! with `fire-launch.exe` beside it on Windows, where the service is registered through the
//! launcher (D-F17-68, D-F17-69). Cargo builds a package's programs for its own integration tests
//! only, so this test is what makes `cargo test --workspace` build `fire-launch` on a fresh target
//! folder, before any scenario runs.

#[test]
fn the_launcher_is_built_for_the_scenarios_that_place_it() {
    let launcher = std::path::Path::new(env!("CARGO_BIN_EXE_fire-launch"));
    assert!(launcher.is_file(), "{} is not built", launcher.display());
}
