// SPDX-License-Identifier: Apache-2.0
//! The one question the estimator is asked (spec F09, D-F09-36).
//!
//! `fire_estimate::rank` answers a [`RankRequest`], and a request is more than an intent and a
//! slot: it states which engines can be used on this machine, the backend of each, and what the
//! user ruled out. A run composes it, and so does anything that shows "the catalog, judged for
//! this machine" outside a run — the local API, for one. If each composed its own, the command
//! and the view would rank one catalog two ways. So it is composed here, once, by a function
//! that takes what any caller has and needs no run, no lock and no state root.

use fire_types::kb::Slot;
use fire_types::{Intent, RankRequest};

use crate::ports::Knowledge;
use crate::validate::Constraints;

/// What the estimator is asked for one slot at one intent, on the machine `knowledge` reads.
///
/// Pure: it reads the knowledge it is given and nothing else. A model the user picked is not
/// part of the question — a pick is looked up in the answer (`Board::best_of_model`), so that
/// the catalog is ranked the same whether or not anything was picked.
pub fn rank_request(
    knowledge: &dyn Knowledge,
    intent: Intent,
    slot: Slot,
    constraints: &Constraints,
) -> RankRequest {
    let mut ask = RankRequest::new(intent, slot);
    // Whether an engine can be used here, and with which backend, is this crate's reading of
    // the engine articles and the probe, which the estimator takes as an input (D-F09-34).
    let engines = knowledge.usable_engines(slot);
    for engine in &engines {
        if let Some(backend) = knowledge.backend(engine) {
            ask.backends.insert(engine.clone(), backend);
        }
    }
    ask.engines = Some(engines);
    ask.licence = constraints.licence.clone();
    // What the model is for: the estimator reads its floors and its task (D-F09-81).
    ask.workload.clone_from(&constraints.workload);
    // The models nobody has run, only where the person asked (spec F09, D-F09-142).
    ask.untested = constraints.untested_ask();
    ask
}
