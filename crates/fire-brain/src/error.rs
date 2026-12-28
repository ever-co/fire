// SPDX-License-Identifier: Apache-2.0
//! What can go wrong when a brain is asked (spec F07, D-F07-10).
//!
//! Five variants, because the caller does five different things with them. The ladder above these
//! errors — a second attempt with the validator's message, then the knowledge base's deterministic
//! default, then a question — belongs to the run state machine (F09): only it knows what the
//! default for a decision is. A brain never fails a run; there is always a default below it.

use std::fmt;
use std::time::Duration;

use crate::validate::Invalid;

/// Why a brain did not answer, or answered something Fire refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum BrainError {
    /// Unreachable: no network, a dead sidecar, a gateway that is down, or no brain configured.
    #[error("the brain is not available: {reason}")]
    Unavailable {
        /// What was wrong, in one sentence, with nothing from a provider's body in it.
        reason: String,
        /// How long to wait before trying again, when the far side said.
        retry_after: Option<Duration>,
    },
    /// The account's or the device's budget is spent.
    #[error("the brain is rate-limited; it can be used again in {}s", retry_after.as_secs())]
    RateLimited {
        /// How long to wait. A far side that gave no usable delay gets the one-minute default.
        retry_after: Duration,
        /// Which budget ran out, as the far side named it.
        budget: Option<String>,
    },
    /// The answer failed validation (D-F07-6). Nothing changed.
    #[error("the brain's answer was refused: {0}")]
    Invalid(#[from] Invalid),
    /// The deadline passed with no complete answer.
    #[error("the brain did not answer within {}ms", after.as_millis())]
    Timeout {
        /// The deadline that passed.
        after: Duration,
    },
    /// No token, an expired token that refresh did not fix, or a key the provider rejected.
    #[error("the brain refused the credentials: {reason}")]
    Auth {
        /// What was wrong, without any detail from the provider's body beyond its status.
        reason: String,
    },
}

impl BrainError {
    /// An [`BrainError::Unavailable`] with no delay.
    pub fn unavailable(reason: impl Into<String>) -> Self {
        Self::Unavailable {
            reason: reason.into(),
            retry_after: None,
        }
    }

    /// The code a script and the command line branch on.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Unavailable { .. } => "brain_unavailable",
            Self::RateLimited { .. } => "brain_rate_limited",
            Self::Invalid(_) => "brain_invalid_output",
            Self::Timeout { .. } => "brain_timeout",
            Self::Auth { .. } => "brain_auth",
        }
    }

    /// What this crate itself does next.
    ///
    /// At most one transport-level retry, only for the two variants that mean "the far side did
    /// not answer", and only inside the call's deadline. Everything beyond that is F09's ladder.
    pub const fn advice(&self) -> RetryAdvice {
        match self {
            Self::Unavailable { retry_after, .. } => RetryAdvice::RetryOnce {
                after: match retry_after {
                    Some(delay) => *delay,
                    None => Duration::from_millis(500),
                },
            },
            Self::Timeout { .. } => RetryAdvice::RetryOnce {
                after: Duration::from_millis(0),
            },
            // A rate limit is the state machine's pause, an invalid answer is its retry with the
            // validator's message, and bad credentials need a person. None of them is ours.
            Self::RateLimited { .. } | Self::Invalid(_) | Self::Auth { .. } => RetryAdvice::Stop,
        }
    }
}

/// What the adapter does after a failure, before it gives up and returns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RetryAdvice {
    /// Try the same call once more after this delay, if the deadline allows it.
    RetryOnce {
        /// How long to wait first.
        after: Duration,
    },
    /// Return the error to the caller.
    Stop,
}

