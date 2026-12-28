// SPDX-License-Identifier: Apache-2.0
//! Where Fire signs in, and the rules about it (spec F08, D-F08-5).
//!
//! The endpoints are read from the issuer's own metadata document, never assembled from guessed
//! paths — and every one of them must be on the issuer's own host, so a metadata document cannot
//! send a token exchange somewhere else.

use fire_brain::transport::{HttpRequest, Transport};
use serde_json::Value;

use crate::error::AuthError;

/// The environment variable that points Fire at another issuer than its provider's own — a
/// development provider, or the stage instance of the same one.
pub const ISSUER_ENV: &str = "FIRE_AUTH_ISSUER";

/// Fire's one permission. A token with more than its provider's scope is refused (D-F08-1); the
/// providers and what each is asked for are in [`crate::provider`].
pub const SCOPE: &str = "fire:setup";

/// The path of the metadata document.
const METADATA_PATH: &str = "/.well-known/openid-configuration";

/// The host part of an address, lower-cased, without the port.
fn host_of(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?', '#']).next()?;
    let host = authority
        .rsplit_once(':')
        .map_or(authority, |(host, _)| host);
    (!host.is_empty()).then(|| host.to_lowercase())
}

/// Whether an address is on this machine.
fn is_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "::1" | "[::1]")
}

/// The sign-in service Fire talks to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issuer {
    url: String,
    host: String,
}

impl Issuer {
    /// An issuer at this address.
    ///
    /// It must be `https`, unless it is on this machine — a development provider on loopback is
    /// the one exception, and it is the only one.
    pub fn new(url: &str) -> Result<Self, AuthError> {
        let url = url.trim_end_matches('/').to_owned();
        let host = host_of(&url).ok_or_else(|| AuthError::Issuer {
            reason: format!("`{url}` is not an address"),
        })?;
        let secure =
            url.starts_with("https://") || (url.starts_with("http://") && is_loopback(&host));
        if !secure {
            return Err(AuthError::Issuer {
                reason: "only `https` is accepted, except on this machine".to_owned(),
            });
        }
        Ok(Self { url, host })
    }

    /// The address.
    pub fn url(&self) -> &str {
        &self.url
    }

    /// Its host.
    pub fn host(&self) -> &str {
        &self.host
    }

    /// The metadata document's address.
    pub fn metadata_url(&self) -> String {
        format!("{}{METADATA_PATH}", self.url)
    }

    /// Reads the metadata document and checks every endpoint it names.
    pub async fn metadata(&self, transport: &dyn Transport) -> Result<Metadata, AuthError> {
        let response = transport
            .send(HttpRequest::get(self.metadata_url()))
            .await
            .map_err(|error| match error {
                fire_brain::transport::TransportError::NotBuilt => AuthError::NoTransport,
                other => AuthError::Unavailable {
                    reason: other.to_string(),
                },
            })?;
        if response.status != 200 {
            return Err(AuthError::Unavailable {
                reason: format!(
                    "the metadata document answered with status {}",
                    response.status
                ),
            });
        }
        let value: Value =
            serde_json::from_str(&response.body.as_text()).map_err(|_| AuthError::Malformed {
                what: "the metadata document is not JSON".to_owned(),
            })?;
        Metadata::read(&value, self)
    }
}

/// The endpoints the issuer publishes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Metadata {
    /// Where a browser is sent.
    pub authorization_endpoint: Option<String>,
    /// Where a device code is asked for.
    pub device_authorization_endpoint: Option<String>,
    /// Where a token is exchanged and refreshed.
    pub token_endpoint: String,
    /// Where a token is revoked.
    pub revocation_endpoint: Option<String>,
    /// Where an access token is asked whose account it is (D-F08-21).
    pub userinfo_endpoint: Option<String>,
}

