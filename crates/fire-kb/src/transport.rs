// SPDX-License-Identifier: Apache-2.0
//! The transport the release-asset source runs on (spec F03, D-F03-14).
//!
//! This is the whole of the join between the knowledge base and the network: it hands an address
//! and a cap to Fire's one HTTPS client and turns what comes back into this crate's own errors.
//! It is deliberately thin, because everything that carries trust — the signature, the roles,
//! the policy, the freshness, the hashes — happens afterwards on the bytes, and none of it may
//! depend on how they arrived.
//!
//! The transport is behind the `net` feature, on by default. Turning it off leaves
//! [`NoTransport`](crate::NoTransport) as the only transport and `fire kb sync` without
//! `--kb-source` fails with `TRANSPORT_UNAVAILABLE`, which is the honest answer for a build
//! whose target cannot link the TLS stack.

use fire_net::{Fetch, HttpClient, NetError};

use crate::error::{KbError, RejectReason, Result};
use crate::source::{HttpRequest, HttpTransport};

/// Fire's HTTPS client, as a transport for the release assets.
#[derive(Debug, Clone)]
pub struct NetTransport {
    client: HttpClient,
}

impl NetTransport {
    /// A transport over `client`.
    pub const fn new(client: HttpClient) -> Self {
        Self { client }
    }

    /// A transport over a client that identifies itself as this build of Fire.
    ///
    /// The user agent is the product name and its version and nothing else: no host name, no
    /// user name, no machine identifier (AGENTS.md rule 6).
    pub fn for_fire() -> Self {
        Self::new(HttpClient::new(format!("fire/{}", crate::FIRE_VERSION)))
    }
}

impl Default for NetTransport {
    fn default() -> Self {
        Self::for_fire()
    }
}

impl HttpTransport for NetTransport {
    fn describe(&self) -> String {
        self.client.describe()
    }

    fn get(&self, request: &HttpRequest<'_>) -> Result<Vec<u8>> {
        self.client
            .get(&Fetch {
                url: request.url,
                max_bytes: request.max_bytes,
                token: request.token,
            })
            .map_err(into_kb_error)
    }
}

/// Turns a client error into this crate's.
///
/// A reply over the cap becomes `TOO_LARGE`, the same refusal an oversized file inside an
/// archive gets, because to the knowledge base it is the same thing: content that broke a limit
/// the client set. Everything else is "could not be fetched", which leaves the stored release in
/// place and makes the posture stale rather than failing the machine.
fn into_kb_error(error: NetError) -> KbError {
    match error {
        NetError::TooLarge { url, .. } => RejectReason::TooLarge(url).into(),
        other => KbError::Unavailable {
            reason: other.to_string(),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_over_the_cap_is_a_refusal_and_not_a_network_problem() {
        let error = into_kb_error(NetError::TooLarge {
            url: "https://example.org/manifest.json".to_owned(),
            max_bytes: 16,
        });
        assert_eq!(error.reason_code(), Some("TOO_LARGE"));
    }

    #[test]
    fn everything_else_leaves_the_stored_release_alone() {
        for error in [
            NetError::Status {
                url: "https://example.org/latest.json".to_owned(),
                status: 404,
            },
            NetError::Timeout {
                url: "https://example.org/latest.json".to_owned(),
            },
            NetError::Unreachable {
                url: "https://example.org/latest.json".to_owned(),
                detail: "the name does not resolve".to_owned(),
            },
            NetError::NotHttps("http://example.org/latest.json".to_owned()),
            NetError::Tls {
                url: "https://example.org/latest.json".to_owned(),
                detail: "the certificate is not trusted".to_owned(),
            },
        ] {
            let kind = error.kind();
            let error = into_kb_error(error);
            assert_eq!(error.reason_code(), None, "{kind}");
            assert!(
                matches!(error, KbError::Unavailable { .. }),
                "{kind} should be unavailable"
            );
        }
    }

    #[test]
    fn a_plain_http_address_never_reaches_the_network() {
        let transport = NetTransport::for_fire();
        let error = transport
            .get(&HttpRequest {
                url: "http://127.0.0.1:1/latest.json",
                max_bytes: 1024,
                token: None,
            })
            .unwrap_err();
        assert!(matches!(error, KbError::Unavailable { .. }));
        assert!(error.to_string().contains("https"));
    }

    #[test]
    fn it_describes_itself_for_the_journal() {
        let described = NetTransport::for_fire().describe();
        assert_ne!(described, "");
        assert!(described.contains("HTTPS"));
    }
}
