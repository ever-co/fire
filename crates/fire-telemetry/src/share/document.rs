// SPDX-License-Identifier: Apache-2.0
//! The sharing documents of one state root (spec F18, D-F18-16, A-F18-17): what
//! `GET /fire/v1/sharing`, its preview and its receipts answer and `fire share` prints — one
//! function each, so the command and the server cannot disagree about a root.

use fire_state::{RecordFile, RelPath, Scrub, StateDir, StateError, StateLock, layout};
use fire_types::bench::BenchRecord;
use fire_types::telemetry::{
    DecidedBy, LastExchange, SendFailure, SharePreview, SharingOffer, SharingStatus,
};
use fire_types::{Config, Sharing, Timestamp};

use super::facts::ReleaseFacts;
use super::receipts;
use super::send::{self, Queue};

/// What is shared, in one sentence: shown before the switch is set, and in the status.
pub const WHAT: &str = "When sharing is on, Fire sends the anonymous result rows of its benchmarks \
                        — the hardware's model names and sizes, the engine, the model and the \
                        speeds measured — to the knowledge base, and nothing else: no host or \
                        user name, no path, no address, no serial, no account, no prompt, and the \
                        day it was received, not the time. Nothing is sent before you have seen \
                        this switch, and nothing measured before you turned it on.";

/// Everything a sharing document is made from.
pub struct Context<'a> {
    /// The state root.
    pub dir: &'a StateDir,
    /// The switch, as `config.json` holds it.
    pub sharing: Sharing,
    /// The release in use. `None`: none is synced, and no record can be judged shareable.
    pub facts: Option<&'a dyn ReleaseFacts>,
    /// The ingest's address, or why there is none (D-F18-15, D-F18-21).
    pub endpoint: Result<String, SendFailure>,
    /// Now.
    pub now: Timestamp,
}

impl std::fmt::Debug for Context<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Context")
            .field("sharing", &self.sharing)
            .field("endpoint", &self.endpoint)
            .field("now", &self.now)
            .finish_non_exhaustive()
    }
}

/// The switch in force (spec F19, D-F19-25): `config.json`'s — the default when the file says
/// nothing — with an attachment's decision over it while the machine is attached, and never
/// reaching back past a time an attachment held it off. Every reader of the switch reads this:
/// the sender, the status, the preview and a record's `benchmark` event.
pub fn sharing(dir: &StateDir) -> Result<Sharing, StateError> {
    let config: Config = dir
        .read_json(&RelPath::new(layout::files::CONFIG)?)?
        .unwrap_or_default();
    let attachment = fire_state::attachment::read(dir)?;
    let log = fire_state::attachment::lines(dir)?;
    Ok(fire_types::effective_sharing(
        &config,
        attachment.as_ref(),
        &log,
    ))
}

/// Whether an attachment states the switch: it is then the controller's, and a person's `on` or
/// `off` is refused (D-F19-19).
pub fn managed(dir: &StateDir) -> Result<bool, StateError> {
    Ok(fire_state::attachment::read(dir)?
        .is_some_and(|attachment| attachment.policy.share_results.is_some()))
}

/// Every record of `bench/results.jsonl`, oldest first; a torn last line is left out.
pub fn records(dir: &StateDir) -> Result<Vec<BenchRecord>, StateError> {
    Ok(
        RecordFile::new(dir, RelPath::new(layout::files::BENCH_RESULTS)?)
            .read()?
            .0,
    )
}

/// The queue of `context`'s root.
pub fn queue(context: &Context<'_>) -> Result<Queue, StateError> {
    let mut records = records(context.dir)?;
    // The local sharing decision covers only this installation's measurements. Keep the
    // original bytes and ordering intact for readers of the history itself.
    if records.iter().any(|record| record.machine_id.is_some()) {
        let install = fire_state::inspect(context.dir.root())?.install;
        records.retain(|record| match &install {
            Some(local) => record.is_local_to(local.machine_id),
            None => record.machine_id.is_none(),
        });
    }
    let state = receipts::state(context.dir)?;
    let none = super::facts::FixedFacts::default();
    let facts: &dyn ReleaseFacts = context.facts.unwrap_or(&none);
    Ok(send::queue(
        &records,
        &context.sharing,
        facts,
        &state,
        context.now,
    ))
}

/// `GET /fire/v1/sharing/preview`, `fire share preview`.
pub fn preview(context: &Context<'_>) -> Result<SharePreview, StateError> {
    Ok(send::preview(&queue(context)?))
}

