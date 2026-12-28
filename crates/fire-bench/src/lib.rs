// SPDX-License-Identifier: Apache-2.0
//! Measuring what Fire set up (spec F06, D-F06-28, D-F06-29, D-F06-33, D-F06-34).
//!
//! This crate is a client of Fire's own model endpoint and a writer of records. It is given
//! everything it works with — where the endpoint listens and the key that opens it, a
//! benchmark profile of the release and its prompt, the endpoint's own timings, the load the
//! machine was under, the lock of the state root — and returns what it measured. It opens
//! no listener, owns no supervisor, takes no lock of its own, and knows no engine, no model
//! and no option: what is asked is the profile's, and what is counted is the engine's.
//!
//! Two calls make a benchmark:
//!
//! 1. [`benchmark`] sends the profile's requests through the endpoint as any client would —
//!    a test of text on the chat route, a test of another slot on its own route (spec F06,
//!    D-F06-83) — and gives one [`fire_types::bench::TestRecord`] per test of the profile;
//! 2. [`record`] puts those beside the load sample and what the caller states of the
//!    machine and the instance, and [`append`] adds the record to `bench/results.jsonl`.
//!
//! No word of a prompt or of an answer is kept anywhere: a prompt goes into a request's
//! body, an answer's bytes are counted and dropped.

mod calibrate;
mod client;
mod hardware;
mod kinds;
mod prompt;
mod record;
mod run;
mod tune;
mod weigh;

pub use calibrate::{Calibrated, Skipped, calibrate, figure, generation};
pub use client::{Limits, Through};
pub use hardware::hardware;
pub use kinds::{Clip, Inputs};
pub use prompt::{Estimator, Sizing};
pub use record::{Subject, append, record};
pub use run::benchmark;
pub use tune::{
    Budget, Clock, KnobValues, Monotonic, Plan, Trial, Trials, base_of, tune, unchanged,
};
pub use weigh::{Over, claim_with, fits, growth, weighable};
