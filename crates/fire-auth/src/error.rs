// SPDX-License-Identifier: Apache-2.0
//! What can go wrong while signing in (spec F08).
//!
//! No variant carries a token, a code or a key, and none quotes a provider's body beyond a code
//! the specification defines. An error message is read by a person and written to a log.

/// Why a sign-in step did not work.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AuthError {
    /// This build has no network transport yet (spec F07, D-F07-14).
    #[error("no network transport is built into this binary yet, so signing in cannot be tried")]
    NoTransport,
    /// The identity provider could not be reached.
    #[error("the sign-in service could not be reached: {reason}")]
    Unavailable {
        /// What happened, in one sentence.
        reason: String,
    },
    /// The provider's answer was not what the protocol says.
    #[error("the sign-in service answered in a way Fire does not understand: {what}")]
    Malformed {
        /// Which part was wrong.
        what: String,
    },
    /// The configuration of the issuer itself is refused.
    #[error("the sign-in address is refused: {reason}")]
    Issuer {
        /// Why.
        reason: String,
    },
    /// A sign-in setting in the environment is wrong (spec F08, D-F08-19).
    #[error("the sign-in settings are wrong: {reason}")]
    Config {
        /// Which setting, and what it takes.
        reason: String,
    },
    /// The provider has no client for Fire at this issuer, and the environment names none
    /// (D-F08-19).
    #[error(
        "{provider} has no client registered for Fire at this issuer: set \
         `FIRE_AUTH_CLIENT_ID=<client id>` to name one, or `FIRE_AUTH_PROVIDER=rauthy` to sign in \
         with Rauthy"
    )]
    NoClient {
        /// The provider's name.
        provider: String,
    },
    /// The session kept on this machine was made at another issuer, or with another client, so
    /// its token is not sent here (D-F08-19).
    #[error(
        "the session kept on this machine was made at {stored}, not at {current}, so its token \
         is not sent there; sign in again"
    )]
    OtherIssuer {
        /// Where the kept session was made.
        stored: String,
        /// Where Fire signs in now.
        current: String,
    },
    /// The user has not finished signing in yet.
    #[error("waiting for the sign-in to be approved")]
    Pending,
    /// The user said no.
    #[error("the sign-in was declined")]
    Denied,
    /// The code ran out before it was used.
    #[error("the sign-in code expired before it was used")]
    Expired,
    /// The provider refused the token or the grant.
    #[error("signing in failed: {reason}")]
    Refused {
        /// The error code the protocol defines, never prose from the body.
        reason: String,
    },
    /// The token came back with more than Fire asked for.
    #[error("the token came back with a wider scope than `{wanted}`, so it was not kept")]
    WiderScope {
        /// What Fire asked for.
        wanted: String,
    },
    /// The callback did not match the request Fire made.
    #[error("the sign-in answer did not match the request Fire made, so it was ignored")]
    StateMismatch,
    /// There is no session on this machine.
    #[error("this machine is not signed in to Ever")]
    NotSignedIn,
    /// The secret store could not be read or written.
    #[error("the token store could not be used: {reason}")]
    Store {
        /// Why.
        reason: String,
    },
    /// The operating system's random source failed.
    #[error("the operating system's random source is not available: {reason}")]
    Random {
        /// Why.
        reason: String,
    },
    /// A browser could not be opened, or a port could not be bound.
    #[error("the browser flow is not available here: {reason}")]
    NoBrowser {
        /// Why.
        reason: String,
    },
    /// Nothing happened before the deadline.
    #[error("the sign-in was not completed in time")]
    TimedOut,
}

impl AuthError {
    /// The code a script and the command line branch on.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::NoTransport | Self::Unavailable { .. } | Self::NoBrowser { .. } => {
                "brain_unavailable"
            }
            Self::Pending | Self::TimedOut => "auth_pending",
            Self::Denied
            | Self::Expired
            | Self::Refused { .. }
            | Self::WiderScope { .. }
            | Self::StateMismatch
            | Self::NotSignedIn
            | Self::OtherIssuer { .. } => "brain_auth",
            Self::Malformed { .. }
            | Self::Issuer { .. }
            | Self::Store { .. }
            | Self::Random { .. } => "auth_failed",
            // An environment variable is wrong or missing: the command line's `usage`.
            Self::Config { .. } | Self::NoClient { .. } => "usage",
        }
    }

    /// Whether the caller should keep polling.
    pub const fn is_pending(&self) -> bool {
        matches!(self, Self::Pending)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_message_carries_a_secret() {
        // Every variant is built from Fire's own words or a protocol code.
        let errors = [
            AuthError::NoTransport,
            AuthError::Unavailable {
                reason: "the host did not answer".to_owned(),
            },
            AuthError::Refused {
                reason: "invalid_grant".to_owned(),
            },
            AuthError::WiderScope {
                wanted: "fire:setup".to_owned(),
            },
            AuthError::StateMismatch,
            AuthError::NotSignedIn,
            AuthError::NoClient {
                provider: "Ever ID".to_owned(),
            },
            AuthError::OtherIssuer {
                stored: "https://auth.ever.co (client `ever-fire`)".to_owned(),
                current: "https://auth.ever.co".to_owned(),
            },
        ];
        for error in errors {
            let shown = format!("{error} {error:?}");
            assert!(!shown.contains("Bearer"));
            assert!(!shown.to_lowercase().contains("secret"));
        }
    }

    #[test]
    fn the_codes_separate_waiting_from_failing() {
        assert!(AuthError::Pending.is_pending());
        assert_eq!(AuthError::Pending.code(), "auth_pending");
        assert_eq!(AuthError::Denied.code(), "brain_auth");
        assert_eq!(AuthError::NoTransport.code(), "brain_unavailable");
        assert!(!AuthError::Denied.is_pending());
    }

    #[test]
    fn a_setting_is_a_usage_error_and_a_session_from_elsewhere_is_a_sign_in_again() {
        let missing = AuthError::NoClient {
            provider: "Ever ID".to_owned(),
        };
        assert_eq!(missing.code(), "usage");
        let shown = missing.to_string();
        assert!(
            shown.starts_with("Ever ID has no client registered for Fire at this issuer"),
            "{shown}"
        );
        assert!(
            shown.contains("`FIRE_AUTH_CLIENT_ID=<client id>`"),
            "{shown}"
        );
        assert!(shown.contains("`FIRE_AUTH_PROVIDER=rauthy`"), "{shown}");
        assert!(
            !shown.contains("  "),
            "the continued line reads as one: {shown}"
        );

        let elsewhere = AuthError::OtherIssuer {
            stored: "https://auth.ever.co".to_owned(),
            current: "https://auth.ever.co".to_owned(),
        };
        assert_eq!(elsewhere.code(), "brain_auth");
        assert!(elsewhere.to_string().ends_with("sign in again"));
        assert!(!elsewhere.to_string().contains("  "));
    }
}
