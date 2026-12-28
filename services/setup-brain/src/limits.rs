// SPDX-License-Identifier: Apache-2.0
//! Who may ask, how often (spec F08, D-F08-14 and D-F08-15).
//!
//! Four budgets, each keyed on the account **and** on the device, so one account cannot drive a
//! room full of machines through the free brain. A request is admitted or refused **before** any
//! token is spent upstream, so a refusal never leaves a half-answered call or a charge.
//!
//! The numbers are the service's configuration and go back in every answer, so changing them
//! needs no Fire release.

use std::collections::BTreeMap;
use std::sync::Mutex;

use serde::{Deserialize, Serialize};

use crate::contract::Budget;

/// A minute, in milliseconds.
const MINUTE_MS: i64 = 60_000;
/// A day, in milliseconds.
const DAY_MS: i64 = 86_400_000;

/// What an account and a device may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Budgets {
    /// Requests a minute for the account.
    pub account_requests_per_minute: u32,
    /// Requests a minute for one device.
    pub device_requests_per_minute: u32,
    /// Tokens a day for the account.
    pub account_tokens_per_day: u64,
    /// Whole setup runs a day for the account.
    pub account_runs_per_day: u32,
    /// Streams at once for one device.
    pub device_concurrent_streams: u32,
}

impl Default for Budgets {
    /// The proposed default for the hosted pieces: enough for three full setups a day, and not
    /// enough to run a farm.
    fn default() -> Self {
        Self {
            account_requests_per_minute: 60,
            device_requests_per_minute: 20,
            account_tokens_per_day: 600_000,
            account_runs_per_day: 3,
            device_concurrent_streams: 1,
        }
    }
}

/// Who is asking.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Key {
    /// The account's opaque identifier, from the token.
    pub subject: String,
    /// The per-device key, from the header.
    pub device: String,
}

/// What one request is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Admission {
    /// Who is asking.
    pub key: Key,
    /// The run it belongs to, when it names one.
    pub run: Option<String>,
    /// Whether it asks for a stream.
    pub stream: bool,
}

/// Whether a request may go upstream.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// It may.
    Admit,
    /// It may not, and this is why and for how long.
    Refuse {
        /// Which budget ran out.
        budget: Budget,
        /// How long to wait, in whole seconds, never zero.
        retry_after_s: u64,
        /// When it comes back, in milliseconds since the epoch.
        resets_at_ms: i64,
    },
}

/// Where the time comes from, so the day boundary can be tested without waiting for one.
pub trait Clock: Send + Sync {
    /// Milliseconds since the epoch, in UTC.
    fn now_ms(&self) -> i64;
}

/// The system's clock.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemClock;

impl Clock for SystemClock {
    fn now_ms(&self) -> i64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .ok()
            .and_then(|since| i64::try_from(since.as_millis()).ok())
            .unwrap_or(0)
    }
}

/// A clock a test moves by hand.
#[derive(Debug, Default)]
pub struct TestClock(Mutex<i64>);

impl TestClock {
    /// A clock at this moment.
    pub fn at(ms: i64) -> Self {
        Self(Mutex::new(ms))
    }

    /// Moves it forward.
    pub fn advance(&self, ms: i64) {
        if let Ok(mut held) = self.0.lock() {
            *held += ms;
        }
    }
}

impl Clock for TestClock {
    fn now_ms(&self) -> i64 {
        self.0.lock().map_or(0, |held| *held)
    }
}

/// What one account or device has used so far.
#[derive(Debug, Clone, Copy, Default)]
struct Window {
    minute_start_ms: i64,
    minute_count: u32,
    day_start_ms: i64,
    tokens_today: u64,
    runs_today: u32,
    streams_open: u32,
}

impl Window {
    /// Moves the windows on when they have run out. Day boundaries are UTC.
    fn roll(&mut self, now_ms: i64) {
        if now_ms - self.minute_start_ms >= MINUTE_MS {
            self.minute_start_ms = now_ms - now_ms.rem_euclid(MINUTE_MS);
            self.minute_count = 0;
        }
        let day_start = now_ms - now_ms.rem_euclid(DAY_MS);
        if day_start != self.day_start_ms {
            self.day_start_ms = day_start;
            self.tokens_today = 0;
            self.runs_today = 0;
        }
    }
}

/// Decides, counts and remembers.
pub struct Limiter {
    budgets: Budgets,
    clock: Box<dyn Clock>,
    accounts: Mutex<BTreeMap<String, Window>>,
    devices: Mutex<BTreeMap<String, Window>>,
    runs: Mutex<BTreeMap<String, Vec<String>>>,
}

