// SPDX-License-Identifier: Apache-2.0
//! What is kept between runs, and where (spec F08, D-F08-6 and D-F08-7).
//!
//! The refresh token and the device key go to `fire-state`'s secret store — the operating
//! system's keychain where there is one, an owner-only file where there is not. The access token
//! is **never** written anywhere: it lives in memory and a restart costs one refresh.
//!
//! The settings get a block with no secret in it at all: the account's opaque identifier, the
//! scope, the expiry, which store holds the token, and where the session was made — the issuer,
//! the provider and the client id — so `fire auth status` can answer without touching a secret,
//! and a refresh token made at one issuer is never sent to another (D-F08-19).

use fire_state::{SecretName, SecretStore, SecretValue};
use fire_types::{Config, Timestamp};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::AuthError;
use crate::pkce::random_token;
use crate::provider::{AuthConfig, label};

/// The name the refresh token is stored under.
pub const REFRESH_SECRET: &str = "auth.ever.refresh";
/// The name the per-device key is stored under.
pub const DEVICE_SECRET: &str = "auth.ever.device";
/// The key in `config.json` that holds the session's description.
pub const CONFIG_KEY: &str = "auth";
/// How many random bytes the device key is made of.
pub const DEVICE_KEY_BYTES: usize = 32;

fn name(text: &str) -> Result<SecretName, AuthError> {
    SecretName::new(text).map_err(|error| AuthError::Store {
        reason: error.to_string(),
    })
}

fn store_error(error: &fire_state::StateError) -> AuthError {
    AuthError::Store {
        reason: error.to_string(),
    }
}

/// What `fire auth status` reports. No token, and no claim beyond the subject.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoredAuth {
    /// The account, as the provider's opaque identifier.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    /// The scope the session has.
    pub scope: String,
    /// When the access token of that session stopped, or stops, working.
    pub expires_at: Timestamp,
    /// Which store holds the refresh token: `keychain` or `file`.
    pub store: String,
    /// When this machine signed in.
    pub signed_in_at: Timestamp,
    /// The issuer the session was made at. A block written before Fire recorded it has none, and
    /// its token is used nowhere (D-F08-19).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issuer: Option<String>,
    /// The provider it was made with: `ever-id` or `rauthy`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provider: Option<String>,
    /// Fire's public client id there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_id: Option<String>,
}

impl StoredAuth {
    /// Whether the session was made at this issuer with this client, by this provider, so its
    /// refresh token may be sent there. A session whose issuer was not recorded belongs nowhere.
    /// The provider is compared when it was recorded: Rauthy's default issuer is Ever ID's
    /// (D-F08-20), so the issuer alone does not tell the two apart.
    pub fn belongs_to(&self, config: &AuthConfig) -> bool {
        self.issuer.as_deref() == Some(config.issuer().url())
            && self.client_id.as_deref() == config.client_id()
            && self
                .provider
                .as_deref()
                .is_none_or(|provider| provider == config.provider().as_str())
    }

    /// Where the session was made, in words.
    pub fn made_at(&self) -> String {
        label(self.issuer.as_deref(), self.client_id.as_deref())
    }
}

/// Puts the refresh token in the secret store.
pub fn save_refresh(store: &mut dyn SecretStore, token: &SecretValue) -> Result<(), AuthError> {
    store
        .set(&name(REFRESH_SECRET)?, token)
        .map_err(|error| store_error(&error))
}

/// Reads the refresh token, if this machine has one.
pub fn load_refresh(store: &dyn SecretStore) -> Result<Option<SecretValue>, AuthError> {
    store
        .get(&name(REFRESH_SECRET)?)
        .map_err(|error| store_error(&error))
}

/// Removes the refresh token. Says whether there was one.
pub fn delete_refresh(store: &mut dyn SecretStore) -> Result<bool, AuthError> {
    store
        .delete(&name(REFRESH_SECRET)?)
        .map_err(|error| store_error(&error))
}

/// The per-device key, created on first use.
///
/// It is random, it is not the machine id, and it is derived from no hardware fact: revoking a
/// device tells nobody anything about the machine (D-F08-7).
pub fn ensure_device_key(store: &mut dyn SecretStore) -> Result<SecretValue, AuthError> {
    let key = name(DEVICE_SECRET)?;
    if let Some(found) = store.get(&key).map_err(|error| store_error(&error))? {
        return Ok(found);
    }
    let fresh = SecretValue::new(&random_token(DEVICE_KEY_BYTES)?);
    store
        .set(&key, &fresh)
        .map_err(|error| store_error(&error))?;
    Ok(fresh)
}

/// Removes the device key. The next sign-in makes a new one.
pub fn delete_device_key(store: &mut dyn SecretStore) -> Result<bool, AuthError> {
    store
        .delete(&name(DEVICE_SECRET)?)
        .map_err(|error| store_error(&error))
}

/// Reads the session's description out of the settings.
pub fn read_auth(config: &Config) -> Option<StoredAuth> {
    config
        .extra
        .get(CONFIG_KEY)
        .and_then(|stored| serde_json::from_value(stored.clone()).ok())
}

/// Writes it, leaving everything else in the settings as it was.
pub fn write_auth(config: &mut Config, auth: &StoredAuth) {
    let value = serde_json::to_value(auth).unwrap_or(Value::Null);
    config.extra.insert(CONFIG_KEY.to_owned(), value);
}

