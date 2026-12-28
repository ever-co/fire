// SPDX-License-Identifier: Apache-2.0
//! `GET /fire/v1/runs` and what is under it: a run's files, **as they are stored**
//! (spec F12, D-F12-22 and D-F12-26).
//!
//! A run is four files in its own folder — `run.json`, `plan.json`, `review.json` and
//! `journal.jsonl` — written by the run state machine (F09) through F01's run store. This module
//! serves them, and the rule it exists for is that it serves **the text that was written**:
//!
//! > A stored document is never parsed and printed again on its way out.
//!
//! A number written as text and read back through a parser can come out different in its last
//! digit, and a number that differs between the file and the wire means the browser and the
//! command show two plans. So every answer here is the file's own bytes with the layout between
//! its tokens removed ([`without_layout`]) and nothing else touched: a string and a number leave
//! character for character as they were stored. A document is still checked before it is sent —
//! as a copy, parsed into the type that owns it — so that a file that is not what it should be
//! is a refusal and not an answer; what is sent is the original.
//!
//! The two answers that hold several stored documents — the list of runs and the tail of a
//! journal — are put together as text around those documents, for the same reason.
//!
//! Reading needs no lock (D-F01-15), so a plan can be written in one terminal while this server
//! reads it in another. This module defines no run.

use std::path::PathBuf;

use fire_state::{RunStore, StateDir, StateError};
use fire_types::{JournalRecord, Plan, RunId, RunRecord};
use schemars::JsonSchema;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::route::{RunReader, Stored, StoredReader};
use crate::view::ReadView;

/// How many journal records one answer holds at most: the newest ones.
pub const JOURNAL_TAIL: usize = 500;

/// The run's record, as F01 names it.
const RUN_FILE: &str = "run.json";
/// The run's current plan, as F01 names it.
const PLAN_FILE: &str = "plan.json";
/// The run's journal, as F01 names it.
const JOURNAL_FILE: &str = "journal.jsonl";
/// The run's review, as F09 names it.
const REVIEW_FILE: &str = fire_agent::files::REVIEW_FILE;

/// What `GET /fire/v1/runs` holds: every run of the state root, oldest first, each exactly as
/// its `run.json` holds it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunList {
    /// The runs.
    pub runs: Vec<RunRecord>,
}

/// What `GET /fire/v1/runs/{run_id}/journal` holds.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct RunJournal {
    /// The newest records, oldest of them first, each exactly as its line holds it. At most
    /// [`JOURNAL_TAIL`]; the first one's `seq` says where the tail begins.
    pub records: Vec<JournalRecord>,
    /// How many records the journal holds.
    pub total: u64,
}

/// A JSON text with the layout between its tokens removed, and nothing else touched.
///
/// Spaces, tabs and line breaks outside a string are dropped. Everything else — every character
/// of every string, every digit of every number — is copied as it is. This is what "the same
/// document on one line" means, and it is all this server ever does to a stored document.
pub fn without_layout(stored: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(stored.len());
    let (mut in_string, mut escaped) = (false, false);
    for &byte in stored {
        if in_string {
            out.push(byte);
            if escaped {
                escaped = false;
            } else if byte == b'\\' {
                escaped = true;
            } else if byte == b'"' {
                in_string = false;
            }
        } else if byte == b'"' {
            in_string = true;
            out.push(byte);
        } else if !matches!(byte, b' ' | b'\t' | b'\n' | b'\r') {
            out.push(byte);
        }
    }
    out
}

/// A run that is not there, or a file of it that is not there yet, is "no such path".
fn missing_is_not_found(error: StateError) -> ApiError {
    match error {
        StateError::NotFound { .. } => ApiError::not_found(),
        other => other.into(),
    }
}

/// Where one file of one run is. The run must exist; nothing but a typed run id and a name
/// this module chose is ever joined to the state root's path.
fn file_of(view: &ReadView, run_id: RunId, name: &str) -> Result<PathBuf, ApiError> {
    let dir = StateDir::new(view.root());
    let handle = RunStore::new(&dir)
        .open(run_id)
        .map_err(missing_is_not_found)?;
    Ok(dir.path(&handle.rel().join(name)?))
}

/// The bytes of one file of one run, checked as `T` and sent as they are.
///
/// The check parses a copy. A file that does not read as the type that owns it is corrupt, and
/// is refused as F01 refuses a corrupt file; a file that reads is sent without having been
/// through that type.
fn stored<T: DeserializeOwned>(
    view: &ReadView,
    run_id: RunId,
    name: &str,
) -> Result<Stored, ApiError> {
    let path = file_of(view, run_id, name)?;
    let bytes = match std::fs::read(&path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Err(ApiError::not_found());
        }
        Err(error) => return Err(StateError::io("read", &path, error).into()),
    };
    if let Err(error) = serde_json::from_slice::<T>(&bytes) {
        return Err(StateError::Corrupt {
            path,
            line: None,
            reason: error.to_string(),
        }
        .into());
    }
    Ok(Stored::new(without_layout(&bytes)))
}

