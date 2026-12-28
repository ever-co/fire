// SPDX-License-Identifier: Apache-2.0
//! F12's threat-model suite, whole, against a server that serves the model endpoint too
//! (spec F11, A-F11-16).
//!
//! The suite is `security.rs`, compiled a second time: every test of it runs here against a
//! server built by the same helper, which mounts the endpoint for this target and for no
//! other (`support::mounted`). Nothing of the suite is copied, so nothing of it can be left
//! behind when it changes.

#[path = "security.rs"]
mod suite;
