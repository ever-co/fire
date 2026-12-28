// SPDX-License-Identifier: Apache-2.0
//! Tickets (spec F11, D-F11-70): an event a request thread waits on.
//!
//! Whoever owns the engines answers a load and an unload with a ticket at once, and completes
//! it when the load or the release has ended. A request waits on the ticket — never by
//! sleeping — and the residency manager registers a hook that runs once, when it completes, to
//! give back the one load's token. A completion dropped without an outcome completes the
//! ticket with the outcome that says nobody was there to finish it.

use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Instant;

use fire_types::service::StartError;

/// A hook run once when a ticket completes.
type Hook<T> = Box<dyn FnOnce(&T) + Send>;

struct State<T> {
    outcome: Option<T>,
    hooks: Vec<Hook<T>>,
}

struct Shared<T> {
    state: Mutex<State<T>>,
    done: Condvar,
}

/// What an outcome is when the side that should complete a ticket went away first.
pub trait Abandoned {
    /// The outcome of a ticket whose completion was dropped.
    fn abandoned() -> Self;
}

/// An event that completes once with an outcome. Cloned, it is the same event.
pub struct Ticket<T> {
    shared: Arc<Shared<T>>,
}

impl<T> Clone for Ticket<T> {
    fn clone(&self) -> Self {
        Self {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<T> std::fmt::Debug for Ticket<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Ticket")
    }
}

/// The one side that completes a ticket.
pub struct Completion<T: Abandoned + Clone> {
    shared: Option<Arc<Shared<T>>>,
}

impl<T: Abandoned + Clone> std::fmt::Debug for Completion<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Completion")
    }
}

impl<T: Abandoned + Clone + Send + 'static> Ticket<T> {
    /// A ticket, and the side that completes it.
    pub fn new() -> (Self, Completion<T>) {
        let shared = Arc::new(Shared {
            state: Mutex::new(State {
                outcome: None,
                hooks: Vec::new(),
            }),
            done: Condvar::new(),
        });
        (
            Self {
                shared: Arc::clone(&shared),
            },
            Completion {
                shared: Some(shared),
            },
        )
    }

    /// A ticket that is already complete.
    pub fn done(outcome: T) -> Self {
        let (ticket, completion) = Self::new();
        completion.complete(outcome);
        ticket
    }

    /// Waits until the ticket completes or `until` passes. `None`: it had not completed.
    pub fn wait(&self, until: Instant) -> Option<T> {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        loop {
            if let Some(outcome) = &state.outcome {
                return Some(outcome.clone());
            }
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return None;
            }
            state = self
                .shared
                .done
                .wait_timeout(state, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
    }

    /// The outcome, if it has completed.
    pub fn outcome(&self) -> Option<T> {
        self.shared
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .outcome
            .clone()
    }

    /// Runs `hook` once, when the ticket completes — at once, on this thread, if it has.
    pub fn on_done(&self, hook: impl FnOnce(&T) + Send + 'static) {
        let mut state = self
            .shared
            .state
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match state.outcome.clone() {
            Some(outcome) => {
                drop(state);
                hook(&outcome);
            }
            None => state.hooks.push(Box::new(hook)),
        }
    }
}

impl<T: Abandoned + Clone> Completion<T> {
    /// Completes the ticket: every waiter wakes, and every hook runs, once, on this thread,
    /// after the outcome is set and outside the ticket's own lock.
    pub fn complete(mut self, outcome: T) {
        self.finish(outcome);
    }

    // Taken by value: the outcome is the ticket's from here on, kept in it and handed to hooks.
    #[allow(clippy::needless_pass_by_value)]
    fn finish(&mut self, outcome: T) {
        let Some(shared) = self.shared.take() else {
            return;
        };
        let hooks = {
            let mut state = shared.state.lock().unwrap_or_else(PoisonError::into_inner);
            if state.outcome.is_some() {
                return;
            }
            state.outcome = Some(outcome.clone());
            std::mem::take(&mut state.hooks)
        };
        shared.done.notify_all();
        for hook in hooks {
            hook(&outcome);
        }
    }
}

impl<T: Abandoned + Clone> Drop for Completion<T> {
    fn drop(&mut self) {
        self.finish(T::abandoned());
    }
}

/// Why a load did not make its instance ready.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoadFailure {
    /// The start's own code (spec F10, D-F10-17). `None`: no start was made — nobody could
    /// load it, or the side that loads went away first.
    pub code: Option<StartError>,
}

/// How a load ended: ready, or why not.
pub type LoadOutcome = Result<(), LoadFailure>;

impl Abandoned for LoadOutcome {
    fn abandoned() -> Self {
        Err(LoadFailure { code: None })
    }
}

/// A load asked of whoever owns the engines (spec F11, D-F11-70).
pub type LoadTicket = Ticket<LoadOutcome>;

/// How a release ended (spec F10, D-F10-78).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Released {
    /// Whether the memory was seen given back. `false`: the release was completed at the end
    /// of the process without that, and the view says `RELEASE_UNOBSERVED`.
    pub observed: bool,
}

impl Abandoned for Released {
    fn abandoned() -> Self {
        Self { observed: false }
    }
}

/// An unload asked of whoever owns the engines: complete when the release is.
pub type ReleaseTicket = Ticket<Released>;

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use super::*;

    #[test]
    fn a_waiter_wakes_when_the_ticket_completes_and_each_hook_runs_once() {
        let (ticket, completion) = LoadTicket::new();
        let ran = Arc::new(AtomicU32::new(0));
        let counted = Arc::clone(&ran);
        ticket.on_done(move |outcome| {
            assert_eq!(*outcome, Ok(()));
            counted.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(ticket.outcome(), None);
        assert_eq!(ticket.wait(Instant::now()), None, "a wait that is over");
        let waiter = {
            let ticket = ticket.clone();
            std::thread::spawn(move || ticket.wait(Instant::now() + Duration::from_secs(30)))
        };
        completion.complete(Ok(()));
        assert_eq!(waiter.join().unwrap(), Some(Ok(())));
        assert_eq!(ran.load(Ordering::SeqCst), 1);
        // A hook registered after the end runs at once.
        let counted = Arc::clone(&ran);
        ticket.on_done(move |_| {
            counted.fetch_add(1, Ordering::SeqCst);
        });
        assert_eq!(ran.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn a_completion_dropped_says_nobody_finished() {
        let (load, completion) = LoadTicket::new();
        drop(completion);
        assert_eq!(load.outcome(), Some(Err(LoadFailure { code: None })));
        let (release, completion) = ReleaseTicket::new();
        drop(completion);
        assert_eq!(release.outcome(), Some(Released { observed: false }));
        assert_eq!(
            ReleaseTicket::done(Released { observed: true }).outcome(),
            Some(Released { observed: true })
        );
    }
}
