// SPDX-License-Identifier: Apache-2.0
//! The event files and their cursor feed (spec F18, D-F18-5).
//!
//! `seq` starts at 1 and rises by one per event across day files; it is read from the last
//! whole line at open, as a journal's is (D-F01-17), so it goes on across days and across a
//! restart. A reader that was away longer than the events are kept is told so by a `gap` line
//! first, instead of believing it saw everything.

use std::sync::Mutex;

use fire_state::{RecordFile, RelPath, StateDir, StateError, StateLock, layout};
use fire_types::telemetry::{TelemetryEvent, TelemetryEventKind};
use fire_types::{Config, Object, TelemetrySettings, Timestamp};
use serde_json::json;

use crate::day;
use crate::store::{self, Kind};

/// The most events one read of the feed returns (D-F18-5).
pub const LIMIT_MAX: usize = 1000;
/// What one read returns when the reader names no limit.
pub const LIMIT_DEFAULT: usize = 500;

/// The writer's side: the next `seq`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EventLog {
    next: u64,
}

impl EventLog {
    /// Opens the log of `dir`: the next `seq` is one past the last whole line of the newest
    /// event file that holds one, or 1.
    pub fn open(dir: &StateDir) -> Result<Self, StateError> {
        for day in store::days(dir, Kind::Events)?.iter().rev() {
            let lines: Vec<TelemetryEvent> = store::read_day(dir, Kind::Events, day)?;
            if let Some(last) = lines.iter().rev().find_map(|event| event.seq) {
                return Ok(Self { next: last + 1 });
            }
        }
        Ok(Self { next: 1 })
    }

    /// The `seq` the next event gets.
    pub const fn next_seq(&self) -> u64 {
        self.next
    }

    /// Writes one event at `at`. `None`: events are not kept (`events_days` is 0), and none is
    /// numbered.
    pub fn append(
        &mut self,
        dir: &StateDir,
        lock: &StateLock,
        settings: &TelemetrySettings,
        at: Timestamp,
        kind: TelemetryEventKind,
        data: Object,
    ) -> Result<Option<TelemetryEvent>, StateError> {
        if settings.events_days == 0 || kind == TelemetryEventKind::Gap {
            return Ok(None);
        }
        let event = TelemetryEvent {
            seq: Some(self.next),
            at: Some(at),
            kind,
            data,
        };
        let rel = store::day_path(Kind::Events, &day::day_of(at))?;
        RecordFile::new(dir, rel).append(lock, &event)?;
        self.next += 1;
        Ok(Some(event))
    }
}

/// One writer of the event files at a time in this process: `seq` is read from the last line
/// and the next line written under the same hold, so two threads never write one `seq` twice.
static WRITING: Mutex<()> = Mutex::new(());

/// Writes one event now, numbered after the last one kept, under the settings `config.json`
/// holds: what the lock holder writes of a run, a benchmark, a release, a minute or an exchange
/// (D-F18-5, D-F18-8). `None`: events are not kept.
pub fn note(
    dir: &StateDir,
    lock: &StateLock,
    kind: TelemetryEventKind,
    data: Object,
) -> Result<Option<TelemetryEvent>, StateError> {
    let config: Config = dir
        .read_json(&RelPath::new(layout::files::CONFIG)?)?
        .unwrap_or_default();
    let _writing = WRITING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    EventLog::open(dir)?.append(dir, lock, &config.telemetry, Timestamp::now(), kind, data)
}

