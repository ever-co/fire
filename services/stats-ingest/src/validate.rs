// SPDX-License-Identifier: Apache-2.0
//! What the ingest checks (spec F18, D-F18-17 steps 1–5).
//!
//! An envelope is read whole first: not JSON, not the envelope's shape, no row or too many is
//! `ENVELOPE_INVALID`; another `schema` is `SCHEMA_UNKNOWN`; a release the ingest does not hold
//! is `KB_RELEASE_UNKNOWN`. Then each row on its own: the shared row's closed shape and its text
//! fields (`FIELD_REFUSED`), the engine and its build (`ENGINE_UNKNOWN`), the artifact and its
//! digest (`ARTIFACT_UNKNOWN`), each flag declared (`FIELD_REFUSED`), the conditions
//! (`CONDITIONS_NOT_HELD`); then it is completed and checked against the knowledge base's own row
//! (`ROW_SCHEMA`). Whether it was received before (`DUPLICATE`) is the store's to say.

use std::sync::Arc;

use fire_telemetry::share::ReleaseFacts;
use fire_telemetry::share::{eligible, scrub};
use fire_types::kb::bench::{ResultRow, RowSource};
use fire_types::telemetry::{
    EnvelopeRefusal, RowRefusal, SHARE_ROWS_MAX, SHARE_SCHEMA, ShareKb, ShareRow,
};
use serde_json::{Value, json};

use crate::contract;

/// The releases the ingest holds, each checked at built-in trust when it was synced.
#[derive(Clone, Default)]
pub struct Releases {
    held: Vec<Arc<dyn ReleaseFacts + Send + Sync>>,
}

impl std::fmt::Debug for Releases {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let kbs: Vec<ShareKb> = self.held.iter().map(|release| release.kb()).collect();
        f.debug_struct("Releases").field("held", &kbs).finish()
    }
}

impl Releases {
    /// The releases `held`.
    pub fn new(held: Vec<Arc<dyn ReleaseFacts + Send + Sync>>) -> Self {
        Self { held }
    }

    /// The release `kb` names. `None`: the ingest does not hold it.
    pub fn find(&self, kb: ShareKb) -> Option<&(dyn ReleaseFacts + Send + Sync)> {
        self.held
            .iter()
            .find(|release| release.kb() == kb)
            .map(AsRef::as_ref)
    }
}

/// An envelope, read whole: its release and its rows, each still as it was sent.
#[derive(Debug, Clone, PartialEq)]
pub struct Envelope {
    /// The release the rows say they were measured under.
    pub kb: ShareKb,
    /// The rows.
    pub rows: Vec<Value>,
}

/// Reads an envelope's body (D-F18-17).
pub fn envelope(body: &[u8], releases: &Releases) -> Result<Envelope, EnvelopeRefusal> {
    let value: Value =
        serde_json::from_slice(body).map_err(|_| EnvelopeRefusal::EnvelopeInvalid)?;
    let object = value.as_object().ok_or(EnvelopeRefusal::EnvelopeInvalid)?;
    match object.get("schema").and_then(Value::as_str) {
        Some(SHARE_SCHEMA) => {}
        Some(_) => return Err(EnvelopeRefusal::SchemaUnknown),
        None => return Err(EnvelopeRefusal::EnvelopeInvalid),
    }
    if object
        .keys()
        .any(|key| !matches!(key.as_str(), "schema" | "kb" | "rows"))
    {
        return Err(EnvelopeRefusal::EnvelopeInvalid);
    }
    let kb: ShareKb = object
        .get("kb")
        .cloned()
        .and_then(|kb| serde_json::from_value(kb).ok())
        .ok_or(EnvelopeRefusal::EnvelopeInvalid)?;
    let rows = object
        .get("rows")
        .and_then(Value::as_array)
        .ok_or(EnvelopeRefusal::EnvelopeInvalid)?;
    if rows.is_empty() || rows.len() > SHARE_ROWS_MAX {
        return Err(EnvelopeRefusal::EnvelopeInvalid);
    }
    if releases.find(kb).is_none() {
        return Err(EnvelopeRefusal::KbReleaseUnknown);
    }
    Ok(Envelope {
        kb,
        rows: rows.clone(),
    })
}

/// Checks one row against `facts` and completes it for `day` (`yyyy-mm-dd`, the ingest's UTC
/// day) under `licence`.
pub fn row(
    sent: &Value,
    facts: &dyn ReleaseFacts,
    day: &str,
    licence: &str,
) -> Result<ResultRow, RowRefusal> {
    // 1. The shared row's closed shape, its fingerprint's form and its text fields.
    let mut shared: ShareRow =
        serde_json::from_value(sent.clone()).map_err(|_| RowRefusal::FieldRefused)?;
    let fingerprint = &shared.hardware.fingerprint;
    if fingerprint.len() != 16
        || !fingerprint
            .bytes()
            .all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))
    {
        return Err(RowRefusal::FieldRefused);
    }
    scrub::check(&shared).map_err(|_| RowRefusal::FieldRefused)?;
    // 2. Against the release.
    if facts.engine_build(&shared.engine.id).as_deref() != Some(shared.engine.build.as_str()) {
        return Err(RowRefusal::EngineUnknown);
    }
    // A curated model's pin, or a tier candidate's file on the hub (spec F18, D-F18-54).
    if !eligible::model_pinned(&shared.model, facts) {
        return Err(RowRefusal::ArtifactUnknown);
    }
    if let Some(flags) = &shared.engine.flags
        && flags
            .iter()
            .any(|(name, value)| !scrub::flag_kept(facts, &shared.engine.id, name, value))
    {
        return Err(RowRefusal::FieldRefused);
    }
    // The coefficients' priors held to the release, as Fire's scrub holds them: an entry the
    // release does not hold is dropped, never a refusal (D-F18-46).
    if let Some(coefficients) = shared.coefficients.as_mut() {
        let _ = scrub::hold_coefficients(coefficients, facts);
    }
    // 3. The conditions.
    let conditions = &shared.conditions;
    if conditions.on_ac == Some(false)
        || conditions.thermal_throttle == Some(true)
        || conditions.require_held == Some(false)
    {
        return Err(RowRefusal::ConditionsNotHeld);
    }
    // 4. Completed: its id from its own content, the day, the source and the licence.
    let normal = serde_json::to_value(&shared).map_err(|_| RowRefusal::RowSchema)?;
    let mut completed = normal.clone();
    let Some(fields) = completed.as_object_mut() else {
        return Err(RowRefusal::RowSchema);
    };
    fields.insert("row_id".to_owned(), json!(contract::row_id(&normal)));
    fields.insert("submitted".to_owned(), json!(day));
    fields.insert("source".to_owned(), json!(RowSource::UserShared));
    fields.insert("licence".to_owned(), json!(licence));
    // 5. The knowledge base's own row, closed.
    let row: ResultRow = serde_json::from_value(completed).map_err(|_| RowRefusal::RowSchema)?;
    if row.licence.is_empty() || row.licence.len() > 64 {
        return Err(RowRefusal::RowSchema);
    }
    Ok(row)
}
