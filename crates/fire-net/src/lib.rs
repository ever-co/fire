// SPDX-License-Identifier: Apache-2.0
//! Ever Fire's one HTTPS client (spec F03, D-F03-14; spec F17, D-F17-4).
//!
//! Everything Fire fetches over the network — a knowledge-base release today, a brain's answer
//! and a sign-in exchange later — comes through this crate, so there is one place where the
//! rules about addresses, caps, credentials and timeouts are written down and one TLS stack in
//! the binary.
//!
//! **What this crate does not do.** It takes no decision about *whether* an address may be
//! fetched. That judgement belongs to the caller, out of signed data: for the knowledge base it
//! is the host allowlist in `fire-kb`, which is checked against the manifest that was signed.
//! This crate only refuses what it can refuse on its own — a plain `http` address, a reply over
//! the cap, a status that is not a success — so a caller cannot accidentally weaken the check by
//! going around it.
//!
//! ## The stack, and why
//!
//! A blocking, pure-Rust client over a Rust TLS implementation, with the root certificates
//! compiled into the binary and a cryptography provider whose assembly and C are compiled from
//! source at build time. That last part is the one that looked impossible for a while, so it is
//! worth writing down plainly: **a build script that compiles C is not a vendor development
//! kit**. Every target is cross-built from Linux, and the build already carries two complete
//! C cross-compilers with their own headers and libc. What D-F17-4 rules out is a kit that
//! cannot be downloaded onto a Linux machine — Apple's or Microsoft's — and this stack needs
//! neither. The six targets are built and the binaries checked on every pull request.
//!
//! Roots are compiled in rather than read from the operating system's store, which is also what
//! keeps the stack the same on all six targets: reading the machine's store would need a system
//! framework on two of them, and that *would* be a vendor kit.

#![forbid(unsafe_code)]

#[cfg(feature = "https")]
mod client;
#[cfg(feature = "https")]
pub mod download;
#[cfg(feature = "https")]
mod error;
pub mod loopback;
#[cfg(any(test, feature = "test-support"))]
pub mod test_support;

#[cfg(feature = "https")]
pub use client::{
    Answer, Exchange, Fetch, HttpClient, LONGEST_FETCH, Posted, SLOWEST_LINE_BYTES_PER_S, Timeouts,
    fetch_deadline,
};
#[cfg(feature = "https")]
pub use error::{NetError, Result};