/// `GET /fire/v1/sharing`, `fire share status`.
pub fn status(context: &Context<'_>) -> Result<SharingStatus, StateError> {
    let queued = u32::try_from(queue(context)?.queued.len()).unwrap_or(u32::MAX);
    let state = receipts::state(context.dir)?;
    let last = receipts::receipts(context.dir, 1)?.into_iter().next();
    let sharing = &context.sharing;
    let managed = managed(context.dir)?;
    let mut offers = Vec::new();
    if !managed && (!sharing.results || sharing.shown_at.is_none()) {
        offers.push(SharingOffer::On);
    }
    if !managed && (sharing.results || sharing.shown_at.is_none()) {
        offers.push(SharingOffer::Off);
    }
    if sharing.results && sharing.shown_at.is_some() && queued > 0 && context.endpoint.is_ok() {
        offers.push(SharingOffer::Send);
    }
    Ok(SharingStatus {
        results: sharing.results,
        managed,
        shown_at: sharing.shown_at,
        on_since: sharing.on_since,
        decided_by: sharing.decided_by,
        endpoint: context.endpoint.clone().ok(),
        queued,
        last_exchange: last.map(|receipt| LastExchange {
            accepted: receipt.answer.as_ref().map_or(0, |answer| {
                u32::try_from(answer.accepted.len()).unwrap_or(u32::MAX)
            }),
            rejected: receipt.answer.as_ref().map_or_else(
                || u32::try_from(receipt.records.len()).unwrap_or(u32::MAX),
                |answer| u32::try_from(answer.rejected.len()).unwrap_or(u32::MAX),
            ),
            receipt_id: receipt.receipt_id,
            at: receipt.at,
            status: receipt.status,
        }),
        last_failure: state
            .last_failure
            .or_else(|| context.endpoint.clone().err()),
        next_attempt: state.next_attempt.filter(|_| queued > 0),
        what: WHAT.to_owned(),
        offers,
    })
}

/// Whether `record` would be shared, and why not (D-F18-11): what its `benchmark` event says.
pub fn judged(
    dir: &StateDir,
    facts: &dyn ReleaseFacts,
    record: &BenchRecord,
    now: Timestamp,
) -> Result<(), fire_types::telemetry::NotShared> {
    let sharing = sharing(dir).unwrap_or_default();
    let state = receipts::state(dir).unwrap_or_default();
    super::eligible::judge(record, &sharing, facts, &state, now)
        .and_then(|row| super::scrub::scrub(row, facts).map(|_| ()))
}

/// The data of a record's `benchmark` event (D-F18-5): the record, the model and the engine, the
/// generation and prompt speeds, whether the requirement held, and whether it is queued to
/// share or why not.
pub fn benchmark_event(
    record: &BenchRecord,
    share: Result<(), fire_types::telemetry::NotShared>,
) -> fire_types::Object {
    let row = record.row.as_ref();
    let speed = |test: fire_types::kb::bench::TestKind| {
        row.and_then(|row| {
            row.measurements
                .iter()
                .find(|measurement| measurement.test == test)
                .and_then(|measurement| measurement.tps)
        })
    };
    let value = serde_json::json!({
        "record_id": record.record_id,
        "profile": record.profile,
        // A tier candidate's row has no model id: it is named by its file on the hub.
        "model": row.map(|row| row.model.name()),
        "engine": row.map(|row| row.engine.id.clone()),
        "backend": row.map(|row| row.engine.backend),
        "tg_tps": speed(fire_types::kb::bench::TestKind::Tg),
        "pp_tps": speed(fire_types::kb::bench::TestKind::Pp),
        "require": record.require.held,
        "share": match share {
            Ok(()) => serde_json::json!("queued"),
            Err(code) => serde_json::to_value(code).unwrap_or_default(),
        },
    });
    match value {
        serde_json::Value::Object(mut map) => {
            map.retain(|_, item| !item.is_null());
            map
        }
        _ => fire_types::Object::new(),
    }
}

/// Sets the switch (D-F18-10): `shown_at` when it was never set, `on_since` when it is turned
/// on, and who decided. Turning it off empties the queue by itself: nothing recorded while it
/// was on and not yet sent is ever sent.
pub fn set(
    dir: &StateDir,
    lock: &StateLock,
    results: bool,
    by: DecidedBy,
    now: Timestamp,
) -> Result<Sharing, StateError> {
    let path = RelPath::new(layout::files::CONFIG)?;
    let mut config: Config = dir.read_json(&path)?.unwrap_or_default();
    let sharing = &mut config.sharing;
    if sharing.shown_at.is_none() {
        sharing.shown_at = Some(now);
    }
    if results && !sharing.results {
        sharing.on_since = Some(now);
    }
    sharing.results = results;
    sharing.decided_by = Some(by);
    let set = sharing.clone();
    dir.write_json(lock, &path, &config, Scrub::Secrets)?;
    Ok(set)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn the_switch_is_shown_once_and_turned_on_from_now() {
        let temp = tempfile::tempdir().unwrap();
        let dir = StateDir::new(temp.path());
        let lock = StateLock::acquire(temp.path(), "test", "0.0.0").unwrap();
        let first: Timestamp = "2026-11-16T09:00:00.000Z".parse().unwrap();
        let later: Timestamp = "2026-11-16T10:00:00.000Z".parse().unwrap();
        // Confirming the default: shown now, on since nothing (the default counts as shown).
        let set_on = set(&dir, &lock, true, DecidedBy::Cli, first).unwrap();
        assert_eq!(set_on.shown_at, Some(first));
        assert_eq!(set_on.on_since, None);
        let off = set(&dir, &lock, false, DecidedBy::Setup, later).unwrap();
        assert_eq!(off.shown_at, Some(first), "shown once");
        assert!(!off.results);
        let again = set(&dir, &lock, true, DecidedBy::Cli, later).unwrap();
        assert_eq!(again.on_since, Some(later));
        assert_eq!(sharing(&dir).unwrap(), again);
    }
}
