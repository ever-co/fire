// SPDX-License-Identifier: Apache-2.0
//! What Fire records about the knowledge base under `kb/` (spec F03, D-F03-16).
//!
//! Two small documents, both written atomically through `fire-state`:
//!
//! - `kb/trust.json` — the anti-rollback floor per channel. It only ever rises, and only after a
//!   release has been verified **and** unpacked.
//! - `kb/current.json` — which release is in use, and how it was trusted. A file and not a link,
//!   because a link needs a privilege or a developer mode on Windows.
//!
//! The release's own files (`manifest.json`, the indices, `files/…`) are **not** records: they are
//! written byte for byte as they were verified, never through the redactor, because a knowledge
//! base slug that happened to look like a credential would otherwise be rewritten and then fail
//! its own hash check (spec F01, Q-F01-10).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::kb::manifest::KeyIdHex;
use crate::kb::time::KbTimestamp;
use crate::kb::vocab::{SignerRole, TrustLevel};
use crate::{Channel, Timestamp};

/// `kb/trust.json`: the anti-rollback floor per channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct TrustRecord {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The floor per channel, by the channel's written name.
    #[serde(default)]
    pub channels: BTreeMap<String, ChannelTrust>,
}

impl Default for TrustRecord {
    fn default() -> Self {
        Self {
            schema_version: crate::SCHEMA_VERSION,
            channels: BTreeMap::new(),
        }
    }
}

impl TrustRecord {
    /// The highest release accepted on a channel so far.
    pub fn floor(&self, channel: Channel) -> Option<u64> {
        self.channels
            .get(channel.as_str())
            .map(|trust| trust.release)
    }

    /// Raises a channel's floor. A lower number never lowers it.
    pub fn raise(&mut self, channel: Channel, release: u64, at: Timestamp) {
        let entry = self
            .channels
            .entry(channel.as_str().to_owned())
            .or_insert(ChannelTrust {
                release,
                accepted: at,
            });
        if release > entry.release {
            entry.release = release;
            entry.accepted = at;
        }
    }
}

/// What Fire has accepted on one channel.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ChannelTrust {
    /// The highest release accepted with keys compiled into Fire.
    pub release: u64,
    /// When that happened.
    pub accepted: Timestamp,
}

/// `kb/current.json`: the release in use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct CurrentRelease {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// The channel the release is from.
    pub channel: Channel,
    /// The knowledge base's schema major.
    pub major: u32,
    /// The release number.
    pub release: u64,
    /// The manifest's SHA-256, which keys the lexical cache.
    pub manifest_sha256: String,
    /// When the release was compiled.
    pub created: KbTimestamp,
    /// When it expires.
    pub expires: KbTimestamp,
    /// How its signatures were trusted.
    pub trust: TrustLevel,
    /// Which roles signed it.
    pub roles: Vec<SignerRole>,
    /// Which keys the next release may use. Shown, never trusted (spec F03, D-F03-3).
    #[serde(default)]
    pub keys_next: Vec<KeyIdHex>,
    /// The repository the release was compiled from.
    pub source_repo: String,
    /// The commit it was compiled from.
    pub source_commit: String,
    /// When Fire accepted it.
    pub accepted: Timestamp,
}

impl CurrentRelease {
    /// The release's folder under `kb/`.
    pub fn directory(&self) -> String {
        format!("kb/releases/{}", self.release)
    }

    /// Whether the release has passed its expiry at `now` (seconds since the Unix epoch).
    pub fn is_expired(&self, now: i64) -> bool {
        now >= self.expires.unix_seconds()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn at(millis: i64) -> Timestamp {
        Timestamp::from_unix_millis(millis).unwrap_or_else(Timestamp::now)
    }

    #[test]
    fn the_floor_only_rises() {
        let mut record = TrustRecord::default();
        assert_eq!(record.floor(Channel::Edge), None);

        record.raise(Channel::Edge, 7, at(1));
        assert_eq!(record.floor(Channel::Edge), Some(7));

        record.raise(Channel::Edge, 5, at(2));
        assert_eq!(
            record.floor(Channel::Edge),
            Some(7),
            "a lower release never lowers it"
        );

        record.raise(Channel::Edge, 9, at(3));
        assert_eq!(record.floor(Channel::Edge), Some(9));
        assert_eq!(
            record.floor(Channel::Beta),
            None,
            "channels do not interact"
        );

        record.raise(Channel::Beta, 2, at(4));
        assert_eq!(record.floor(Channel::Beta), Some(2));
        assert_eq!(record.floor(Channel::Edge), Some(9));
    }

    #[test]
    fn the_records_round_trip() {
        let trust = json!({
            "schema_version": 1,
            "channels": { "edge": { "release": 7, "accepted": "2026-11-13T10:00:00.000Z" } }
        });
        let record: TrustRecord = serde_json::from_value(trust.clone()).unwrap();
        assert_eq!(record.floor(Channel::Edge), Some(7));
        assert_eq!(serde_json::to_value(&record).unwrap(), trust);

        let current = json!({
            "schema_version": 1,
            "channel": "edge",
            "major": 1,
            "release": 7,
            "manifest_sha256": "a".repeat(64),
            "created": "2026-11-12T09:00:00Z",
            "expires": "2026-11-26T09:00:00Z",
            "trust": "built_in",
            "roles": ["dev"],
            "keys_next": [],
            "source_repo": "ever-co/fire-kb",
            "source_commit": "0123456789abcdef0123456789abcdef01234567",
            "accepted": "2026-11-13T10:00:00.000Z"
        });
        let release: CurrentRelease = serde_json::from_value(current.clone()).unwrap();
        assert_eq!(release.directory(), "kb/releases/7");
        assert!(!release.is_expired(1_794_474_000));
        assert!(release.is_expired(1_795_690_000));
        assert_eq!(serde_json::to_value(&release).unwrap(), current);
    }

    #[test]
    fn an_unknown_trust_level_is_refused() {
        let current = json!({
            "channel": "edge", "major": 1, "release": 7,
            "manifest_sha256": "a".repeat(64),
            "created": "2026-11-12T09:00:00Z", "expires": "2026-11-26T09:00:00Z",
            "trust": "whatever", "roles": ["dev"],
            "source_repo": "x", "source_commit": "y",
            "accepted": "2026-11-13T10:00:00.000Z"
        });
        assert!(serde_json::from_value::<CurrentRelease>(current).is_err());
    }
}
