// SPDX-License-Identifier: Apache-2.0
//! A sign-in that lasts (spec F08, D-F08-8, D-F08-9, D-F08-10).
//!
//! The session is what the `ever` brain reads: it implements `fire-brain`'s `TokenProvider`, so
//! that crate never depends on this one and sign-in stays off every other path.
//!
//! [`Session::bearer`] never blocks and never refreshes: it hands over the access token it has, or
//! says the session needs attention. Refreshing is [`Session::ensure_fresh`], which the caller runs
//! before a run — the alternative, a refresh hidden inside a synchronous getter, would be a
//! network call where nothing looks like one.

use std::sync::Mutex;

use fire_brain::error::BrainError;
use fire_brain::transport::{TokenProvider, Transport};
use fire_state::{SecretStore, SecretValue};
use fire_types::{Config, Timestamp};

use crate::error::AuthError;
use crate::issuer::{Issuer, Metadata};
use crate::provider::{AuthConfig, label};
use crate::store::{self, StoredAuth};
use crate::token::{self, TokenSet};

/// What `fire auth status` prints. Nothing in it is a secret.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Status {
    /// Whether this machine has a session.
    pub signed_in: bool,
    /// The account, as an opaque identifier.
    pub subject: Option<String>,
    /// The scope it has.
    pub scope: Option<String>,
    /// When the access token stops working.
    pub expires_at: Option<Timestamp>,
    /// Which store holds the refresh token.
    pub store: Option<String>,
    /// Whether a device key exists.
    pub device_key: bool,
    /// Whether the access token in memory is still usable.
    pub access_token_fresh: bool,
    /// Where Fire signs in.
    pub issuer: String,
    /// The provider it signs in with: `ever-id` or `rauthy` (D-F08-19).
    pub provider: String,
    /// Fire's public client id there; none while the provider has no client for Fire.
    pub client_id: Option<String>,
    /// Where a session this machine keeps was made, when that is not here — another issuer or
    /// another client. Such a session is not used: its token is never sent here.
    pub other_session: Option<String>,
}

/// A sign-in that is held for the life of the process.
pub struct Session {
    config: AuthConfig,
    tokens: Mutex<Option<TokenSet>>,
    device_key: Mutex<Option<SecretValue>>,
    stored: Mutex<Option<StoredAuth>>,
}

impl Session {
    /// An empty session with these settings: a provider, its issuer and Fire's client there.
    pub fn new(config: AuthConfig) -> Self {
        Self {
            config,
            tokens: Mutex::new(None),
            device_key: Mutex::new(None),
            stored: Mutex::new(None),
        }
    }

    /// Where it signs in.
    pub const fn issuer(&self) -> &Issuer {
        self.config.issuer()
    }

    /// Its settings.
    pub const fn config(&self) -> &AuthConfig {
        &self.config
    }

    /// Refuses a kept refresh token that was made at another issuer or with another client, or
    /// whose origin was not recorded: it is never sent here (D-F08-19).
    fn check_kept(&self, kept: Option<&StoredAuth>) -> Result<(), AuthError> {
        match kept {
            Some(auth) if auth.belongs_to(&self.config) => Ok(()),
            other => Err(AuthError::OtherIssuer {
                stored: other.map_or_else(|| label(None, None), StoredAuth::made_at),
                current: self.config.label(),
            }),
        }
    }

    /// Takes the tokens a flow produced.
    pub fn adopt(&self, tokens: TokenSet) {
        if let Ok(mut held) = self.tokens.lock() {
            *held = Some(tokens);
        }
    }

    /// Reads what the last sign-in left behind: the device key and the settings block. The access
    /// token is not among them, because it is never written down.
    pub fn restore(&self, secrets: &mut dyn SecretStore, config: &Config) {
        if let Ok(key) = store::ensure_device_key(secrets)
            && let Ok(mut held) = self.device_key.lock()
        {
            *held = Some(key);
        }
        if let Ok(mut held) = self.stored.lock() {
            *held = store::read_auth(config);
        }
    }

    /// Whether there is an access token with life left in it.
    pub fn has_fresh_token(&self) -> bool {
        self.tokens
            .lock()
            .ok()
            .and_then(|held| held.as_ref().map(TokenSet::is_fresh))
            .unwrap_or(false)
    }

