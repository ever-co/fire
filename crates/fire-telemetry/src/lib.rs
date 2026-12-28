// SPDX-License-Identifier: Apache-2.0
//! Local telemetry and stats sharing (spec F18).
//!
//! Two things live here and must not be confused.
//!
//! **Local telemetry** never leaves the machine (D-F18-1): the sampler's [`Sample`]s
//! ([`sample`]), the per-minute counts of the model endpoint's requests ([`usage`]), the day
//! files they are kept in and their retention ([`store`]), the event files and their cursor
//! ([`events`]), and the three readings of them a server serves — the scrapers' text format
//! ([`metrics`]), the dashboard's series and its usage per day ([`series`]).
//!
//! **Stats sharing** is the one exception (AGENTS.md rule 6), in [`share`]: which benchmark records
//! may be shared and why the others may not, the scrub that turns a record's row into the anonymous
//! row that leaves, the preview that is the exact bytes, the sender, and the receipts kept of every
//! exchange.
//!
//! This crate opens no listener, starts no process and reads no figure of the machine itself:
//! the readers are traits the caller hands in, and what leaves goes through a
//! [`share::ShareTransport`] the caller gives. Every file it writes is written through
//! `fire-state`, under the lock the caller holds.
//!
//! [`Sample`]: fire_types::telemetry::Sample

pub mod buckets;
pub mod day;
pub mod events;
pub mod metrics;
pub mod sample;
pub mod series;
pub mod share;
pub mod store;
pub mod usage;

pub use events::EventLog;
pub use sample::{
    DeviceReader, Monotonic, ProcessShares, Sampler, ServiceReader, StorageReader, SystemReader,
};
pub use store::{Appended, TelemetryStore};
pub use usage::{Totals, UsageSink};
