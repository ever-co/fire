// SPDX-License-Identifier: Apache-2.0
//! The download host allowlist, served for F05 to enforce (spec F03, D-F03-37).
//!
//! This crate opens no connection. It answers one question about one address — may this be
//! downloaded from here — out of the **signed** manifest and the release's host policy, and the
//! store calls it on every request and on every redirect (architecture §16.2).

use fire_types::kb::{HostEntry, HostPolicy, HostRole};

use crate::pattern::Pattern;

/// What the allowlist says about one address.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub enum HostDecision {
    /// It may be fetched.
    Allowed {
        /// The host.
        host: String,
        /// What it is on the list for.
        role: HostRole,
    },
    /// It may not.
    Refused {
        /// A stable code.
        code: &'static str,
        /// What to tell the user.
        detail: String,
    },
}

impl HostDecision {
    /// Whether the address may be fetched.
    pub const fn is_allowed(&self) -> bool {
        matches!(self, Self::Allowed { .. })
    }

    /// The refusal's code, when it is one.
    pub const fn code(&self) -> Option<&'static str> {
        match self {
            Self::Allowed { .. } => None,
            Self::Refused { code, .. } => Some(code),
        }
    }

    fn refuse(code: &'static str, detail: impl Into<String>) -> Self {
        Self::Refused {
            code,
            detail: detail.into(),
        }
    }
}

/// Whether an address may be fetched (spec F03, D-F03-37).
///
/// - the host must be in the manifest's `hosts`, which is what was signed;
/// - the host must be in the release's host policy, which says what it is for;
/// - a `download` host's URL path must match one of its immutable patterns, which is how "always
///   an immutable revision" is enforced;
/// - a `redirect` host may only be reached **through** a redirect, never as a first request.
pub fn host_allowed(
    url: &str,
    manifest_hosts: &[String],
    policy: Option<&HostPolicy>,
    after_redirect: bool,
) -> HostDecision {
    let Some((host, path)) = split(url) else {
        return HostDecision::refuse(
            "KB_HOST_URL_INVALID",
            format!("`{url}` is not an https address"),
        );
    };
    if !manifest_hosts.iter().any(|listed| listed == &host) {
        return HostDecision::refuse(
            "KB_HOST_NOT_ALLOWED",
            format!("`{host}` is not in the release's signed host list"),
        );
    }
    let Some(policy) = policy else {
        return HostDecision::refuse(
            "KB_HOST_POLICY_MISSING",
            "the release ships no host policy, so no download host has a path rule".to_owned(),
        );
    };
    let Some(entry) = policy.host(&host) else {
        return HostDecision::refuse(
            "KB_HOST_NOT_ALLOWED",
            format!("`{host}` is not in the release's host policy"),
        );
    };
    match entry.role {
        HostRole::Download => check_path(entry, &host, &path),
        HostRole::Redirect if after_redirect => HostDecision::Allowed {
            host,
            role: entry.role,
        },
        HostRole::Redirect => HostDecision::refuse(
            "KB_HOST_REDIRECT_ONLY",
            format!("`{host}` may only be reached through a redirect from a download host"),
        ),
        HostRole::Registry => HostDecision::Allowed {
            host,
            role: entry.role,
        },
    }
}

/// A download host's path must match one of its anchored patterns.
fn check_path(entry: &HostEntry, host: &str, path: &str) -> HostDecision {
    if entry.immutable_paths.is_empty() {
        return HostDecision::refuse(
            "KB_HOST_NO_PATH_RULE",
            format!("`{host}` is a download host with no immutable path rule"),
        );
    }
    let matched = entry
        .immutable_paths
        .iter()
        .any(|pattern| Pattern::compile(pattern).is_ok_and(|compiled| compiled.is_match(path)));
    if matched {
        HostDecision::Allowed {
            host: host.to_owned(),
            role: entry.role,
        }
    } else {
        HostDecision::refuse(
            "KB_HOST_PATH_NOT_IMMUTABLE",
            format!("`{path}` on `{host}` is not one of its immutable paths"),
        )
    }
}

