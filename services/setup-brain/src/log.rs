// SPDX-License-Identifier: Apache-2.0
//! What the gateway writes down (spec F08, D-F08-16).
//!
//! Counts, not content. One record per request: when, a salted hash of the account, a salted hash
//! of the device, the model, the status, the latency, the token counts, and which budget refused
//! it when one did.
//!
//! **Never** the messages, the system prompt, the tool definitions, the machine summary, the
//! knowledge-base snippets or the answer. The type below is the enforcement: its constructor
//! takes the admission and the counts, and there is no field and no method that could be handed a
//! request body.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::contract::Budget;
use crate::limits::Key;

/// How many characters of a hash are kept. Enough to tell two accounts apart in a day's traffic,
/// not enough to be a handle on anybody.
pub const HASH_CHARS: usize = 16;

/// A salted hash of an identifier.
pub fn salted(salt: &str, value: &str) -> String {
    use std::fmt::Write;
    let mut hasher = Sha256::new();
    hasher.update(salt.as_bytes());
    hasher.update(b":");
    hasher.update(value.as_bytes());
    let digest = hasher.finalize();
    let mut out = String::with_capacity(HASH_CHARS);
    for byte in digest.iter().take(HASH_CHARS / 2) {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// What happened to one request. Counts and a status, and nothing that could hold a body.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Outcome {
    /// The status that went back.
    pub status: u16,
    /// How long it took.
    pub latency_ms: u64,
    /// Tokens in the request.
    pub prompt_tokens: u64,
    /// Tokens in the answer.
    pub completion_tokens: u64,
    /// Which budget refused it, when one did.
    pub refused: Option<Budget>,
}

impl Outcome {
    /// A request that was refused before it reached the model.
    pub const fn refused(status: u16, budget: Option<Budget>) -> Self {
        Self {
            status,
            latency_ms: 0,
            prompt_tokens: 0,
            completion_tokens: 0,
            refused: budget,
        }
    }
}

/// One line of the gateway's log.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RequestRecord {
    /// When, in milliseconds since the epoch.
    pub at_ms: i64,
    /// The account, hashed with the service's salt.
    pub subject_hash: String,
    /// The device, hashed with the same salt.
    pub device_hash: String,
    /// Which model answered.
    pub model: String,
    /// The status that went back.
    pub status: u16,
    /// How long it took.
    pub latency_ms: u64,
    /// Tokens in the request.
    pub prompt_tokens: u64,
    /// Tokens in the answer.
    pub completion_tokens: u64,
    /// Which budget refused it, when one did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub refused_budget: Option<String>,
}

impl RequestRecord {
    /// Records one request. There is no argument here that could carry a body.
    pub fn of(salt: &str, key: &Key, at_ms: i64, model: &str, outcome: &Outcome) -> Self {
        Self {
            at_ms,
            subject_hash: salted(salt, &key.subject),
            device_hash: salted(salt, &key.device),
            model: model.to_owned(),
            status: outcome.status,
            latency_ms: outcome.latency_ms,
            prompt_tokens: outcome.prompt_tokens,
            completion_tokens: outcome.completion_tokens,
            refused_budget: outcome.refused.map(|budget| budget.as_str().to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key() -> Key {
        Key {
            subject: "an-account".to_owned(),
            device: "a-device".to_owned(),
        }
    }

    #[test]
    fn a_record_holds_counts_and_nothing_else() {
        let record = RequestRecord::of(
            "a-salt",
            &key(),
            1_700_000_000_000,
            "whatever-serves-it",
            &Outcome {
                status: 200,
                latency_ms: 1234,
                prompt_tokens: 900,
                completion_tokens: 40,
                refused: None,
            },
        );
        let value = serde_json::to_value(&record).unwrap();
        let fields: Vec<&String> = value.as_object().unwrap().keys().collect();
        assert_eq!(
            fields,
            [
                "at_ms",
                "completion_tokens",
                "device_hash",
                "latency_ms",
                "model",
                "prompt_tokens",
                "status",
                "subject_hash",
            ]
        );
    }

    #[test]
    fn a_distinctive_string_from_a_request_is_in_no_field() {
        // The string below stands in for a user's machine summary. The record is built from the
        // admission and the counts, so there is nowhere for it to go.
        let secret_sentence = "this machine is called sams-laptop and has a key in it";
        let record = RequestRecord::of(
            "a-salt",
            &key(),
            0,
            "whatever-serves-it",
            &Outcome::refused(429, Some(Budget::AccountRunsPerDay)),
        );
        let written = serde_json::to_string(&record).unwrap();
        assert!(!written.contains(secret_sentence));
        assert!(!written.contains("sams-laptop"));
        assert!(!written.contains("an-account"), "the account is hashed");
        assert!(!written.contains("a-device"), "the device is hashed");
        assert!(written.contains("account_runs_per_day"));
    }

    #[test]
    fn the_hash_is_salted_and_stable() {
        let first = salted("a-salt", "an-account");
        assert_eq!(first, salted("a-salt", "an-account"));
        assert_ne!(first, salted("another-salt", "an-account"));
        assert_ne!(first, salted("a-salt", "another-account"));
        assert_eq!(first.len(), HASH_CHARS);
        assert!(first.chars().all(|c| c.is_ascii_hexdigit()));
    }
}
