// SPDX-License-Identifier: Apache-2.0
//! The model endpoint (spec F11): what answers on `/v1`.
//!
//! A library with no listener, no process and no engine (D-F11-25). The server hands it a
//! request that is already authenticated, routed and read, and a writer for the answer; the
//! router finds the instance that serves the model, lets as many requests through as the
//! plan has sequences, forwards the client's bytes, relays the engine's bytes as they arrive,
//! and says honestly, at once and in one document, when no engine can serve.
//!
//! - [`keys`]: the data-plane keys — 256 random bits, kept as a digest, shown once.
//! - [`Router`]: every route of the table (spec F11 §11.1). [`Backends`] is how it reaches an
//!   instance, implemented by the server over the supervisor, so this crate links nothing that
//!   starts a program. [`Router::route_of`] names a request's route before its body is read.
//! - [`form`]: the bounded reader of a form, whose boundary the server judges from the header.
//! - [`shape`]: the public shapes' paths and member names, in one place.
//! - `residency`: the ledger of devices, budgets and claims; what to load, what to unload,
//!   least recently used, idle, one load at a time, the waits as [`Ticket`]s (D-F11-50 …
//!   D-F11-55, D-F11-70 … D-F11-79).
//! - [`answers`]: the table of reasons a request is not served, as one function.
//! - [`RequestTiming`](fire_types::endpoint::RequestTiming) is what a request leaves behind;
//!   it holds none of its words.
//!
//! The router reads three fields of a request from a copy — `model`, `stream` and, on the image
//! and audio routes, `response_format` — and changes none; what reaches the engine is the
//! client's bytes — after one leading UTF-8 byte order mark, which is skipped (spec
//! F12, D-F12-94) — and what reaches the client is the engine's (D-F11-14, D-F11-15). Its sources name no engine, no route of any engine, and no field of any
//! engine's answer but `usage`.

#![forbid(unsafe_code)]

mod adapter;
mod admit;
pub mod answers;
mod fill;
pub mod form;
mod forward;
mod jobs;
pub mod keys;
mod limits;
mod media;
mod models;
mod peek;
mod registry;
mod residency;
mod rewrite;
mod router;
mod routes;
pub mod shape;
mod shaping;
mod ticket;
mod timing;
mod vorbis_setup;
mod ws;

pub use jobs::PendingJob;
pub use limits::Limits;
pub use peek::without_byte_order_mark;
pub use registry::{Backend, BackendState, Backends, Target};
pub use residency::Using;
pub use router::{ClientStream, DataRequest, RealtimeClient, RealtimeRequest, Router};
pub use routes::{Routed, Served};
pub use shape::{CHAT_PATH, COMPLETIONS_PATH, MODELS_PATH};
pub use ticket::{
    Abandoned, Completion, LoadFailure, LoadOutcome, LoadTicket, ReleaseTicket, Released, Ticket,
};
pub use timing::{Ring, TimingSink};
pub use ws::ClientSocket;
