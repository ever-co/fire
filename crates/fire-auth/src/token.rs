// SPDX-License-Identifier: Apache-2.0
//! Tokens: what comes back, what is kept, and how it is renewed (spec F08, D-F08-6, D-F08-8).
//!
//! The access token lives in memory and nowhere else. The refresh token goes to the secret store.
//! Neither is ever written to a log, a journal or an error message, and the types here make that
//! the easy path: both are [`SecretValue`], whose debug output is `[redacted]`.

use std::time::Duration;

use fire_brain::transport::{HttpRequest, HttpResponse, Transport, TransportError};
use fire_state::SecretValue;
use fire_types::Timestamp;
use serde_json::Value;

use crate::error::AuthError;
use crate::issuer::Metadata;
use crate::pkce::{Verifier, urlencode};
use crate::provider::Client;

/// How long before expiry a token is renewed.
pub const RENEW_BEFORE: Duration = Duration::from_secs(60);

/// How long a token request may take.
const REQUEST_DEADLINE: Duration = Duration::from_secs(30);

/// A form-encoded POST, which is what these endpoints take.
pub(crate) fn post_form(url: &str, fields: &[(&str, &str)]) -> HttpRequest {
    let body = fields
        .iter()
        .map(|(name, value)| format!("{}={}", urlencode(name), urlencode(value)))
        .collect::<Vec<_>>()
        .join("&");
    HttpRequest {
        method: "POST".to_owned(),
        url: url.to_owned(),
        headers: vec![(
            "content-type".to_owned(),
            "application/x-www-form-urlencoded".to_owned(),
        )],
        body: Some(body.into_bytes()),
        stream: false,
        deadline: REQUEST_DEADLINE,
    }
}

/// Sends one request to the identity provider.
pub(crate) async fn send(
    transport: &dyn Transport,
    request: HttpRequest,
) -> Result<HttpResponse, AuthError> {
    transport.send(request).await.map_err(|error| match error {
        TransportError::NotBuilt => AuthError::NoTransport,
        other => AuthError::Unavailable {
            reason: other.to_string(),
        },
    })
}

/// The body as JSON, whatever the status was.
pub(crate) fn body_of(response: &HttpResponse) -> Value {
    serde_json::from_str(&response.body.as_text()).unwrap_or(Value::Null)
}

/// The protocol's error code, when the body carries one.
pub(crate) fn error_code(response: &HttpResponse) -> Option<String> {
    body_of(response)
        .get("error")
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// Maps a failed token request to a typed error, quoting the protocol's code and nothing else.
pub(crate) fn refusal(response: &HttpResponse) -> AuthError {
    match error_code(response).as_deref() {
        Some("access_denied") => AuthError::Denied,
        Some("expired_token") => AuthError::Expired,
        Some(code) => AuthError::Refused {
            reason: code.to_owned(),
        },
        None => AuthError::Refused {
            reason: format!("status {}", response.status),
        },
    }
}

/// What a sign-in produced.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenSet {
    access: SecretValue,
    refresh: Option<SecretValue>,
    /// When the access token stops working.
    pub expires_at: Timestamp,
    /// The scope it came back with.
    pub scope: String,
    /// The account, as an opaque identifier, when the provider gives one.
    pub subject: Option<String>,
}

// Written by hand and deliberately incomplete: the tokens themselves are never shown.
#[allow(clippy::missing_fields_in_debug)]
impl std::fmt::Debug for TokenSet {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenSet")
            .field("expires_at", &self.expires_at)
            .field("scope", &self.scope)
            .field("has_refresh", &self.refresh.is_some())
            .finish()
    }
}

