// SPDX-License-Identifier: Apache-2.0
//! The residency manager (spec F11, D-F11-50 … D-F11-58 and D-F11-70 … D-F11-79).
//!
//! The ledger: for each device `active.json` gives a budget for, what the plan may hold there;
//! what is held, asked of whoever owns the engines ([`Backends::held`]); and, per instance, what
//! keeps it busy, when it was last used, and what is under way for it. The manager decides what
//! to load and what to unload; the supervisor's thread acts, and answers each with a ticket.
//!
//! One load at a time: a token, taken before the fit is checked and given back by the load's
//! ticket when the load ends — not when its first client stops waiting (D-F11-71). Nothing here
//! waits by sleeping: a wait is on a ticket, or on the ledger's condition, in slices of
//! `client_poll` so that a client that left is seen.
//!
//! The ledger's lock is never held while a [`Backends`] question is asked: the thread that
//! answers completes tickets whose hooks take that lock.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use fire_types::endpoint::{
    ActiveConfig, ActiveSlot, DeviceBudget, DeviceLedger, InstanceResidency, RefusalReason,
    ResidencyMode, ResidencyNote, ResidencyView, UnloadCause, Unloaded,
};
use fire_types::ids::KbRef;
use fire_types::service::{HeldMemory, MemoryClaim, ServiceState, StartError};
use fire_types::{ServiceId, Timestamp};

use crate::limits::Limits;
use crate::registry::{Backend, BackendState, Backends};
use crate::ticket::{LoadTicket, ReleaseTicket};

/// One configured instance, as the ledger knows it.
#[derive(Debug)]
struct Entry {
    model: KbRef,
    slot: String,
    mode: ResidencyMode,
    /// Requests, sessions and jobs on it now, waiting ones included (D-F11-73).
    in_flight: u32,
    /// Requests waiting for its load (counted against `queue_len`).
    waiting: u32,
    /// When its last use ended.
    last_used: Option<(Instant, Timestamp)>,
    /// Since when it has had nothing in flight: the end of its last use, or of its load.
    idle_from: Option<(Instant, Timestamp)>,
    /// Its load under way.
    load: Option<LoadTicket>,
    /// An unload of it has been decided; the ticket is there once it was asked.
    unloading: bool,
    unload: Option<ReleaseTicket>,
    /// A resident instance unloaded by hand: not loaded again until a load by hand (D-F11-74).
    held_down: bool,
    unloaded: Option<Unloaded>,
    load_refused: Option<RefusalReason>,
    start_error: Option<StartError>,
    notes: BTreeSet<ResidencyNote>,
    /// How many of its loads have failed: what a request in flight compares with the count it
    /// found when it arrived, so that a failure reported while it was on its way answers it too
    /// (D-F11-75).
    failed_loads: u64,
}

impl Entry {
    fn of(slot: &ActiveSlot) -> Self {
        Self {
            model: slot.model.clone(),
            slot: slot.slot.clone(),
            mode: if slot.resident {
                ResidencyMode::Resident
            } else {
                ResidencyMode::OnDemand
            },
            in_flight: 0,
            waiting: 0,
            last_used: None,
            idle_from: None,
            load: None,
            unloading: false,
            unload: None,
            held_down: false,
            unloaded: None,
            load_refused: None,
            start_error: None,
            notes: BTreeSet::new(),
            failed_loads: 0,
        }
    }

    /// Its load under way, while it has not ended.
    fn loading(&self) -> Option<LoadTicket> {
        self.load
            .clone()
            .filter(|ticket| ticket.outcome().is_none())
    }

    /// Whether something keeps it from being unloaded for room or for being idle.
    fn busy(&self) -> bool {
        self.in_flight > 0 || self.waiting > 0 || self.loading().is_some() || self.unloading
    }
}

#[derive(Debug, Default)]
struct Ledger {
    budgets: Vec<DeviceBudget>,
    idle_unload_s: Option<u64>,
    /// In the order of `active.json`.
    order: Vec<ServiceId>,
    entries: BTreeMap<ServiceId, Entry>,
    /// The instance whose load holds the one token (D-F11-71).
    token: Option<ServiceId>,
    /// Loads waiting for the token, by turn, first in first out.
    turns: VecDeque<u64>,
    next_turn: u64,
}

/// Why a request was not given a ready instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotReady {
    /// One of the endpoint's reasons.
    Refused(RefusalReason),
    /// The client went away while it waited; the load, if any, goes on.
    Gone,
}

