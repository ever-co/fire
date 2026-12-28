// SPDX-License-Identifier: Apache-2.0
//! The checked-in OpenAPI document is the generated one (spec F12, D-F12-23; acceptance
//! A-F12-18).
//!
//! `openapi/fire-v1.json` is generated from the route table and the types that serve the
//! responses. This test fails when the file and the code differ, and rewrites the file when
//! `FIRE_UPDATE_SCHEMAS=1` is set — the same switch that rewrites `schemas/` (D-F01-9), so one
//! command refreshes every generated contract. A missing file is a failure, not a skip.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod support;

use std::path::PathBuf;

fn checked_in() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("openapi")
        .join("fire-v1.json")
}

#[test]
fn the_checked_in_description_is_the_generated_one() {
    let generated = fire_server::openapi::render(&fire_server::openapi::document());
    let path = checked_in();
    if std::env::var_os("FIRE_UPDATE_SCHEMAS").is_some_and(|value| value == "1") {
        std::fs::write(&path, &generated).unwrap();
    }
    let on_disk = std::fs::read_to_string(&path)
        .unwrap_or_else(|error| {
            panic!(
                "{} cannot be read ({error}); run the tests with FIRE_UPDATE_SCHEMAS=1 to write it",
                path.display()
            )
        })
        // A checkout may have turned the line endings into the platform's own.
        .replace("\r\n", "\n");
    assert!(
        on_disk == generated,
        "{} is not what the code generates; run the tests with FIRE_UPDATE_SCHEMAS=1 and commit \
         the result",
        path.display()
    );
}

#[test]
fn the_server_serves_the_description_it_was_built_from() {
    let root = support::state_root();
    let admin = support::admin_token(root.path());
    // With the default limits, which are the ones the checked-in file describes. A server
    // without a `Host` serves M4's description (D-F12-73); `writing.rs` checks that one with a
    // `Host` serves the checked-in file.
    let server = support::serve(root.path(), fire_server::Limits::default());
    let reply = support::get(server.port(), "/fire/v1/openapi.json", &admin);
    assert_eq!(reply.status, 200);
    let over_the_socket = fire_server::openapi::render(&reply.json());
    let generated = fire_server::openapi::render(&fire_server::openapi::read_only());
    assert_eq!(over_the_socket, generated);
    server.stop();
}

#[test]
fn the_description_names_every_class_and_reason_a_refusal_can_carry() {
    let document = fire_server::openapi::document();
    let classes = document["x-fire-errors"]["classes"].as_array().unwrap();
    for class in fire_server::ErrorClass::ALL {
        assert!(
            classes
                .iter()
                .any(|entry| entry["code"] == class.name() && entry["exit_code"] == class.number()),
            "{}",
            class.name()
        );
    }
    let reasons = document["x-fire-errors"]["reasons"].as_array().unwrap();
    for reason in fire_server::Reason::ALL {
        assert!(
            reasons.iter().any(|entry| entry["reason"] == reason.code()),
            "{}",
            reason.code()
        );
    }
    assert_eq!(document["x-fire-limits"]["max_body_bytes"], 0);
    assert_eq!(document["x-fire-limits"]["max_header_bytes"], 8192);
}
