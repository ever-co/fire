// SPDX-License-Identifier: Apache-2.0
//! Ever Fire's memory planner, speed estimator and ranking (spec F06).
//!
//! Three questions stand behind a plan: does a model fit, how fast will it be, and which of the
//! ones that fit is best for what the user asked for. This crate is the mechanism that answers
//! them — the arithmetic and the order of the questions — and it holds none of the knowledge.
//! Every margin, floor, weight and coefficient comes out of the signed knowledge base; the code
//! applies it. `tests/discipline.rs` reads this crate's own sources to keep it so.
//!
//! * [`budget`] — what the class rules and the thresholds policy allow on each device.
//! * [`memory`] — the memory planner: weights, per-layer context cache, state, margins; a full
//!   placement or a partial offload, and the context that results.
//! * [`speed`] — the speed estimator at the `prior` level: a range, its level, what it rests on.
//! * [`ladder`] — the one place that knows where the order of quantisation labels is read from.
//! * [`rank`] — the ranking: every hard filter, then the utility, with a coded reason for every
//!   candidate that was kept or kept out.
//! * [`slot`] — the cost model of each slot: how its memory is planned and which figure is
//!   estimated, from which coefficient (spec F06, §16).
//!
//! Everything here is a pure function over data: no file, no socket, no clock. The same inputs
//! give the same answer, byte for byte, on every run and on every platform.

#![forbid(unsafe_code)]

pub mod budget;
pub mod buffers;
pub mod facts;
pub mod inputs;
pub mod ladder;
pub mod memory;
pub mod rank;
pub mod slot;
pub mod speed;
mod text;
pub mod untested;

pub use inputs::Inputs;
pub use rank::rank;
