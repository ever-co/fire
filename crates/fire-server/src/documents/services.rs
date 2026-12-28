// SPDX-License-Identifier: Apache-2.0
//! What the server is told of the engines its starter owns, and the resources that show it
//! (spec F12, D-F12-47 to D-F12-49; `AR-F12-2`, `AR-F12-8`).
//!
//! This crate starts no engine and holds no supervisor (D-F12-38). Whoever starts the server
//! and owns the engines hands it an [`Engines`]: two questions, both answered from what the
//! owner last saw, neither of which can change anything.

use fire_state::{StateError, layout};
use fire_types::ServiceId;
use fire_types::endpoint::{ActiveConfig, ResidencyView};
use fire_types::measure::ProcessSample;
use fire_types::service::ServiceStatus;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::documents::runs::without_layout;
use crate::error::ApiError;
use crate::route::{Reader, Stored, StoredReader};
use crate::view::ReadView;

/// The engines of a server, as their owner last saw them. Read-only: there is no way to ask
/// for a start or a stop through it.
pub trait Engines: Send + Sync {
    /// Every instance, as the person who runs the machine may see it: its state, its
    /// process, its port. Never its secret, which no type of this list can hold.
    fn services(&self) -> Vec<ServiceStatus>;

    /// Every slot that is set up, in the order of the configuration, with whether it serves.
    fn models(&self) -> Vec<ServedModel>;

    /// The residency manager's view of the ledger (spec F11, D-F11-77; D-F12-102). `None`: the
    /// owner has no router to ask.
    fn residency(&self) -> Option<ResidencyView> {
        None
    }

    /// What each running instance's process held when the owner last looked (spec F10,
    /// D-F10-108; F18, D-F18-49), each with its moment. Empty: the owner does not say.
    fn samples(&self) -> Vec<(ServiceId, ProcessSample)> {
        Vec::new()
    }
}

/// The engines of a server that owns none.
#[derive(Debug, Clone, Copy, Default)]
pub struct NoEngines;

impl Engines for NoEngines {
    fn services(&self) -> Vec<ServiceStatus> {
        Vec::new()
    }

    fn models(&self) -> Vec<ServedModel> {
        Vec::new()
    }
}

/// One model that is set up, and whether the endpoint serves it now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServedModel {
    /// The slot.
    pub slot: String,
    /// The model, by the name a client sends.
    pub model: String,
    /// The instance the configuration names for it.
    pub service_id: ServiceId,
    /// Whether the instance is started with the server and kept loaded. `false` is stated:
    /// it is loaded on demand.
    pub resident: bool,
    /// Whether its engine is ready now. `false` is stated, and `reason` says why.
    pub serving: bool,
    /// Why it is not serving, in one fixed word: the endpoint's own reason for a request
    /// that names it (`STARTING`, `RESTARTING`, `NOT_RUNNING`, `DEGRADED`), or what kept it
    /// from being started (`NOT_REGISTERED`, `ON_DEMAND`, or the code of the start that
    /// failed). Absent when it is serving.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// For a slot set up with a build of a model nobody has run, that a person took: where it is
    /// from on the hub, and its licence as the tier states it (spec F12, D-F12-144). Absent for
    /// every curated model, and while the release in use cannot be read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub untested: Option<fire_types::Untested>,
}

/// The model endpoint, as `GET /fire/v1/status` states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EndpointStatus {
    /// Where the endpoint is: this server's own address and `/v1`. Never an engine's.
    pub base_url: String,
    /// Every model that is set up. Empty: none is.
    pub models: Vec<ServedModel>,
    /// For each model that is set up, one ready-made command per shell of this build's
    /// operating system, with `<key>` where a key goes (D-F12-67). Written by a server with a
    /// `Host`; absent otherwise.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub examples: Vec<EndpointExample>,
}

/// One ready-made command that sends one chat request to the endpoint (D-F12-67).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct EndpointExample {
    /// The model it names.
    pub model: String,
    /// The shell it is written for.
    pub shell: Shell,
    /// The command, with the literal `<key>` where a key goes.
    pub command: String,
}

/// A shell a ready-made command is written for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Shell {
    /// A POSIX shell, with `curl`: Linux and macOS.
    Posix,
    /// Windows PowerShell, with `curl.exe`: `curl` alone names another command there.
    Powershell,
}

/// The place a key goes in a ready-made command. The page puts a key it has just made here.
pub const KEY_PLACEHOLDER: &str = "<key>";