    /// Renews the access token when it is close to expiry, and only then.
    ///
    /// Returns the new tokens when a refresh happened, so the caller can store the refresh token
    /// the provider may have rotated. Two calls in a row make one request: the second finds a
    /// fresh token and does nothing.
    ///
    /// A `stored_refresh` is used only when the kept session was made at this issuer with this
    /// client, as [`Session::restore`] read it; otherwise the answer is "sign in again" and the
    /// token goes nowhere (D-F08-19).
    pub async fn ensure_fresh(
        &self,
        metadata: &Metadata,
        transport: &dyn Transport,
        stored_refresh: Option<SecretValue>,
    ) -> Result<Option<TokenSet>, AuthError> {
        if self.has_fresh_token() {
            return Ok(None);
        }
        let held = self
            .tokens
            .lock()
            .ok()
            .and_then(|held| held.as_ref().and_then(TokenSet::refresh_token));
        let refresh_token = match (held, stored_refresh) {
            (Some(token), _) => token,
            (None, Some(token)) => {
                let kept = self.stored.lock().ok().and_then(|held| held.clone());
                self.check_kept(kept.as_ref())?;
                token
            }
            (None, None) => return Err(AuthError::NotSignedIn),
        };
        let client = self.config.client()?;
        let renewed = token::refresh(metadata, &client, transport, &refresh_token).await?;
        self.adopt(renewed.clone());
        Ok(Some(renewed))
    }

    /// What `fire auth status` reports. A session kept from another issuer or client is not
    /// this one: it is named in `other_session` and counts as not signed in.
    pub fn status(&self) -> Status {
        let (stored, other_session) = match self.stored.lock().ok().and_then(|held| held.clone()) {
            Some(auth) if auth.belongs_to(&self.config) => (Some(auth), None),
            Some(auth) => (None, Some(auth.made_at())),
            None => (None, None),
        };
        Status {
            signed_in: stored.is_some() || self.has_fresh_token(),
            subject: stored.as_ref().and_then(|auth| auth.subject.clone()),
            scope: stored.as_ref().map(|auth| auth.scope.clone()),
            expires_at: stored.as_ref().map(|auth| auth.expires_at),
            store: stored.as_ref().map(|auth| auth.store.clone()),
            device_key: self.device_key.lock().is_ok_and(|held| held.is_some()),
            access_token_fresh: self.has_fresh_token(),
            issuer: self.config.issuer().url().to_owned(),
            provider: self.config.provider().as_str().to_owned(),
            client_id: self.config.client_id().map(str::to_owned),
            other_session,
        }
    }

    /// Writes what a successful sign-in leaves behind: the refresh token in the secret store, and
    /// a block with no secret in it in the settings, which records where the session was made.
    /// A session kept from another provider is replaced: a machine holds one.
    pub fn remember(
        &self,
        tokens: &TokenSet,
        secrets: &mut dyn SecretStore,
        config: &mut Config,
    ) -> Result<(), AuthError> {
        let client = self.config.client()?;
        match tokens.refresh_token() {
            Some(refresh) => store::save_refresh(secrets, &refresh)?,
            // A token kept from an earlier session — perhaps at the other provider — must not
            // stay behind under a block that now names this issuer.
            None => {
                store::delete_refresh(secrets)?;
            }
        }
        let key = store::ensure_device_key(secrets)?;
        if let Ok(mut held) = self.device_key.lock() {
            *held = Some(key);
        }
        let auth = StoredAuth {
            subject: tokens.subject.clone(),
            scope: tokens.scope.clone(),
            expires_at: tokens.expires_at,
            store: secrets.backend().as_str().to_owned(),
            signed_in_at: Timestamp::now(),
            issuer: Some(self.config.issuer().url().to_owned()),
            provider: Some(self.config.provider().as_str().to_owned()),
            client_id: Some(client.id().to_owned()),
        };
        store::write_auth(config, &auth);
        if let Ok(mut held) = self.stored.lock() {
            *held = Some(auth);
        }
        self.adopt(tokens.clone());
        Ok(())
    }

    /// Forgets everything in this process.
    pub fn forget(&self) {
        if let Ok(mut held) = self.tokens.lock() {
            *held = None;
        }
        if let Ok(mut held) = self.device_key.lock() {
            *held = None;
        }
        if let Ok(mut held) = self.stored.lock() {
            *held = None;
        }
    }
}

impl TokenProvider for Session {
    fn bearer(&self) -> Result<SecretValue, BrainError> {
        let held = self.tokens.lock().map_err(|_| BrainError::Auth {
            reason: "the sign-in session could not be read".to_owned(),
        })?;
        let Some(tokens) = held.as_ref() else {
            return Err(BrainError::Auth {
                reason: "this machine is not signed in to Ever".to_owned(),
            });
        };
        if !tokens.is_fresh() {
            return Err(BrainError::Auth {
                reason: "the Ever session has expired and was not renewed".to_owned(),
            });
        }
        Ok(tokens.access())
    }

