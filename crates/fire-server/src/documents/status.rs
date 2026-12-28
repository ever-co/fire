// SPDX-License-Identifier: Apache-2.0
//! `GET /fire/v1/status`: what this Fire is and what its API serves (spec F12, D-F12-22).
//!
//! The one document this crate defines itself, as F15 foresaw (D-F15-11). It invents no field of
//! its own where a command already prints one: the build's facts carry the names and meanings of
//! `fire version --json`, and the install's those of `fire state --json`. A test that runs the
//! binary compares them field by field.

use std::path::Path;

use fire_state::{LAYOUT_VERSION, RunStore, StateDir, StateError};
use fire_types::{Channel, InstallScope, MachineId, RunId, RunState, SCHEMA_VERSION, ServerId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::documents::alerts::{self, Alert};
use crate::documents::services::{EndpointStatus, examples};
use crate::error::ApiError;
use crate::host::{Host, Operation, SetupState, Waiting};
use crate::route::Reader;
use crate::view::ReadView;

/// The version of the control plane, as it appears in every path.
pub const API_VERSION: &str = "v1";

/// What state the machine's setup is in.
///
/// The vocabulary is the design's. A server says [`FireState::New`] while no model is set
/// up, [`FireState::Ready`] when every model that is set up is served, and
/// [`FireState::Degraded`] when one is not (D-F12-48); the other members are here so that a
/// client written today already knows every word it can be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum FireState {
    /// Nothing has been set up.
    New,
    /// A setup run is in progress.
    SettingUp,
    /// The endpoint serves.
    Ready,
    /// The endpoint serves, with something wrong.
    Degraded,
    /// A tuning run is in progress.
    Tuning,
    /// Fire itself is being updated.
    Updating,
    /// Setup failed and nothing serves.
    Error,
}

/// The document of `GET /fire/v1/status`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct Status {
    /// The version of the control plane: `v1`.
    pub api_version: String,
    /// The names of the resources this server serves, sorted. A client asks for a feature by
    /// name instead of guessing from a version; names are only ever added.
    pub api_features: Vec<String>,
    /// What state the machine's setup is in.
    pub state: FireState,
    /// Whether this API can change anything. `true`: it has no writing route; `false`: a `Host`
    /// is mounted (D-F12-65).
    pub read_only: bool,
    /// What the page may do now, as the `Host` says (D-F12-65). Absent without a `Host`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub setup: Option<SetupState>,
    /// The long operation in hand, or the last that ended (D-F12-62). Absent while there has
    /// been none, and without a `Host`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation: Option<Operation>,
    /// The model endpoint on this server's socket, and what it serves. Absent: this server
    /// serves no endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub endpoint: Option<EndpointStatus>,
    /// The attachment to a controller and the policy in force (spec F19, D-F19-8): `attached:
    /// false` with the policy when there is none. Absent: a server older than M8.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attachment: Option<fire_types::AttachmentView>,
    /// What is wrong now, each as the spec that knows the condition says it, in the order of
    /// F14 D-F14-10's table (`AR-F12-F14-2`). Absent: nothing is wrong, or the server is older
    /// than M7.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub alerts: Vec<Alert>,
    /// The id of this start of the server (`AR-F12-F16-2`): made when `fire serve` started and
    /// kept in its memory only. A client that opened a session compares it with the id it was
    /// given then: another id is another server, on which that session is not open. Absent from
    /// a server older than M7; this server always states it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub server_id: Option<ServerId>,
    /// The id of this machine, from the install record.
    pub machine_id: MachineId,
    /// The install scope, from the install record.
    pub scope: InstallScope,
    /// The version of the running Fire, as `fire version --json` prints it.
    pub version: String,
    /// The commit the running Fire was built from, or `unknown`.
    pub commit: String,
    /// The target triple the running Fire was built for.
    pub target: String,
    /// `debug` or `release`.
    pub profile: String,
    /// The release channel the running Fire was built for.
    pub channel: Channel,
    /// The schema major this Fire writes.
    pub schema_version: u32,
    /// The layout version this Fire writes.
    pub layout_version: u32,
}