/// Removes it.
pub fn clear_auth(config: &mut Config) {
    config.extra.remove(CONFIG_KEY);
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_state::MemorySecretStore;
    use fire_types::InstallScope;
    use serde_json::json;

    fn auth() -> StoredAuth {
        StoredAuth {
            subject: Some("an-opaque-subject".to_owned()),
            scope: crate::issuer::SCOPE.to_owned(),
            expires_at: Timestamp::now(),
            store: "file".to_owned(),
            signed_in_at: Timestamp::now(),
            issuer: Some("https://auth.ever.co".to_owned()),
            provider: Some("rauthy".to_owned()),
            client_id: Some("ever-fire".to_owned()),
        }
    }

    #[test]
    fn the_refresh_token_is_kept_and_forgotten() {
        let mut store = MemorySecretStore::new();
        assert_eq!(load_refresh(&store).unwrap(), None);
        save_refresh(&mut store, &SecretValue::new("a-refresh-token")).unwrap();
        assert_eq!(
            load_refresh(&store).unwrap().unwrap().expose(),
            "a-refresh-token"
        );
        assert!(delete_refresh(&mut store).unwrap());
        assert!(!delete_refresh(&mut store).unwrap());
        assert_eq!(load_refresh(&store).unwrap(), None);
    }

    #[test]
    fn the_device_key_is_made_once_and_is_not_the_machine_id() {
        let mut store = MemorySecretStore::new();
        let first = ensure_device_key(&mut store).unwrap();
        let again = ensure_device_key(&mut store).unwrap();
        assert_eq!(first.expose(), again.expose(), "made once");
        assert!(first.expose().len() >= 43);
        assert!(!first.expose().starts_with("mch_"), "not the machine id");

        assert!(delete_device_key(&mut store).unwrap());
        let after = ensure_device_key(&mut store).unwrap();
        assert_ne!(first.expose(), after.expose(), "a new one after sign-out");
    }

    #[test]
    fn the_settings_block_holds_no_token() {
        let mut config = Config::for_scope(InstallScope::User);
        config.extra.insert("other".to_owned(), json!(1));
        write_auth(&mut config, &auth());

        let written = serde_json::to_string(&config).unwrap();
        assert!(!written.contains("refresh"));
        assert!(!written.contains("access"));
        assert_eq!(config.extra.get("other"), Some(&json!(1)));

        let read = read_auth(&config).unwrap();
        assert_eq!(read.subject.as_deref(), Some("an-opaque-subject"));
        assert_eq!(read.store, "file");

        clear_auth(&mut config);
        assert_eq!(read_auth(&config), None);
        assert_eq!(config.extra.get("other"), Some(&json!(1)));
    }

    #[test]
    fn a_damaged_block_reads_as_not_signed_in_rather_than_failing() {
        let mut config = Config::default();
        config
            .extra
            .insert(CONFIG_KEY.to_owned(), json!("not an object"));
        assert_eq!(read_auth(&config), None);
    }

    #[test]
    fn the_secret_names_are_valid_names() {
        assert!(SecretName::new(REFRESH_SECRET).is_ok());
        assert!(SecretName::new(DEVICE_SECRET).is_ok());
    }

    #[test]
    fn the_block_records_where_the_session_was_made_and_matches_only_there() {
        use crate::provider::Provider;

        let mut config = Config::default();
        write_auth(&mut config, &auth());
        let read = read_auth(&config).unwrap();
        assert_eq!(read.issuer.as_deref(), Some("https://auth.ever.co"));
        assert_eq!(read.provider.as_deref(), Some("rauthy"));
        assert_eq!(read.client_id.as_deref(), Some("ever-fire"));

        let rauthy = AuthConfig::of(Provider::Rauthy).unwrap();
        assert!(read.belongs_to(&rauthy));
        let ever_id = AuthConfig::of(Provider::EverId)
            .unwrap()
            .with_client_id("ever-fire")
            .unwrap();
        assert!(
            !read.belongs_to(&ever_id),
            "another provider at the same issuer, even with the same client id"
        );
        let elsewhere = rauthy
            .clone()
            .with_issuer(crate::issuer::Issuer::new("https://auth.example.invalid").unwrap());
        assert!(!read.belongs_to(&elsewhere), "another issuer");
        let other_client = rauthy.clone().with_client_id("another-client").unwrap();
        assert!(
            !read.belongs_to(&other_client),
            "the same issuer, another client"
        );
        assert_eq!(read.made_at(), "https://auth.ever.co (client `ever-fire`)");
    }

    #[test]
    fn a_block_from_before_the_issuer_was_recorded_still_reads_and_belongs_nowhere() {
        use crate::provider::Provider;

        let mut config = Config::default();
        config.extra.insert(
            CONFIG_KEY.to_owned(),
            json!({
                "subject": "an-opaque-subject",
                "scope": "fire:setup",
                "expires_at": serde_json::to_value(Timestamp::now()).unwrap(),
                "store": "file",
                "signed_in_at": serde_json::to_value(Timestamp::now()).unwrap()
            }),
        );
        let read = read_auth(&config).expect("an older block still reads");
        assert_eq!(read.issuer, None);
        for provider in Provider::ALL {
            assert!(!read.belongs_to(&AuthConfig::of(provider).unwrap()));
        }
        assert_eq!(read.made_at(), "an issuer this machine did not record");
    }
}
