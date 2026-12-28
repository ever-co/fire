// SPDX-License-Identifier: Apache-2.0
//! Fire's own releases: verifying them, installing and updating Fire, and the per-user service
//! (spec F17 §9).
//!
//! Nothing here installs, registers or replaces anything by itself on the machine that builds
//! it: every effect on a system goes through a trait with a recording fake, and the tests run
//! in temporary folders (spec F17, §9's first rule).

#![forbid(unsafe_code)]

pub mod apply;
pub mod check;
pub mod error;
pub mod install;
pub mod keys;
pub mod preflight;
pub mod records;
pub mod register;
pub mod release;
pub mod service;
pub mod source;
pub mod spawn;
pub mod stage;
pub mod status;
pub mod swap;
pub mod verify;
pub mod version;
pub mod watch;

pub use error::{Class, Reason, Result, UpdateError};

/// Lower-case hexadecimal.
pub(crate) fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}
