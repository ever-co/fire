// SPDX-License-Identifier: Apache-2.0
//! The stats ingest (spec F18, D-F18-17 … D-F18-19): a service with an image of its own, never
//! shipped in a Fire bundle.
//!
//! `POST /v1/rows` takes the envelope Fire's sender posts ([`contract`]), checks each row
//! against the knowledge-base release the envelope names ([`validate`]), completes it and keeps
//! it on the ingest's volume ([`store`]). `stats-ingest publish` turns a day's rows into the
//! files of one pull request on the knowledge base ([`publish`]).
//!
//! **What it never keeps:** the sender's address, any header, the time beyond the day, which
//! rows came together. Its log has one line per request: the route, the status and the counts.
//! The rate limit per sender is in memory only, under a keyed hash whose key is made at start
//! and never written ([`limit`]).

pub mod contract;
pub mod http;
pub mod limit;
pub mod publish;
pub mod store;
pub mod validate;

pub use http::{Ingest, serve};
pub use store::IngestStore;
pub use validate::Releases;