impl From<RefusalReason> for NotReady {
    fn from(reason: RefusalReason) -> Self {
        Self::Refused(reason)
    }
}

/// The residency manager of one router.
#[derive(Debug, Default)]
pub(crate) struct Residency {
    ledger: Mutex<Ledger>,
    changed: Condvar,
}

/// A use of an instance: counted as in flight until it is dropped (D-F11-73).
#[derive(Debug)]
pub struct Using {
    residency: Arc<Residency>,
    service: ServiceId,
    /// How many loads of the instance had failed when this use began (D-F11-75).
    failed_seen: u64,
}

impl Drop for Using {
    fn drop(&mut self) {
        let mut ledger = self.residency.lock();
        if let Some(entry) = ledger.entries.get_mut(&self.service) {
            entry.in_flight = entry.in_flight.saturating_sub(1);
            let now = (Instant::now(), Timestamp::now());
            entry.last_used = Some(now);
            if entry.in_flight == 0 {
                entry.idle_from = Some(now);
            }
        }
        drop(ledger);
        self.residency.changed.notify_all();
    }
}

/// Who asks for a load: a request, or a person through the admin's route.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asker {
    Request,
    ByHand,
}

impl Residency {
    fn lock(&self) -> MutexGuard<'_, Ledger> {
        self.ledger.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What is configured now. Instances the configuration still names keep what the ledger
    /// knew of them; the others are forgotten.
    pub(crate) fn configure(&self, active: Option<&ActiveConfig>) {
        let mut ledger = self.lock();
        let mut entries = std::mem::take(&mut ledger.entries);
        ledger.order.clear();
        ledger.budgets.clear();
        ledger.idle_unload_s = None;
        if let Some(active) = active {
            ledger.budgets.clone_from(&active.devices);
            ledger.idle_unload_s = active.residency.and_then(|policy| policy.idle_unload_s);
            for slot in &active.slots {
                let entry = entries
                    .remove(&slot.service_id)
                    .unwrap_or_else(|| Entry::of(slot));
                ledger.order.push(slot.service_id);
                ledger.entries.insert(slot.service_id, entry);
            }
        }
        drop(ledger);
        self.changed.notify_all();
    }

    /// Counts a use of `service` until the guard is dropped.
    pub(crate) fn using(self: &Arc<Self>, service: ServiceId) -> Using {
        let failed_seen = self.lock().entries.get_mut(&service).map_or(0, |entry| {
            entry.in_flight += 1;
            entry.idle_from = None;
            entry.failed_loads
        });
        Using {
            residency: Arc::clone(self),
            service,
            failed_seen,
        }
    }

    /// Whether a load of `service` has failed since `seen` were counted.
    fn failed_since(&self, service: ServiceId, seen: u64) -> bool {
        self.lock()
            .entries
            .get(&service)
            .is_some_and(|entry| entry.failed_loads > seen)
    }

