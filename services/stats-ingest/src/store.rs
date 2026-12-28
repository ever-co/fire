// SPDX-License-Identifier: Apache-2.0
//! The ingest's volume (spec F18, D-F18-17 step 6, D-F18-18 step 6, D-F18-19).
//!
//! | Path | Holds | Kept |
//! |---|---|---|
//! | `incoming/<yyyy-mm-dd>.jsonl` | the completed rows of a UTC day, in the order received | 30 days after its pull request was merged or closed |
//! | `rejected/<yyyy-mm-dd>.jsonl` | rows the daily job moved out as outliers, with the code | 30 days |
//! | `published/<yyyy-mm-dd>.json` | that the day was published, its pull request, when it closed | as long as the volume |
//!
//! Nothing else is kept: no address, no header, no time beyond the day.

use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use fire_types::kb::bench::ResultRow;
use serde::{Deserialize, Serialize};

/// How long a day's files are kept after its pull request closed, and rejected rows at all.
pub const KEPT_DAYS: i64 = 30;

/// What is known of one published day.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Published {
    /// The day.
    pub day: String,
    /// Rows published.
    pub rows: u64,
    /// Rows moved out as outliers.
    pub rejected: u64,
    /// The pull request's address, once one was opened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull_request: Option<String>,
    /// The day it was merged or closed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub closed_on: Option<String>,
}

/// One row moved out by the daily job, and why.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RejectedRow {
    /// Why: `OUTLIER`.
    pub code: String,
    /// The row.
    pub row: ResultRow,
}

/// The ingest's volume.
#[derive(Debug)]
pub struct IngestStore {
    root: PathBuf,
    /// The ids of every row kept, so the same row twice is one row.
    known: Mutex<HashSet<String>>,
}

impl IngestStore {
    /// Opens the volume at `root`, making its folders, and reads the ids of the rows it keeps.
    pub fn open(root: impl Into<PathBuf>) -> io::Result<Self> {
        let root = root.into();
        for folder in ["incoming", "rejected", "published"] {
            fs::create_dir_all(root.join(folder))?;
        }
        let store = Self {
            root,
            known: Mutex::new(HashSet::new()),
        };
        let mut known = HashSet::new();
        for day in store.days("incoming")? {
            for row in store.incoming(&day)? {
                known.insert(row.row_id);
            }
        }
        *store
            .known
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = known;
        Ok(store)
    }

    /// The volume's folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Keeps each of `rows` under `day` unless it is kept already. Returns, per row, whether it
    /// was a duplicate. Every line is flushed to the disk before this returns.
    pub fn keep(&self, day: &str, rows: &[ResultRow]) -> io::Result<Vec<bool>> {
        let mut known = self
            .known
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let path = self.root.join("incoming").join(format!("{day}.jsonl"));
        let mut file = OpenOptions::new().create(true).append(true).open(&path)?;
        let mut duplicates = Vec::with_capacity(rows.len());
        for row in rows {
            if known.contains(&row.row_id) {
                duplicates.push(true);
                continue;
            }
            let mut line = serde_json::to_vec(row).map_err(io::Error::other)?;
            line.push(b'\n');
            file.write_all(&line)?;
            known.insert(row.row_id.clone());
            duplicates.push(false);
        }
        file.sync_all()?;
        Ok(duplicates)
    }

    /// Whether a row of `row_id` is kept.
    pub fn knows(&self, row_id: &str) -> bool {
        self.known
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains(row_id)
    }

    /// The rows kept under `day`, in the order received; a torn last line is left out.
    pub fn incoming(&self, day: &str) -> io::Result<Vec<ResultRow>> {
        read_lines(&self.root.join("incoming").join(format!("{day}.jsonl")))
    }

    /// Writes the rows the daily job moved out of `day`.
    pub fn write_rejected(&self, day: &str, rows: &[RejectedRow]) -> io::Result<()> {
        let mut text = String::new();
        for row in rows {
            text.push_str(&serde_json::to_string(row).map_err(io::Error::other)?);
            text.push('\n');
        }
        fs::write(
            self.root.join("rejected").join(format!("{day}.jsonl")),
            text,
        )
    }

    /// What is known of `day`'s publication. `None`: it was not published.
    pub fn published(&self, day: &str) -> io::Result<Option<Published>> {
        match fs::read(self.published_path(day)) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map(Some)
                .map_err(io::Error::other),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    /// Records what is known of a day's publication.
    pub fn record_published(&self, published: &Published) -> io::Result<()> {
        let mut text = serde_json::to_string_pretty(published).map_err(io::Error::other)?;
        text.push('\n');
        fs::write(self.published_path(&published.day), text)
    }

    /// Deletes what D-F18-19 no longer keeps on `today` (`yyyy-mm-dd`), and names it.
    pub fn prune(&self, today: &str) -> io::Result<Vec<String>> {
        let mut removed = Vec::new();
        let today_n = day_number(today);
        for day in self.days("incoming")? {
            let closed = self
                .published(&day)?
                .and_then(|published| published.closed_on);
            if let (Some(closed), Some(today)) = (closed.as_deref().and_then(day_number), today_n)
                && today - closed >= KEPT_DAYS
            {
                fs::remove_file(self.root.join("incoming").join(format!("{day}.jsonl")))?;
                removed.push(format!("incoming/{day}.jsonl"));
            }
        }
        for day in self.days("rejected")? {
            if let (Some(of), Some(today)) = (day_number(&day), today_n)
                && today - of >= KEPT_DAYS
            {
                fs::remove_file(self.root.join("rejected").join(format!("{day}.jsonl")))?;
                removed.push(format!("rejected/{day}.jsonl"));
            }
        }
        Ok(removed)
    }

    /// The days that have a file in `folder`, oldest first.
    pub fn days(&self, folder: &str) -> io::Result<Vec<String>> {
        let mut days = Vec::new();
        for entry in fs::read_dir(self.root.join(folder))? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if let Some(day) = name.strip_suffix(".jsonl")
                && day_number(day).is_some()
            {
                days.push(day.to_owned());
            }
        }
        days.sort();
        Ok(days)
    }

    fn published_path(&self, day: &str) -> PathBuf {
        self.root.join("published").join(format!("{day}.json"))
    }
}

/// Every whole line of a JSON-lines file; a torn last line is left out, a missing file is empty.
pub fn read_lines<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<Vec<T>> {
    let text = match fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut out = Vec::new();
    let whole = text.ends_with('\n');
    let lines: Vec<&str> = text.lines().collect();
    for (index, line) in lines.iter().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        match serde_json::from_str(line) {
            Ok(value) => out.push(value),
            // A last line without its end is one a write did not finish.
            Err(_) if index + 1 == lines.len() && !whole => {}
            Err(error) => return Err(io::Error::other(error)),
        }
    }
    Ok(out)
}

/// Days since the epoch of `yyyy-mm-dd`. `None`: not a day.
pub fn day_number(day: &str) -> Option<i64> {
    let at: fire_types::Timestamp = format!("{day}T00:00:00.000Z").parse().ok()?;
    i64::try_from(at.unix_millis() / 86_400_000).ok()
}

/// `yyyy-mm-dd` of `days` since the epoch.
pub fn day_name(days: i64) -> Option<String> {
    let at = fire_types::Timestamp::from_unix_millis(days.checked_mul(86_400_000)?)?;
    Some(at.to_string().chars().take(10).collect())
}