    fn device_key(&self) -> Option<SecretValue> {
        self.device_key.lock().ok().and_then(|held| held.clone())
    }
}

/// Signs out: revokes the refresh token, then removes it, the device key and the settings block —
/// **also** when the revocation fails (spec F08, D-F08-9).
///
/// Returns what went wrong with the revocation, if anything. The removal has happened either way.
/// A token kept from another issuer or client is not sent to this one to be revoked
/// (D-F08-19): it is removed, and that is reported as the revocation's failure.
pub async fn sign_out(
    session: &Session,
    metadata: Option<&Metadata>,
    transport: &dyn Transport,
    secrets: &mut dyn SecretStore,
    config: &mut Config,
) -> Result<Option<AuthError>, AuthError> {
    let refresh = store::load_refresh(secrets)?;
    let mut failure = None;
    if let (Some(metadata), Some(token)) = (metadata, refresh.as_ref()) {
        let kept = store::read_auth(config);
        let client = session
            .check_kept(kept.as_ref())
            .and_then(|()| session.config.client());
        let attempt = match client {
            Ok(client) => token::revoke(metadata, &client, transport, token).await,
            Err(error) => Err(error),
        };
        failure = attempt.err();
    }
    store::delete_refresh(secrets)?;
    store::delete_device_key(secrets)?;
    store::clear_auth(config);
    session.forget();
    Ok(failure)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::issuer::SCOPE;
    use crate::provider::Provider;
    use fire_brain::block_on;
    use fire_brain::transport::{Body, HttpResponse, RecordedTransport};
    use fire_state::MemorySecretStore;
    use serde_json::json;

    /// Rauthy's client, at the issuer the recorded endpoints belong to.
    fn settings() -> AuthConfig {
        AuthConfig::of(Provider::Rauthy)
            .unwrap()
            .with_issuer(Issuer::new("https://auth.example.invalid").unwrap())
    }

    /// Ever ID with a client id, at the same recorded issuer.
    fn ever_id_settings() -> AuthConfig {
        AuthConfig::of(Provider::EverId)
            .unwrap()
            .with_client_id("312345678901234567")
            .unwrap()
            .with_issuer(Issuer::new("https://auth.example.invalid").unwrap())
    }

    fn metadata() -> Metadata {
        Metadata {
            authorization_endpoint: None,
            device_authorization_endpoint: None,
            token_endpoint: "https://auth.example.invalid/token".to_owned(),
            revocation_endpoint: Some("https://auth.example.invalid/revoke".to_owned()),
            userinfo_endpoint: None,
        }
    }

    fn tokens(expires_in: i64) -> TokenSet {
        TokenSet::read(
            &json!({
                "access_token": "an-access-token",
                "refresh_token": "a-refresh-token",
                "expires_in": expires_in,
                "scope": SCOPE,
                "sub": "an-opaque-subject"
            }),
            SCOPE,
        )
        .unwrap()
    }

    #[test]
    fn a_session_with_nothing_in_it_is_an_auth_error_not_an_empty_token() {
        let session = Session::new(settings());
        let error = session.bearer().unwrap_err();
        assert_eq!(error.code(), "brain_auth");
        assert!(session.device_key().is_none());
        assert!(!session.status().signed_in);
    }

    #[test]
    fn a_signed_in_session_hands_over_a_token_and_a_device_key() {
        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        let session = Session::new(settings());
        session
            .remember(&tokens(3600), &mut secrets, &mut config)
            .unwrap();

        assert_eq!(session.bearer().unwrap().expose(), "an-access-token");
        assert!(session.device_key().is_some());

        let status = session.status();
        assert!(status.signed_in);
        assert_eq!(status.subject.as_deref(), Some("an-opaque-subject"));
        assert_eq!(status.scope.as_deref(), Some(SCOPE));
        assert_eq!(status.store.as_deref(), Some("memory"));
        assert!(status.device_key);
        assert!(status.access_token_fresh);
    }

    #[test]
    fn an_expired_token_is_an_auth_error_rather_than_a_token_that_will_be_refused_far_away() {
        let session = Session::new(settings());
        session.adopt(tokens(1));
        let error = session.bearer().unwrap_err();
        assert_eq!(error.code(), "brain_auth");
        assert!(error.to_string().contains("expired"));
    }

    #[test]
    fn nothing_the_session_writes_holds_a_token() {
        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        let session = Session::new(settings());
        session
            .remember(&tokens(3600), &mut secrets, &mut config)
            .unwrap();

        let written = serde_json::to_string(&config).unwrap();
        assert!(!written.contains("an-access-token"));
        assert!(!written.contains("a-refresh-token"));

        let status = serde_json::to_string(&session.status()).unwrap();
        assert!(!status.contains("an-access-token"));
        assert!(!status.contains("a-refresh-token"));
    }

    #[test]
    fn a_fresh_token_is_not_renewed_and_two_calls_make_one_request() {
        let transport = RecordedTransport::new();
        transport.push(Ok(HttpResponse::ok_json(&json!({
            "access_token": "a-newer-access-token",
            "expires_in": 3600,
            "scope": SCOPE
        }))));
        let session = Session::new(settings());
        session.adopt(tokens(1));

        let first = block_on(session.ensure_fresh(&metadata(), &transport, None)).unwrap();
        assert!(first.is_some(), "it was about to expire");
        let second = block_on(session.ensure_fresh(&metadata(), &transport, None)).unwrap();
        assert!(second.is_none(), "the first call renewed it");
        assert_eq!(transport.requests().len(), 1);
        assert_eq!(session.bearer().unwrap().expose(), "a-newer-access-token");
    }

    #[test]
    fn a_refresh_that_the_provider_refuses_is_reported_and_the_caller_signs_in_again() {
        let transport = RecordedTransport::answering(HttpResponse::new(
            400,
            Body::json(&json!({ "error": "invalid_grant" })),
        ));
        let session = Session::new(settings());
        session.adopt(tokens(1));
        let error = block_on(session.ensure_fresh(&metadata(), &transport, None)).unwrap_err();
        assert_eq!(
            error,
            AuthError::Refused {
                reason: "invalid_grant".to_owned()
            }
        );
    }

    #[test]
    fn a_session_with_no_refresh_token_at_all_says_it_is_not_signed_in() {
        let transport = RecordedTransport::new();
        let session = Session::new(settings());
        assert_eq!(
            block_on(session.ensure_fresh(&metadata(), &transport, None)).unwrap_err(),
            AuthError::NotSignedIn
        );
        assert_eq!(transport.requests().len(), 0);
    }

    #[test]
    fn signing_out_removes_everything_even_when_the_revocation_fails() {
        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        let session = Session::new(settings());
        session
            .remember(&tokens(3600), &mut secrets, &mut config)
            .unwrap();

        // The provider is unreachable: nothing was recorded for the revocation.
        let transport = RecordedTransport::new();
        let failure = block_on(sign_out(
            &session,
            Some(&metadata()),
            &transport,
            &mut secrets,
            &mut config,
        ))
        .unwrap();
        assert!(failure.is_some(), "the failure is reported");

        assert_eq!(store::load_refresh(&secrets).unwrap(), None);
        assert_eq!(store::read_auth(&config), None);
        assert!(session.bearer().is_err());
        assert!(session.device_key().is_none());
        assert!(!session.status().signed_in);
    }

    #[test]
    fn signing_out_when_nothing_is_signed_in_is_not_an_error() {
        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        let session = Session::new(settings());
        let transport = RecordedTransport::new();
        let failure = block_on(sign_out(
            &session,
            Some(&metadata()),
            &transport,
            &mut secrets,
            &mut config,
        ))
        .unwrap();
        assert!(failure.is_none(), "there was nothing to revoke");
        assert_eq!(transport.requests().len(), 0);
    }

    #[test]
    fn a_session_restores_its_device_key_and_description_but_never_a_token() {
        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        let first = Session::new(settings());
        first
            .remember(&tokens(3600), &mut secrets, &mut config)
            .unwrap();

        let next_run = Session::new(settings());
        next_run.restore(&mut secrets, &config);
        assert!(next_run.device_key().is_some());
        assert!(next_run.status().signed_in);
        assert!(
            next_run.bearer().is_err(),
            "the access token was never written down"
        );
    }

    #[test]
    fn the_kept_session_records_where_it_was_made_and_status_says_so() {
        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        let session = Session::new(settings());
        session
            .remember(&tokens(3600), &mut secrets, &mut config)
            .unwrap();

        let kept = store::read_auth(&config).unwrap();
        assert_eq!(kept.issuer.as_deref(), Some("https://auth.example.invalid"));
        assert_eq!(kept.provider.as_deref(), Some("rauthy"));
        assert_eq!(kept.client_id.as_deref(), Some("ever-fire"));

        let status = session.status();
        assert_eq!(status.provider, "rauthy");
        assert_eq!(status.client_id.as_deref(), Some("ever-fire"));
        assert_eq!(status.other_session, None);
    }

    #[test]
    fn a_kept_refresh_token_is_used_at_the_issuer_and_client_it_was_made_with() {
        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        Session::new(ever_id_settings())
            .remember(&tokens(1), &mut secrets, &mut config)
            .unwrap();

        let next_run = Session::new(ever_id_settings());
        next_run.restore(&mut secrets, &config);
        let transport = RecordedTransport::answering(HttpResponse::ok_json(&json!({
            "access_token": "a-newer-access-token",
            "expires_in": 3600,
            "scope": "openid email offline_access"
        })));
        let stored = store::load_refresh(&secrets).unwrap();
        let renewed = block_on(next_run.ensure_fresh(&metadata(), &transport, stored)).unwrap();
        assert!(renewed.is_some());
        let body = String::from_utf8(transport.last_request().unwrap().body.unwrap()).unwrap();
        assert!(body.contains("client_id=312345678901234567"), "{body}");
        assert!(body.contains("refresh_token=a-refresh-token"), "{body}");
    }

    #[test]
    fn a_refresh_token_kept_from_one_issuer_is_never_sent_to_the_other() {
        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        // Signed in with Rauthy ...
        let rauthy = AuthConfig::of(Provider::Rauthy).unwrap();
        Session::new(rauthy)
            .remember(&tokens(3600), &mut secrets, &mut config)
            .unwrap();

        // ... and now switched to Ever ID.
        let ever_id = AuthConfig::of(Provider::EverId)
            .unwrap()
            .with_client_id("312345678901234567")
            .unwrap();
        let session = Session::new(ever_id);
        session.restore(&mut secrets, &config);

        let status = session.status();
        assert!(!status.signed_in, "that session is not this one");
        assert_eq!(status.provider, "ever-id");
        assert_eq!(status.issuer, "https://auth.ever.co");
        assert_eq!(
            status.other_session.as_deref(),
            Some("https://auth.ever.co (client `ever-fire`)")
        );
        assert_eq!(
            status.subject, None,
            "nothing of the other session is shown as this one"
        );

        let transport = RecordedTransport::new();
        let stored = store::load_refresh(&secrets).unwrap();
        assert!(stored.is_some());
        let error = block_on(session.ensure_fresh(&metadata(), &transport, stored)).unwrap_err();
        assert!(matches!(error, AuthError::OtherIssuer { .. }));
        assert_eq!(error.code(), "brain_auth");
        let message = error.to_string();
        assert!(message.contains("client `ever-fire`"), "{message}");
        assert!(message.contains("https://auth.ever.co"), "{message}");
        assert!(message.ends_with("sign in again"), "{message}");
        assert!(!message.contains("a-refresh-token"));
        assert_eq!(transport.requests().len(), 0, "nothing was sent anywhere");
    }

    #[test]
    fn the_same_issuer_with_another_client_is_another_session_too() {
        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        Session::new(ever_id_settings())
            .remember(&tokens(3600), &mut secrets, &mut config)
            .unwrap();
        let other_client = Session::new(ever_id_settings().with_client_id("another").unwrap());
        other_client.restore(&mut secrets, &config);
        assert!(!other_client.status().signed_in);

        let transport = RecordedTransport::new();
        let stored = store::load_refresh(&secrets).unwrap();
        assert!(matches!(
            block_on(other_client.ensure_fresh(&metadata(), &transport, stored)),
            Err(AuthError::OtherIssuer { .. })
        ));
        assert_eq!(transport.requests().len(), 0);
    }

    #[test]
    fn a_kept_token_whose_issuer_was_never_recorded_is_used_nowhere() {
        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        store::save_refresh(&mut secrets, &SecretValue::new("a-refresh-token")).unwrap();
        // A block written before the issuer was recorded.
        config.extra.insert(
            store::CONFIG_KEY.to_owned(),
            json!({
                "scope": "fire:setup",
                "expires_at": serde_json::to_value(Timestamp::now()).unwrap(),
                "store": "memory",
                "signed_in_at": serde_json::to_value(Timestamp::now()).unwrap()
            }),
        );
        let session = Session::new(settings());
        session.restore(&mut secrets, &config);
        assert!(!session.status().signed_in);
        assert_eq!(
            session.status().other_session.as_deref(),
            Some("an issuer this machine did not record")
        );

        let transport = RecordedTransport::new();
        let stored = store::load_refresh(&secrets).unwrap();
        assert!(matches!(
            block_on(session.ensure_fresh(&metadata(), &transport, stored)),
            Err(AuthError::OtherIssuer { .. })
        ));
        // A refresh token with no block at all goes nowhere either.
        let bare = Session::new(settings());
        let stored = store::load_refresh(&secrets).unwrap();
        assert!(matches!(
            block_on(bare.ensure_fresh(&metadata(), &transport, stored)),
            Err(AuthError::OtherIssuer { .. })
        ));
        assert_eq!(transport.requests().len(), 0);
    }

    #[test]
    fn signing_out_does_not_send_another_issuers_token_to_be_revoked_and_removes_it_anyway() {
        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        Session::new(AuthConfig::of(Provider::Rauthy).unwrap())
            .remember(&tokens(3600), &mut secrets, &mut config)
            .unwrap();

        let session = Session::new(ever_id_settings());
        let transport = RecordedTransport::answering(HttpResponse::ok_json(&json!({})));
        let failure = block_on(sign_out(
            &session,
            Some(&metadata()),
            &transport,
            &mut secrets,
            &mut config,
        ))
        .unwrap();
        assert!(matches!(failure, Some(AuthError::OtherIssuer { .. })));
        assert_eq!(transport.requests().len(), 0, "no revocation was sent");
        assert_eq!(store::load_refresh(&secrets).unwrap(), None);
        assert_eq!(store::read_auth(&config), None);
    }

    #[test]
    fn signing_out_revokes_at_the_issuer_the_session_was_made_at_as_its_client() {
        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        let session = Session::new(ever_id_settings());
        session
            .remember(&tokens(3600), &mut secrets, &mut config)
            .unwrap();
        let transport = RecordedTransport::answering(HttpResponse::ok_json(&json!({})));
        let failure = block_on(sign_out(
            &session,
            Some(&metadata()),
            &transport,
            &mut secrets,
            &mut config,
        ))
        .unwrap();
        assert_eq!(failure, None);
        let body = String::from_utf8(transport.last_request().unwrap().body.unwrap()).unwrap();
        assert!(body.contains("client_id=312345678901234567"), "{body}");
    }

    #[test]
    fn a_new_sign_in_without_a_refresh_token_does_not_leave_the_old_one_under_its_name() {
        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        Session::new(AuthConfig::of(Provider::Rauthy).unwrap())
            .remember(&tokens(3600), &mut secrets, &mut config)
            .unwrap();
        assert!(store::load_refresh(&secrets).unwrap().is_some());

        // Ever ID answers without a refresh token.
        let without_refresh = TokenSet::read(
            &json!({ "access_token": "an-access-token", "scope": "openid email offline_access" }),
            "openid email offline_access",
        )
        .unwrap();
        let session = Session::new(ever_id_settings());
        session
            .remember(&without_refresh, &mut secrets, &mut config)
            .unwrap();
        assert_eq!(
            store::load_refresh(&secrets).unwrap(),
            None,
            "Rauthy's token would otherwise pass for Ever ID's"
        );
        assert!(session.status().signed_in);
    }

    #[test]
    fn ever_id_without_a_client_reports_its_status_and_refuses_to_keep_or_renew_anything() {
        // Ever ID at an issuer Fire has no client at: the build knows only auth.ever.co's and
        // auth-stage.ever.co's.
        let config = AuthConfig::from_env(|name| {
            (name == crate::issuer::ISSUER_ENV).then(|| "https://id.example".to_owned())
        })
        .unwrap();
        let session = Session::new(config);
        let status = session.status();
        assert_eq!(status.provider, "ever-id");
        assert_eq!(status.issuer, "https://id.example");
        assert_eq!(status.client_id, None);
        assert!(!status.signed_in);

        let mut secrets = MemorySecretStore::new();
        let mut config = Config::default();
        assert!(matches!(
            session.remember(&tokens(3600), &mut secrets, &mut config),
            Err(AuthError::NoClient { .. })
        ));
        assert_eq!(store::load_refresh(&secrets).unwrap(), None, "nothing kept");

        session.adopt(tokens(1));
        let transport = RecordedTransport::new();
        assert!(matches!(
            block_on(session.ensure_fresh(&metadata(), &transport, None)),
            Err(AuthError::NoClient { .. })
        ));
        assert_eq!(transport.requests().len(), 0);
    }
}
