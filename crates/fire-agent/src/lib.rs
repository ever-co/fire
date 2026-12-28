// SPDX-License-Identifier: Apache-2.0
//! Ever Fire's run state machine, from the start of a run to a plan a person can review
//! (spec F09).
//!
//! Something has to turn "this machine, this goal" into "this engine, this model, these steps",
//! and that something includes a small language model that is useful and untrusted in the same
//! breath. So this crate is a state machine and not a conversation: the machine is the memory,
//! each stage has one narrow job, and a model is asked one small question at a time with nothing
//! in front of it but what Fire chose to show.
//!
//! # The property this crate exists for
//!
//! *In this milestone a run ends at a plan, and nothing on the machine has changed.* That is a
//! property of the crate's shape:
//!
//! - **The machine's world is five ports, and none can change the machine.** A [`Brain`] answers
//!   one call; [`Knowledge`] reads a verified release; a ranker returns candidates; a [`User`]
//!   answers a question card; [`RunFiles`] writes the three files of a run through F01's run
//!   store. There is no port for a download, a step, a process or a setting, so there is nothing
//!   to call that could perform one. A plan's steps are data it writes down.
//! - **[`Stage`] has no member after `REVIEW`.** The transition function cannot return a state in
//!   which something is installed, because the type has no such value.
//! - **The crate does not link what it must not use.** No probe, no HTTP client, no command line;
//!   `tests/discipline.rs` reads the manifest and the sources to keep it so.
//!
//! # What a brain can do here
//!
//! Move a slot down a ladder: asked, asked again with the validator's message, the knowledge
//! base's default, the user ([`ladder`]). Every answer is validated a second time, here, against
//! the identifiers of the call it answers, whatever the brain did with it first. A refused answer
//! changes nothing but the rung.
//!
//! # What is on disk
//!
//! `run.json`, `journal.jsonl` and `plan.json`, in the run's own folder. The journal is the
//! run's memory: every decision is appended before it takes effect, and [`Progress`] — where a
//! run stands — is nothing but a fold over it, so a run that was killed resumes from its files
//! alone.

#![forbid(unsafe_code)]

pub mod agent;
pub mod board;
pub mod context;
pub mod error;
pub mod event;
pub mod events;
pub mod execute;
pub mod files;
pub mod ladder;
pub mod limits;
pub mod offer;
pub mod plan;
pub mod policy;
pub mod ports;
pub mod progress;
pub mod question;
pub mod ranking;
pub mod real;
pub mod reestimate;
pub mod residency;
pub mod stage;
pub mod validate;
pub mod violation;

#[cfg(test)]
pub(crate) mod testing;

pub use agent::{Machine, Outcome, Request, Run, World};
pub use board::{Board, candidate_id};
pub use error::AgentError;
pub use event::{CallOutcome, CallRecord, Event, Purpose, Rung};
pub use events::Publish;
pub use files::{Log, MemoryLog, REVIEW_FILE, RunFiles};
pub use fire_brain::Brain;
pub use ladder::{Answer, Check, Ladder, SlotStep};
pub use limits::Limits;
pub use offer::{Offered, SlotOffer};
pub use plan::{
    AlternateNeed, BrainUse, ConsentNeed, Download, DownloadFor, KeptOut, KeptOutFor, Note, Ranked,
    ReasonText, RefusedChoice, RefusedPick, Review, ReviewOutcome, SlotReview, Undecided,
    consents_needed,
};
pub use ports::{
    Attendance, Blocker, Chosen, EngineSteps, Knob, Knowledge, NoUser, PinFacts, Planner,
    PreparedQuestion, PreparedReason, Retried, Serving, TuningSpace, User,
};
pub use progress::{Progress, Refusal, SlotOutcome, SlotProgress};
pub use question::{Card, CardOption, PickOption, Reply};
pub use ranking::rank_request;
pub use real::{FoundLookup, Site};
pub use stage::Stage;
pub use validate::{Checker, Constraints};
pub use violation::{Violation, ViolationCode};
