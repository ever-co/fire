// SPDX-License-Identifier: Apache-2.0
//! Letting requests through to an instance (spec F11, D-F11-18).
//!
//! As many requests reach an engine as its plan has sequences. Up to `queue_len` more wait,
//! each at most `queue_wait`; beyond either the answer is `QUEUE_FULL`. Admission is per
//! instance, not per route: a chat request and a completion request to one engine share its
//! sequences. A client that goes away while it waits gives its place up within `client_poll`.

use std::collections::BTreeMap;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Instant;

use fire_types::ServiceId;

use crate::limits::Limits;

#[derive(Debug, Default)]
struct Gate {
    in_flight: u32,
    waiting: u32,
}

/// The gates of every instance.
#[derive(Debug, Default)]
pub(crate) struct Admission {
    gates: Mutex<BTreeMap<ServiceId, Gate>>,
    freed: Condvar,
}

/// One request let through. Dropping it frees its sequence.
#[derive(Debug)]
pub(crate) struct Permit<'a> {
    admission: &'a Admission,
    service: ServiceId,
}

impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut gates = self
            .admission
            .gates
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if let Some(gate) = gates.get_mut(&self.service) {
            gate.in_flight = gate.in_flight.saturating_sub(1);
        }
        drop(gates);
        self.admission.freed.notify_all();
    }
}

/// A request that was let through, and what it found when it arrived.
#[derive(Debug)]
pub(crate) struct Admitted<'a> {
    /// Held for what dropping it does.
    _permit: Permit<'a>,
    /// How many requests the instance was serving when this one arrived.
    pub(crate) in_flight: u32,
}

/// Why a request was not let through.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NotAdmitted {
    /// Every sequence is busy and the wait is full, or this request's wait is over. Carries
    /// how many requests the instance was serving when this one arrived.
    QueueFull(u32),
    /// The client went away while it waited.
    ClientGone,
}

impl Admission {
    /// Lets a request through to `service`, which serves `sequences` at once, or says why
    /// not. `gone` is asked, between waits, whether the client is still there.
    pub(crate) fn admit(
        &self,
        service: ServiceId,
        sequences: u32,
        limits: &Limits,
        gone: &mut dyn FnMut() -> bool,
    ) -> Result<Admitted<'_>, NotAdmitted> {
        let sequences = sequences.max(1);
        let arrived = Instant::now();
        let mut gates = self.gates.lock().unwrap_or_else(PoisonError::into_inner);
        let gate = gates.entry(service).or_default();
        let in_flight = gate.in_flight;
        if gate.in_flight < sequences {
            gate.in_flight += 1;
            return Ok(self.through(service, in_flight));
        }
        if gate.waiting >= limits.queue_len {
            return Err(NotAdmitted::QueueFull(in_flight));
        }
        gate.waiting += 1;
        loop {
            gates = self
                .freed
                .wait_timeout(gates, limits.client_poll)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
            let gate = gates.entry(service).or_default();
            if gate.in_flight < sequences {
                gate.waiting = gate.waiting.saturating_sub(1);
                gate.in_flight += 1;
                return Ok(self.through(service, in_flight));
            }
            let refused = if gone() {
                Some(NotAdmitted::ClientGone)
            } else if arrived.elapsed() >= limits.queue_wait {
                Some(NotAdmitted::QueueFull(in_flight))
            } else {
                None
            };
            if let Some(refused) = refused {
                gate.waiting = gate.waiting.saturating_sub(1);
                return Err(refused);
            }
        }
    }

    fn through(&self, service: ServiceId, in_flight: u32) -> Admitted<'_> {
        Admitted {
            _permit: Permit {
                admission: self,
                service,
            },
            in_flight,
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    fn limits(queue_len: u32, queue_wait_ms: u64) -> Limits {
        Limits {
            queue_len,
            queue_wait: Duration::from_millis(queue_wait_ms),
            client_poll: Duration::from_millis(20),
            ..Limits::default()
        }
    }

    #[test]
    fn as_many_are_let_through_as_there_are_sequences_and_a_freed_one_lets_the_next_in() {
        let admission = Admission::default();
        let service = ServiceId::generate();
        let never = &mut || false;
        let first = admission
            .admit(service, 2, &limits(4, 2000), never)
            .unwrap();
        let second = admission
            .admit(service, 2, &limits(4, 2000), never)
            .unwrap();
        assert_eq!((first.in_flight, second.in_flight), (0, 1));

        // A third waits, and is let through when one of the two is done. Its first look at the
        // client is the event that says it waits: nothing here depends on how long a thread
        // takes to start on a crowded machine.
        let (waits, waiting_now) = std::sync::mpsc::channel();
        let freed = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|scope| {
            let waiting = scope.spawn(|| {
                let mut told = false;
                let third = admission
                    .admit(service, 2, &limits(4, 60_000), &mut || {
                        if !told {
                            told = true;
                            let _ = waits.send(());
                        }
                        false
                    })
                    .unwrap();
                (
                    third.in_flight,
                    freed.load(std::sync::atomic::Ordering::SeqCst),
                )
            });
            waiting_now
                .recv_timeout(Duration::from_secs(60))
                .expect("the third waits");
            freed.store(true, std::sync::atomic::Ordering::SeqCst);
            drop(first);
            let (in_flight, after_a_free) = waiting.join().unwrap();
            assert_eq!(in_flight, 2, "what it found when it arrived");
            assert!(after_a_free, "let through only once a sequence was freed");
        });
        drop(second);

        // Another instance has sequences of its own.
        let other = ServiceId::generate();
        assert_eq!(
            admission
                .admit(other, 1, &limits(0, 0), never)
                .unwrap()
                .in_flight,
            0
        );
    }

    #[test]
    fn a_full_wait_and_a_wait_that_is_over_are_refused() {
        let admission = Admission::default();
        let service = ServiceId::generate();
        let _busy = admission
            .admit(service, 1, &limits(0, 0), &mut || false)
            .unwrap();
        // No place to wait at all.
        assert_eq!(
            admission
                .admit(service, 1, &limits(0, 2000), &mut || false)
                .unwrap_err(),
            NotAdmitted::QueueFull(1)
        );
        // A place, and a wait that runs out.
        let began = Instant::now();
        assert_eq!(
            admission
                .admit(service, 1, &limits(1, 100), &mut || false)
                .unwrap_err(),
            NotAdmitted::QueueFull(1)
        );
        assert!(began.elapsed() >= Duration::from_millis(100));
        // The place it held is free again.
        assert_eq!(
            admission
                .admit(service, 1, &limits(1, 60), &mut || false)
                .unwrap_err(),
            NotAdmitted::QueueFull(1)
        );
    }

    #[test]
    fn a_client_that_leaves_gives_its_place_up() {
        let admission = Admission::default();
        let service = ServiceId::generate();
        let _busy = admission
            .admit(service, 1, &limits(1, 0), &mut || false)
            .unwrap();
        let began = Instant::now();
        assert_eq!(
            admission
                .admit(service, 1, &limits(1, 60_000), &mut || true)
                .unwrap_err(),
            NotAdmitted::ClientGone
        );
        assert!(began.elapsed() < Duration::from_secs(2));
    }
}