impl TokenSet {
    /// Reads a token response, refusing a scope wider than Fire asked for.
    pub fn read(value: &Value, wanted: &str) -> Result<Self, AuthError> {
        let access = value
            .get("access_token")
            .and_then(Value::as_str)
            .ok_or_else(|| AuthError::Malformed {
                what: "the answer carries no access token".to_owned(),
            })?;
        let granted = value.get("scope").and_then(Value::as_str).unwrap_or(wanted);
        let wanted_set: Vec<&str> = wanted.split_whitespace().collect();
        if granted
            .split_whitespace()
            .any(|scope| !wanted_set.contains(&scope))
        {
            return Err(AuthError::WiderScope {
                wanted: wanted.to_owned(),
            });
        }
        let seconds = value
            .get("expires_in")
            .and_then(Value::as_i64)
            .unwrap_or(3600);
        let expires_at = Timestamp::from_unix_millis(
            i64::try_from(Timestamp::now().unix_millis()).unwrap_or(0) + seconds * 1000,
        )
        .unwrap_or_else(Timestamp::now);
        Ok(Self {
            access: SecretValue::new(access),
            refresh: value
                .get("refresh_token")
                .and_then(Value::as_str)
                .map(SecretValue::new),
            expires_at,
            scope: granted.to_owned(),
            subject: value.get("sub").and_then(Value::as_str).map(str::to_owned),
        })
    }

    /// The access token, for one request.
    pub fn access(&self) -> SecretValue {
        self.access.clone()
    }

    /// The refresh token, when there is one.
    pub fn refresh_token(&self) -> Option<SecretValue> {
        self.refresh.clone()
    }

    /// Whether the access token has enough life left to start a call.
    pub fn is_fresh(&self) -> bool {
        let left = self.expires_at.unix_millis() - Timestamp::now().unix_millis();
        left > i128::try_from(RENEW_BEFORE.as_millis()).unwrap_or(i128::MAX)
    }

    /// The same set keeping the refresh token of an earlier one, for a provider that does not
    /// send a new one with every refresh.
    #[must_use]
    pub fn keeping_refresh(mut self, earlier: Option<SecretValue>) -> Self {
        if self.refresh.is_none() {
            self.refresh = earlier;
        }
        self
    }
}

/// Exchanges an authorization code for tokens, as the client that asked for it.
pub async fn exchange_code(
    metadata: &Metadata,
    client: &Client,
    transport: &dyn Transport,
    code: &str,
    verifier: &Verifier,
    redirect_uri: &str,
) -> Result<TokenSet, AuthError> {
    let request = post_form(
        &metadata.token_endpoint,
        &[
            ("grant_type", "authorization_code"),
            ("client_id", client.id()),
            ("code", code),
            ("code_verifier", verifier.as_str()),
            ("redirect_uri", redirect_uri),
        ],
    );
    let response = send(transport, request).await?;
    if response.status != 200 {
        return Err(refusal(&response));
    }
    TokenSet::read(&body_of(&response), client.scope())
}

/// Renews an access token, as the client it was issued to.
pub async fn refresh(
    metadata: &Metadata,
    client: &Client,
    transport: &dyn Transport,
    refresh_token: &SecretValue,
) -> Result<TokenSet, AuthError> {
    let request = post_form(
        &metadata.token_endpoint,
        &[
            ("grant_type", "refresh_token"),
            ("client_id", client.id()),
            ("refresh_token", refresh_token.expose()),
        ],
    );
    let response = send(transport, request).await?;
    if response.status != 200 {
        return Err(refusal(&response));
    }
    Ok(TokenSet::read(&body_of(&response), client.scope())?
        .keeping_refresh(Some(refresh_token.clone())))
}

