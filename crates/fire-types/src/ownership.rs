// SPDX-License-Identifier: Apache-2.0
//! Ownership records (`ownership.jsonl`): everything Fire created or changed on this machine.
//!
//! Uninstall removes what this file lists and nothing else.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::{Object, RunId, Timestamp};

/// One line of the ownership manifest.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct OwnershipRecord {
    /// When the line was written.
    pub at: Timestamp,
    /// The run that made the change; absent for what initialisation itself creates.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<RunId>,
    /// What kind of thing it is.
    pub kind: OwnedKind,
    /// Which one: a path (relative to the state root when inside it), a service id, a setting
    /// key, a package name.
    pub target: String,
    /// What happened to it.
    pub change: OwnershipChange,
    /// Anything else uninstall needs to know.
    #[serde(default, skip_serializing_if = "Object::is_empty")]
    pub detail: Object,
}

impl OwnershipRecord {
    /// A line stamped with the current time.
    pub fn new(
        run_id: Option<RunId>,
        kind: OwnedKind,
        target: impl Into<String>,
        change: OwnershipChange,
    ) -> Self {
        Self {
            at: Timestamp::now(),
            run_id,
            kind,
            target: target.into(),
            change,
            detail: Object::new(),
        }
    }
}

/// What kind of thing Fire owns.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum OwnedKind {
    /// A file.
    File,
    /// A folder.
    Dir,
    /// A registered service.
    Service,
    /// An operating-system setting.
    Setting,
    /// A system package.
    Package,
    /// A link Fire made under its root to a file it did not make (spec F04, D-F04-85).
    Link,
    /// The one-shot resume of a run that waits for a restart (spec F04, D-F04-84).
    Hook,
    /// A container image in a container runtime's store (spec F04, D-F04-87).
    Image,
    /// A container a step kept (spec F04, D-F04-87).
    Container,
}

/// What happened to an owned thing.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OwnershipChange {
    /// Fire created it.
    Created,
    /// It existed and Fire changed it.
    Changed,
    /// Fire removed it, or put it back; it is no longer owned.
    Removed,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trips_without_optional_fields() {
        let source = json!({
            "at": "2026-11-13T10:00:00.000Z",
            "kind": "dir",
            "target": "runs",
            "change": "created"
        });
        let record: OwnershipRecord = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(record.kind, OwnedKind::Dir);
        assert!(record.run_id.is_none());
        assert_eq!(serde_json::to_value(&record).unwrap(), source);
    }
}
