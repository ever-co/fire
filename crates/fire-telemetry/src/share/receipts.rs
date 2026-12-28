// SPDX-License-Identifier: Apache-2.0
//! The receipts of every exchange with the ingest, and the sender's own state (spec F18,
//! D-F18-14, D-F18-27).
//!
//! `telemetry/shared/receipts.jsonl` is the person's copy of every byte sent: one [`Receipt`]
//! per exchange, kept until the person deletes them. `telemetry/shared/state.json` is the
//! sender's memory — its back-off and the records exchanged for good — kept apart, so that
//! clearing the receipts never sends a row twice.

use fire_state::{RecordFile, RelPath, Scrub, StateDir, StateError, StateLock, layout};
use fire_types::Timestamp;
use fire_types::telemetry::{Receipt, SharedState};

use crate::day;

use super::eligible::TOO_OLD_DAYS;

/// The folder of the receipts and the sender's state.
const SHARED: &str = "telemetry/shared";

fn receipts_path() -> Result<RelPath, StateError> {
    RelPath::new(layout::files::SHARE_RECEIPTS)
}

fn state_path() -> Result<RelPath, StateError> {
    RelPath::new(layout::files::SHARE_STATE)
}

/// Every receipt, newest first, at most `limit`.
pub fn receipts(dir: &StateDir, limit: usize) -> Result<Vec<Receipt>, StateError> {
    let (mut all, _) = RecordFile::new(dir, receipts_path()?).read::<Receipt>()?;
    all.reverse();
    all.truncate(limit);
    Ok(all)
}

/// Adds one receipt.
pub fn keep(dir: &StateDir, lock: &StateLock, receipt: &Receipt) -> Result<(), StateError> {
    RecordFile::new(dir, receipts_path()?).append(lock, receipt)
}

/// Deletes every receipt (`fire share receipts --clear`). The sender's state is kept.
pub fn clear(dir: &StateDir, lock: &StateLock) -> Result<(), StateError> {
    dir.remove_file(lock, &receipts_path()?)
}

/// The sender's state; the default when none was written.
pub fn state(dir: &StateDir) -> Result<SharedState, StateError> {
    Ok(dir.read_json(&state_path()?)?.unwrap_or_default())
}

/// Replaces the sender's state, after pruning what `TOO_OLD` would refuse anyway.
pub fn save(
    dir: &StateDir,
    lock: &StateLock,
    state: &SharedState,
    now: Timestamp,
) -> Result<(), StateError> {
    let mut kept = state.clone();
    let oldest = now.unix_millis() - (TOO_OLD_DAYS + 1) * day::DAY_MS;
    kept.exchanged
        .retain(|done| done.recorded_at.unix_millis() >= oldest);
    dir.ensure_dir(lock, &RelPath::new(SHARED)?)?;
    dir.write_json(lock, &state_path()?, &kept, Scrub::Secrets)
}
