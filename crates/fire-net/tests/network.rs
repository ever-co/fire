// SPDX-License-Identifier: Apache-2.0
//! What can only be proven against a real server.
//!
//! These are ignored by default, because a test suite that needs a route out of the machine is a
//! test suite that fails for the wrong reason. Run them with `cargo test -p fire-net -- --ignored`
//! when the question is whether the TLS stack in *this* binary actually completes a handshake.
//!
//! The ordinary suite proves everything that can be proven without a server; the six target
//! builds in CI prove the stack links; this proves it works.

use std::time::Duration;

use fire_net::{Fetch, HttpClient, Timeouts};

/// A host that serves a small, stable file over TLS and is not Fire's own infrastructure, so the
/// test says something about the stack rather than about our servers being up.
const SMALL_FILE: &str = "https://index.crates.io/config.json";

fn client() -> HttpClient {
    HttpClient::with_timeouts(
        "fire-net-test/0",
        Timeouts {
            connect: Duration::from_secs(10),
            total: Duration::from_secs(30),
        },
    )
}

#[test]
#[ignore = "needs a route out of the machine"]
fn it_completes_a_handshake_and_returns_the_bytes() {
    let bytes = client()
        .get(&Fetch {
            url: SMALL_FILE,
            max_bytes: 64 * 1024,
            token: None,
        })
        .unwrap_or_else(|error| panic!("{error}"));
    assert_ne!(bytes.len(), 0);
}

#[test]
#[ignore = "needs a route out of the machine"]
fn a_cap_below_the_file_is_a_refusal_and_not_a_short_read() {
    let error = client()
        .get(&Fetch {
            url: SMALL_FILE,
            max_bytes: 4,
            token: None,
        })
        .unwrap_err();
    assert_eq!(error.kind(), "too-large");
}

#[test]
#[ignore = "needs a route out of the machine"]
fn a_status_that_is_not_a_success_is_reported_as_itself() {
    let error = client()
        .get(&Fetch {
            url: "https://index.crates.io/this-is-not-there",
            max_bytes: 1024,
            token: None,
        })
        .unwrap_err();
    assert_eq!(error.kind(), "status");
}
