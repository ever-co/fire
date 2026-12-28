// SPDX-License-Identifier: Apache-2.0
//! Which identity provider Fire signs in with, and as which client (spec F08, D-F08-19).
//!
//! Two providers and one switch. Ever ID — the ZITADEL instance behind `auth.ever.co` — is the
//! default; Rauthy, the second open-source provider, stays a choice, and its default issuer is Ever
//! ID's too, so a build with nothing set never points at a host Ever does not run (D-F08-20). The switch,
//! the issuer and the client id each come from one environment variable, which the command line
//! reads and hands in here as a lookup: this crate never reads the process's environment itself.
//!
//! Fire is a public client at both: an identifier, and nothing to prove it with (D-F08-1).

use std::fmt;

use crate::error::AuthError;
use crate::issuer::{ISSUER_ENV, Issuer, SCOPE};

/// The environment variable that picks the provider: `ever-id`, the default, or `rauthy`.
pub const PROVIDER_ENV: &str = "FIRE_AUTH_PROVIDER";

/// The environment variable that names Fire's client id at the provider.
pub const CLIENT_ID_ENV: &str = "FIRE_AUTH_CLIENT_ID";

/// Ever ID's issuer.
pub const EVER_ID_ISSUER: &str = "https://auth.ever.co";

/// Ever ID's stage instance, which `FIRE_AUTH_ISSUER` may name.
pub const EVER_ID_STAGE_ISSUER: &str = "https://auth-stage.ever.co";

/// Fire's native client at Ever ID, `ever-fire-cli` in the project `ever-fire` (ZITADEL assigns
/// the identifier). Public: an identifier, never a secret.
pub const EVER_ID_CLIENT_ID: &str = "402975707405224416";

/// Fire's native client at Ever ID's stage instance, `ever-fire-cli-stage`.
pub const EVER_ID_STAGE_CLIENT_ID: &str = "402975626304161154";

/// What Fire asks Ever ID for (D-F08-20): `openid`, without which ZITADEL refuses the request;
/// `email`, so `fire auth login` can say whose account it signed in to; and `offline_access`,
/// without which ZITADEL gives no refresh token and every new `fire` process would be signed out
/// (Q-F08-13). ZITADEL has no scope for Fire's one permission: the token's audience, Fire's own
/// project, is that permission. A token with anything else is refused.
pub const EVER_ID_SCOPE: &str = "openid email offline_access";

/// Rauthy's default issuer: Ever ID's, so nothing points at a host Ever does not run
/// (D-F08-20). Whoever runs Rauthy names theirs with `FIRE_AUTH_ISSUER`.
pub const RAUTHY_ISSUER: &str = EVER_ID_ISSUER;

/// Fire's public client identifier at Rauthy.
pub const RAUTHY_CLIENT_ID: &str = "ever-fire";

/// The longest client id accepted from the environment.
const CLIENT_ID_MAX: usize = 255;

/// The identity provider Fire signs in with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Provider {
    /// Ever ID, the ZITADEL instance at `auth.ever.co`. The default.
    #[default]
    EverId,
    /// Rauthy, the second open-source provider, at the issuer `FIRE_AUTH_ISSUER` names.
    Rauthy,
}

impl Provider {
    /// Both, Ever ID first.
    pub const ALL: [Self; 2] = [Self::EverId, Self::Rauthy];

    /// Reads the switch's value: `ever-id` (or `ever_id`) or `rauthy`, in any case. Anything else is
    /// a configuration error, never a silent fall back to the default.
    pub fn parse(text: &str) -> Result<Self, AuthError> {
        let wanted = text.trim();
        match wanted.to_ascii_lowercase().as_str() {
            "ever-id" | "ever_id" => Ok(Self::EverId),
            "rauthy" => Ok(Self::Rauthy),
            _ => Err(AuthError::Config {
                reason: format!(
                    "`{PROVIDER_ENV}` is `{wanted}`, and it takes `ever-id` or `rauthy`"
                ),
            }),
        }
    }

