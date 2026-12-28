// SPDX-License-Identifier: Apache-2.0
//! What a request leaves behind (spec F11, D-F11-23): a timing, and never its words.
//!
//! A [`RequestTiming`] holds no part of a request's or an answer's text, no header and no
//! address. It is handed to a [`TimingSink`]; the one built here keeps the last few in
//! memory, which is what a benchmark's client reads after each request to tell Fire's own
//! share of a delay from the engine's. Persisting usage is not this crate's.

use std::collections::VecDeque;
use std::sync::{Condvar, Mutex, PoisonError};
use std::time::Instant;

use fire_types::endpoint::RequestTiming;

/// Where a timing goes.
pub trait TimingSink: Send + Sync {
    /// Takes one request's timing.
    fn record(&self, timing: RequestTiming);
}

/// The last `most` timings, in memory. The oldest is dropped.
#[derive(Debug)]
pub struct Ring {
    kept: Mutex<Kept>,
    /// Told each time a timing is recorded.
    recorded: Condvar,
    most: usize,
}

/// What a ring holds, and how many timings were ever recorded in it.
#[derive(Debug, Default)]
struct Kept {
    timings: VecDeque<RequestTiming>,
    count: u64,
}

impl Ring {
    /// A ring that keeps `most` timings.
    pub fn new(most: usize) -> Self {
        Self {
            kept: Mutex::new(Kept::default()),
            recorded: Condvar::new(),
            most,
        }
    }

    /// What is kept, oldest first.
    pub fn timings(&self) -> Vec<RequestTiming> {
        self.lock().timings.iter().cloned().collect()
    }

    /// How many timings were ever recorded: a mark to read what comes after it by.
    pub fn count(&self) -> u64 {
        self.lock().count
    }

    /// The timings recorded after `mark` (a [`count`](Self::count)), oldest first, once there
    /// is at least one — waiting for it until `until`. A request's timing is recorded after the
    /// last byte of its answer was written, so its client can see the answer end a moment
    /// before: a reader that wants the timing of the request it just made waits for it here,
    /// never for a length of time. Those dropped since are not there. Empty: none came in time.
    pub fn after(&self, mark: u64, until: Instant) -> Vec<RequestTiming> {
        let mut kept = self.lock();
        while kept.count <= mark {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return Vec::new();
            }
            kept = self
                .recorded
                .wait_timeout(kept, left)
                .unwrap_or_else(PoisonError::into_inner)
                .0;
        }
        let new = usize::try_from(kept.count - mark).unwrap_or(usize::MAX);
        let skip = kept.timings.len().saturating_sub(new);
        kept.timings.iter().skip(skip).cloned().collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl TimingSink for Ring {
    fn record(&self, timing: RequestTiming) {
        let mut kept = self.lock();
        kept.count += 1;
        if self.most > 0 {
            while kept.timings.len() >= self.most {
                kept.timings.pop_front();
            }
            kept.timings.push_back(timing);
        }
        drop(kept);
        self.recorded.notify_all();
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use std::time::Duration;

    use fire_types::Timestamp;
    use fire_types::endpoint::{AnswerSource, RequestTiming};

    use super::{Ring, TimingSink};

    fn timing(status: u16) -> RequestTiming {
        RequestTiming {
            at: Timestamp::now(),
            route: None,
            model: None,
            key_id: None,
            status,
            stream: false,
            source: AnswerSource::Router,
            in_flight: 0,
            queued_ms: 0,
            upstream_first_byte_ms: None,
            total_ms: 0,
            request_bytes: 0,
            response_bytes: 0,
            prompt_tokens: None,
            completion_tokens: None,
            load_wait_ms: None,
            convert_ms: None,
            job: None,
        }
    }

    /// What is recorded after a mark is what a reader of it gets — waiting for it when it is
    /// recorded a moment later, on another thread — and the oldest are dropped past the ring's
    /// size; a mark nothing came after gives nothing once its time is up.
    #[test]
    fn what_is_recorded_after_a_mark_is_waited_for_and_read() {
        let ring = Ring::new(3);
        ring.record(timing(200));
        let mark = ring.count();
        assert_eq!(mark, 1);
        let far = std::time::Instant::now() + Duration::from_secs(30);
        std::thread::scope(|scope| {
            let reader = scope.spawn(|| ring.after(mark, far));
            ring.record(timing(201));
            let read = reader.join().unwrap();
            assert_eq!(read.iter().map(|t| t.status).collect::<Vec<_>>(), [201]);
        });
        for status in [202, 203, 204] {
            ring.record(timing(status));
        }
        // Four came after the mark; the ring keeps three.
        let read = ring.after(mark, far);
        assert_eq!(
            read.iter().map(|t| t.status).collect::<Vec<_>>(),
            [202, 203, 204]
        );
        assert_eq!(ring.count(), 5);
        assert_eq!(ring.after(5, std::time::Instant::now()), Vec::new());
    }
}