impl Limiter {
    /// A limiter with these budgets and this clock.
    pub fn new(budgets: Budgets, clock: Box<dyn Clock>) -> Self {
        Self {
            budgets,
            clock,
            accounts: Mutex::new(BTreeMap::new()),
            devices: Mutex::new(BTreeMap::new()),
            runs: Mutex::new(BTreeMap::new()),
        }
    }

    /// The budgets it enforces, which every answer carries.
    pub const fn budgets(&self) -> Budgets {
        self.budgets
    }

    /// Whether this request may go upstream, counting it when it may.
    ///
    /// Everything is decided here, before a single token is spent (D-F08-14).
    pub fn admit(&self, admission: &Admission) -> Decision {
        let now = self.clock.now_ms();
        let (Ok(mut accounts), Ok(mut devices), Ok(mut runs)) =
            (self.accounts.lock(), self.devices.lock(), self.runs.lock())
        else {
            // A poisoned lock must not become an open door.
            return Decision::Refuse {
                budget: Budget::AccountRequestsPerMinute,
                retry_after_s: 60,
                resets_at_ms: now + MINUTE_MS,
            };
        };

        let account = accounts.entry(admission.key.subject.clone()).or_default();
        account.roll(now);
        let device = devices.entry(admission.key.device.clone()).or_default();
        device.roll(now);

        let minute_reset = |window: &Window| window.minute_start_ms + MINUTE_MS;
        let day_reset = |window: &Window| window.day_start_ms + DAY_MS;

        if account.minute_count >= self.budgets.account_requests_per_minute {
            return refuse(Budget::AccountRequestsPerMinute, now, minute_reset(account));
        }
        if device.minute_count >= self.budgets.device_requests_per_minute {
            return refuse(Budget::DeviceRequestsPerMinute, now, minute_reset(device));
        }
        if account.tokens_today >= self.budgets.account_tokens_per_day {
            return refuse(Budget::AccountTokensPerDay, now, day_reset(account));
        }
        if admission.stream && device.streams_open >= self.budgets.device_concurrent_streams {
            return refuse(Budget::DeviceConcurrentStreams, now, now + 5_000);
        }

        // A run is counted once, the first time one of its requests arrives today.
        if let Some(run) = &admission.run {
            let seen = runs.entry(admission.key.subject.clone()).or_default();
            if !seen.iter().any(|held| held == run) {
                if account.runs_today >= self.budgets.account_runs_per_day {
                    return refuse(Budget::AccountRunsPerDay, now, day_reset(account));
                }
                account.runs_today += 1;
                seen.push(run.clone());
            }
        }

        account.minute_count += 1;
        device.minute_count += 1;
        if admission.stream {
            device.streams_open += 1;
        }
        Decision::Admit
    }

    /// Records what a request used, after the answer came back.
    pub fn record_usage(&self, key: &Key, tokens: u64) {
        let now = self.clock.now_ms();
        if let Ok(mut accounts) = self.accounts.lock() {
            let account = accounts.entry(key.subject.clone()).or_default();
            account.roll(now);
            account.tokens_today += tokens;
        }
    }

    /// Records that a stream has finished.
    pub fn stream_closed(&self, key: &Key) {
        if let Ok(mut devices) = self.devices.lock() {
            let device = devices.entry(key.device.clone()).or_default();
            device.streams_open = device.streams_open.saturating_sub(1);
        }
    }

    /// How many tokens this account has used today.
    pub fn tokens_today(&self, key: &Key) -> u64 {
        self.accounts
            .lock()
            .ok()
            .and_then(|held| held.get(&key.subject).map(|window| window.tokens_today))
            .unwrap_or(0)
    }
}

