// SPDX-License-Identifier: Apache-2.0
//! The helper's libraries come from the system folder (spec F17, D-F17-87).

#![cfg(windows)]
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

/// System libraries a program of Fire names, and that Windows looks for beside a program first.
const NAMES: [&str; 13] = [
    "bcrypt", "dxgi", "iphlpapi", "ktmw32", "netapi32", "netutils", "pdh", "powrprof", "samcli",
    "secur32", "sspicli", "userenv", "version",
];

#[test]
fn a_library_beside_the_helper_is_not_taken() {
    let folder = tempfile::tempdir().unwrap();
    let helper = folder.path().join("fire-helper.exe");
    std::fs::copy(env!("CARGO_BIN_EXE_fire-helper"), &helper).unwrap();
    for name in NAMES {
        // No library at all: a program that took it would not start.
        let file = folder.path().join(format!("{name}.dll"));
        std::fs::write(file, "not a library").unwrap();
    }
    // With no argument the helper says what it expects, and ends with 2.
    let ended = Command::new(&helper).output().unwrap();
    assert_eq!(
        ended.status.code(),
        Some(2),
        "{}",
        String::from_utf8_lossy(&ended.stderr)
    );
}
