// SPDX-License-Identifier: Apache-2.0
//! The documents the dashboard reads that no command printed before M7 (spec F14; spec F12,
//! `AR-F12-F14-1`, `AR-F12-F14-6`, `AR-F12-F14-8`): what this machine serves now and what it
//! was measured at, what the store keeps, and the settings a person may change. Each reads files
//! of the state root and the server's own view; none writes.

use std::collections::BTreeSet;

use fire_state::{RunStore, StateDir, StateError, layout};
use fire_types::bench::BenchRecord;
use fire_types::endpoint::{ActiveConfig, ResidencyMode};
use fire_types::{
    ArtifactSource, Config, KbRef, RunId, ServiceId, SpeedEstimate, StoreRef, UndoAction,
    UpdateMode,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::error::ApiError;
use crate::route::Reader;
use crate::view::ReadView;

// ── capabilities ─────────────────────────────────────────────────────────────

/// `GET /fire/v1/capabilities`: what this machine serves now, model by model, in the order of
/// `active.json` (`AR-F12-F14-1`; F14 D-F14-10).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ServedCapabilities {
    /// Every slot that is set up. Empty: nothing is.
    pub models: Vec<ServedCapability>,
}

/// One slot that is set up.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ServedCapability {
    /// The slot.
    pub slot: String,
    /// The model, by the knowledge base's id.
    pub model: KbRef,
    /// The engine instance that serves it.
    pub service_id: ServiceId,
    /// Whether it stays loaded or is loaded on demand.
    pub residency: ResidencyMode,
    /// Whether it serves now.
    pub serving: bool,
    /// The reason word when it does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The context it is served at, in tokens. Absent: the configuration states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// The plan's estimate of its speed, from the review of the run that published the
    /// configuration, as the review holds it. Absent: the review states none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub estimate: Option<SpeedEstimate>,
    /// Its newest benchmark record, as `bench/results.jsonl` holds it. Absent: it was never
    /// measured.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured: Option<Measured>,
}

/// A benchmark record, and where it is.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Measured {
    /// The record's line in `bench/results.jsonl`, from 1.
    pub line: u64,
    /// The record.
    pub record: BenchRecord,
}

fn active(view: &ReadView) -> Result<Option<ActiveConfig>, ApiError> {
    let dir = StateDir::new(view.root());
    Ok(dir.read_json(&fire_state::RelPath::new(layout::files::ACTIVE)?)?)
}

/// The newest record of each instance, by its `service_id`.
fn newest_records(view: &ReadView) -> Vec<(u64, BenchRecord)> {
    let path = view.root().join(layout::files::BENCH_RESULTS);
    let Ok(text) = std::fs::read_to_string(&path) else {
        return Vec::new();
    };
    text.lines()
        .enumerate()
        .filter_map(|(index, line)| {
            let record = serde_json::from_str::<BenchRecord>(line.trim()).ok()?;
            Some((u64::try_from(index + 1).ok()?, record))
        })
        .collect()
}

/// The chosen candidate's speed estimate of `slot`, from a run's `review.json`.
fn estimate_of(view: &ReadView, run_id: RunId, slot: &str) -> Option<SpeedEstimate> {
    let path = view
        .root()
        .join(layout::files::RUNS)
        .join(run_id.to_string())
        .join("review.json");
    let review: serde_json::Value = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let entry = review["slots"]
        .as_array()?
        .iter()
        .find(|one| one["slot"] == slot)?;
    serde_json::from_value(entry["chosen"]["speed"].clone()).ok()
}

