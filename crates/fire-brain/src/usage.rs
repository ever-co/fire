// SPDX-License-Identifier: Apache-2.0
//! What a call cost (spec F07, D-F07-11).
//!
//! Token counts come from the provider's own answer where it gives them, and are marked estimated
//! otherwise. A cost is computed only from a price the knowledge base carries for that model; with
//! no price the cost is `None` and is reported as unknown — never as zero, because a bill of zero
//! is a statement and "I do not know" is the truth.

use serde::{Deserialize, Serialize};

use crate::capability::Price;

/// What one call used.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Usage {
    /// Tokens in the request.
    pub prompt_tokens: u64,
    /// Tokens in the answer.
    pub completion_tokens: u64,
    /// Both together.
    pub total_tokens: u64,
    /// Tokens the provider said it served from its own cache.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cached_tokens: Option<u64>,
    /// Whether the counts are Fire's estimate rather than the provider's own.
    pub estimated: bool,
    /// What it cost, in millionths of a unit of currency, when a price is known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_micros: Option<u64>,
    /// How long the call took.
    pub latency_ms: u64,
    /// How many attempts it took, including the first.
    pub attempts: u32,
}

impl Usage {
    /// Counts the provider reported itself.
    pub const fn reported(prompt_tokens: u64, completion_tokens: u64) -> Self {
        Self {
            prompt_tokens,
            completion_tokens,
            total_tokens: prompt_tokens + completion_tokens,
            cached_tokens: None,
            estimated: false,
            cost_micros: None,
            latency_ms: 0,
            attempts: 1,
        }
    }

    /// Counts Fire worked out from the bytes it sent and received.
    pub const fn estimated(prompt_tokens: u64, completion_tokens: u64) -> Self {
        Self {
            estimated: true,
            ..Self::reported(prompt_tokens, completion_tokens)
        }
    }

    /// How long it took.
    #[must_use]
    pub const fn took(mut self, latency_ms: u64) -> Self {
        self.latency_ms = latency_ms;
        self
    }

    /// How many attempts it took.
    #[must_use]
    pub const fn after(mut self, attempts: u32) -> Self {
        self.attempts = attempts;
        self
    }

    /// Prices the call, when the knowledge base carries a price for the model.
    ///
    /// An estimated token count is never priced: an estimate on a bill would look like a number.
    #[must_use]
    pub fn priced(mut self, price: Option<Price>) -> Self {
        self.cost_micros = match price {
            Some(price) if !self.estimated => Some(
                self.prompt_tokens * price.input_micros_per_1k / 1000
                    + self.completion_tokens * price.output_micros_per_1k / 1000,
            ),
            _ => None,
        };
        self
    }
}

/// What a run has used so far, over every call to every brain.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Ledger {
    /// How many calls were made.
    pub calls: u32,
    /// Tokens in the requests.
    pub prompt_tokens: u64,
    /// Tokens in the answers.
    pub completion_tokens: u64,
    /// How long they took together.
    pub latency_ms: u64,
    /// What they cost together, when every call had a price.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_micros: Option<u64>,
    /// Whether at least one call had no price, so the cost above is not the whole bill.
    pub cost_partial: bool,
    /// Whether at least one call's counts were estimated.
    pub estimated: bool,
}

impl Ledger {
    /// An empty ledger.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds one call.
    pub fn add(&mut self, usage: &Usage) {
        self.calls += 1;
        self.prompt_tokens += usage.prompt_tokens;
        self.completion_tokens += usage.completion_tokens;
        self.latency_ms += usage.latency_ms;
        self.estimated |= usage.estimated;
        match usage.cost_micros {
            Some(cost) => self.cost_micros = Some(self.cost_micros.unwrap_or(0) + cost),
            None => self.cost_partial = true,
        }
    }

    /// Tokens in both directions.
    pub const fn total_tokens(&self) -> u64 {
        self.prompt_tokens + self.completion_tokens
    }

    /// What to show a person: the cost, whether it is complete, or that it is unknown.
    pub fn cost_summary(&self) -> String {
        match (self.cost_micros, self.cost_partial) {
            (None, _) => "unknown".to_owned(),
            (Some(cost), true) => format!("at least {cost} µ"),
            (Some(cost), false) => format!("{cost} µ"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRICE: Price = Price {
        input_micros_per_1k: 100,
        output_micros_per_1k: 400,
    };

    #[test]
    fn a_reported_call_is_priced_from_the_knowledge_bases_numbers() {
        let usage = Usage::reported(2000, 500).took(1200).priced(Some(PRICE));
        assert_eq!(usage.total_tokens, 2500);
        assert!(!usage.estimated);
        assert_eq!(usage.cost_micros, Some(200 + 200));
        assert_eq!(usage.latency_ms, 1200);
        assert_eq!(usage.attempts, 1);
    }

    #[test]
    fn no_price_means_unknown_and_never_zero() {
        let usage = Usage::reported(1000, 1000).priced(None);
        assert_eq!(usage.cost_micros, None);
        let mut ledger = Ledger::new();
        ledger.add(&usage);
        assert_eq!(ledger.cost_summary(), "unknown");
        assert!(ledger.cost_partial);
    }

    #[test]
    fn an_estimate_is_never_priced() {
        let usage = Usage::estimated(1000, 1000).priced(Some(PRICE));
        assert!(usage.estimated);
        assert_eq!(usage.cost_micros, None);
    }

    #[test]
    fn the_ledger_sums_and_says_when_it_is_incomplete() {
        let mut ledger = Ledger::new();
        ledger.add(&Usage::reported(1000, 100).took(10).priced(Some(PRICE)));
        ledger.add(&Usage::reported(1000, 100).took(20).priced(Some(PRICE)));
        assert_eq!(ledger.calls, 2);
        assert_eq!(ledger.total_tokens(), 2200);
        assert_eq!(ledger.latency_ms, 30);
        assert_eq!(ledger.cost_summary(), "280 µ");
        assert!(!ledger.cost_partial);

        ledger.add(&Usage::reported(10, 10).priced(None));
        assert!(ledger.cost_partial);
        assert_eq!(ledger.cost_summary(), "at least 280 µ");
    }

    #[test]
    fn the_ledger_remembers_that_a_count_was_estimated() {
        let mut ledger = Ledger::new();
        ledger.add(&Usage::reported(10, 10));
        assert!(!ledger.estimated);
        ledger.add(&Usage::estimated(10, 10));
        assert!(ledger.estimated);
    }
}