/// A refusal with a delay that is never zero: a delay of zero is an invitation to hammer.
fn refuse(budget: Budget, now_ms: i64, resets_at_ms: i64) -> Decision {
    let seconds = (resets_at_ms - now_ms + 999) / 1000;
    Decision::Refuse {
        budget,
        retry_after_s: u64::try_from(seconds.max(1)).unwrap_or(1),
        resets_at_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A clock several things can share, so a test can move time while a limiter holds one.
    struct Shared(std::sync::Arc<TestClock>);

    impl Clock for Shared {
        fn now_ms(&self) -> i64 {
            self.0.now_ms()
        }
    }

    fn key() -> Key {
        Key {
            subject: "an-account".to_owned(),
            device: "a-device".to_owned(),
        }
    }

    fn request() -> Admission {
        Admission {
            key: key(),
            run: None,
            stream: false,
        }
    }

    fn limiter(budgets: Budgets) -> (std::sync::Arc<TestClock>, Limiter) {
        let clock = std::sync::Arc::new(TestClock::at(1_700_000_000_000));
        let limiter = Limiter::new(budgets, Box::new(Shared(clock.clone())));
        (clock, limiter)
    }

    #[test]
    fn requests_are_admitted_up_to_the_minute_budget_and_then_refused() {
        let budgets = Budgets {
            device_requests_per_minute: 3,
            ..Budgets::default()
        };
        let (clock, limiter) = limiter(budgets);
        for _ in 0..3 {
            assert_eq!(limiter.admit(&request()), Decision::Admit);
        }
        let Decision::Refuse {
            budget,
            retry_after_s,
            ..
        } = limiter.admit(&request())
        else {
            panic!("the budget ran out");
        };
        assert_eq!(budget, Budget::DeviceRequestsPerMinute);
        assert!(retry_after_s >= 1, "never zero");

        clock.advance(MINUTE_MS);
        assert_eq!(limiter.admit(&request()), Decision::Admit);
    }

    #[test]
    fn the_account_budget_holds_across_devices() {
        let budgets = Budgets {
            account_requests_per_minute: 2,
            device_requests_per_minute: 100,
            ..Budgets::default()
        };
        let (_clock, limiter) = limiter(budgets);
        for device in ["one", "two", "three"] {
            let admission = Admission {
                key: Key {
                    subject: "an-account".to_owned(),
                    device: device.to_owned(),
                },
                ..request()
            };
            let decision = limiter.admit(&admission);
            if device == "three" {
                let Decision::Refuse { budget, .. } = decision else {
                    panic!("one account cannot drive many machines");
                };
                assert_eq!(budget, Budget::AccountRequestsPerMinute);
            } else {
                assert_eq!(decision, Decision::Admit);
            }
        }
    }

    #[test]
    fn the_day_budgets_reset_at_the_day_boundary() {
        let budgets = Budgets {
            account_tokens_per_day: 100,
            ..Budgets::default()
        };
        let (clock, limiter) = limiter(budgets);
        assert_eq!(limiter.admit(&request()), Decision::Admit);
        limiter.record_usage(&key(), 150);
        assert_eq!(limiter.tokens_today(&key()), 150);

        let Decision::Refuse { budget, .. } = limiter.admit(&request()) else {
            panic!("the day's tokens are spent");
        };
        assert_eq!(budget, Budget::AccountTokensPerDay);

        clock.advance(DAY_MS);
        assert_eq!(limiter.admit(&request()), Decision::Admit);
        assert_eq!(limiter.tokens_today(&key()), 0);
    }

    #[test]
    fn a_run_is_counted_once_and_the_days_runs_are_capped() {
        let budgets = Budgets {
            account_runs_per_day: 2,
            ..Budgets::default()
        };
        let (_clock, limiter) = limiter(budgets);
        let with_run = |run: &str| Admission {
            run: Some(run.to_owned()),
            ..request()
        };
        // Many requests of one run count as one run.
        for _ in 0..5 {
            assert_eq!(limiter.admit(&with_run("run_a")), Decision::Admit);
        }
        assert_eq!(limiter.admit(&with_run("run_b")), Decision::Admit);
        let Decision::Refuse { budget, .. } = limiter.admit(&with_run("run_c")) else {
            panic!("the third run is the one too many");
        };
        assert_eq!(budget, Budget::AccountRunsPerDay);
        // A request that names no run is still admitted.
        assert_eq!(limiter.admit(&request()), Decision::Admit);
    }

    #[test]
    fn one_stream_at_a_time_for_one_device() {
        let (_clock, limiter) = limiter(Budgets::default());
        let streaming = Admission {
            stream: true,
            ..request()
        };
        assert_eq!(limiter.admit(&streaming), Decision::Admit);
        let Decision::Refuse { budget, .. } = limiter.admit(&streaming) else {
            panic!("one stream at a time");
        };
        assert_eq!(budget, Budget::DeviceConcurrentStreams);

        limiter.stream_closed(&key());
        assert_eq!(limiter.admit(&streaming), Decision::Admit);
    }

    #[test]
    fn the_default_budgets_are_the_proposal() {
        let budgets = Budgets::default();
        assert_eq!(budgets.account_requests_per_minute, 60);
        assert_eq!(budgets.account_runs_per_day, 3);
        assert_eq!(budgets.device_concurrent_streams, 1);
    }

    #[test]
    fn a_refusal_always_names_a_whole_number_of_seconds() {
        let decision = refuse(Budget::AccountTokensPerDay, 1_000, 1_500);
        let Decision::Refuse { retry_after_s, .. } = decision else {
            panic!("a refusal");
        };
        assert_eq!(retry_after_s, 1, "half a second rounds up to one");
    }
}
