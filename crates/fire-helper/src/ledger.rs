// SPDX-License-Identifier: Apache-2.0
//! The helper's ledger and its floor: the two files under the system root's `helper/` folder
//! that only the helper writes (spec F04, D-F04-74 and D-F04-76; spec F01, D-F01-32).
//!
//! The ledger is one JSON line per event, each flushed to the disk before the next thing
//! happens. A last line a crash left unfinished is cut off when the file is next opened to be
//! written, and left out when it is read: it can only be a write that was interrupted.

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use fire_types::Channel;
use fire_types::helper::{HelperOp, LedgerEvent, LedgerLine};
use fire_types::recipe::Package;
use fire_types::undo::BeforeState;
use fire_types::{ActionCode, RunId, SafetyClass, StepRef, Timestamp};

/// The ledger's file name inside the helper's folder.
pub const LEDGER: &str = "ledger.jsonl";

/// The floor's file name inside the helper's folder.
pub const FLOOR: &str = "trust.json";

/// What one line says, before the ledger numbers and dates it.
#[derive(Debug, Clone, PartialEq)]
pub struct Entry {
    /// The account that asked.
    pub user: String,
    /// The state root the request named.
    pub root: String,
    /// The run.
    pub run_id: RunId,
    /// The action's `step` line.
    pub journal_seq: u64,
    /// What was asked.
    pub op: HelperOp,
    /// What happened.
    pub line: LedgerEvent,
    /// The step.
    pub step: StepRef,
    /// The class the helper computed. `None`: it refused before it knew.
    pub class: Option<SafetyClass>,
    /// What the helper read before the effect.
    pub before: Option<BeforeState>,
    /// What an install added.
    pub appeared: Vec<Package>,
    /// Why it was refused or failed.
    pub code: Option<ActionCode>,
    /// In a sentence.
    pub detail: Option<String>,
}

/// The helper's folder: its ledger and its floor.
#[derive(Debug, Clone)]
pub struct Ledger {
    dir: PathBuf,
}

impl Ledger {
    /// The ledger in `dir`: the system root's `helper/` folder, or a test's own folder.
    pub fn at(dir: impl Into<PathBuf>) -> Self {
        Self { dir: dir.into() }
    }

    /// The folder.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Every whole line, in order. A file that is not there is an empty ledger.
    pub fn lines(&self) -> std::io::Result<Vec<LedgerLine>> {
        let text = match fs::read_to_string(self.dir.join(LEDGER)) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => return Err(error),
        };
        let mut lines = Vec::new();
        let mut rest = text.as_str();
        while let Some((line, after)) = rest.split_once('\n') {
            rest = after;
            if line.trim().is_empty() {
                continue;
            }
            let read: LedgerLine = serde_json::from_str(line).map_err(|error| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string())
            })?;
            lines.push(read);
        }
        // What follows the last line end is a line a crash cut short, and is not read.
        Ok(lines)
    }

    /// Every line about one effect, in order.
    pub fn about(&self, run_id: &RunId, journal_seq: u64) -> std::io::Result<Vec<LedgerLine>> {
        Ok(self
            .lines()?
            .into_iter()
            .filter(|line| &line.run_id == run_id && line.journal_seq == journal_seq)
            .collect())
    }

    /// Every effect the ledger says may still be on the machine, oldest first (spec F17,
    /// D-F17-18): for each key (state root, run, action) whose effect began — an `intent` line
    /// of an `apply` — the last line about applying or undoing it that is not a refusal, when
    /// that line is not `undone`. `intent`, `done`, `failed` and `undo_failed` all mean an
    /// effect may be there. A key whose effect never began (refusals, or an inverse asked of
    /// it alone) is not open, and a restart changes nothing the helper could undo.
    pub fn open(&self) -> std::io::Result<Vec<LedgerLine>> {
        let mut began: Vec<(String, String, u64)> = Vec::new();
        let mut last: BTreeMap<(String, String, u64), LedgerLine> = BTreeMap::new();
        for line in self.lines()? {
            if line.op == HelperOp::Restart || line.line == LedgerEvent::Refused {
                continue;
            }
            let key = (line.root.clone(), line.run_id.to_string(), line.journal_seq);
            if line.op == HelperOp::Apply && line.line == LedgerEvent::Intent {
                began.push(key.clone());
            }
            last.insert(key, line);
        }
        let mut open: Vec<LedgerLine> = last
            .into_iter()
            .filter(|(key, line)| began.contains(key) && line.line != LedgerEvent::Undone)
            .map(|(_, line)| line)
            .collect();
        open.sort_by_key(|line| line.seq);
        Ok(open)
    }

    /// Appends one line, numbered after the last whole one, and flushes it to the disk before
    /// it returns. A last line a crash left unfinished is cut off first.
    pub fn append(&self, entry: Entry) -> std::io::Result<LedgerLine> {
        fs::create_dir_all(&self.dir)?;
        let path = self.dir.join(LEDGER);
        let text = match fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(error) => return Err(error),
        };
        let whole = text.rfind('\n').map_or(0, |at| at + 1);
        if whole < text.len() {
            let file = fs::OpenOptions::new().write(true).open(&path)?;
            file.set_len(whole as u64)?;
            file.sync_all()?;
        }
        let seq = self.lines()?.last().map_or(1, |last| last.seq + 1);
        let line = LedgerLine {
            seq,
            at: Timestamp::now(),
            user: entry.user,
            root: entry.root,
            run_id: entry.run_id,
            journal_seq: entry.journal_seq,
            op: entry.op,
            line: entry.line,
            step: entry.step,
            class: entry.class,
            before: entry.before,
            appeared: entry.appeared,
            code: entry.code,
            detail: entry.detail,
        };
        let mut bytes =
            serde_json::to_vec(&line).map_err(|error| std::io::Error::other(error.to_string()))?;
        bytes.push(b'\n');
        let mut file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(line)
    }

    /// The newest release the helper has verified on a channel, if any.
    pub fn floor(&self, channel: Channel) -> std::io::Result<Option<u64>> {
        Ok(self.floors()?.get(&word(channel)).copied())
    }

    /// The newest release the helper has verified on each channel, by the channel's word.
    fn floors(&self) -> std::io::Result<BTreeMap<String, u64>> {
        match fs::read(self.dir.join(FLOOR)) {
            Ok(bytes) => serde_json::from_slice(&bytes).map_err(|error| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, error.to_string())
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(BTreeMap::new()),
            Err(error) => Err(error),
        }
    }

    /// Raises a channel's floor to `release`; a lower release never lowers it. The file is
    /// replaced whole: written beside itself, flushed, renamed over.
    pub fn raise(&self, channel: Channel, release: u64) -> std::io::Result<()> {
        let mut floors = self.floors()?;
        let floor = floors.entry(word(channel)).or_insert(release);
        *floor = (*floor).max(release);
        fs::create_dir_all(&self.dir)?;
        let bytes = serde_json::to_vec_pretty(&floors)
            .map_err(|error| std::io::Error::other(error.to_string()))?;
        let temporary = self
            .dir
            .join(format!(".{FLOOR}.{}.tmp", std::process::id()));
        {
            let mut file = fs::File::create(&temporary)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
        }
        fs::rename(&temporary, self.dir.join(FLOOR))
    }
}

/// A channel as its files spell it.
fn word(channel: Channel) -> String {
    serde_json::to_value(channel)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}