/// Asks the provider to revoke a refresh token. Sign-out deletes it either way (D-F08-9).
pub async fn revoke(
    metadata: &Metadata,
    client: &Client,
    transport: &dyn Transport,
    refresh_token: &SecretValue,
) -> Result<(), AuthError> {
    let Some(endpoint) = metadata.revocation_endpoint.as_deref() else {
        return Err(AuthError::Malformed {
            what: "the sign-in service publishes no revocation endpoint".to_owned(),
        });
    };
    let request = post_form(
        endpoint,
        &[
            ("client_id", client.id()),
            ("token", refresh_token.expose()),
            ("token_type_hint", "refresh_token"),
        ],
    );
    let response = send(transport, request).await?;
    // The specification says a revocation answers 200 even for a token it does not know.
    if response.status == 200 {
        Ok(())
    } else {
        Err(refusal(&response))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::issuer::SCOPE;
    use crate::provider::{AuthConfig, Provider};
    use fire_brain::block_on;
    use fire_brain::transport::{Body, RecordedTransport};
    use serde_json::json;

    fn rauthy() -> Client {
        AuthConfig::of(Provider::Rauthy).unwrap().client().unwrap()
    }

    fn ever_id() -> Client {
        AuthConfig::of(Provider::EverId)
            .unwrap()
            .with_client_id("312345678901234567")
            .unwrap()
            .client()
            .unwrap()
    }

    fn metadata() -> Metadata {
        Metadata {
            authorization_endpoint: Some("https://auth.example.invalid/authorize".to_owned()),
            device_authorization_endpoint: Some("https://auth.example.invalid/device".to_owned()),
            token_endpoint: "https://auth.example.invalid/token".to_owned(),
            revocation_endpoint: Some("https://auth.example.invalid/revoke".to_owned()),
            userinfo_endpoint: None,
        }
    }

    fn granted() -> Value {
        json!({
            "access_token": "an-access-token",
            "refresh_token": "a-refresh-token",
            "expires_in": 3600,
            "scope": SCOPE,
            "token_type": "Bearer"
        })
    }

    #[test]
    fn a_token_is_read_and_its_life_is_known() {
        let tokens = TokenSet::read(&granted(), SCOPE).unwrap();
        assert_eq!(tokens.access().expose(), "an-access-token");
        assert_eq!(tokens.refresh_token().unwrap().expose(), "a-refresh-token");
        assert_eq!(tokens.scope, SCOPE);
        assert!(tokens.is_fresh());
    }

    #[test]
    fn a_token_that_is_about_to_expire_is_not_fresh() {
        let short = TokenSet::read(
            &json!({ "access_token": "a", "expires_in": 10, "scope": SCOPE }),
            SCOPE,
        )
        .unwrap();
        assert!(!short.is_fresh());
    }

    #[test]
    fn a_wider_scope_is_refused() {
        let wide = json!({
            "access_token": "a",
            "expires_in": 3600,
            "scope": "fire:setup account:admin"
        });
        assert!(matches!(
            TokenSet::read(&wide, SCOPE),
            Err(AuthError::WiderScope { .. })
        ));
        // The same scope in another order is fine.
        assert!(TokenSet::read(&json!({ "access_token": "a", "scope": SCOPE }), SCOPE).is_ok());
    }

    #[test]
    fn an_answer_without_a_token_is_refused() {
        assert!(matches!(
            TokenSet::read(&json!({ "token_type": "Bearer" }), SCOPE),
            Err(AuthError::Malformed { .. })
        ));
    }

    #[test]
    fn a_token_never_shows_in_debug_output() {
        let tokens = TokenSet::read(&granted(), SCOPE).unwrap();
        let shown = format!("{tokens:?}");
        assert!(!shown.contains("an-access-token"));
        assert!(!shown.contains("a-refresh-token"));
        assert!(shown.contains("has_refresh: true"));
    }

    #[test]
    fn a_code_is_exchanged_with_the_proof_key() {
        let transport = RecordedTransport::answering(HttpResponse::ok_json(&granted()));
        let verifier = Verifier::from_text("a-verifier");
        let tokens = block_on(exchange_code(
            &metadata(),
            &rauthy(),
            &transport,
            "a-code",
            &verifier,
            "http://127.0.0.1:1234/callback",
        ))
        .unwrap();
        assert_eq!(tokens.access().expose(), "an-access-token");

        let request = transport.last_request().unwrap();
        let body = String::from_utf8(request.body.clone().unwrap()).unwrap();
        assert!(body.contains("grant_type=authorization_code"));
        assert!(body.contains("code_verifier=a-verifier"));
        assert!(body.contains("client_id=ever-fire"));
        assert!(!body.contains("client_secret"), "Fire is a public client");
        assert_eq!(
            request.header("content-type"),
            Some("application/x-www-form-urlencoded")
        );
    }

    #[test]
    fn a_refresh_keeps_the_earlier_refresh_token_when_none_comes_back() {
        let transport = RecordedTransport::answering(HttpResponse::ok_json(&json!({
            "access_token": "a-newer-access-token",
            "expires_in": 3600,
            "scope": SCOPE
        })));
        let earlier = SecretValue::new("a-refresh-token");
        let tokens = block_on(refresh(&metadata(), &rauthy(), &transport, &earlier)).unwrap();
        assert_eq!(tokens.access().expose(), "a-newer-access-token");
        assert_eq!(tokens.refresh_token().unwrap().expose(), "a-refresh-token");
    }

    #[test]
    fn an_invalid_grant_is_named_and_nothing_else_from_the_body_is() {
        let transport = RecordedTransport::answering(HttpResponse::new(
            400,
            Body::json(&json!({
                "error": "invalid_grant",
                "error_description": "something the provider wrote that Fire does not repeat"
            })),
        ));
        let error = block_on(refresh(
            &metadata(),
            &rauthy(),
            &transport,
            &SecretValue::new("stale"),
        ))
        .unwrap_err();
        assert_eq!(
            error,
            AuthError::Refused {
                reason: "invalid_grant".to_owned()
            }
        );
        assert!(!error.to_string().contains("something the provider wrote"));
    }

    #[test]
    fn a_revocation_is_sent_and_an_unknown_token_is_still_a_success() {
        let transport = RecordedTransport::answering(HttpResponse::ok_json(&json!({})));
        block_on(revoke(
            &metadata(),
            &rauthy(),
            &transport,
            &SecretValue::new("a-refresh-token"),
        ))
        .unwrap();
        let body = String::from_utf8(transport.last_request().unwrap().body.unwrap()).unwrap();
        assert!(body.contains("token_type_hint=refresh_token"));
    }

    #[test]
    fn a_service_with_no_revocation_endpoint_says_so() {
        let mut metadata = metadata();
        metadata.revocation_endpoint = None;
        let transport = RecordedTransport::new();
        let error = block_on(revoke(
            &metadata,
            &rauthy(),
            &transport,
            &SecretValue::new("x"),
        ))
        .unwrap_err();
        assert!(matches!(error, AuthError::Malformed { .. }));
        assert_eq!(transport.requests().len(), 0);
    }

    #[test]
    fn with_ever_id_every_request_names_its_client_and_openid_is_accepted_back() {
        let transport = RecordedTransport::new();
        let granted = json!({
            "access_token": "an-access-token",
            "refresh_token": "a-refresh-token",
            "id_token": "an-id-token",
            "expires_in": 3600,
            "scope": "openid email offline_access",
            "token_type": "Bearer"
        });
        transport.push(Ok(HttpResponse::ok_json(&granted)));
        transport.push(Ok(HttpResponse::ok_json(&granted)));
        transport.push(Ok(HttpResponse::ok_json(&json!({}))));

        let verifier = Verifier::from_text("a-verifier");
        let tokens = block_on(exchange_code(
            &metadata(),
            &ever_id(),
            &transport,
            "a-code",
            &verifier,
            "http://127.0.0.1:1234/callback",
        ))
        .unwrap();
        assert_eq!(tokens.scope, "openid email offline_access");
        let refreshed = block_on(refresh(
            &metadata(),
            &ever_id(),
            &transport,
            &SecretValue::new("r"),
        ));
        assert!(refreshed.is_ok());
        block_on(revoke(
            &metadata(),
            &ever_id(),
            &transport,
            &SecretValue::new("r"),
        ))
        .unwrap();

        for request in transport.requests() {
            let body = String::from_utf8(request.body.unwrap()).unwrap();
            assert!(body.contains("client_id=312345678901234567"), "{body}");
            assert!(!body.contains("ever-fire"), "{body}");
            assert!(!body.contains("client_secret"), "a public client: {body}");
        }
        assert_eq!(transport.requests().len(), 3);
    }

    #[test]
    fn each_provider_refuses_what_it_did_not_ask_for() {
        let openid = json!({ "access_token": "a", "scope": "openid email offline_access" });
        // Ever ID was asked for `openid email offline_access` (D-F08-20), so all three may come
        // back, and fewer too.
        assert!(TokenSet::read(&openid, ever_id().scope()).is_ok());
        let fewer = json!({ "access_token": "a", "scope": "openid" });
        assert!(TokenSet::read(&fewer, ever_id().scope()).is_ok());
        // Rauthy was asked for Fire's one scope only: `openid` coming back from it is wider.
        assert!(matches!(
            TokenSet::read(&openid, rauthy().scope()),
            Err(AuthError::WiderScope { .. })
        ));
        let wider = json!({ "access_token": "a", "scope": "openid email offline_access profile" });
        assert!(matches!(
            TokenSet::read(&wider, ever_id().scope()),
            Err(AuthError::WiderScope { .. })
        ));
    }
}