/// What this machine serves now (`AR-F12-F14-1`).
pub fn capabilities(view: &ReadView) -> Result<ServedCapabilities, ApiError> {
    let Some(active) = active(view)? else {
        return Ok(ServedCapabilities { models: Vec::new() });
    };
    let served = view.models();
    let records = newest_records(view);
    let models = active
        .slots
        .iter()
        .map(|slot| {
            let now = served
                .iter()
                .find(|model| model.service_id == slot.service_id);
            let measured = records
                .iter()
                .rev()
                .find(|(_, record)| {
                    record.is_local_to(active.machine_id)
                        && record.service_id == slot.service_id
                        && record.row.is_some()
                })
                .map(|(line, record)| Measured {
                    line: *line,
                    record: record.clone(),
                });
            ServedCapability {
                slot: slot.slot.clone(),
                model: slot.model.clone(),
                service_id: slot.service_id,
                residency: if slot.resident {
                    ResidencyMode::Resident
                } else {
                    ResidencyMode::OnDemand
                },
                serving: now.is_some_and(|model| model.serving),
                reason: now.and_then(|model| model.reason.clone()),
                context: slot.context,
                estimate: estimate_of(view, active.run_id, &slot.slot),
                measured,
            }
        })
        .collect();
    Ok(ServedCapabilities { models })
}

/// The reader behind `GET /fire/v1/capabilities`.
pub(crate) struct CapabilitiesReader;

impl Reader for CapabilitiesReader {
    type Document = ServedCapabilities;

    fn read(&self, view: &ReadView) -> Result<ServedCapabilities, ApiError> {
        capabilities(view)
    }
}

// ── the store ────────────────────────────────────────────────────────────────

/// `GET /fire/v1/models`: what the store keeps (`AR-F12-F14-6`; F14 D-F14-11), file by file in
/// the order of their names, with the slots that serve each and the runs that keep it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StoreInventory {
    /// Every file the store keeps. Empty: none.
    pub files: Vec<StoredFile>,
    /// Their sizes together, in bytes.
    pub total_bytes: u64,
}

/// One file the store keeps.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct StoredFile {
    /// Its SHA-256, which is its name.
    pub sha256: String,
    /// Its size, in bytes.
    pub bytes: u64,
    /// The artifacts it is, by the id of their pin.
    pub artifacts: Vec<KbRef>,
    /// Where its bytes came from.
    pub source: ArtifactSource,
    /// The slots of `active.json` whose artifact it is. Empty: none serves it.
    pub served_by: Vec<String>,
    /// The runs whose undo would remove it, oldest first. Empty: none.
    pub kept_by: Vec<RunId>,
}

/// What the store keeps (`AR-F12-F14-6`). A model is removed by undoing the run that fetched it
/// (F04 D-F04-26: the store has one way to remove a file), so no file offers `remove` here.
pub fn model_store(view: &ReadView) -> Result<StoreInventory, ApiError> {
    let dir = StateDir::new(view.root());
    let refs = view.root().join("store").join("refs");
    let mut names: Vec<String> = match std::fs::read_dir(&refs) {
        Ok(entries) => entries
            .filter_map(Result::ok)
            .filter_map(|entry| entry.file_name().into_string().ok())
            .filter(|name| {
                std::path::Path::new(name)
                    .extension()
                    .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
            })
            .collect(),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(error) => return Err(StateError::io("read", &refs, error).into()),
    };
    names.sort();
    let active = active(view)?;
    let runs = RunStore::new(&dir);
    let kept: Vec<(RunId, BTreeSet<KbRef>)> = runs
        .list()?
        .into_iter()
        .filter_map(|run_id| {
            let records = runs.open(run_id).ok()?.read_undo().ok()?.0;
            let artifacts: BTreeSet<KbRef> = records
                .into_iter()
                .filter_map(|record| match record.action {
                    UndoAction::RemoveArtifact { artifact } => Some(artifact),
                    _ => None,
                })
                .collect();
            (!artifacts.is_empty()).then_some((run_id, artifacts))
        })
        .collect();
    let mut files = Vec::new();
    for name in names {
        let Ok(bytes) = std::fs::read(refs.join(&name)) else {
            continue;
        };
        let Ok(found) = serde_json::from_slice::<StoreRef>(&bytes) else {
            continue;
        };
        let served_by = active
            .as_ref()
            .map(|active| {
                active
                    .slots
                    .iter()
                    .filter(|slot| found.artifacts.contains(&slot.artifact))
                    .map(|slot| slot.slot.clone())
                    .collect()
            })
            .unwrap_or_default();
        let kept_by = kept
            .iter()
            .filter(|(_, artifacts)| found.artifacts.iter().any(|one| artifacts.contains(one)))
            .map(|(run_id, _)| *run_id)
            .collect();
        files.push(StoredFile {
            sha256: found.sha256.to_string(),
            bytes: found.bytes,
            artifacts: found.artifacts,
            source: found.source,
            served_by,
            kept_by,
        });
    }
    let total_bytes = files.iter().map(|file| file.bytes).sum();
    Ok(StoreInventory { files, total_bytes })
}

