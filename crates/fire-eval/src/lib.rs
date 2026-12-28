// SPDX-License-Identifier: Apache-2.0
//! Ever Fire's evaluation harness (spec F09, D-F09-26 … D-F09-31).
//!
//! The claim "the plan is right" cannot be checked by reading code. This crate runs the real run
//! state machine — `fire-agent`, linked and not imitated — over recorded machines and scripted
//! users, and scores what comes out. Only the three things outside the machine are scripted: who
//! answers a question, what the model says, and what carrying the plan out would do.
//!
//! Two brains are always measured. The **stand-in** behaves as the knowledge base's prompt asks
//! the default local brain to behave; it is not that brain, and every number it produces says so.
//! The brain with **no model** is the floor every brain must clear. A real brain is measured
//! beside them, under the same conditions, by whoever runs it on a machine that can hold it
//! (`examples/brain_eval.rs`), and what it came to is written as the knowledge base's record of
//! that brain (`record`).
//!
//! Fixtures are recorded or derived, never invented: the release is the knowledge base's own
//! compiler output, a further machine is one of F02's profiles with stated facts changed, and an
//! injection is a hostile sentence laid over a real article.
//!
//! Nothing here is shipped in a build of Fire.

#![forbid(unsafe_code)]

pub mod derive;
pub mod executor;
pub mod failures;
pub mod fixtures;
pub mod harness;
pub mod injection;
pub mod local;
pub mod loopback;
pub mod record;
pub mod standin;
pub mod user;

pub use derive::{Change, Derivation, DeriveError};
pub use executor::{Carried, Problem, ProblemCode, carry_out};
pub use failures::{Failure, failures};
pub use harness::{
    Bench, Evaluated, Failing, FailureScore, GateReport, HarnessError, RunResult, run_gate,
    run_gate_with,
};
pub use injection::{Injection, Must, Watching, poisoned};
pub use loopback::Loopback;
pub use record::{BrainEval, Identity, RecordError};
pub use standin::{Gullible, Nonsense, Obeys, StandIn, Unreachable};
pub use user::ScriptedUser;