/// Builds the status from the install record and the build.
pub fn status(view: &ReadView) -> Result<Status, ApiError> {
    let install =
        fire_state::inspect(view.root())?
            .install
            .ok_or_else(|| StateError::NotInitialised {
                root: view.root().to_path_buf(),
            })?;
    let build = view.build();
    let host = view.host();
    let endpoint = view.endpoint().map(|base_url| {
        let models = view.models();
        EndpointStatus {
            base_url: base_url.to_owned(),
            // The ready-made commands are the page's, and the page is a `Host`'s (D-F12-67).
            examples: if host.is_some() {
                examples(base_url, &models)
            } else {
                Vec::new()
            },
            models,
        }
    });
    let models = endpoint
        .as_ref()
        .map_or(&[][..], |endpoint| &endpoint.models);
    // A model loaded on demand that nobody has asked for is not a fault: it is what loading
    // on demand means (D-F12-100, D-F12-103).
    let served = if models.is_empty() {
        FireState::New
    } else if models
        .iter()
        .all(|model| model.serving || model.reason.as_deref() == Some(ON_DEMAND))
    {
        FireState::Ready
    } else {
        FireState::Degraded
    };
    // The run the `Host` carries says first, while it is between `EXECUTE` and `PUBLISH`
    // (D-F12-90); then a setup that waits for a restart part-way through (D-F12-103).
    let setup = host.map(|host| host.setup().in_order());
    // Fire itself being replaced says first: from the swap to the commit (spec F17, D-F17-46).
    let updating = host
        .filter(|host| host.updating())
        .map(|_| FireState::Updating);
    let state = updating
        .or_else(|| {
            host.and_then(Host::carried)
                .and_then(|run_id| carried_state(view.root(), run_id))
        })
        .or_else(|| {
            setup
                .as_ref()
                .filter(|setup| setup.waiting == Some(Waiting::Reboot))
                .map(|_| FireState::SettingUp)
        })
        .unwrap_or(served);
    let posture = fire_kb::Kb::open(view.root())
        .ok()
        .map(|kb| kb.status(crate::view::unix_now()).posture);
    let alerts = alerts::alerts(
        view.raised(),
        setup.as_ref(),
        models,
        &view.services(),
        posture,
    );
    Ok(Status {
        api_version: API_VERSION.to_owned(),
        api_features: view.features().to_vec(),
        state,
        read_only: host.is_none(),
        setup,
        operation: host.and_then(Host::operation),
        alerts,
        endpoint,
        attachment: crate::documents::attachment::view(view).ok(),
        server_id: Some(view.server_id()),
        machine_id: install.machine_id,
        scope: install.scope,
        version: build.version.clone(),
        commit: build.commit.clone(),
        target: build.target.clone(),
        profile: build.profile.clone(),
        channel: build.channel,
        schema_version: SCHEMA_VERSION,
        layout_version: LAYOUT_VERSION,
    })
}

/// The word a slot loaded on demand is said with while it is not loaded (D-F12-43).
const ON_DEMAND: &str = "ON_DEMAND";

/// The word of D-F12-90 for the run the `Host` carries: `setting_up` from `EXECUTE` to `PUBLISH`,
/// `tuning` in `TUNE`. `None` — D-F12-48's word stands — for any other state, and for a record
/// that cannot be read: a status never fails for the run.
fn carried_state(root: &Path, run_id: RunId) -> Option<FireState> {
    let dir = StateDir::new(root);
    let run = RunStore::new(&dir).open(run_id).ok()?.load().ok()?;
    match run.state {
        RunState::Execute | RunState::Bench | RunState::Verify | RunState::Publish => {
            Some(FireState::SettingUp)
        }
        RunState::Tune => Some(FireState::Tuning),
        _ => None,
    }
}

/// The reader behind `GET /fire/v1/status`.
pub(crate) struct StatusReader;

impl Reader for StatusReader {
    type Document = Status;

    fn read(&self, view: &ReadView) -> Result<Status, ApiError> {
        status(view)
    }
}
