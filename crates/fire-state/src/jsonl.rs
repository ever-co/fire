// SPDX-License-Identifier: Apache-2.0
//! Append-only JSONL files (spec F01, D-F01-16).
//!
//! A record is one line, appended in a single write and flushed before the call returns. A last
//! line that is incomplete or is not valid JSON can only be a write that a crash interrupted: it
//! is cut off when the file is opened for appending, and skipped by a reader. An invalid line
//! anywhere else is corruption.

use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::{Result, StateError};

/// What opening or reading a JSONL file found.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Recovery {
    /// How many valid records the file holds.
    pub records: u64,
    /// How many bytes of an interrupted last write were cut off (or skipped, for a reader).
    pub dropped_bytes: u64,
}

/// A JSONL file opened for appending.
#[derive(Debug)]
pub(crate) struct JsonlFile {
    file: File,
    path: PathBuf,
}

/// The valid records of a file and where they end.
struct Scan {
    values: Vec<Value>,
    valid_len: u64,
    total_len: u64,
}

impl JsonlFile {
    /// Opens `path` for appending, creating it if needed, and repairs an interrupted last write.
    /// Returns the records already in the file.
    pub(crate) fn open(path: &Path) -> Result<(Self, Vec<Value>, Recovery)> {
        let scan = scan(path)?;
        if scan.valid_len < scan.total_len {
            // A handle opened for appending cannot shorten a file on every system.
            let repair = OpenOptions::new()
                .write(true)
                .open(path)
                .map_err(|e| StateError::io("open", path, e))?;
            repair
                .set_len(scan.valid_len)
                .and_then(|()| repair.sync_all())
                .map_err(|e| StateError::io("repair", path, e))?;
        }
        let file = OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)
            .map_err(|e| StateError::io("open", path, e))?;
        let recovery = Recovery {
            records: scan.values.len() as u64,
            dropped_bytes: scan.total_len - scan.valid_len,
        };
        let opened = Self {
            file,
            path: path.to_path_buf(),
        };
        Ok((opened, scan.values, recovery))
    }

    /// Appends one record and flushes it to the disk.
    pub(crate) fn append(&mut self, value: &Value) -> Result<()> {
        let mut line = serde_json::to_string(value).map_err(|e| StateError::Corrupt {
            path: self.path.clone(),
            line: None,
            reason: format!("the record cannot be written as JSON: {e}"),
        })?;
        line.push('\n');
        self.file
            .write_all(line.as_bytes())
            .and_then(|()| self.file.sync_data())
            .map_err(|e| StateError::io("append to", &self.path, e))
    }
}

/// Reads the valid records of `path` without changing it. A missing file is an empty one.
pub(crate) fn read(path: &Path) -> Result<(Vec<Value>, Recovery)> {
    let scan = scan(path)?;
    let recovery = Recovery {
        records: scan.values.len() as u64,
        dropped_bytes: scan.total_len - scan.valid_len,
    };
    Ok((scan.values, recovery))
}

