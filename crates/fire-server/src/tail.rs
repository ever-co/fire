// SPDX-License-Identifier: Apache-2.0
//! A run's events for the stream, read from its journal (spec F12, D-F12-28).
//!
//! In this milestone a run is made by another process — `fire plan`, which holds the lock while
//! it writes — and the server learns of it the only way a reader without a lock can: by reading
//! the lines the run appends to its journal. Each new line is turned into an event by
//! `fire_agent::events::of_record`, which is the one place a journal line becomes an event
//! (F09, D-F09-38), and published to the stream unchanged. **This module defines no event and
//! adds nothing to one**: the event's name on the stream is the name its type gives it, and its
//! data is the `RunEvent` as it serialises.
//!
//! A line that is a brain call, a search or a note gives no event, so nothing a brain was sent
//! or wrote reaches the stream.
//!
//! The reading is polite: a journal is only read again when its size has changed, and a last
//! line caught half-written is left for the next look, as F01's reader leaves it.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use fire_state::{RunStore, StateDir};
use fire_types::RunId;

use crate::events::Events;

/// How often the journals are looked at.
pub(crate) const POLL: Duration = Duration::from_millis(250);

/// The journal's file in a run's folder, as F01 names it.
const JOURNAL_FILE: &str = "journal.jsonl";

/// How far one journal has been read.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct Cursor {
    /// The size the file had when it was last read.
    bytes: u64,
    /// The `seq` of the last line that was read.
    seq: u64,
}

/// Where every journal of a state root has been read up to.
#[derive(Debug, Default)]
pub(crate) struct Tail {
    cursors: BTreeMap<RunId, Cursor>,
}

impl Tail {
    /// Starts at the end of every journal that is there: the stream carries what happens from
    /// now on, and what happened before is in the run's own documents.
    pub(crate) fn at_the_end(root: &Path) -> Self {
        let mut tail = Self::default();
        tail.advance(root, None);
        tail
    }

    /// Publishes the event of every line appended since the last look.
    pub(crate) fn publish_new(&mut self, root: &Path, events: &Events) {
        self.advance(root, Some(events));
    }

    fn advance(&mut self, root: &Path, events: Option<&Events>) {
        let dir = StateDir::new(root);
        let store = RunStore::new(&dir);
        let Ok(runs) = store.list() else {
            return;
        };
        for run_id in runs {
            // A folder without its record yet is not a run yet; it is looked at again.
            let Ok(handle) = store.open(run_id) else {
                continue;
            };
            let Ok(journal) = handle.rel().join(JOURNAL_FILE) else {
                continue;
            };
            let bytes = std::fs::metadata(dir.path(&journal)).map_or(0, |file| file.len());
            let cursor = self.cursors.entry(run_id).or_default();
            if bytes == cursor.bytes {
                continue;
            }
            let Ok((records, _recovery)) = handle.read_journal() else {
                continue;
            };
            let read_up_to = cursor.seq;
            for record in records.iter().filter(|record| record.seq > read_up_to) {
                if let (Some(events), Some(event)) = (events, fire_agent::events::of_record(record))
                {
                    events.publish(event.what.name(), &event);
                }
                cursor.seq = record.seq;
            }
            cursor.bytes = bytes;
        }
    }
}