    /// The switch's value for it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::EverId => "ever-id",
            Self::Rauthy => "rauthy",
        }
    }

    /// Its name, as a person reads it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::EverId => "Ever ID",
            Self::Rauthy => "Rauthy",
        }
    }

    /// Its issuer, unless `FIRE_AUTH_ISSUER` names another.
    pub const fn issuer(self) -> &'static str {
        match self {
            Self::EverId => EVER_ID_ISSUER,
            Self::Rauthy => RAUTHY_ISSUER,
        }
    }

    /// What Fire asks it for, and the widest scope a token from it may carry.
    pub const fn scope(self) -> &'static str {
        match self {
            Self::EverId => EVER_ID_SCOPE,
            Self::Rauthy => SCOPE,
        }
    }

    /// Fire's client id at this issuer, when the build knows one. Ever ID's are assigned by
    /// ZITADEL per instance, so the stage instance has its own; any other issuer needs
    /// `FIRE_AUTH_CLIENT_ID`.
    pub fn registered_client(self, issuer: &str) -> Option<&'static str> {
        match self {
            Self::EverId if issuer == EVER_ID_ISSUER => Some(EVER_ID_CLIENT_ID),
            Self::EverId if issuer == EVER_ID_STAGE_ISSUER => Some(EVER_ID_STAGE_CLIENT_ID),
            Self::EverId => None,
            Self::Rauthy => Some(RAUTHY_CLIENT_ID),
        }
    }
}

impl fmt::Display for Provider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Fire as a public client of one issuer: its identifier there and the scope it asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Client {
    id: String,
    scope: &'static str,
}

impl Client {
    /// A client with this identifier, asking for this scope.
    ///
    /// The identifier is one to 255 visible characters with no space: it goes into a form field
    /// and a query string, and a value with a space or a line break in it is a pasting mistake.
    pub fn new(id: &str, scope: &'static str) -> Result<Self, AuthError> {
        let id = id.trim();
        let visible =
            !id.is_empty() && id.len() <= CLIENT_ID_MAX && id.bytes().all(|b| b.is_ascii_graphic());
        if !visible {
            return Err(AuthError::Config {
                reason: format!(
                    "`{CLIENT_ID_ENV}` must be 1 to {CLIENT_ID_MAX} visible characters with no space"
                ),
            });
        }
        Ok(Self {
            id: id.to_owned(),
            scope,
        })
    }

    /// The identifier.
    pub fn id(&self) -> &str {
        &self.id
    }

    /// The scope it asks for.
    pub const fn scope(&self) -> &'static str {
        self.scope
    }
}

/// Where Fire signs in and as whom: the provider, its issuer, and Fire's client id there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthConfig {
    provider: Provider,
    issuer: Issuer,
    client_id: Option<String>,
}

impl AuthConfig {
    /// A provider at its own issuer, with the client the build knows there, if any.
    pub fn of(provider: Provider) -> Result<Self, AuthError> {
        Ok(Self {
            provider,
            issuer: Issuer::new(provider.issuer())?,
            client_id: provider
                .registered_client(provider.issuer())
                .map(str::to_owned),
        })
    }

