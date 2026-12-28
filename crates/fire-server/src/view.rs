// SPDX-License-Identifier: Apache-2.0
//! What a resource is given to read with (spec F12, D-F12-20).
//!
//! A reader gets a [`ReadView`]: where the state root is, what this build is, and the time.
//! What it does **not** get is the point. F01 ties every write under the state root to a
//! reference to the held single-writer lock (D-F01-15), and a view holds no lock and has no way
//! to take one — so a reader has nothing to write with, and the server of this milestone cannot
//! change the machine by mistake.

use std::path::{Path, PathBuf};

use std::sync::Arc;

use fire_types::service::ServiceStatus;
use fire_types::{Channel, ServerId};

use crate::documents::services::{Engines, ServedModel};
use crate::documents::telemetry::Live;
use crate::host::Host;

/// What the running binary is. The binary hands it in: it is the one place that knows, and a
/// library that guessed would report its own build instead.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuildInfo {
    /// The version of Fire.
    pub version: String,
    /// The first twelve characters of the commit, or `unknown`.
    pub commit: String,
    /// The target triple the binary was built for.
    pub target: String,
    /// `debug` or `release`.
    pub profile: String,
    /// The release channel the binary was built for.
    pub channel: Channel,
}

/// A read-only view of one state root.
#[derive(Clone)]
pub struct ReadView {
    root: PathBuf,
    build: BuildInfo,
    server_id: ServerId,
    raised: Arc<crate::documents::alerts::Raised>,
    features: Vec<String>,
    endpoint: Option<Mounted>,
    host: Option<Arc<dyn Host>>,
    telemetry: Option<Arc<dyn Live>>,
    /// Where the extra listener stands (spec F19, D-F19-8): written by its watcher, read by
    /// the attachment's view. `None`: no listener was asked for since the server started.
    listen_extra: Arc<std::sync::Mutex<Option<fire_types::attachment::ListenerStatus>>>,
}

/// The model endpoint a server serves: where it is, and what its starter says of the engines.
#[derive(Clone)]
struct Mounted {
    base_url: String,
    engines: Arc<dyn Engines>,
}

impl std::fmt::Debug for Mounted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mounted")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for ReadView {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ReadView")
            .field("root", &self.root)
            .field("build", &self.build)
            .field("server_id", &self.server_id)
            .field("raised", &self.raised)
            .field("features", &self.features)
            .field("endpoint", &self.endpoint)
            .field("host", &self.host.is_some())
            .field("telemetry", &self.telemetry.is_some())
            .field("listen_extra", &self.listen_extra)
            .finish()
    }
}

impl ReadView {
    /// A view of the state root at `root`, for a server that serves `features`. Each view is
    /// one server's, and is given that server's id here (`AR-F12-F16-2`).
    pub fn new(root: impl Into<PathBuf>, build: BuildInfo, features: Vec<String>) -> Self {
        Self {
            root: root.into(),
            build,
            server_id: ServerId::generate(),
            raised: Arc::default(),
            features,
            endpoint: None,
            host: None,
            telemetry: None,
            listen_extra: Arc::default(),
        }
    }

    /// Where the extra listener stands, as its watcher last said (spec F19, D-F19-8).
    pub fn listen_extra(&self) -> Option<fire_types::attachment::ListenerStatus> {
        self.listen_extra
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }

    /// Says where the extra listener stands now.
    pub(crate) fn set_listen_extra(&self, status: Option<fire_types::attachment::ListenerStatus>) {
        *self
            .listen_extra
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = status;
    }

    /// Says that this server has a `Host`, and serves `features` with it (D-F12-57).
    pub(crate) fn mount_host(&mut self, host: Arc<dyn Host>, features: Vec<String>) {
        self.host = Some(host);
        self.features = features;
    }

    /// Says that the command running the server keeps telemetry, and how to read it (spec
    /// F18, D-F18-6).
    pub(crate) fn mount_telemetry(&mut self, live: Arc<dyn Live>) {
        self.telemetry = Some(live);
    }

    /// What the command running the server knows of its own run. `None`: it keeps none.
    pub fn telemetry(&self) -> Option<&dyn Live> {
        self.telemetry.as_deref()
    }

    /// The `Host`, when this server has one. A reader asks it what the page may do; it never
    /// asks it for a command.
    pub fn host(&self) -> Option<&dyn Host> {
        self.host.as_deref()
    }

    /// Says that this server serves the model endpoint at `base_url`, and who answers for
    /// its engines.
    pub(crate) fn mount(&mut self, base_url: String, engines: Arc<dyn Engines>) {
        self.endpoint = Some(Mounted { base_url, engines });
    }

    /// Where the model endpoint is. `None`: this server serves none.
    pub fn endpoint(&self) -> Option<&str> {
        self.endpoint
            .as_ref()
            .map(|mounted| mounted.base_url.as_str())
    }

    /// Every instance the server's starter owns, as it last saw them. Empty: it owns none.
    pub fn services(&self) -> Vec<ServiceStatus> {
        self.endpoint
            .as_ref()
            .map(|mounted| mounted.engines.services())
            .unwrap_or_default()
    }

    /// The residency manager's view. `None`: this server serves no model endpoint.
    pub fn residency(&self) -> Option<fire_types::endpoint::ResidencyView> {
        self.endpoint
            .as_ref()
            .and_then(|mounted| mounted.engines.residency())
    }

    /// Every model that is set up, with whether it is served. Empty: none is set up.
    pub fn models(&self) -> Vec<ServedModel> {
        self.endpoint
            .as_ref()
            .map(|mounted| mounted.engines.models())
            .unwrap_or_default()
    }

    /// The state root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// What the running binary is.
    pub const fn build(&self) -> &BuildInfo {
        &self.build
    }

    /// The moments the alerts that hold were first seen (`AR-F12-F14-2`).
    pub(crate) fn raised(&self) -> &crate::documents::alerts::Raised {
        &self.raised
    }

    /// The id of this start of the server: made when it started, kept in memory only
    /// (`AR-F12-F16-2`, spec F01 D-F01-50).
    pub const fn server_id(&self) -> ServerId {
        self.server_id
    }

    /// The names of the resources this server serves, sorted.
    pub fn features(&self) -> &[String] {
        &self.features
    }
}

/// Now, in seconds since the Unix epoch: the clock the knowledge base's expiry is judged by.
pub(crate) fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| i64::try_from(since.as_secs()).unwrap_or(0))
}