/// The host and the path of an `https` address.
///
/// Only `https` is read: the knowledge base's own pin schema allows nothing else, and a plain
/// address would be a downgrade a signature cannot undo.
fn split(url: &str) -> Option<(String, String)> {
    let rest = url.strip_prefix("https://")?;
    let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
    // Credentials in an address are refused outright, rather than parsed and ignored.
    if authority.contains('@') || authority.is_empty() {
        return None;
    }
    let host = authority
        .split(':')
        .next()
        .unwrap_or(authority)
        .to_ascii_lowercase();
    if host.is_empty() {
        return None;
    }
    let path = format!("/{}", path.split(['?', '#']).next().unwrap_or(path));
    Some((host, path))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn policy() -> HostPolicy {
        serde_json::from_value(json!({
            "hosts": [
                {
                    "host": "example.org",
                    "role": "download",
                    "immutable_paths": [
                        "^/releases/download/[^/]+/[^/]+$",
                        "^/models/[^/]+/resolve/[0-9a-f]{40}/[^/]+$"
                    ]
                },
                { "host": "objects.example.org", "role": "redirect" },
                { "host": "registry.example.org", "role": "registry" },
                { "host": "norule.example.org", "role": "registry" }
            ],
            "reviewed": "2026-11-01"
        }))
        .unwrap_or_else(|error| panic!("{error}"))
    }

    fn manifest_hosts() -> Vec<String> {
        vec![
            "example.org".to_owned(),
            "objects.example.org".to_owned(),
            "registry.example.org".to_owned(),
        ]
    }

    fn decide(url: &str, after_redirect: bool) -> HostDecision {
        host_allowed(url, &manifest_hosts(), Some(&policy()), after_redirect)
    }

    #[test]
    fn a_listed_download_host_with_an_immutable_path_is_allowed() {
        let decision = decide(
            "https://example.org/releases/download/b100/engine.tar.zst",
            false,
        );
        assert!(decision.is_allowed());
        assert_eq!(decision.code(), None);
        assert!(
            decide(
                &format!(
                    "https://example.org/models/org/resolve/{}/w.gguf",
                    "a".repeat(40)
                ),
                false
            )
            .is_allowed()
        );
    }

    #[test]
    fn a_listed_download_host_with_a_mutable_path_is_refused() {
        let decision = decide("https://example.org/releases/latest/engine.tar.zst", false);
        assert_eq!(decision.code(), Some("KB_HOST_PATH_NOT_IMMUTABLE"));
        let decision = decide("https://example.org/models/org/resolve/main/w.gguf", false);
        assert_eq!(decision.code(), Some("KB_HOST_PATH_NOT_IMMUTABLE"));
    }

    #[test]
    fn an_unlisted_host_is_refused_whatever_the_path() {
        let decision = decide("https://elsewhere.example/releases/download/b100/x", false);
        assert_eq!(decision.code(), Some("KB_HOST_NOT_ALLOWED"));

        // In the manifest but not in the policy, and the other way round.
        let decision = host_allowed(
            "https://norule.example.org/x",
            &manifest_hosts(),
            Some(&policy()),
            false,
        );
        assert_eq!(decision.code(), Some("KB_HOST_NOT_ALLOWED"));
    }

    #[test]
    fn a_redirect_host_may_not_be_a_first_request() {
        let url = "https://objects.example.org/blob/abc";
        assert_eq!(decide(url, false).code(), Some("KB_HOST_REDIRECT_ONLY"));
        assert!(decide(url, true).is_allowed());
    }

    #[test]
    fn a_registry_host_is_allowed_without_a_path_rule() {
        assert!(
            decide(
                "https://registry.example.org/v2/image/manifests/sha256:abc",
                false
            )
            .is_allowed()
        );
    }

    #[test]
    fn an_address_that_is_not_https_or_carries_a_credential_is_refused() {
        for bad in [
            "http://example.org/releases/download/b100/x",
            "ftp://example.org/x",
            "https://user:secret@example.org/releases/download/b100/x",
            "https:///releases/download/b100/x",
            "example.org/releases/download/b100/x",
        ] {
            assert_eq!(
                decide(bad, false).code(),
                Some("KB_HOST_URL_INVALID"),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_query_string_and_a_port_do_not_change_the_answer() {
        assert!(
            decide(
                "https://example.org:443/releases/download/b100/engine.tar.zst?token=x",
                false
            )
            .is_allowed()
        );
        assert!(
            decide(
                "https://EXAMPLE.ORG/releases/download/b100/engine.tar.zst",
                false
            )
            .is_allowed(),
            "a host name is compared without case"
        );
    }

    #[test]
    fn a_release_with_no_host_policy_allows_nothing() {
        let decision = host_allowed(
            "https://example.org/releases/download/b100/x",
            &manifest_hosts(),
            None,
            false,
        );
        assert_eq!(decision.code(), Some("KB_HOST_POLICY_MISSING"));
    }
}
