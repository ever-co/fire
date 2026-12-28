// SPDX-License-Identifier: Apache-2.0
//! The install record (`fire.json`) and the lock-holder record (`lock.json`).

use std::collections::BTreeMap;

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{Channel, InstallScope, MachineId, Timestamp};

/// `fire.json`: what this state root is. Written once, when the root is initialised.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InstallRecord {
    /// Schema major of this document.
    #[serde(default = "crate::schema_version")]
    pub schema_version: u32,
    /// Version of the folder layout under the state root.
    pub layout_version: u32,
    /// Install scope.
    pub scope: InstallScope,
    /// Version of Fire that created the root.
    pub version: String,
    /// Release channel Fire follows.
    pub channel: Channel,
    /// The id of this machine. Every other object names it.
    pub machine_id: MachineId,
    /// When the root was created.
    pub created: Timestamp,
    /// The public half of the machine key (spec F19, D-F19-23, `AR-F01-F19-3`): the key the
    /// extra listener's certificate is made from. Absent until it is first needed (D-F19-39).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine_key: Option<MachineKey>,
    /// The account engines run as at system scope, and whether Fire's install made it (spec
    /// F19, D-F19-73): `fire uninstall` removes only one it made. Absent: no system install has
    /// looked for it, or it was removed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub engine_account: Option<EngineAccountRecord>,
    /// Fields written by a newer Fire; kept when the file is rewritten.
    #[serde(flatten)]
    pub extra: BTreeMap<String, Value>,
}

/// The engines' account as a system install left it (spec F19, D-F19-73).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EngineAccountRecord {
    /// Its name.
    pub name: String,
    /// Whether an install of this root made it. `false`: it was there before, and is the
    /// machine's to keep.
    pub made: bool,
}

/// The public half of the machine key; the private half is in the secret store.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct MachineKey {
    /// The algorithm.
    pub algorithm: MachineKeyAlgorithm,
    /// The public key, base64 (standard alphabet, padded).
    pub public: String,
}

/// The algorithm of the machine key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MachineKeyAlgorithm {
    /// Ed25519.
    Ed25519,
}

/// `lock.json`: who holds the single-writer lock.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct LockHolder {
    /// Process id of the holder.
    pub pid: u32,
    /// What the holder is doing, for example `serve`, `init` or `hold`.
    pub purpose: String,
    /// Version of Fire that holds the lock.
    pub version: String,
    /// When the lock was taken.
    pub since: Timestamp,
    /// The loopback port the holder serves the local API on, when it is a server: how a
    /// command that reads finds the one process that knows the engines' state (spec F15,
    /// D-F15-25). Absent: the holder serves nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listening: Option<u16>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_fields_it_does_not_know() {
        let source = json!({
            "schema_version": 1,
            "layout_version": 1,
            "scope": "user",
            "version": "0.1.0",
            "channel": "edge",
            "machine_id": "mch_01JD3W5N8Q0000000000000000",
            "created": "2026-11-13T10:00:00.000Z",
            "added_later": { "by": "a newer Fire" }
        });
        let record: InstallRecord = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(record.scope, InstallScope::User);
        assert!(record.extra.contains_key("added_later"));
        assert_eq!(serde_json::to_value(&record).unwrap(), source);
    }

    #[test]
    fn an_unknown_scope_is_refused() {
        let source = json!({
            "layout_version": 1, "scope": "roaming", "version": "0.1.0", "channel": "edge",
            "machine_id": "mch_01JD3W5N8Q0000000000000000", "created": "2026-11-13T10:00:00Z"
        });
        assert!(serde_json::from_value::<InstallRecord>(source).is_err());
    }
}