/// Why an answer was refused. One code per check of D-F07-6, plus the two the stream can raise.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InvalidCode {
    /// The answer was not JSON.
    NotJson,
    /// Something followed the JSON document.
    TrailingContent,
    /// The document was not an object.
    NotAnObject,
    /// The object had no `action` field.
    NoAction,
    /// A field was given twice.
    RepeatedField,
    /// The action name is not one Fire defines.
    UnknownAction,
    /// The action exists but is not allowed in this call's state.
    ActionNotAllowed,
    /// A field the action needs is missing.
    MissingField,
    /// A field the action does not have was present.
    UnknownField,
    /// A field had the wrong JSON type.
    WrongType,
    /// An identifier was not a member of the enumeration sent with the call.
    UnknownValue,
    /// An integer was outside the bound the schema gave.
    OutOfRange,
    /// Text was longer than its limit.
    TooLong,
    /// Text held a control character.
    ControlCharacter,
    /// More than five options were offered.
    TooManyOptions,
    /// The stream ended before the document was complete.
    Truncated,
    /// The answer repeated itself, or passed the output cap without completing.
    Loop,
}

impl InvalidCode {
    /// The code as a script reads it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotJson => "not_json",
            Self::TrailingContent => "trailing_content",
            Self::NotAnObject => "not_an_object",
            Self::NoAction => "no_action",
            Self::RepeatedField => "repeated_field",
            Self::UnknownAction => "unknown_action",
            Self::ActionNotAllowed => "action_not_allowed",
            Self::MissingField => "missing_field",
            Self::UnknownField => "unknown_field",
            Self::WrongType => "wrong_type",
            Self::UnknownValue => "unknown_value",
            Self::OutOfRange => "out_of_range",
            Self::TooLong => "too_long",
            Self::ControlCharacter => "control_character",
            Self::TooManyOptions => "too_many_options",
            Self::Truncated => "truncated",
            Self::Loop => "loop",
        }
    }
}

impl fmt::Display for InvalidCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_variant_has_its_code_and_its_advice() {
        let unavailable = BrainError::unavailable("no transport");
        assert_eq!(unavailable.code(), "brain_unavailable");
        assert!(matches!(
            unavailable.advice(),
            RetryAdvice::RetryOnce { .. }
        ));

        let limited = BrainError::RateLimited {
            retry_after: Duration::from_secs(30),
            budget: Some("requests_per_minute".to_owned()),
        };
        assert_eq!(limited.code(), "brain_rate_limited");
        assert_eq!(limited.advice(), RetryAdvice::Stop);

        let auth = BrainError::Auth {
            reason: "not signed in".to_owned(),
        };
        assert_eq!(auth.code(), "brain_auth");
        assert_eq!(
            auth.advice(),
            RetryAdvice::Stop,
            "credentials need a person"
        );

        let timeout = BrainError::Timeout {
            after: Duration::from_secs(60),
        };
        assert_eq!(timeout.code(), "brain_timeout");
        assert!(matches!(timeout.advice(), RetryAdvice::RetryOnce { .. }));
    }

    #[test]
    fn an_invalid_answer_is_never_retried_by_this_crate() {
        let invalid = BrainError::Invalid(Invalid::new(InvalidCode::UnknownAction, "install"));
        assert_eq!(invalid.code(), "brain_invalid_output");
        assert_eq!(invalid.advice(), RetryAdvice::Stop);
    }

    #[test]
    fn a_rate_limit_says_how_long_to_wait() {
        let limited = BrainError::RateLimited {
            retry_after: Duration::from_secs(45),
            budget: None,
        };
        assert!(limited.to_string().contains("45s"));
    }

    #[test]
    fn every_code_is_distinct() {
        let codes = [
            InvalidCode::NotJson,
            InvalidCode::TrailingContent,
            InvalidCode::NotAnObject,
            InvalidCode::NoAction,
            InvalidCode::RepeatedField,
            InvalidCode::UnknownAction,
            InvalidCode::ActionNotAllowed,
            InvalidCode::MissingField,
            InvalidCode::UnknownField,
            InvalidCode::WrongType,
            InvalidCode::UnknownValue,
            InvalidCode::OutOfRange,
            InvalidCode::TooLong,
            InvalidCode::ControlCharacter,
            InvalidCode::TooManyOptions,
            InvalidCode::Truncated,
            InvalidCode::Loop,
        ];
        let mut seen: Vec<&str> = codes.iter().map(|code| code.as_str()).collect();
        seen.sort_unstable();
        let count = seen.len();
        seen.dedup();
        assert_eq!(seen.len(), count);
    }
}
