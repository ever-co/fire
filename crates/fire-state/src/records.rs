// SPDX-License-Identifier: Apache-2.0
//! Record files: one line per record, and a file that only grows (spec F01, D-F01-31).
//!
//! A record file is not a journal. It has no sequence numbers, no transitions and no inverse:
//! it is what was observed, kept in the order it was observed, and nothing ever takes a line
//! back. An undo never names one (spec F04, D-F04-26).
//!
//! What it shares with the journals is how a line is written — whole, and flushed to the disk
//! before the call returns — and how an interrupted last line is treated: cut off by the next
//! writer, left out by a reader.

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::Result;
use crate::error::StateError;
use crate::jsonl::{self, JsonlFile, Recovery};
use crate::lock::StateLock;
use crate::path::RelPath;
use crate::redact::Scrub;
use crate::store::StateDir;

/// One record file of a state root.
#[derive(Debug, Clone)]
pub struct RecordFile<'dir> {
    dir: &'dir StateDir,
    rel: RelPath,
}

impl<'dir> RecordFile<'dir> {
    /// The record file at `rel` under the state root of `dir`. Nothing is opened or made.
    pub const fn new(dir: &'dir StateDir, rel: RelPath) -> Self {
        Self { dir, rel }
    }

    /// Appends one record as one line and flushes it to the disk before returning. The
    /// folder that holds the file is made when it is not there. A last line that an earlier
    /// write left unfinished is cut off first, so the file never holds half a record
    /// followed by a whole one.
    ///
    /// Credentials are scrubbed from the line, as from everything Fire writes; paths are
    /// kept, because a record is evidence.
    pub fn append<T: Serialize>(&self, lock: &StateLock, record: &T) -> Result<()> {
        self.dir.check_lock(lock)?;
        let path = self.dir.path(&self.rel);
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder).map_err(|e| StateError::io("create", folder, e))?;
        }
        let (mut file, _, _) = JsonlFile::open(&path)?;
        file.append(&self.dir.redacted(record, Scrub::Secrets, &path)?)
    }

    /// Every whole record, in the order written, and what was left out: an unfinished last
    /// line is not a record. A file that is not there holds none. Nothing is changed.
    pub fn read<T: DeserializeOwned>(&self) -> Result<(Vec<T>, Recovery)> {
        let path = self.dir.path(&self.rel);
        let (values, recovery) = jsonl::read(&path)?;
        let records = values
            .into_iter()
            .zip(1_u64..)
            .map(|(value, line)| {
                serde_json::from_value(value).map_err(|e| StateError::Corrupt {
                    path: path.clone(),
                    line: Some(line),
                    reason: e.to_string(),
                })
            })
            .collect::<Result<Vec<T>>>()?;
        Ok((records, recovery))
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use std::io::Write as _;

    use serde::{Deserialize, Serialize};

    use super::*;
    use crate::layout::files;

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    struct Seen {
        what: String,
        value: f64,
    }

    fn seen(what: &str, value: f64) -> Seen {
        Seen {
            what: what.to_owned(),
            value,
        }
    }

    #[test]
    fn a_record_file_only_grows_and_needs_the_lock() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let file = RecordFile::new(&dir, RelPath::new(files::BENCH_RESULTS).unwrap());

        // A file that is not there holds no record, and reading it makes nothing.
        let (none, recovery) = file.read::<Seen>().unwrap();
        assert!(none.is_empty() && recovery.dropped_bytes == 0);
        assert!(!root.path().join("bench").exists());

        let lock = StateLock::acquire(root.path(), "test", "0.0.0").unwrap();
        file.append(&lock, &seen("first", 1.5)).unwrap();
        file.append(&lock, &seen("second", 2.5)).unwrap();
        let (records, _) = file.read::<Seen>().unwrap();
        assert_eq!(records, [seen("first", 1.5), seen("second", 2.5)]);
        // One line per record, each ended.
        let text = std::fs::read_to_string(root.path().join(files::BENCH_RESULTS)).unwrap();
        assert_eq!(text.lines().count(), 2);
        assert!(text.ends_with('\n'));

        // The lock of another root is not this root's.
        let elsewhere = tempfile::tempdir().unwrap();
        let other = StateLock::acquire(elsewhere.path(), "test", "0.0.0").unwrap();
        assert!(file.append(&other, &seen("third", 3.5)).is_err());
        assert_eq!(file.read::<Seen>().unwrap().0.len(), 2);
    }

    #[test]
    fn an_unfinished_last_line_is_left_out_by_a_reader_and_cut_off_by_the_next_writer() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let file = RecordFile::new(&dir, RelPath::new(files::BENCH_RESULTS).unwrap());
        let lock = StateLock::acquire(root.path(), "test", "0.0.0").unwrap();
        file.append(&lock, &seen("whole", 1.0)).unwrap();

        // A write that was interrupted: half a line, with no end.
        let path = root.path().join(files::BENCH_RESULTS);
        let mut raw = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        raw.write_all(br#"{"what":"torn","val"#).unwrap();
        drop(raw);

        let (records, recovery) = file.read::<Seen>().unwrap();
        assert_eq!(records, [seen("whole", 1.0)]);
        assert!(recovery.dropped_bytes > 0);
        // Reading changed nothing.
        assert!(std::fs::read_to_string(&path).unwrap().contains("torn"));

        // The next record follows the last whole one.
        file.append(&lock, &seen("next", 2.0)).unwrap();
        let (records, recovery) = file.read::<Seen>().unwrap();
        assert_eq!(records, [seen("whole", 1.0), seen("next", 2.0)]);
        assert_eq!(recovery.dropped_bytes, 0);
        assert!(!std::fs::read_to_string(&path).unwrap().contains("torn"));
    }

    #[test]
    fn a_line_that_is_whole_and_is_not_the_record_is_an_error_with_its_line() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let file = RecordFile::new(&dir, RelPath::new(files::BENCH_RESULTS).unwrap());
        let lock = StateLock::acquire(root.path(), "test", "0.0.0").unwrap();
        file.append(&lock, &seen("whole", 1.0)).unwrap();
        file.append(&lock, &serde_json::json!({ "other": true }))
            .unwrap();
        let error = file.read::<Seen>().unwrap_err();
        assert!(
            matches!(error, StateError::Corrupt { line: Some(2), .. }),
            "{error:?}"
        );
    }
}
