// SPDX-License-Identifier: Apache-2.0
//! The bounds of the mechanism (spec F05, D-F05-31).
//!
//! None of these says anything about a model, an engine or a host: each bounds what Fire's
//! own code does while it downloads. They are one value, so that a test can tighten one and
//! nothing reads a second copy.

use std::time::Duration;

/// The limits of a download.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// How many redirects one download may be sent through. One more is refused as a redirect
    /// that is not allowed.
    pub redirects: u32,
    /// How long a connection, its handshake included, may take to be made.
    pub connect: Duration,
    /// How long nothing may arrive. It bounds a stall, never the download: the whole may take
    /// as long as it takes while bytes keep arriving.
    pub idle: Duration,
    /// How much is read at once, in bytes: how often the cancel flag and the rate cap are
    /// looked at, and how often progress is reported.
    pub block_bytes: usize,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            redirects: 5,
            connect: Duration::from_secs(15),
            idle: Duration::from_secs(60),
            block_bytes: 64 * 1024,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_the_ones_the_spec_states() {
        let limits = Limits::default();
        assert_eq!(limits.redirects, 5);
        assert_eq!(limits.connect, Duration::from_secs(15));
        assert_eq!(limits.idle, Duration::from_secs(60));
        assert_eq!(limits.block_bytes, 65_536);
    }
}