/// One run's record: `run.json`, as stored.
pub fn run(view: &ReadView, run_id: RunId) -> Result<Stored, ApiError> {
    stored::<RunRecord>(view, run_id, RUN_FILE)
}

/// One run's current plan: `plan.json`, as stored. "No such path" until the run has one.
pub fn plan(view: &ReadView, run_id: RunId) -> Result<Stored, ApiError> {
    stored::<Plan>(view, run_id, PLAN_FILE)
}

/// One run's review: `review.json`, as stored — the document `fire plan --json` printed.
/// "No such path" until the run has written one.
pub fn review(view: &ReadView, run_id: RunId) -> Result<Stored, ApiError> {
    stored::<fire_agent::Review>(view, run_id, REVIEW_FILE)
}

/// One run's tuning: `tuning.json`, as stored (spec F12, D-F12-51). "No such path" until the
/// run has tuned.
pub fn tuning(view: &ReadView, run_id: RunId) -> Result<Stored, ApiError> {
    stored::<fire_types::tuning::Tuning>(view, run_id, fire_state::layout::files::TUNING)
}

/// What the benchmark measured in one run: every record of `bench/results.jsonl` whose run is
/// this one, in the order written, each as its line holds it (spec F12, D-F12-51). The run must
/// exist; a run that has measured nothing has no records.
///
/// A last line that does not read is a write caught in the middle and is left out, as the
/// record file's own reader leaves it out. A line that does not read anywhere else is
/// corruption.
pub fn bench(view: &ReadView, run_id: RunId) -> Result<Stored, ApiError> {
    // The run is named in the path: one that does not exist is "no such path".
    let _ = file_of(view, run_id, RUN_FILE)?;
    let path = view.root().join(fire_state::layout::files::BENCH_RESULTS);
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(StateError::io("read", &path, error).into()),
    };
    let lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let mut body = b"{\"records\":[".to_vec();
    let mut first = true;
    for (index, line) in lines.iter().enumerate() {
        let record = match serde_json::from_str::<fire_types::bench::BenchRecord>(line) {
            Ok(record) => record,
            Err(_) if index + 1 == lines.len() => break,
            Err(error) => {
                return Err(StateError::Corrupt {
                    path,
                    line: u64::try_from(index + 1).ok(),
                    reason: error.to_string(),
                }
                .into());
            }
        };
        if record.run_id != Some(run_id) {
            continue;
        }
        if !first {
            body.push(b',');
        }
        first = false;
        body.extend_from_slice(&without_layout(line.as_bytes()));
    }
    body.extend_from_slice(b"]}");
    Ok(Stored::new(body))
}

/// The reader behind `GET /fire/v1/runs/{run_id}/tuning`.
pub(crate) struct TuningReader;

impl RunReader for TuningReader {
    type Describes = fire_types::tuning::Tuning;

    fn read(&self, view: &ReadView, run_id: RunId) -> Result<Stored, ApiError> {
        tuning(view, run_id)
    }
}

/// The document of `GET /fire/v1/runs/{run_id}/bench`, as the OpenAPI document describes it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize, schemars::JsonSchema)]
pub struct RunBench {
    /// Every record the benchmark wrote in this run, in the order written.
    pub records: Vec<fire_types::bench::BenchRecord>,
}

/// The reader behind `GET /fire/v1/runs/{run_id}/bench`.
pub(crate) struct BenchReader;

impl RunReader for BenchReader {
    type Describes = RunBench;

    fn read(&self, view: &ReadView, run_id: RunId) -> Result<Stored, ApiError> {
        bench(view, run_id)
    }
}

/// Every run of the state root, oldest first, each as its `run.json` holds it.
pub fn runs(view: &ReadView) -> Result<Stored, ApiError> {
    let dir = StateDir::new(view.root());
    let mut body = b"{\"runs\":[".to_vec();
    let mut first = true;
    for run_id in RunStore::new(&dir).list()? {
        // A folder that appeared a moment ago may not have its record yet: it is not a run
        // until it does.
        let record = match run(view, run_id) {
            Ok(record) => record,
            Err(error) if error.class() == crate::ErrorClass::NotFound => continue,
            Err(error) => return Err(error),
        };
        if !first {
            body.push(b',');
        }
        first = false;
        body.extend_from_slice(record.bytes());
    }
    body.extend_from_slice(b"]}");
    Ok(Stored::new(body))
}