/// The events after `cursor`, oldest first, at most `limit` (capped at [`LIMIT_MAX`]). No
/// cursor: from the oldest kept. A cursor older than the oldest event kept gets a `gap` line
/// first, naming the `seq`s it missed. Needs no lock; a torn last line is left out.
pub fn read(
    dir: &StateDir,
    cursor: Option<u64>,
    limit: usize,
) -> Result<Vec<TelemetryEvent>, StateError> {
    let limit = limit.clamp(1, LIMIT_MAX);
    let after = cursor.unwrap_or(0);
    let mut out = Vec::new();
    let mut oldest: Option<u64> = None;
    for day in store::days(dir, Kind::Events)? {
        let lines: Vec<TelemetryEvent> = store::read_day(dir, Kind::Events, &day)?;
        for event in lines {
            let Some(seq) = event.seq else {
                continue;
            };
            oldest = Some(oldest.map_or(seq, |oldest| oldest.min(seq)));
            if seq > after && out.len() < limit {
                out.push(event);
            }
        }
        if out.len() >= limit {
            break;
        }
    }
    if let (Some(cursor), Some(oldest)) = (cursor, oldest)
        && oldest > cursor + 1
    {
        let mut data = Object::new();
        data.insert("from".to_owned(), json!(cursor + 1));
        data.insert("to".to_owned(), json!(oldest - 1));
        out.insert(
            0,
            TelemetryEvent {
                seq: None,
                at: None,
                kind: TelemetryEventKind::Gap,
                data,
            },
        );
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    fn root() -> (tempfile::TempDir, StateDir, StateLock) {
        let temp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(temp.path());
        let lock = StateLock::acquire(temp.path(), "test", "0.0.0").unwrap();
        (temp, dir, lock)
    }

    fn data(value: u64) -> Object {
        let mut data = Object::new();
        data.insert("n".to_owned(), json!(value));
        data
    }

    #[test]
    fn a4_the_feed_gives_the_events_after_the_cursor_in_order_and_seq_goes_on() {
        let (_temp, dir, lock) = root();
        let settings = TelemetrySettings::default();
        let mut log = EventLog::open(&dir).unwrap();
        assert_eq!(log.next_seq(), 1);
        for (n, at) in [
            "2026-11-15T23:59:00.000Z",
            "2026-11-15T23:59:30.000Z",
            "2026-11-16T00:00:30.000Z",
        ]
        .iter()
        .enumerate()
        {
            log.append(
                &dir,
                &lock,
                &settings,
                at.parse().unwrap(),
                TelemetryEventKind::Service,
                data(n as u64),
            )
            .unwrap();
        }
        // Across a restart, seq goes on from the last line.
        let mut again = EventLog::open(&dir).unwrap();
        assert_eq!(again.next_seq(), 4);
        again
            .append(
                &dir,
                &lock,
                &settings,
                "2026-11-16T00:01:00.000Z".parse().unwrap(),
                TelemetryEventKind::Kb,
                data(9),
            )
            .unwrap();

        let all = read(&dir, None, LIMIT_DEFAULT).unwrap();
        let seqs: Vec<_> = all.iter().map(|event| event.seq).collect();
        assert_eq!(seqs, [Some(1), Some(2), Some(3), Some(4)]);
        let after = read(&dir, Some(2), 1).unwrap();
        assert_eq!(after.len(), 1, "at most the limit");
        assert_eq!(after[0].seq, Some(3));
        assert_eq!(read(&dir, Some(4), LIMIT_DEFAULT).unwrap().len(), 0);
    }

    #[test]
    fn a4_a_cursor_older_than_the_oldest_kept_begins_with_a_gap() {
        let (_temp, dir, lock) = root();
        let settings = TelemetrySettings {
            events_days: 1,
            ..TelemetrySettings::default()
        };
        let mut log = EventLog::open(&dir).unwrap();
        for at in [
            "2026-11-14T10:00:00.000Z",
            "2026-11-15T10:00:00.000Z",
            "2026-11-16T10:00:00.000Z",
        ] {
            log.append(
                &dir,
                &lock,
                &settings,
                at.parse().unwrap(),
                TelemetryEventKind::Update,
                Object::new(),
            )
            .unwrap();
        }
        crate::store::TelemetryStore::new(&dir)
            .prune(
                &lock,
                "2026-11-16T12:00:00.000Z".parse().unwrap(),
                &settings,
            )
            .unwrap();
        let feed = read(&dir, Some(1), LIMIT_DEFAULT).unwrap();
        assert_eq!(feed[0].kind, TelemetryEventKind::Gap);
        assert_eq!(feed[0].seq, None);
        assert_eq!(feed[0].data["from"], json!(2));
        assert_eq!(feed[0].data["to"], json!(2));
        assert_eq!(feed[1].seq, Some(3));
        // No cursor: from the oldest kept, and no gap.
        assert_eq!(read(&dir, None, LIMIT_DEFAULT).unwrap()[0].seq, Some(3));
        // After every event file is pruned but the newest, seq still goes on.
        assert_eq!(EventLog::open(&dir).unwrap().next_seq(), 4);
    }
}
