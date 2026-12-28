// SPDX-License-Identifier: Apache-2.0
//! Ever Fire's recipe engine (spec F04).
//!
//! This crate is the code that stands between a recipe somebody reviewed and a machine, so it is
//! where the product's central promise is kept: **the brain selects, Fire acts, and what Fire does is a recipe somebody reviewed.**
//!
//! It is built in two halves, and a feature separates them:
//!
//! - **the model half**, always built, is data in and data out. [`read`] is the one door from
//!   `index/recipes.json` to a typed recipe; [`check`] is Fire's own validation of it;
//!   [`select`] chooses a variant, deterministically; [`classify`] and [`download_facts`]
//!   compute the safety class and the consent flags; [`resolve`] turns the selected variant
//!   into actions whose every field is concrete; [`preview`] and [`digest`] are what a person
//!   approves and what a plan records of it; [`alternatives`] is what may follow a failure.
//!   This half starts no process, opens no socket and writes no file;
//! - **the executor**, behind the `exec` feature ([`exec`]), carries an action out, records
//!   its inverse before the effect, undoes it, and resumes an interrupted run. The traits it
//!   is handed — [`Recorder`], [`Cancel`], [`Progress`] — are in the model half.
//!
//! The rule that keeps the code honest is the repository's own: **facts in code, knowledge in
//! the knowledge base.** This crate knows what a download, an unpacked folder and a started
//! process are. It does not know one engine, one model, one option of any program, or one
//! number that says when something is too much; `tests/discipline.rs` reads the sources and
//! fails when it comes to.

#![forbid(unsafe_code)]

mod alt;
mod check;
mod class;
mod effects;
mod finding;
mod members;
mod params;
mod pyenv;
mod read;
mod resolve;
mod select;
mod subst;
mod switch;

#[cfg(feature = "exec")]
pub mod exec;

pub use alt::{alternatives, retry_value, tried_value};
pub use check::{check, check_with};
pub use class::{Classified, classify, download_facts, found_facts, may_restart, step_class};
pub use effects::{
    Cancel, ContainerEnd, Containers, Effects, Elevated, Elevation, FactsNow, FreeMemory,
    InspectedContainer, Limits, Personal, Progress, Recorder, Restarts, RollBack, Silent, Stopped,
    Waiting,
};
pub use finding::Finding;
pub use members::Member;
pub use params::{ModelSource, Refused, Sources, plan_facts_applied};
pub use read::read;
pub use resolve::{
    Resolved, alternates_digest, canonical, digest, find_step, firewall_rule, preview, resolve,
    resolve_step, store_model, store_model_folder, store_model_found,
};
pub use select::{Capabilities, Nearest, Reason, Selection, select, select_variant};
pub use switch::{NotListed, Switch, switches};