/// The tail of one run's journal, each record as its line holds it.
///
/// A last line that does not read is a write this reader caught in the middle, and is left out,
/// as F01's own reader leaves it out. A line that does not read anywhere else is corruption.
pub fn journal(view: &ReadView, run_id: RunId) -> Result<Stored, ApiError> {
    let path = file_of(view, run_id, JOURNAL_FILE)?;
    let text = match std::fs::read_to_string(&path) {
        Ok(text) => text,
        // A run that has not appended yet has an empty journal, not a missing one.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(error) => return Err(StateError::io("read", &path, error).into()),
    };
    let mut lines: Vec<&str> = text
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .collect();
    let unreadable = lines.iter().enumerate().find_map(|(index, line)| {
        serde_json::from_str::<JournalRecord>(line)
            .err()
            .map(|error| (index, error.to_string()))
    });
    if let Some((index, reason)) = unreadable {
        if index + 1 != lines.len() {
            return Err(StateError::Corrupt {
                path,
                line: u64::try_from(index + 1).ok(),
                reason,
            }
            .into());
        }
        lines.pop();
    }

    let total = lines.len();
    let tail = &lines[total.saturating_sub(JOURNAL_TAIL)..];
    let mut body = b"{\"records\":[".to_vec();
    for (index, line) in tail.iter().enumerate() {
        if index > 0 {
            body.push(b',');
        }
        body.extend_from_slice(&without_layout(line.as_bytes()));
    }
    body.extend_from_slice(format!("],\"total\":{total}}}").as_bytes());
    Ok(Stored::new(body))
}

/// The reader behind `GET /fire/v1/runs`.
pub(crate) struct RunsReader;

impl StoredReader for RunsReader {
    type Describes = RunList;

    fn read(&self, view: &ReadView) -> Result<Stored, ApiError> {
        runs(view)
    }
}

/// The reader behind `GET /fire/v1/runs/{run_id}`.
pub(crate) struct OneRunReader;

impl RunReader for OneRunReader {
    type Describes = RunRecord;

    fn read(&self, view: &ReadView, run_id: RunId) -> Result<Stored, ApiError> {
        run(view, run_id)
    }
}

/// The reader behind `GET /fire/v1/runs/{run_id}/plan`.
pub(crate) struct PlanReader;

impl RunReader for PlanReader {
    type Describes = Plan;

    fn read(&self, view: &ReadView, run_id: RunId) -> Result<Stored, ApiError> {
        plan(view, run_id)
    }
}

/// The reader behind `GET /fire/v1/runs/{run_id}/review`.
pub(crate) struct ReviewReader;

impl RunReader for ReviewReader {
    /// The run machine's own type. It describes the document; what is sent is the file.
    type Describes = fire_agent::Review;

    fn read(&self, view: &ReadView, run_id: RunId) -> Result<Stored, ApiError> {
        review(view, run_id)
    }
}

/// The reader behind `GET /fire/v1/runs/{run_id}/journal`.
pub(crate) struct JournalReader;

impl RunReader for JournalReader {
    type Describes = RunJournal;

    fn read(&self, view: &ReadView, run_id: RunId) -> Result<Stored, ApiError> {
        journal(view, run_id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(bytes: &[u8]) -> &str {
        std::str::from_utf8(bytes).unwrap()
    }

    #[test]
    fn layout_goes_and_every_character_of_a_string_and_a_number_stays() {
        let stored = "{\n  \"a\": 1e2,\r\n\t\"b\" : [ 0.10 , 1.50, 12345678901234567890 ],\n  \
                      \"c\": 0.1234567890123456789\n}\n";
        assert_eq!(
            text(&without_layout(stored.as_bytes())),
            "{\"a\":1e2,\"b\":[0.10,1.50,12345678901234567890],\"c\":0.1234567890123456789}"
        );
    }

    #[test]
    fn nothing_inside_a_string_is_layout() {
        let stored =
            r#"{ "a b" : " two  spaces\tand a tab ", "q" : "a \" quote, a \\", "u": "é \n" }"#;
        assert_eq!(
            text(&without_layout(stored.as_bytes())),
            r#"{"a b":" two  spaces\tand a tab ","q":"a \" quote, a \\","u":"é \n"}"#
        );
        // A string that ends in an escaped backslash ends there, and layout after it goes.
        assert_eq!(text(&without_layout(br#"[ "\\" , 1 ]"#)), r#"["\\",1]"#);
    }

    #[test]
    fn a_text_that_is_already_on_one_line_is_unchanged() {
        let line = r#"{"seq":1,"at":"2026-11-13T10:04:11.250Z","n":1.0}"#;
        assert_eq!(text(&without_layout(line.as_bytes())), line);
    }

    #[test]
    fn a_parser_would_have_changed_what_this_keeps() {
        // The reason the function exists: the default parser and printer do not give back the
        // text they were given.
        let stored = r#"{"score":1e2,"share":0.10}"#;
        let parsed: serde_json::Value = serde_json::from_str(stored).unwrap();
        assert_ne!(parsed.to_string(), stored);
        assert_eq!(text(&without_layout(stored.as_bytes())), stored);
    }
}
