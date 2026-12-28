// SPDX-License-Identifier: Apache-2.0
//! The channel pointer, `latest.json` (spec F03, §3.2).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::Channel;
use crate::kb::manifest::Sha256Hex;
use crate::kb::time::KbTimestamp;

/// `latest.json`: which release is newest on a channel.
///
/// It carries **no trust**. Fire uses it to learn which release to fetch and then verifies that
/// release from its manifest alone; `manifest_sha256` only lets Fire notice a mismatched asset
/// set early (spec F03, D-F03-14).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LatestPointer {
    /// The schema of this pointer: `ever-fire/latest@1`.
    pub schema: String,
    /// The schema major the release belongs to.
    pub major: u32,
    /// The channel.
    pub channel: Channel,
    /// The newest release number on the channel.
    pub release: u64,
    /// The release tag the assets live under: `kb-<major>-<channel>-<release>`.
    pub tag: String,
    /// The archive's asset name.
    pub bundle: String,
    /// The manifest's asset name. Always `manifest.json`.
    pub manifest: String,
    /// The signature's asset name. Always `manifest.json.minisig`.
    pub signature: String,
    /// The manifest's SHA-256, cross-checked after the manifest is fetched.
    pub manifest_sha256: Sha256Hex,
    /// When the release was compiled.
    pub created: KbTimestamp,
    /// When the release expires.
    pub expires: KbTimestamp,
    /// Fields written by a newer compiler of the same major; kept and ignored.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trips_the_shape_the_compiler_writes() {
        let source = json!({
            "schema": "ever-fire/latest@1",
            "major": 1,
            "channel": "edge",
            "release": 7,
            "tag": "kb-1-edge-7",
            "bundle": "kb-1-edge-7.tar.zst",
            "manifest": "manifest.json",
            "signature": "manifest.json.minisig",
            "manifest_sha256": "d".repeat(64),
            "created": "2026-11-12T09:00:00Z",
            "expires": "2026-11-26T09:00:00Z"
        });
        let pointer: LatestPointer = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(pointer.channel, Channel::Edge);
        assert_eq!(pointer.release, 7);
        assert_eq!(pointer.tag, "kb-1-edge-7");
        assert_eq!(serde_json::to_value(&pointer).unwrap(), source);
    }
}