/// The reader behind `GET /fire/v1/models`.
pub(crate) struct ModelStoreReader;

impl Reader for ModelStoreReader {
    type Document = StoreInventory;

    fn read(&self, view: &ReadView) -> Result<StoreInventory, ApiError> {
        model_store(view)
    }
}

// ── settings ─────────────────────────────────────────────────────────────────

/// `GET /fire/v1/settings`: what a person may set on the dashboard, each with whether it may be
/// changed here (`AR-F12-F14-8`; F14 D-F14-17, D-F14-18). The listening port is not one of them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Settings {
    /// Where model files are kept, when not under the state root. Not writable: the store keeps
    /// its files under the state root until F05 builds one outside it (Q-F05-8).
    pub models_dir: FolderSetting,
    /// Programs on this machine may call the endpoint without a key (`AR-F11-F14-1`).
    pub keyless_loopback: FlagSetting,
    /// Web pages allowed to call the endpoint (`AR-F11-F14-2`). Not writable until the endpoint
    /// answers them (F11's CORS).
    pub cors_origins: OriginsSetting,
    /// How Fire itself is updated (F17).
    pub updates_mode: UpdateModeSetting,
}

/// A folder setting: its value and whether this server changes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FolderSetting {
    /// The folder. Absent: under the state root.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<String>,
    /// Whether `POST /fire/v1/settings` changes it here.
    pub writable: bool,
}

/// A switch: its value and whether this server changes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct FlagSetting {
    /// On or off.
    pub value: bool,
    /// Whether `POST /fire/v1/settings` changes it here.
    pub writable: bool,
}

/// A list of origins: its value and whether this server changes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct OriginsSetting {
    /// Each origin, as written.
    pub value: Vec<String>,
    /// Whether `POST /fire/v1/settings` changes it here.
    pub writable: bool,
}

/// The update mode: its value and whether this server changes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct UpdateModeSetting {
    /// The mode in force.
    pub value: UpdateMode,
    /// Whether `POST /fire/v1/settings` changes it here.
    pub writable: bool,
    /// Whether the controller the machine is attached to holds it (spec F19, D-F19-19): it is
    /// then shown with no control, and a change of it is `409 SETTING_MANAGED`.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub managed: bool,
}

/// The body of `POST /fire/v1/settings`: the settings to change, each optional, at least one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsChange {
    /// Programs on this machine without a key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub keyless_loopback: Option<bool>,
    /// How Fire itself is updated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updates_mode: Option<UpdateMode>,
}

/// The settings now, from `config.json`.
pub fn settings(view: &ReadView) -> Result<Settings, ApiError> {
    let dir = StateDir::new(view.root());
    let config: Config = dir
        .read_json(&fire_state::RelPath::new(layout::files::CONFIG)?)?
        .unwrap_or_default();
    let writes = view.host().is_some_and(crate::host::Host::writes);
    // The update mode in force: an attachment may hold it (spec F19, D-F19-19).
    let attachment = fire_state::attachment::read(&dir).ok().flatten();
    let policy = fire_types::effective_policy(&config, attachment.as_ref());
    Ok(Settings {
        models_dir: FolderSetting {
            value: config.models_dir,
            writable: false,
        },
        keyless_loopback: FlagSetting {
            value: config.endpoint.keyless_loopback,
            writable: writes,
        },
        cors_origins: OriginsSetting {
            value: config.endpoint.cors_origins,
            writable: false,
        },
        updates_mode: UpdateModeSetting {
            value: policy.updates.value,
            writable: writes && !policy.updates.managed(),
            managed: policy.updates.managed(),
        },
    })
}

/// The reader behind `GET /fire/v1/settings`.
pub(crate) struct SettingsReader;

impl Reader for SettingsReader {
    type Document = Settings;

    fn read(&self, view: &ReadView) -> Result<Settings, ApiError> {
        settings(view)
    }
}
