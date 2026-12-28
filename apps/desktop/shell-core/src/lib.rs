// SPDX-License-Identifier: Apache-2.0
//! Everything the Ever Fire desktop app decides, with no window and no operating system
//! (spec F16, D-F16-2).
//!
//! The desktop app is a shell around the page Fire serves: it finds the `fire` program beside
//! itself, works out from what `fire` says which of a few states it is in, shows Fire's page in a
//! window it keeps on Fire's origin, keeps a tray icon, notifies when Fire needs the person, and
//! keeps a sign-in entry of its own. Each of those is decided here, as a function of what it was
//! told; each effect — running `fire`, asking the local API, the clock, the tray, a notification,
//! the sign-in entry — is a trait the `shell` program implements and a test fakes.
//!
//! What it never does (D-F16-1): read or write the state root, hold the admin token, or carry
//! any logic of setup, the dashboard, sign-in or elevation.

#![forbid(unsafe_code)]

pub mod child;
pub mod documents;
pub mod fire;
pub mod handoff;
pub mod log;
pub mod navigation;
pub mod notify;
pub mod relaunch;
pub mod session;
pub mod sign_in;
pub mod state;
pub mod stream;
pub mod tray;
pub mod words;

#[cfg(test)]
mod fakes;