    /// The instance of `slot`, ready, for a request that already counts as using it — `using`
    /// (D-F11-54, D-F11-78): an on-demand instance that is not ready is loaded and waited for,
    /// up to `cold_wait`; a resident one keeps the answers given at once (D-F11-20). The second
    /// value is how long the request waited for a load, when it did. A load of the instance that
    /// fails while the request is in flight answers it `LOAD_FAILED`, however far it had come
    /// (D-F11-75): it never asks for a second load of its own.
    pub(crate) fn ready_instance(
        self: &Arc<Self>,
        slot: &ActiveSlot,
        using: &Using,
        backends: &dyn Backends,
        limits: &Limits,
        gone: &mut dyn FnMut() -> bool,
    ) -> Result<(Backend, Option<Duration>), NotReady> {
        let service = slot.service_id;
        let began = Instant::now();
        let until = began + limits.cold_wait;
        let mut waited = false;
        loop {
            // What is under way for it is the ledger's to say: a request is never sent to an
            // instance that is being unloaded, and never asks for a second load of one.
            let (unload, load, held_down, budget, asking) = {
                let ledger = self.lock();
                let entry = ledger.entries.get(&service);
                (
                    entry
                        .filter(|entry| entry.unloading)
                        .map(|entry| entry.unload.clone()),
                    entry.and_then(Entry::loading),
                    entry.is_some_and(|entry| entry.held_down),
                    !ledger.budgets.is_empty(),
                    // This router holds the token for it: its load is being asked, and its
                    // ticket is not in the ledger yet.
                    ledger.token == Some(service),
                )
            };
            if held_down {
                return Err(RefusalReason::NotRunning.into());
            }
            if let Some(unload) = unload {
                waited = true;
                self.wait_for(unload.as_ref(), until, limits, gone)?;
                continue;
            }
            // A resident instance being loaded by hand is starting, and says so at once
            // (D-F11-54's last sentence).
            if load.is_some() && slot.resident {
                return Err(RefusalReason::Starting.into());
            }
            if let Some(load) = load {
                waited = true;
                self.wait_for_load(service, &load, until, limits, gone)?;
                continue;
            }
            let Some(backend) = backends.lookup(service) else {
                return Err(RefusalReason::NotRunning.into());
            };
            let on_demand = !slot.resident;
            match backend.state {
                BackendState::Ready => {
                    let wait = waited.then(|| began.elapsed());
                    return Ok((backend, wait));
                }
                // Starting because this router has just asked for its load, whose ticket is
                // not in the ledger yet: the request waits for the ledger to have it, and then
                // for the load, as every request does (D-F11-54). Only a start this router did
                // not ask for is a refusal.
                BackendState::Starting if on_demand && asking => {
                    waited = true;
                    self.wait_for(None, until, limits, gone)?;
                }
                BackendState::Starting => return Err(RefusalReason::Starting.into()),
                BackendState::Restarting => return Err(RefusalReason::Restarting.into()),
                BackendState::Degraded => return Err(RefusalReason::Degraded.into()),
                BackendState::NotRunning if !on_demand => {
                    return Err(RefusalReason::NotRunning.into());
                }
                // A configuration published before M6 gives no budget: nothing is loaded on
                // demand (D-F11-52).
                BackendState::NotRunning if !budget => {
                    return Err(RefusalReason::MemoryNotAvailable.into());
                }
                BackendState::NotRunning => {
                    // Its load failed while it was on its way: that failure is its answer.
                    if self.failed_since(service, using.failed_seen) {
                        return Err(RefusalReason::LoadFailed.into());
                    }
                    waited = true;
                    self.count_waiting(service, limits)?;
                    let asked = self.ask_load(
                        service,
                        backends,
                        limits,
                        (Asker::Request, using.failed_seen),
                        until,
                        gone,
                    );
                    self.uncount_waiting(service);
                    let load = asked?;
                    self.wait_for_load(service, &load, until, limits, gone)?;
                }
            }
        }
    }

    fn count_waiting(&self, service: ServiceId, limits: &Limits) -> Result<(), NotReady> {
        let mut ledger = self.lock();
        let Some(entry) = ledger.entries.get_mut(&service) else {
            return Ok(());
        };
        if entry.waiting >= limits.queue_len {
            return Err(RefusalReason::QueueFull.into());
        }
        entry.waiting += 1;
        Ok(())
    }

    fn uncount_waiting(&self, service: ServiceId) {
        if let Some(entry) = self.lock().entries.get_mut(&service) {
            entry.waiting = entry.waiting.saturating_sub(1);
        }
        self.changed.notify_all();
    }

    /// Waits for an unload to complete, or for its ticket to exist.
    fn wait_for(
        &self,
        unload: Option<&ReleaseTicket>,
        until: Instant,
        limits: &Limits,
        gone: &mut dyn FnMut() -> bool,
    ) -> Result<(), NotReady> {
        let slice = Instant::now() + limits.client_poll;
        if let Some(ticket) = unload.filter(|ticket| ticket.outcome().is_none()) {
            ticket.wait(slice.min(until));
        } else {
            // Decided and not yet asked, or ended and its hook not yet run: the ledger says
            // when it changes.
            let ledger = self.lock();
            let left = slice.min(until).saturating_duration_since(Instant::now());
            drop(
                self.changed
                    .wait_timeout(ledger, left)
                    .unwrap_or_else(PoisonError::into_inner),
            );
        }
        Self::still(until, gone)
    }

    /// Waits for a load to end. A failure is `LOAD_FAILED` (D-F11-75); an end that made it ready
    /// returns, and the caller looks again.
    fn wait_for_load(
        &self,
        service: ServiceId,
        load: &LoadTicket,
        until: Instant,
        limits: &Limits,
        gone: &mut dyn FnMut() -> bool,
    ) -> Result<(), NotReady> {
        loop {
            match load.wait((Instant::now() + limits.client_poll).min(until)) {
                Some(Ok(())) => {
                    // The hook that gives the token back has run or is about to: either way the
                    // instance's state is looked at again once it has.
                    self.settled(service);
                    return Ok(());
                }
                Some(Err(_)) => return Err(RefusalReason::LoadFailed.into()),
                None => Self::still(until, gone)?,
            }
        }
    }