impl Metadata {
    /// Reads the document, refusing an endpoint that is not on the issuer's host.
    pub fn read(value: &Value, issuer: &Issuer) -> Result<Self, AuthError> {
        let endpoint = |name: &str| -> Result<Option<String>, AuthError> {
            let Some(found) = value.get(name).and_then(Value::as_str) else {
                return Ok(None);
            };
            match host_of(found) {
                Some(host) if host == issuer.host => Ok(Some(found.to_owned())),
                _ => Err(AuthError::Issuer {
                    reason: format!("`{name}` points away from {}", issuer.host()),
                }),
            }
        };
        let token_endpoint = endpoint("token_endpoint")?.ok_or_else(|| AuthError::Malformed {
            what: "the metadata document names no token endpoint".to_owned(),
        })?;
        Ok(Self {
            authorization_endpoint: endpoint("authorization_endpoint")?,
            device_authorization_endpoint: endpoint("device_authorization_endpoint")?,
            token_endpoint,
            revocation_endpoint: endpoint("revocation_endpoint")?,
            userinfo_endpoint: endpoint("userinfo_endpoint")?,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_brain::block_on;
    use fire_brain::transport::{HttpResponse, RecordedTransport};
    use serde_json::json;

    fn document() -> Value {
        json!({
            "issuer": "https://auth.example.invalid",
            "authorization_endpoint": "https://auth.example.invalid/authorize",
            "device_authorization_endpoint": "https://auth.example.invalid/device",
            "token_endpoint": "https://auth.example.invalid/token",
            "revocation_endpoint": "https://auth.example.invalid/revoke"
        })
    }

    #[test]
    fn only_https_is_accepted_except_on_this_machine() {
        assert!(Issuer::new("https://auth.example.invalid").is_ok());
        assert!(Issuer::new("http://127.0.0.1:8080").is_ok());
        assert!(Issuer::new("http://localhost:8080").is_ok());
        assert!(Issuer::new("http://auth.example.invalid").is_err());
        assert!(Issuer::new("auth.example.invalid").is_err());
        assert!(Issuer::new("").is_err());
    }

    #[test]
    fn the_address_is_tidied_and_the_metadata_path_is_fixed() {
        let issuer = Issuer::new("https://auth.example.invalid/").unwrap();
        assert_eq!(issuer.url(), "https://auth.example.invalid");
        assert_eq!(
            issuer.metadata_url(),
            "https://auth.example.invalid/.well-known/openid-configuration"
        );
        assert_eq!(issuer.host(), "auth.example.invalid");
    }

    #[test]
    fn the_endpoints_are_read_from_the_document() {
        let issuer = Issuer::new("https://auth.example.invalid").unwrap();
        let metadata = Metadata::read(&document(), &issuer).unwrap();
        assert_eq!(
            metadata.token_endpoint,
            "https://auth.example.invalid/token"
        );
        assert_eq!(
            metadata.device_authorization_endpoint.as_deref(),
            Some("https://auth.example.invalid/device")
        );
    }

    #[test]
    fn an_endpoint_that_points_somewhere_else_is_refused() {
        let issuer = Issuer::new("https://auth.example.invalid").unwrap();
        let mut document = document();
        document["token_endpoint"] = json!("https://somewhere-else.invalid/token");
        let error = Metadata::read(&document, &issuer).unwrap_err();
        assert!(matches!(error, AuthError::Issuer { .. }));
        assert!(error.to_string().contains("points away"));
    }

    #[test]
    fn a_document_without_a_token_endpoint_is_refused() {
        let issuer = Issuer::new("https://auth.example.invalid").unwrap();
        assert!(matches!(
            Metadata::read(&json!({}), &issuer),
            Err(AuthError::Malformed { .. })
        ));
    }

    #[test]
    fn the_document_is_fetched_and_a_missing_transport_says_so() {
        let issuer = Issuer::new("https://auth.example.invalid").unwrap();
        let transport = RecordedTransport::answering(HttpResponse::ok_json(&document()));
        let metadata = block_on(issuer.metadata(&transport)).unwrap();
        assert!(metadata.revocation_endpoint.is_some());
        assert_eq!(transport.last_request().unwrap().url, issuer.metadata_url());

        let error = block_on(issuer.metadata(&fire_brain::transport::NoTransport)).unwrap_err();
        assert_eq!(error, AuthError::NoTransport);
    }

    #[test]
    fn a_metadata_document_that_fails_is_reported_as_unavailable() {
        let issuer = Issuer::new("https://auth.example.invalid").unwrap();
        let transport = RecordedTransport::answering(HttpResponse::new(
            503,
            fire_brain::transport::Body::text("{}"),
        ));
        let error = block_on(issuer.metadata(&transport)).unwrap_err();
        assert!(matches!(error, AuthError::Unavailable { .. }));
    }

    #[test]
    fn the_scope_is_one_and_the_client_is_public() {
        assert_eq!(SCOPE, "fire:setup");
        assert!(!SCOPE.contains(' '), "one scope, not a list");
        // The whole crate is searched for a client secret by the test in `lib.rs`; Rauthy's client
        // id is the one it has always been.
        assert_eq!(crate::provider::RAUTHY_CLIENT_ID, "ever-fire");
    }
}
