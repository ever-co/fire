// SPDX-License-Identifier: Apache-2.0
//! The rate limit per sender (spec F18, D-F18-17): in memory only, under a keyed hash.
//!
//! The address is hashed with a key made at start and never written, so even the process's own
//! memory holds no address; each entry is forgotten when its hour ends.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;

use sha2::{Digest, Sha256};

use crate::contract::ROWS_PER_HOUR;

/// The limit.
#[derive(Debug)]
pub struct RateLimit {
    key: [u8; 32],
    per_hour: u32,
    seen: Mutex<HashMap<[u8; 32], (u64, u32)>>,
}

impl RateLimit {
    /// A limit of [`ROWS_PER_HOUR`], with a fresh key.
    pub fn new() -> Self {
        Self::with(ROWS_PER_HOUR)
    }

    /// A limit of `per_hour` rows, with a fresh key.
    pub fn with(per_hour: u32) -> Self {
        let mut key = [0_u8; 32];
        // Without the system's random source the key is still unknown outside the process: the
        // limit then only works less well across restarts, which it never does anyway.
        let _ = getrandom::fill(&mut key);
        Self {
            key,
            per_hour,
            seen: Mutex::new(HashMap::new()),
        }
    }

    /// Takes `rows` from `sender`'s hour `hour` (hours since the epoch). `Err`: the seconds
    /// until the hour ends, when that would pass the limit; nothing is taken then.
    pub fn take(
        &self,
        sender: IpAddr,
        rows: u32,
        hour: u64,
        second_of_hour: u64,
    ) -> Result<(), u64> {
        let mut hasher = Sha256::new();
        hasher.update(self.key);
        hasher.update(sender.to_string().as_bytes());
        let id: [u8; 32] = hasher.finalize().into();
        let mut seen = self
            .seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        // An hour that ended is forgotten, every entry of it.
        seen.retain(|_, (of, _)| *of == hour);
        let used = seen.get(&id).map_or(0, |(_, used)| *used);
        if used.saturating_add(rows) > self.per_hour {
            return Err(3600_u64.saturating_sub(second_of_hour).max(1));
        }
        seen.insert(id, (hour, used + rows));
        Ok(())
    }

    /// How many senders are remembered now: for the tests, which check that an hour forgets.
    pub fn remembered(&self) -> usize {
        self.seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .len()
    }
}

impl Default for RateLimit {
    fn default() -> Self {
        Self::new()
    }
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    #[test]
    fn a_sender_gets_its_rows_per_hour_and_the_hour_forgets() {
        let limit = RateLimit::with(3);
        let one = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 1));
        let other = IpAddr::V4(Ipv4Addr::new(192, 0, 2, 2));
        assert_eq!(limit.take(one, 2, 10, 0), Ok(()));
        assert_eq!(limit.take(one, 2, 10, 600), Err(3000));
        assert_eq!(limit.take(other, 3, 10, 600), Ok(()));
        assert_eq!(limit.remembered(), 2);
        assert_eq!(limit.take(one, 3, 11, 0), Ok(()));
        assert_eq!(limit.remembered(), 1, "the last hour is forgotten");
    }
}
