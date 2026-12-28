// SPDX-License-Identifier: Apache-2.0
//! The parser of outside input this crate keeps private, as a function over bytes for the fuzz
//! harness (spec F20, D-F20-14 and D-F20-37). Compiled only with the `fuzz` feature, which only
//! `fire-fuzz` turns on; nothing here is part of the server's behaviour.

/// The request head as the listener parses it: the default limits, both planes mounted, so
/// that the data plane's and the writers' checks are reached too.
pub fn request_head(bytes: &[u8]) {
    crate::http::request::parse_for_fuzz(bytes);
}