/// The ready-made commands for `models` at `base_url`, for the shells of this build's
/// operating system (D-F12-67).
pub fn examples(base_url: &str, models: &[ServedModel]) -> Vec<EndpointExample> {
    let shell = if cfg!(target_os = "windows") {
        Shell::Powershell
    } else {
        Shell::Posix
    };
    let chat = format!(
        "{}{}",
        base_url.trim_end_matches("/v1"),
        fire_router::CHAT_PATH
    );
    models
        .iter()
        .map(|served| {
            // The model's name is a slug of the knowledge base; it is put in a JSON string, so
            // it is written as one.
            let model = serde_json::to_string(&served.model).unwrap_or_default();
            let body = format!(
                r#"{{"model":{model},"messages":[{{"role":"user","content":"Hello"}}]}}"#
            );
            let headers = format!(
                r#"-H "Authorization: Bearer {KEY_PLACEHOLDER}" -H "Content-Type: application/json""#
            );
            let command = match shell {
                Shell::Posix => format!("curl {chat} {headers} -d '{body}'"),
                // A string piped to a native program reaches it unchanged on every PowerShell,
                // where an argument with quotes in it does not.
                Shell::Powershell => {
                    format!("'{body}' | curl.exe {chat} {headers} --data-binary '@-'")
                }
            };
            EndpointExample {
                model: served.model.clone(),
                shell,
                command,
            }
        })
        .collect()
}

/// The document of `GET /fire/v1/services`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Services {
    /// Every instance, sorted by id. Empty: this server owns none.
    pub services: Vec<ServiceStatus>,
}

/// The reader behind `GET /fire/v1/services`.
pub(crate) struct ServicesReader;

impl Reader for ServicesReader {
    type Document = Services;

    fn read(&self, view: &ReadView) -> Result<Services, ApiError> {
        Ok(Services {
            services: crate::documents::offers::services(view),
        })
    }
}

/// The document of `GET /fire/v1/services/{service_id}/logs` (spec F14, `AR-F12-F14-5`): the
/// newest lines of what the engine instance printed, each as it is in the file — captured,
/// bounded and redacted by the launcher (F10 D-F10-22), never parsed here.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct ServiceLog {
    /// The newest lines, oldest first. Empty: the instance printed nothing yet.
    pub lines: Vec<String>,
    /// Whether older lines are in the file and not here.
    pub truncated: bool,
}

/// How many of the newest lines are served.
pub(crate) const LOG_LINES: usize = 200;
/// How much of the end of a log is read to find them.
const LOG_TAIL_BYTES: u64 = 256 * 1024;

/// The newest lines of one instance's log, for an instance this server owns; `not_found` for
/// any other, and for a log that is not there yet. The path is the instance's own, relative to
/// the state root; nothing of the request goes into it.
pub(crate) fn service_log(view: &ReadView, service: ServiceId) -> Result<ServiceLog, ApiError> {
    use std::io::{Read as _, Seek as _, SeekFrom};
    let owned = view
        .services()
        .into_iter()
        .find(|status| status.service_id == service)
        .ok_or_else(ApiError::not_found)?;
    let mut path = view.root().to_path_buf();
    path.extend(owned.log.split('/'));
    let mut file = match std::fs::File::open(&path) {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(ServiceLog {
                lines: Vec::new(),
                truncated: false,
            });
        }
        Err(error) => return Err(StateError::io("read", &path, error).into()),
    };
    let length = file
        .metadata()
        .map_err(|error| StateError::io("read", &path, error))?
        .len();
    let start = length.saturating_sub(LOG_TAIL_BYTES);
    file.seek(SeekFrom::Start(start))
        .map_err(|error| StateError::io("read", &path, error))?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|error| StateError::io("read", &path, error))?;
    let text = String::from_utf8_lossy(&bytes);
    let mut lines: Vec<&str> = text.lines().collect();
    // A read that began part-way through the file began part-way through a line.
    if start > 0 && !lines.is_empty() {
        lines.remove(0);
    }
    let truncated = start > 0 || lines.len() > LOG_LINES;
    let from = lines.len().saturating_sub(LOG_LINES);
    Ok(ServiceLog {
        lines: lines[from..]
            .iter()
            .map(|line| (*line).to_owned())
            .collect(),
        truncated,
    })
}

/// The reader behind `GET /fire/v1/active`: `active.json` as it was written (D-F12-21).
pub(crate) struct ActiveReader;

impl StoredReader for ActiveReader {
    type Describes = ActiveConfig;

    fn read(&self, view: &ReadView) -> Result<Stored, ApiError> {
        let path = view.root().join(layout::files::ACTIVE);
        let bytes = match std::fs::read(&path) {
            Ok(bytes) => bytes,
            // Nothing is set up: the document does not exist yet, and that is the answer.
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Err(ApiError::not_found());
            }
            Err(error) => return Err(StateError::io("read", &path, error).into()),
        };
        if let Err(error) = serde_json::from_slice::<ActiveConfig>(&bytes) {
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

/// The reader behind `GET /fire/v1/residency` (D-F12-102): the residency manager's view, from
/// the router the server mounts. A server that serves no model endpoint has none to show.
pub(crate) struct ResidencyReader;

impl Reader for ResidencyReader {
    type Document = ResidencyView;

    fn read(&self, view: &ReadView) -> Result<ResidencyView, ApiError> {
        view.residency()
            .map(|residency| crate::documents::offers::residency(view, residency))
            .ok_or_else(ApiError::not_found)
    }
}
