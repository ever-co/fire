// SPDX-License-Identifier: Apache-2.0
//! The readers a server with a `Host` adds beside its writing routes (spec F12, D-F12-63):
//! what a setup measured, the release's workloads, the runs an undo can take back, and the
//! model endpoint's keys. Each reads; none writes.

use fire_kb::Kb;
use fire_router::keys::{self, KeysError};
use fire_state::{StateDir, StateError, layout};
use fire_types::calibration::Calibration;
use fire_types::kb::IntentsPolicy;
use fire_types::{KeyList, KeyShown};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::documents::kb::kb_error;
use crate::documents::runs::without_layout;
use crate::error::ApiError;
use crate::host::UndoList;
use crate::route::{Reader, Stored, StoredReader};
use crate::view::ReadView;

/// The reader behind `GET /fire/v1/machine/calibration`: `machine/calibration.json` as stored
/// (D-F12-26), `not_found` until a setup has measured one.
pub(crate) struct CalibrationReader;

impl StoredReader for CalibrationReader {
    type Describes = Calibration;

    fn read(&self, view: &ReadView) -> Result<Stored, ApiError> {
        let path = view.root().join(layout::files::CALIBRATION);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(ApiError::not_found());
            }
            Err(error) => return Err(StateError::io("read", &path, error).into()),
        };
        if let Err(error) = serde_json::from_slice::<Calibration>(&bytes) {
            return Err(StateError::Corrupt {
                path,
                line: None,
                reason: error.to_string(),
            }
            .into());
        }
        Ok(Stored::new(without_layout(&bytes)))
    }
}

/// The document of `GET /fire/v1/workloads`: what a model can be for, as the release in use
/// defines it (spec F06, D-F06-44; `KR-63`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Workloads {
    /// The workload a run that names none is planned for. Absent in a release that marks none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default: Option<String>,
    /// Every workload, in the release's order. Empty for a release from before them.
    pub workloads: Vec<Workload>,
}

/// One workload, in the release's words.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Workload {
    /// Its id: what `--workload` and a run request take.
    pub id: String,
    /// The task its quality is judged on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub task: Option<String>,
    /// The working context every plan for it reserves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub min_context: Option<u64>,
    /// How many sequences every plan for it serves at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sequences: Option<u32>,
    /// Whether a model must state that it calls tools. Absent: it need not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub requires_tools: bool,
    /// Its name for a person, where the release states one (`KR-63`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// One sentence for a person, where the release states one (`KR-63`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}

/// The workloads of the release in use. `kb_not_synced` without one.
pub fn workloads(view: &ReadView) -> Result<Workloads, ApiError> {
    let kb = Kb::open(view.root()).map_err(|error| kb_error(view, error))?;
    let release = kb.release().map_err(|error| kb_error(view, error))?;
    let policy = release
        .policy()
        .intents
        .as_ref()
        .and_then(|block| IntentsPolicy::from_open(block).ok());
    let Some(policy) = policy else {
        return Ok(Workloads {
            default: None,
            workloads: Vec::new(),
        });
    };
    Ok(of_policy(&policy))
}

/// The document of an intents policy: each workload as the release states it, with the words a
/// person chooses it by (`KR-63`; the knowledge base's D-K05-9), which `WorkloadPolicy` reads by
/// name.
fn of_policy(policy: &IntentsPolicy) -> Workloads {
    Workloads {
        default: policy.default_workload().map(|found| found.id.clone()),
        workloads: policy
            .workloads
            .iter()
            .map(|one| Workload {
                id: one.id.clone(),
                task: one.task.clone(),
                min_context: one.min_context,
                sequences: one.sequences,
                requires_tools: one.requires_tools,
                title: one.title.clone(),
                summary: one.summary.clone(),
            })
            .collect(),
    }
}

/// The reader behind `GET /fire/v1/workloads`.
pub(crate) struct WorkloadsReader;

impl Reader for WorkloadsReader {
    type Document = Workloads;

    fn read(&self, view: &ReadView) -> Result<Workloads, ApiError> {
        workloads(view)
    }
}

/// The model endpoint's keys, as `fire keys list --json` prints them.
pub fn key_list(view: &ReadView) -> Result<KeyList, ApiError> {
    let listed = keys::list(&StateDir::new(view.root())).map_err(|error| match error {
        KeysError::State(state) => ApiError::from(state),
        _ => ApiError::failed(),
    })?;
    Ok(KeyList {
        keys: listed.into_iter().map(KeyShown::from).collect(),
    })
}

/// The reader behind `GET /fire/v1/keys`.
pub(crate) struct KeysReader;

impl Reader for KeysReader {
    type Document = KeyList;

    fn read(&self, view: &ReadView) -> Result<KeyList, ApiError> {
        let list = key_list(view)?;
        Ok(KeyList {
            keys: crate::documents::offers::keys(view, list.keys),
        })
    }
}

/// The reader behind `GET /fire/v1/undo`: the `Host`'s answer (D-F12-74).
pub(crate) struct UndoReader;

/// `GET /fire/v1/update` (spec F17, D-F17-46): the `Host`'s, because what an update stands at
/// is the command's — the install it found and the operation it carries.
pub(crate) struct UpdateReader;

impl Reader for UpdateReader {
    type Document = fire_types::UpdateStatus;

    fn read(&self, view: &ReadView) -> Result<fire_types::UpdateStatus, ApiError> {
        view.host().ok_or_else(ApiError::not_found)?.update_status()
    }
}

impl Reader for UndoReader {
    type Document = UndoList;

    fn read(&self, view: &ReadView) -> Result<UndoList, ApiError> {
        view.host().ok_or_else(ApiError::not_found)?.undoable()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::*;

    /// `KR-63`: a workload's title and summary reach the document as the release states them,
    /// and a release that states none gives none.
    #[test]
    fn a_workloads_words_are_the_releases() {
        let policy: IntentsPolicy = serde_json::from_value(json!({
            "intents": [],
            "workloads": [
                { "id": "chat", "task": "chat", "default": true,
                  "title": "Chat", "summary": "Talking with an assistant." },
                { "id": "coding", "task": "coding", "requires_tools": true }
            ],
            "sources": [],
            "reviewed": "2026-11-16"
        }))
        .unwrap();
        let document = serde_json::to_value(of_policy(&policy)).unwrap();
        assert_eq!(
            document,
            json!({
                "default": "chat",
                "workloads": [
                    { "id": "chat", "task": "chat", "title": "Chat",
                      "summary": "Talking with an assistant." },
                    { "id": "coding", "task": "coding", "requires_tools": true }
                ]
            })
        );
    }
}