fn scan(path: &Path) -> Result<Scan> {
    let bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(StateError::io("read", path, e)),
    };
    let mut values = Vec::new();
    let mut valid_len = 0;
    let mut line_number = 0_u64;
    let mut rest = bytes.as_slice();
    while !rest.is_empty() {
        line_number += 1;
        let (line, terminated, consumed) = match rest.iter().position(|byte| *byte == b'\n') {
            Some(end) => (&rest[..end], true, end + 1),
            None => (rest, false, rest.len()),
        };
        let is_last = consumed == rest.len();
        let parsed = if terminated {
            serde_json::from_slice::<Value>(line).map_err(|e| e.to_string())
        } else {
            Err("the line has no end".to_owned())
        };
        match parsed {
            Ok(value) => {
                values.push(value);
                valid_len += consumed;
            }
            // Only the very last line can be an interrupted write.
            Err(_) if is_last => break,
            Err(reason) => {
                return Err(StateError::Corrupt {
                    path: path.to_path_buf(),
                    line: Some(line_number),
                    reason,
                });
            }
        }
        rest = &rest[consumed..];
    }
    Ok(Scan {
        values,
        valid_len: valid_len as u64,
        total_len: bytes.len() as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn append_all(path: &Path, values: &[Value]) {
        let (mut file, _, _) = JsonlFile::open(path).unwrap();
        for value in values {
            file.append(value).unwrap();
        }
    }

    #[test]
    fn appended_records_are_read_back_in_order() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("journal.jsonl");
        append_all(
            &path,
            &[json!({"seq": 1}), json!({"seq": 2, "note": "two\nlines"})],
        );

        let (values, recovery) = read(&path).unwrap();
        assert_eq!(
            values,
            [json!({"seq": 1}), json!({"seq": 2, "note": "two\nlines"})]
        );
        assert_eq!(
            recovery,
            Recovery {
                records: 2,
                dropped_bytes: 0
            }
        );
        assert_eq!(fs::read_to_string(&path).unwrap().lines().count(), 2);
    }

    #[test]
    fn a_missing_file_reads_as_empty() {
        let folder = tempfile::tempdir().unwrap();
        let (values, recovery) = read(&folder.path().join("none.jsonl")).unwrap();
        assert_eq!(values.len(), 0);
        assert_eq!(recovery, Recovery::default());
    }

    #[test]
    fn a_torn_last_line_is_skipped_by_a_reader_and_cut_off_by_a_writer() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("journal.jsonl");
        append_all(&path, &[json!({"seq": 1}), json!({"seq": 2})]);
        let intact = fs::read(&path).unwrap();
        let torn = b"{\"seq\": 3, \"state\": \"EXEC";
        fs::write(&path, [intact.as_slice(), torn].concat()).unwrap();

        // A reader skips it and leaves the file alone.
        let (values, recovery) = read(&path).unwrap();
        assert_eq!(values.len(), 2);
        assert_eq!(recovery.dropped_bytes, torn.len() as u64);
        assert_eq!(fs::read(&path).unwrap().len(), intact.len() + torn.len());

        // A writer cuts it off, and the next record lands on its own line.
        let (mut file, values, recovery) = JsonlFile::open(&path).unwrap();
        assert_eq!(values.len(), 2);
        assert_eq!(
            recovery,
            Recovery {
                records: 2,
                dropped_bytes: torn.len() as u64
            }
        );
        assert_eq!(fs::read(&path).unwrap(), intact);
        file.append(&json!({"seq": 3})).unwrap();
        let (values, recovery) = read(&path).unwrap();
        assert_eq!(
            values,
            [json!({"seq": 1}), json!({"seq": 2}), json!({"seq": 3})]
        );
        assert_eq!(recovery.dropped_bytes, 0);
    }

    #[test]
    fn a_complete_looking_last_line_without_its_newline_is_also_torn() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("undo.jsonl");
        fs::write(&path, b"{\"seq\":1}\n{\"seq\":2}").unwrap();
        let (_, values, recovery) = JsonlFile::open(&path).unwrap();
        assert_eq!(values, [json!({"seq": 1})]);
        assert_eq!(recovery.dropped_bytes, 9);
    }

    #[test]
    fn an_invalid_last_line_that_ends_with_a_newline_is_torn_too() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("undo.jsonl");
        fs::write(&path, b"{\"seq\":1}\n\0\0\0\0\n").unwrap();
        let (values, recovery) = read(&path).unwrap();
        assert_eq!(values.len(), 1);
        assert_eq!(recovery.dropped_bytes, 5);
    }

    #[test]
    fn an_invalid_line_in_the_middle_is_corruption_with_its_line_number() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("journal.jsonl");
        fs::write(&path, b"{\"seq\":1}\nnot json\n{\"seq\":3}\n").unwrap();
        for result in [read(&path).map(|_| ()), JsonlFile::open(&path).map(|_| ())] {
            match result {
                Err(StateError::Corrupt { line, .. }) => assert_eq!(line, Some(2)),
                other => panic!("expected corruption, got {other:?}"),
            }
        }
        // Nothing was cut off.
        assert_eq!(fs::read(&path).unwrap().len(), 29);
    }
}
