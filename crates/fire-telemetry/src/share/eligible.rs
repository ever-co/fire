// SPDX-License-Identifier: Apache-2.0
//! Which records may be shared (spec F18, D-F18-10, D-F18-11).
//!
//! A record is queued only when every condition holds; otherwise it gets a code, shown in the
//! preview and in its `benchmark` event. The person's switch is the strictest of them: nothing
//! is sent while it was never shown, and only what was measured at or after it was last turned
//! on is sent — never a backlog.

use fire_types::bench::{BenchRecord, Held};
use fire_types::kb::bench::{ResultRow, RowModel};
use fire_types::kb::vocab::TrustLevel;
use fire_types::telemetry::{NotShared, SharedState};
use fire_types::{Sharing, Timestamp};

use super::facts::ReleaseFacts;
use crate::day;

/// How old a record may be and still be shared, in days.
pub const TOO_OLD_DAYS: i128 = 30;

/// The moment from which records may be shared: `max(shown_at, on_since)`, while the switch is
/// on and was shown. `Err`: nothing may be, and why.
pub fn consent_from(sharing: &Sharing) -> Result<Timestamp, NotShared> {
    if !sharing.results {
        return Err(NotShared::SwitchOff);
    }
    let shown = sharing.shown_at.ok_or(NotShared::BeforeConsent)?;
    Ok(sharing.on_since.map_or(shown, |on| on.max(shown)))
}

/// Whether a row's file is one the release names, with the digest the row states: a curated
/// model's by the pin the release signed, a tier candidate's by the build its tier states on the
/// hub (spec F18, D-F18-11, D-F18-54). A model in neither form, or in both, names nothing. The
/// ingest asks the same of every row it receives (D-F18-17 step 2).
pub fn model_pinned(model: &RowModel, facts: &dyn ReleaseFacts) -> bool {
    if !model.is_one_form() {
        return false;
    }
    let stated = match (&model.hub, &model.artifact) {
        (Some(hub), _) => facts.hub_sha256(hub),
        (None, Some(artifact)) => facts.artifact_sha256(artifact),
        (None, None) => None,
    };
    stated.as_deref() == Some(model.sha256.as_str())
}

/// Whether `record` may be shared at `now`, and its row when it may.
pub fn judge<'r>(
    record: &'r BenchRecord,
    sharing: &Sharing,
    facts: &dyn ReleaseFacts,
    state: &SharedState,
    now: Timestamp,
) -> Result<&'r ResultRow, NotShared> {
    if let Some(done) = state
        .exchanged
        .iter()
        .find(|done| done.record_id == record.record_id)
    {
        return Err(if done.row_id.is_some() {
            NotShared::AlreadyShared
        } else {
            NotShared::RejectedByIngest
        });
    }
    let row = record.row.as_ref().ok_or(NotShared::NoRow)?;
    let held = matches!(record.require.held, Held::Held | Held::NotRequired)
        && row.conditions.require_held != Some(false);
    if !held {
        return Err(NotShared::RequirementNotHeld);
    }
    if row.conditions.on_ac == Some(false) {
        return Err(NotShared::OnBattery);
    }
    if row.conditions.thermal_throttle == Some(true) {
        return Err(NotShared::Throttled);
    }
    let kb = record.kb.ok_or(NotShared::ReleaseNotStated)?;
    if !model_pinned(&row.model, facts) {
        return Err(NotShared::ModelNotPinned);
    }
    if facts.engine_build(&row.engine.id).as_deref() != Some(row.engine.build.as_str()) {
        return Err(NotShared::EngineNotInRelease);
    }
    let drafted = record
        .drafting
        .as_ref()
        .is_some_and(fire_types::service::Drafting::is_on);
    if drafted {
        return Err(NotShared::DraftingNotInRow);
    }
    if kb.trust == TrustLevel::Development {
        return Err(NotShared::DevelopmentTrust);
    }
    let from = consent_from(sharing)?;
    if record.at < from {
        return Err(NotShared::BeforeConsent);
    }
    if now.unix_millis() - record.at.unix_millis() > TOO_OLD_DAYS * day::DAY_MS {
        return Err(NotShared::TooOld);
    }
    Ok(row)
}
