// SPDX-License-Identifier: Apache-2.0
//! `update/` under the state root (spec F17, D-F17-45), written through `fire-state` by the
//! holder of the lock.

use std::collections::BTreeSet;

use fire_state::{RecordFile, RelPath, Scrub, StateDir, StateLock};
use fire_types::{
    AvailableRelease, Channel, CheckRecord, TrustFloors, UpdateHistoryLine, UpdateOutcome,
    WatchState,
};

use crate::error::Result;

/// The folder.
pub const UPDATE: &str = "update";
/// The floors.
pub const TRUST: &str = "update/trust.json";
/// The newest release verified.
pub const AVAILABLE: &str = "update/available.json";
/// When the last check ended, and why it failed.
pub const CHECK: &str = "update/check.json";
/// One line per attempt.
pub const HISTORY: &str = "update/history.jsonl";
/// The watchdog's state during a probation.
pub const WATCH: &str = "update/watch.json";
/// The install manifest of a bundle whose folder may not be written.
pub const INSTALL: &str = "update/install.json";
/// Downloaded files, per sequence.
pub const STAGED: &str = "update/staged";
/// The programs replaced last.
pub const PREVIOUS: &str = "update/previous";

fn rel(path: &str) -> Result<RelPath> {
    Ok(RelPath::new(path)?)
}

/// The floors; none when the file is not there.
pub fn floors(dir: &StateDir) -> Result<TrustFloors> {
    Ok(dir.read_json(&rel(TRUST)?)?.unwrap_or_default())
}

/// Raises a channel's floor to `sequence` when it is higher; whether it rose.
pub fn raise_floor(
    dir: &StateDir,
    lock: &StateLock,
    channel: Channel,
    sequence: u64,
) -> Result<bool> {
    let mut floors = floors(dir)?;
    if floors.floor(channel) >= sequence {
        return Ok(false);
    }
    floors.schema_version = fire_types::SCHEMA_VERSION;
    floors.floors.insert(channel, sequence);
    dir.ensure_dir(lock, &rel(UPDATE)?)?;
    dir.write_json(lock, &rel(TRUST)?, &floors, Scrub::Secrets)?;
    Ok(true)
}

/// The newest release verified, when there is one.
pub fn available(dir: &StateDir) -> Result<Option<AvailableRelease>> {
    Ok(dir.read_json(&rel(AVAILABLE)?)?)
}

/// Replaces `available.json`, or removes it with `None`.
pub fn set_available(
    dir: &StateDir,
    lock: &StateLock,
    available: Option<&AvailableRelease>,
) -> Result<()> {
    dir.ensure_dir(lock, &rel(UPDATE)?)?;
    if let Some(available) = available {
        dir.write_json(lock, &rel(AVAILABLE)?, available, Scrub::Secrets)?;
    } else {
        let path = dir.path(&rel(AVAILABLE)?);
        if path.exists() {
            std::fs::remove_file(&path)
                .map_err(|error| fire_state::StateError::io("remove", &path, error))?;
        }
    }
    Ok(())
}

/// When the last check ended, and why it failed.
pub fn last_check(dir: &StateDir) -> Result<Option<CheckRecord>> {
    Ok(dir.read_json(&rel(CHECK)?)?)
}

/// Records the end of a check.
pub fn set_last_check(dir: &StateDir, lock: &StateLock, record: &CheckRecord) -> Result<()> {
    dir.ensure_dir(lock, &rel(UPDATE)?)?;
    dir.write_json(lock, &rel(CHECK)?, record, Scrub::SecretsAndIdentity)?;
    Ok(())
}

/// Every attempt, oldest first.
pub fn history(dir: &StateDir) -> Result<Vec<UpdateHistoryLine>> {
    Ok(RecordFile::new(dir, rel(HISTORY)?).read()?.0)
}

/// Appends one attempt, and notes it as an `update` event of local telemetry (spec F18,
/// D-F18-5: `outcome`, `from`, `to`, `reason`). A telemetry write that fails changes nothing of
/// the update.
pub fn append_history(dir: &StateDir, lock: &StateLock, line: &UpdateHistoryLine) -> Result<()> {
    RecordFile::new(dir, rel(HISTORY)?).append(lock, line)?;
    let mut data = fire_types::Object::new();
    data.insert(
        "outcome".to_owned(),
        serde_json::to_value(line.outcome).unwrap_or_default(),
    );
    data.insert("from".to_owned(), line.from.clone().into());
    data.insert("to".to_owned(), line.to.clone().into());
    if let Some(reason) = &line.reason {
        data.insert("reason".to_owned(), reason.clone().into());
    }
    let _ = fire_telemetry::events::note(
        dir,
        lock,
        fire_types::telemetry::TelemetryEventKind::Update,
        data,
    );
    Ok(())
}

/// The sequences refused for good on a channel: refused, failed at preflight or rolled back
/// (D-F17-37, D-F17-41). Never applied automatically again.
pub fn refused(history: &[UpdateHistoryLine]) -> BTreeSet<(Channel, u64)> {
    history
        .iter()
        .filter(|line| {
            matches!(
                line.outcome,
                UpdateOutcome::Refused
                    | UpdateOutcome::PreflightFailed
                    | UpdateOutcome::RolledBack
                    | UpdateOutcome::RollbackFailed
            )
        })
        .map(|line| (line.channel, line.sequence))
        .collect()
}

/// The watchdog's state, during a probation.
pub fn watch(dir: &StateDir) -> Result<Option<WatchState>> {
    Ok(dir.read_json(&rel(WATCH)?)?)
}

/// Writes or removes the watchdog's state.
pub fn set_watch(dir: &StateDir, lock: &StateLock, watch: Option<&WatchState>) -> Result<()> {
    dir.ensure_dir(lock, &rel(UPDATE)?)?;
    let path = dir.path(&rel(WATCH)?);
    match watch {
        Some(watch) => dir.write_json(lock, &rel(WATCH)?, watch, Scrub::Secrets)?,
        None if path.exists() => std::fs::remove_file(&path)
            .map_err(|error| fire_state::StateError::io("remove", &path, error))?,
        None => {}
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::{InstallMethod, ReleaseTrust, Timestamp};

    #[test]
    fn an_attempt_is_a_history_line_and_an_update_event_of_local_telemetry() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(tmp.path());
        let lock = StateLock::acquire(tmp.path(), "test", "0").unwrap();
        let line = UpdateHistoryLine {
            at: Timestamp::now(),
            from: "0.7.0-edge.10".to_owned(),
            to: "0.7.0-edge.12".to_owned(),
            sequence: 12,
            channel: Channel::Edge,
            trust: ReleaseTrust::Verified,
            method: InstallMethod::Script,
            outcome: UpdateOutcome::RolledBack,
            reason: Some("UPDATE_ROLLED_BACK".to_owned()),
        };
        append_history(&dir, &lock, &line).unwrap();
        assert_eq!(history(&dir).unwrap(), [line]);
        assert!(refused(&history(&dir).unwrap()).contains(&(Channel::Edge, 12)));
        let events = fire_telemetry::events::read(&dir, None, 10).unwrap();
        let update = events
            .iter()
            .find(|event| event.kind == fire_types::telemetry::TelemetryEventKind::Update)
            .expect("an update event");
        assert_eq!(update.data["outcome"], "rolled_back");
        assert_eq!(update.data["to"], "0.7.0-edge.12");
        assert_eq!(update.data["reason"], "UPDATE_ROLLED_BACK");
    }
}