    /// Waits until the hook of a load that ended has run, so that the next look does not see
    /// the load as under way.
    fn settled(&self, service: ServiceId) {
        let mut ledger = self.lock();
        while ledger
            .entries
            .get(&service)
            .and_then(|entry| entry.load.as_ref())
            .is_some_and(|load| load.outcome().is_some())
        {
            ledger = self
                .changed
                .wait_timeout(ledger, Duration::from_millis(50))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    fn still(until: Instant, gone: &mut dyn FnMut() -> bool) -> Result<(), NotReady> {
        if gone() {
            return Err(NotReady::Gone);
        }
        if Instant::now() >= until {
            return Err(RefusalReason::Loading.into());
        }
        Ok(())
    }

    /// Asks for the load of `service`: joins its load under way, or waits for the token, makes
    /// room, and asks whoever owns the engines (D-F11-71, D-F11-72). Returns the ticket to wait
    /// on.
    ///
    /// `failed_seen` is how many loads of it had failed when the asker began: one that fails
    /// while it waits for the token is its answer, `LOAD_FAILED` (D-F11-75).
    fn ask_load(
        self: &Arc<Self>,
        service: ServiceId,
        backends: &dyn Backends,
        limits: &Limits,
        (asker, failed_seen): (Asker, u64),
        until: Instant,
        gone: &mut dyn FnMut() -> bool,
    ) -> Result<LoadTicket, NotReady> {
        let turn = {
            let mut ledger = self.lock();
            if let Some(load) = ledger.entries.get(&service).and_then(Entry::loading) {
                return Ok(load);
            }
            let turn = ledger.next_turn;
            ledger.next_turn += 1;
            ledger.turns.push_back(turn);
            turn
        };
        // The token, in turn.
        {
            let mut ledger = self.lock();
            loop {
                let entry = ledger.entries.get(&service);
                // Its turn is given up: for the load of it under way, which it joins; for a load
                // of it that failed meanwhile, which is its answer; or because the wait is over.
                let leave = if let Some(load) = entry.and_then(Entry::loading) {
                    Some(Ok(load))
                } else if entry.is_some_and(|entry| entry.failed_loads > failed_seen) {
                    Some(Err(RefusalReason::LoadFailed.into()))
                } else if ledger.token.is_none() && ledger.turns.front() == Some(&turn) {
                    ledger.turns.pop_front();
                    ledger.token = Some(service);
                    break;
                } else if gone() {
                    Some(Err(NotReady::Gone))
                } else if Instant::now() >= until {
                    Some(Err(RefusalReason::Loading.into()))
                } else {
                    None
                };
                if let Some(leave) = leave {
                    ledger.turns.retain(|waiting| *waiting != turn);
                    drop(ledger);
                    self.changed.notify_all();
                    return leave;
                }
                let left = (Instant::now() + limits.client_poll)
                    .min(until)
                    .saturating_duration_since(Instant::now());
                ledger = self
                    .changed
                    .wait_timeout(ledger, left)
                    .unwrap_or_else(PoisonError::into_inner)
                    .0;
            }
        }
        // This load holds the token: room, then the load.
        if let Err(reason) = self.make_room(service, backends, asker, until) {
            let mut ledger = self.lock();
            ledger.token = None;
            if let Some(entry) = ledger.entries.get_mut(&service) {
                entry.load_refused = Some(reason);
            }
            drop(ledger);
            self.changed.notify_all();
            return Err(reason.into());
        }
        let load = backends.load(service);
        {
            let mut ledger = self.lock();
            if let Some(entry) = ledger.entries.get_mut(&service) {
                entry.load = Some(load.clone());
            }
        }
        // A request that found the instance starting before its ticket was here looks again.
        self.changed.notify_all();
        let residency = Arc::clone(self);
        load.on_done(move |outcome| {
            let mut ledger = residency.lock();
            if ledger.token == Some(service) {
                ledger.token = None;
            }
            if let Some(entry) = ledger.entries.get_mut(&service) {
                entry.load = None;
                match outcome {
                    Ok(()) => {
                        entry.load_refused = None;
                        entry.start_error = None;
                        entry.held_down = false;
                        if entry.in_flight == 0 {
                            entry.idle_from = Some((Instant::now(), Timestamp::now()));
                        }
                    }
                    Err(failure) => {
                        entry.load_refused = Some(RefusalReason::LoadFailed);
                        entry.start_error = failure.code;
                        entry.failed_loads += 1;
                    }
                }
            }
            drop(ledger);
            residency.changed.notify_all();
        });
        Ok(load)
    }

    /// Makes room for `service`'s claim (D-F11-52, D-F11-53, D-F11-72): when it does not fit,
    /// the idle on-demand instances are unloaded, least recently used first, one at a time and
    /// each waited for until its release completes — but only when unloading them would make it
    /// fit.
    fn make_room(
        self: &Arc<Self>,
        service: ServiceId,
        backends: &dyn Backends,
        asker: Asker,
        until: Instant,
    ) -> Result<(), RefusalReason> {
        let (budgets, resident, model) = {
            let ledger = self.lock();
            let entry = ledger.entries.get(&service);
            (
                ledger.budgets.clone(),
                entry.is_some_and(|entry| entry.mode == ResidencyMode::Resident),
                entry.map(|entry| entry.model.clone()),
            )
        };
        if budgets.is_empty() {
            // A resident instance loaded by hand under a file of M3 starts as before (D-F11-74).
            return if resident && asker == Asker::ByHand {
                Ok(())
            } else {
                Err(RefusalReason::MemoryNotAvailable)
            };
        }
        let claim = backends.claim(service);
        loop {
            let held = backends.held();
            if fits(&held, &[], claim.as_ref(), &budgets) {
                return Ok(());
            }
            // The on-demand instances other than this one, as they are now.
            let others: Vec<(ServiceId, bool, Option<Instant>)> = {
                let ledger = self.lock();
                ledger
                    .order
                    .iter()
                    .filter(|other| **other != service)
                    .filter_map(|other| {
                        let entry = ledger.entries.get(other)?;
                        (entry.mode == ResidencyMode::OnDemand)
                            .then(|| (*other, entry.busy(), entry.last_used.map(|(at, _)| at)))
                    })
                    .collect()
            };
            let mut idle = Vec::new();
            let mut busy = Vec::new();
            for (other, is_busy, last) in others {
                let state = backends.lookup(other).map(|backend| backend.state);
                match state {
                    Some(BackendState::Ready) if !is_busy => idle.push((other, last)),
                    Some(
                        BackendState::Ready | BackendState::Starting | BackendState::Restarting,
                    ) => {
                        busy.push(other);
                    }
                    _ => {}
                }
            }
            // Least recently used first; never used is the oldest.
            idle.sort_by_key(|(_, last)| *last);
            let idle: Vec<ServiceId> = idle.into_iter().map(|(other, _)| other).collect();
            let enough = (1..=idle.len())
                .find(|count| fits(&held, &idle[..*count], claim.as_ref(), &budgets));
            let Some(_) = enough else {
                let all: Vec<ServiceId> = idle.iter().chain(&busy).copied().collect();
                return Err(
                    if !busy.is_empty() && fits(&held, &all, claim.as_ref(), &budgets) {
                        RefusalReason::NoRoom
                    } else {
                        RefusalReason::MemoryNotAvailable
                    },
                );
            };
            // One at a time, the oldest first, and the fit is checked again after each.
            let victim = idle[0];
            let Some(release) =
                self.unload_one(victim, backends, UnloadCause::Room, model.clone(), true)
            else {
                // It became busy in the meantime: look again.
                continue;
            };
            if release.wait(until).is_none() {
                return Err(RefusalReason::Loading);
            }
            self.released(victim);
        }
    }

    /// Waits until the hook of a release that ended has run.
    fn released(&self, service: ServiceId) {
        let mut ledger = self.lock();
        while ledger
            .entries
            .get(&service)
            .and_then(|entry| entry.unload.as_ref())
            .is_some_and(|release| release.outcome().is_some())
        {
            ledger = self
                .changed
                .wait_timeout(ledger, Duration::from_millis(50))
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// Unloads `service` if nothing uses it (or whatever uses it, when `idle_only` is false):
    /// decided under the ledger's lock, so that a request that arrives meanwhile waits for the
    /// release instead of being sent to an instance that is stopping. `None`: it was busy, or an
    /// unload of it was already under way.
    fn unload_one(
        self: &Arc<Self>,
        service: ServiceId,
        backends: &dyn Backends,
        cause: UnloadCause,
        for_model: Option<KbRef>,
        idle_only: bool,
    ) -> Option<ReleaseTicket> {
        {
            let mut ledger = self.lock();
            let entry = ledger.entries.get_mut(&service)?;
            if entry.unloading || (idle_only && entry.busy()) {
                return None;
            }
            entry.unloading = true;
            entry.unloaded = Some(Unloaded {
                at: Timestamp::now(),
                cause,
                for_model: (cause == UnloadCause::Room).then_some(for_model).flatten(),
            });
        }
        let release = backends.unload(service);
        {
            let mut ledger = self.lock();
            if let Some(entry) = ledger.entries.get_mut(&service) {
                entry.unload = Some(release.clone());
            }
        }
        let residency = Arc::clone(self);
        release.on_done(move |released| {
            let mut ledger = residency.lock();
            if let Some(entry) = ledger.entries.get_mut(&service) {
                entry.unloading = false;
                entry.unload = None;
                entry.idle_from = None;
                if released.observed {
                    entry.notes.remove(&ResidencyNote::ReleaseUnobserved);
                } else {
                    entry.notes.insert(ResidencyNote::ReleaseUnobserved);
                }
            }
            drop(ledger);
            residency.changed.notify_all();
        });
        self.changed.notify_all();
        Some(release)
    }

    /// Unloads every on-demand instance that is ready and has been idle longer than
    /// `idle_unload_s` at `now` (D-F11-55, D-F11-76). Asks, and does not wait.
    pub(crate) fn tick(self: &Arc<Self>, now: Instant, backends: &dyn Backends) {
        let due: Vec<ServiceId> = {
            let ledger = self.lock();
            let Some(idle) = ledger.idle_unload_s.map(Duration::from_secs) else {
                return;
            };
            ledger
                .order
                .iter()
                .filter(|service| {
                    ledger.entries.get(service).is_some_and(|entry| {
                        entry.mode == ResidencyMode::OnDemand
                            && !entry.busy()
                            && entry.idle_from.is_some_and(|(from, _)| {
                                now.saturating_duration_since(from) >= idle
                            })
                    })
                })
                .copied()
                .collect()
        };
        for service in due {
            let ready = backends
                .lookup(service)
                .is_some_and(|backend| backend.state == BackendState::Ready);
            if ready {
                let _ = self.unload_one(service, backends, UnloadCause::Idle, None, true);
            } else if let Some(entry) = self.lock().entries.get_mut(&service) {
                // Not loaded: nothing to let go of, and nothing to count from.
                entry.idle_from = None;
            }
        }
    }

    /// What a load by hand forgets before it begins: a resident instance is let up, and the last
    /// refusal and the start's code are this load's to say from now on.
    pub(crate) fn begin_by_hand(&self, service: ServiceId) {
        if let Some(entry) = self.lock().entries.get_mut(&service) {
            entry.held_down = false;
            entry.load_refused = None;
            entry.start_error = None;
        }
    }

    /// The admin's load (D-F11-74): as a request's, from the token to the ticket's end, on the
    /// caller's thread. A resident instance held down is let up first.
    pub(crate) fn load_by_hand(
        self: &Arc<Self>,
        service: ServiceId,
        backends: &dyn Backends,
        limits: &Limits,
    ) -> Result<(), RefusalReason> {
        self.begin_by_hand(service);
        let until = Instant::now() + limits.cold_wait;
        let never = &mut || false;
        let state = backends.lookup(service).map(|backend| backend.state);
        if state == Some(BackendState::Ready) {
            return Ok(());
        }
        let failed_seen = self
            .lock()
            .entries
            .get(&service)
            .map_or(0, |entry| entry.failed_loads);
        let load = match self.ask_load(
            service,
            backends,
            limits,
            (Asker::ByHand, failed_seen),
            until,
            never,
        ) {
            Ok(load) => load,
            Err(NotReady::Refused(reason)) => return Err(reason),
            Err(NotReady::Gone) => return Ok(()),
        };
        match self.wait_for_load(service, &load, until, limits, never) {
            Err(NotReady::Refused(reason)) => Err(reason),
            // Nobody leaves a load by hand: `never` is never gone.
            Ok(()) | Err(NotReady::Gone) => Ok(()),
        }
    }

    /// The admin's unload (D-F11-58, D-F11-74): asked, and not waited for. A resident instance
    /// is held down until a load by hand or the server's next start.
    pub(crate) fn unload_by_hand(self: &Arc<Self>, service: ServiceId, backends: &dyn Backends) {
        if let Some(entry) = self.lock().entries.get_mut(&service)
            && entry.mode == ResidencyMode::Resident
        {
            entry.held_down = true;
        }
        // An instance that runs nothing has nothing to let go of: sending the unload twice
        // reaches the same state (spec F12, D-F12-102).
        let runs = backends.lookup(service).is_some_and(|backend| {
            matches!(
                backend.state,
                BackendState::Ready | BackendState::Starting | BackendState::Restarting
            )
        });
        if runs {
            let _ = self.unload_one(service, backends, UnloadCause::ByHand, None, false);
        }
    }

    /// Whether the card of `slot` says `cold` (D-F11-57, D-F11-77): on demand, under a budget,
    /// not loaded, not loading.
    pub(crate) fn card_state(&self, service: ServiceId, state: Option<BackendState>) -> CardSays {
        let ledger = self.lock();
        let Some(entry) = ledger.entries.get(&service) else {
            return CardSays::AsBefore;
        };
        if ledger.budgets.is_empty() {
            return CardSays::AsBefore;
        }
        let mode = entry.mode;
        if entry.loading().is_some() {
            return CardSays::Starting(mode);
        }
        let cold = mode == ResidencyMode::OnDemand
            && matches!(state, Some(BackendState::NotRunning) | None)
            && !entry.held_down;
        if cold {
            CardSays::Cold(mode)
        } else {
            CardSays::Mode(mode)
        }
    }

    /// The administrator's view of the ledger (D-F11-77).
    pub(crate) fn view(&self, backends: &dyn Backends) -> ResidencyView {
        let (budgets, order, idle_unload_s) = {
            let ledger = self.lock();
            (
                ledger.budgets.clone(),
                ledger.order.clone(),
                ledger.idle_unload_s,
            )
        };
        let held = backends.held();
        let devices_asked: Vec<String> =
            budgets.iter().map(|budget| budget.device.clone()).collect();
        let free = backends.free(&devices_asked);
        let devices = budgets
            .iter()
            .map(|budget| DeviceLedger {
                device: budget.device.clone(),
                budget_bytes: budget.budget_bytes,
                held_bytes: held_on(&held, &budget.device, &[], budget.budget_bytes),
                free_now_bytes: free
                    .iter()
                    .find(|seen| seen.device == budget.device)
                    .and_then(|seen| seen.free_bytes),
            })
            .collect();
        let states: BTreeMap<ServiceId, Option<BackendState>> = order
            .iter()
            .map(|service| {
                (
                    *service,
                    backends.lookup(*service).map(|backend| backend.state),
                )
            })
            .collect();
        let claims: BTreeMap<ServiceId, Option<MemoryClaim>> = order
            .iter()
            .map(|service| (*service, backends.claim(*service)))
            .collect();
        let ledger = self.lock();
        let instances = order
            .iter()
            .filter_map(|service| {
                let entry = ledger.entries.get(service)?;
                let backend = states.get(service).copied().flatten();
                let state = if entry.loading().is_some() {
                    ServiceState::Starting
                } else if entry.unloading {
                    ServiceState::Stopping
                } else {
                    match backend {
                        Some(BackendState::Ready) => ServiceState::Ready,
                        Some(BackendState::Starting) => ServiceState::Starting,
                        Some(BackendState::Restarting) => ServiceState::Exited,
                        Some(BackendState::Degraded) => ServiceState::Degraded,
                        Some(BackendState::NotRunning) | None if entry.unloaded.is_some() => {
                            ServiceState::Stopped
                        }
                        Some(BackendState::NotRunning) | None => ServiceState::Registered,
                    }
                };
                let idle_since = (state == ServiceState::Ready && entry.in_flight == 0)
                    .then_some(entry.idle_from)
                    .flatten()
                    .map(|(_, at)| at);
                Some(InstanceResidency {
                    service_id: *service,
                    model: entry.model.clone(),
                    slot: entry.slot.clone(),
                    residency: entry.mode,
                    state,
                    claim: claims.get(service).cloned().flatten(),
                    in_flight: entry.in_flight,
                    last_used: entry.last_used.map(|(_, at)| at),
                    idle_since,
                    unloaded: entry.unloaded.clone(),
                    load_refused: entry.load_refused,
                    start_error: entry.start_error,
                    notes: entry.notes.iter().copied().collect(),
                    // What may be asked of it is the server's to say (spec F12, `AR-F12-F14-12`).
                    offers: Vec::new(),
                })
            })
            .collect();
        ResidencyView {
            idle_unload_s,
            devices,
            instances,
        }
    }
}

/// What a model card says of residency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CardSays {
    /// A configuration of M3: the card is written as before.
    AsBefore,
    /// Its mode, and the state the instance says.
    Mode(ResidencyMode),
    /// Its load is under way.
    Starting(ResidencyMode),
    /// On demand and not loaded: a request loads it.
    Cold(ResidencyMode),
}

/// What `held` holds on `device`, leaving out `without`; an instance that claims nothing holds
/// the whole budget (D-F11-52).
fn held_on(held: &HeldMemory, device: &str, without: &[ServiceId], budget: u64) -> u64 {
    if held
        .unclaimed
        .iter()
        .any(|service| !without.contains(service))
    {
        return budget.max(1);
    }
    held.devices
        .iter()
        .filter(|held| held.device == device)
        .flat_map(|held| &held.claims)
        .filter(|claim| !without.contains(&claim.service_id))
        .fold(0_u64, |sum, claim| sum.saturating_add(claim.bytes))
}

/// Whether `claim` fits beside what is held, `without` those instances (D-F11-72).
fn fits(
    held: &HeldMemory,
    without: &[ServiceId],
    claim: Option<&MemoryClaim>,
    budgets: &[DeviceBudget],
) -> bool {
    let Some(claim) = claim else {
        // A load that cannot be counted is not loaded beside anything.
        let unclaimed = held
            .unclaimed
            .iter()
            .any(|service| !without.contains(service));
        let anything = held.devices.iter().any(|device| {
            device
                .claims
                .iter()
                .any(|claim| !without.contains(&claim.service_id) && claim.bytes > 0)
        });
        return !unclaimed && !anything;
    };
    let mut parts: Vec<(&str, u64)> = Vec::new();
    for part in &claim.0 {
        match parts.iter_mut().find(|(device, _)| *device == part.device) {
            Some((_, bytes)) => *bytes = bytes.saturating_add(part.bytes),
            None => parts.push((&part.device, part.bytes)),
        }
    }
    parts.iter().all(|(device, bytes)| {
        budgets
            .iter()
            .find(|budget| budget.device == *device)
            .is_some_and(|budget| {
                held_on(held, device, without, budget.budget_bytes).saturating_add(*bytes)
                    <= budget.budget_bytes
            })
    })
}

#[cfg(test)]
mod tests {
    use fire_types::kb::MemoryPool;
    use fire_types::service::{ClaimedMemory, DeviceHeld, HeldClaim};

    use super::*;

    fn claim(parts: &[(&str, u64)]) -> MemoryClaim {
        MemoryClaim(
            parts
                .iter()
                .map(|(device, bytes)| ClaimedMemory {
                    device: (*device).to_owned(),
                    pool: MemoryPool::Ram,
                    bytes: *bytes,
                    floor: None,
                })
                .collect(),
        )
    }

    fn budget(device: &str, bytes: u64) -> DeviceBudget {
        DeviceBudget {
            device: device.to_owned(),
            budget_bytes: bytes,
        }
    }

    #[test]
    fn the_fit_counts_per_device_and_leaves_out_what_would_be_unloaded() {
        let (one, two) = (ServiceId::generate(), ServiceId::generate());
        let held = HeldMemory {
            devices: vec![DeviceHeld {
                device: "ram".to_owned(),
                held_bytes: 700,
                claims: vec![
                    HeldClaim {
                        service_id: one,
                        bytes: 400,
                    },
                    HeldClaim {
                        service_id: two,
                        bytes: 300,
                    },
                ],
            }],
            unclaimed: Vec::new(),
        };
        let budgets = [budget("ram", 1000)];
        assert!(fits(&held, &[], Some(&claim(&[("ram", 300)])), &budgets));
        assert!(!fits(&held, &[], Some(&claim(&[("ram", 301)])), &budgets));
        assert!(fits(&held, &[one], Some(&claim(&[("ram", 700)])), &budgets));
        // Two parts on one device are one claim there.
        assert!(!fits(
            &held,
            &[one],
            Some(&claim(&[("ram", 400), ("ram", 301)])),
            &budgets
        ));
        // A device without a budget does not fit.
        assert!(!fits(&held, &[], Some(&claim(&[("gpu:x", 1)])), &budgets));
        // A load that claims nothing fits only beside nothing.
        assert!(!fits(&held, &[], None, &budgets));
        assert!(fits(&held, &[one, two], None, &budgets));
        // An instance that claims nothing holds the whole budget.
        let unclaimed = HeldMemory {
            devices: Vec::new(),
            unclaimed: vec![one],
        };
        assert!(!fits(
            &unclaimed,
            &[],
            Some(&claim(&[("ram", 1)])),
            &budgets
        ));
        assert!(fits(
            &unclaimed,
            &[one],
            Some(&claim(&[("ram", 1)])),
            &budgets
        ));
    }
}
