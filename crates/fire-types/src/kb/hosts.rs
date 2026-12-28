// SPDX-License-Identifier: Apache-2.0
//! The download host allowlist (spec F03, D-F03-37).
//!
//! The allowlist is the only answer to "may this be downloaded from here". It is data in the
//! signed release, never a setting, and a redirect to a host outside it is refused (architecture
//! §16.2).

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::kb::article::SourceRef;
use crate::kb::time::KbDate;
use crate::kb::vocab::HostRole;

/// `policy/hosts.yaml`, as it is compiled into `index/policy.json`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HostPolicy {
    /// Every host a pin may name, or a download may be redirected to.
    pub hosts: Vec<HostEntry>,
    /// Where the list's entries come from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceRef>,
    /// When the list was last reviewed. A new host needs two reviewers.
    pub reviewed: KbDate,
}

impl HostPolicy {
    /// The entry for a host name, compared without case.
    pub fn host(&self, name: &str) -> Option<&HostEntry> {
        let lower = name.to_ascii_lowercase();
        self.hosts.iter().find(|entry| entry.host == lower)
    }
}

/// One host and what it may be used for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct HostEntry {
    /// The host name, lower case.
    pub host: String,
    /// What it may be used for.
    pub role: HostRole,
    /// Anchored patterns over the URL path; a download URL must match one of them, which is how
    /// "always an immutable revision" is enforced.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub immutable_paths: Vec<String>,
    /// Why the host is on the list.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn round_trips_the_allowlist_the_compiler_ships() {
        let source = json!({
            "hosts": [
                {
                    "host": "example.org",
                    "role": "download",
                    "immutable_paths": [
                        "^/releases/download/[^/]+/[^/]+$",
                        "^/models/[^/]+/resolve/[0-9a-f]{40}/[^/]+$"
                    ]
                },
                { "host": "objects.example.org", "role": "redirect", "note": "release asset storage" },
                { "host": "registry.example.org", "role": "registry" }
            ],
            "sources": [{ "url": "https://example.org/hosts", "read": "2026-11-01" }],
            "reviewed": "2026-11-01"
        });
        let policy: HostPolicy = serde_json::from_value(source.clone()).unwrap();
        assert_eq!(policy.hosts.len(), 3);
        assert_eq!(policy.host("EXAMPLE.ORG").unwrap().role, HostRole::Download);
        assert_eq!(
            policy.host("objects.example.org").unwrap().role,
            HostRole::Redirect
        );
        assert!(policy.host("elsewhere.example").is_none());
        assert_eq!(serde_json::to_value(&policy).unwrap(), source);
    }

    #[test]
    fn refuses_an_unknown_role() {
        let source = json!({
            "hosts": [{ "host": "example.org", "role": "mirror" }],
            "reviewed": "2026-11-01"
        });
        assert!(serde_json::from_value::<HostPolicy>(source).is_err());
    }
}