    /// Reads the switch and the two overrides through `lookup`, which the command line points at
    /// the process's environment and a test at a table. A value that is empty counts as unset.
    ///
    /// `FIRE_AUTH_PROVIDER` picks the provider (Ever ID when unset); `FIRE_AUTH_ISSUER` replaces
    /// its issuer; `FIRE_AUTH_CLIENT_ID` replaces its client id. An unknown provider, an issuer
    /// that is not `https` and a client id that is not one visible word are refused here.
    pub fn from_env(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, AuthError> {
        let read = |name: &str| {
            lookup(name)
                .map(|value| value.trim().to_owned())
                .filter(|value| !value.is_empty())
        };
        let provider = match read(PROVIDER_ENV) {
            Some(value) => Provider::parse(&value)?,
            None => Provider::default(),
        };
        let mut config = Self::of(provider)?;
        if let Some(url) = read(ISSUER_ENV) {
            config.issuer = Issuer::new(&url)?;
            config.client_id = provider
                .registered_client(config.issuer.url())
                .map(str::to_owned);
        }
        if let Some(id) = read(CLIENT_ID_ENV) {
            config = config.with_client_id(&id)?;
        }
        Ok(config)
    }

    /// The same, at another issuer.
    #[must_use]
    pub fn with_issuer(mut self, issuer: Issuer) -> Self {
        self.issuer = issuer;
        self
    }

    /// The same, with another client id.
    pub fn with_client_id(mut self, id: &str) -> Result<Self, AuthError> {
        self.client_id = Some(Client::new(id, self.provider.scope())?.id);
        Ok(self)
    }

    /// The provider.
    pub const fn provider(&self) -> Provider {
        self.provider
    }

    /// The issuer.
    pub const fn issuer(&self) -> &Issuer {
        &self.issuer
    }

    /// Fire's client id there, when there is one.
    pub fn client_id(&self) -> Option<&str> {
        self.client_id.as_deref()
    }

    /// Fire as a client there — or, when the provider has no client for Fire yet, the error that
    /// says how to go on.
    pub fn client(&self) -> Result<Client, AuthError> {
        let id = self
            .client_id
            .as_deref()
            .ok_or_else(|| AuthError::NoClient {
                provider: self.provider.name().to_owned(),
            })?;
        Client::new(id, self.provider.scope())
    }

    /// Where a session made with these settings comes from, in words: the issuer, and the client
    /// when there is one.
    pub fn label(&self) -> String {
        label(Some(self.issuer.url()), self.client_id())
    }
}

/// An issuer and a client id, in words, for a message.
pub(crate) fn label(issuer: Option<&str>, client_id: Option<&str>) -> String {
    match (issuer, client_id) {
        (Some(issuer), Some(client)) => format!("{issuer} (client `{client}`)"),
        (Some(issuer), None) => issuer.to_owned(),
        (None, _) => "an issuer this machine did not record".to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// A lookup over a fixed table, so no test touches the process's environment.
    fn env(pairs: &[(&str, &str)]) -> impl Fn(&str) -> Option<String> {
        let table: HashMap<String, String> = pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect();
        move |name| table.get(name).cloned()
    }

    #[test]
    fn with_nothing_set_fire_signs_in_with_ever_id_as_its_registered_client() {
        let config = AuthConfig::from_env(env(&[])).unwrap();
        assert_eq!(config.provider(), Provider::EverId);
        assert_eq!(config.issuer().url(), "https://auth.ever.co");
        assert_eq!(config.client_id(), Some("402975707405224416"));
        let client = config.client().unwrap();
        assert_eq!(client.id(), EVER_ID_CLIENT_ID);
        assert_eq!(client.scope(), "openid email offline_access");
    }

    #[test]
    fn ever_ids_stage_instance_has_its_own_client() {
        let config =
            AuthConfig::from_env(env(&[(ISSUER_ENV, "https://auth-stage.ever.co/")])).unwrap();
        assert_eq!(config.provider(), Provider::EverId);
        assert_eq!(config.client_id(), Some(EVER_ID_STAGE_CLIENT_ID));
        assert_ne!(EVER_ID_STAGE_CLIENT_ID, EVER_ID_CLIENT_ID);
    }

    #[test]
    fn ever_id_at_an_issuer_fire_has_no_client_at_says_how_to_go_on() {
        let config = AuthConfig::from_env(env(&[(ISSUER_ENV, "https://id.example")])).unwrap();
        assert_eq!(config.provider(), Provider::EverId);
        assert_eq!(config.client_id(), None);

        let error = config.client().unwrap_err();
        assert_eq!(
            error,
            AuthError::NoClient {
                provider: "Ever ID".to_owned()
            }
        );
        let message = error.to_string();
        assert!(message.contains(&format!("{CLIENT_ID_ENV}=")), "{message}");
        assert!(
            message.contains(&format!("{PROVIDER_ENV}=rauthy")),
            "{message}"
        );
        assert_eq!(error.code(), "usage");
    }

    #[test]
    fn rauthy_defaults_to_ever_ids_issuer_and_keeps_its_own_client() {
        let config = AuthConfig::from_env(env(&[(PROVIDER_ENV, "rauthy")])).unwrap();
        assert_eq!(config.provider(), Provider::Rauthy);
        assert_eq!(config.issuer().url(), EVER_ID_ISSUER);
        let client = config.client().unwrap();
        assert_eq!(client.id(), "ever-fire");
        assert_eq!(client.scope(), "fire:setup");
    }

    #[test]
    fn ever_id_asks_for_openid_email_and_a_refresh_token() {
        let config = AuthConfig::from_env(env(&[(CLIENT_ID_ENV, "312345678901234567")])).unwrap();
        let client = config.client().unwrap();
        assert_eq!(client.id(), "312345678901234567");
        assert_eq!(client.scope(), "openid email offline_access");
        assert_eq!(
            config.label(),
            "https://auth.ever.co (client `312345678901234567`)"
        );
    }

    #[test]
    fn the_switch_takes_two_names_in_any_case_and_refuses_everything_else() {
        for (text, provider) in [
            ("ever-id", Provider::EverId),
            ("ever_id", Provider::EverId),
            (" Ever-ID ", Provider::EverId),
            ("rauthy", Provider::Rauthy),
            ("RAUTHY", Provider::Rauthy),
        ] {
            assert_eq!(Provider::parse(text).unwrap(), provider, "{text}");
        }
        for unknown in ["retired", "zitadel", "ever", "ever-id,rauthy", "none"] {
            let error = AuthConfig::from_env(env(&[(PROVIDER_ENV, unknown)])).unwrap_err();
            assert!(matches!(error, AuthError::Config { .. }), "{unknown}");
            let message = error.to_string();
            assert!(message.contains(PROVIDER_ENV), "{message}");
            assert!(message.contains("`ever-id` or `rauthy`"), "{message}");
            assert_eq!(error.code(), "usage");
        }
    }

    #[test]
    fn an_empty_value_counts_as_unset() {
        let config = AuthConfig::from_env(env(&[
            (PROVIDER_ENV, " "),
            (ISSUER_ENV, ""),
            (CLIENT_ID_ENV, ""),
        ]))
        .unwrap();
        assert_eq!(config, AuthConfig::of(Provider::EverId).unwrap());
    }

    #[test]
    fn the_issuer_and_the_client_id_can_each_be_overridden() {
        let config = AuthConfig::from_env(env(&[
            (PROVIDER_ENV, "ever-id"),
            (ISSUER_ENV, "https://auth-stage.ever.co/"),
            (CLIENT_ID_ENV, "a-client@fire"),
        ]))
        .unwrap();
        assert_eq!(config.issuer().url(), "https://auth-stage.ever.co");
        assert_eq!(config.client().unwrap().id(), "a-client@fire");

        // Rauthy at a development provider keeps its own client unless told otherwise.
        let config = AuthConfig::from_env(env(&[
            (PROVIDER_ENV, "rauthy"),
            (ISSUER_ENV, "http://127.0.0.1:8080/auth/v1"),
        ]))
        .unwrap();
        assert_eq!(config.issuer().url(), "http://127.0.0.1:8080/auth/v1");
        assert_eq!(config.client().unwrap().id(), "ever-fire");
    }

    #[test]
    fn a_bad_issuer_or_client_id_is_refused_rather_than_used() {
        assert!(matches!(
            AuthConfig::from_env(env(&[(ISSUER_ENV, "http://auth.example.invalid")])),
            Err(AuthError::Issuer { .. })
        ));
        for bad in ["two words", "a\nline", "a\u{e9}", &"x".repeat(256)] {
            let error = AuthConfig::from_env(env(&[(CLIENT_ID_ENV, bad)])).unwrap_err();
            assert!(matches!(error, AuthError::Config { .. }), "{bad:?}");
            assert!(error.to_string().contains(CLIENT_ID_ENV));
        }
    }

    #[test]
    fn every_provider_has_an_https_issuer_and_asks_for_what_it_needs() {
        for provider in Provider::ALL {
            let config = AuthConfig::of(provider).unwrap();
            assert!(config.issuer().url().starts_with("https://"));
            assert_eq!(
                config.issuer().url(),
                EVER_ID_ISSUER,
                "nothing points at a host Ever does not run"
            );
            assert_eq!(Provider::parse(provider.as_str()).unwrap(), provider);
            assert_eq!(provider.to_string(), provider.as_str());
        }
        assert_eq!(Provider::Rauthy.scope(), SCOPE, "Fire's one permission");
        let ever_id: Vec<&str> = Provider::EverId.scope().split_whitespace().collect();
        assert!(ever_id.contains(&"openid") && ever_id.contains(&"offline_access"));
        assert_eq!(Provider::default(), Provider::EverId);
        assert_eq!(Provider::ALL[0], Provider::EverId, "Ever ID comes first");
    }

    #[test]
    fn a_session_with_no_recorded_issuer_is_named_as_such() {
        assert_eq!(
            label(None, Some("ever-fire")),
            "an issuer this machine did not record"
        );
        assert_eq!(
            label(Some("https://auth.ever.co"), None),
            "https://auth.ever.co"
        );
    }
}
