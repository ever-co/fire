// SPDX-License-Identifier: Apache-2.0
//! How the router reaches an instance (spec F11, D-F11-12, D-F11-25).
//!
//! The registry is two readings joined at the moment of a request: the configuration, which
//! says which instance serves a model, and the instance's state now, which is asked through
//! [`Backends`]. Nothing is kept between two requests, so an engine that ended a second ago
//! is not ready in the next answer. The trait is implemented by the server over the
//! supervisor; this crate links nothing that starts a program. It may ask for the load of an
//! instance configured to be loaded on demand, and for an unload, each answered with a ticket
//! (D-F11-50, D-F11-70; D-F11-35 is replaced).

use fire_state::SecretValue;
use fire_types::ServiceId;
use fire_types::measure::DeviceFree;
use fire_types::service::{AdapterDefinition, HeldMemory, MemoryClaim, ServiceApi};

use crate::ticket::{LoadFailure, LoadTicket, ReleaseTicket, Released};

/// What an instance is, as far as a request needs to know.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BackendState {
    /// Ready and proven: a request may be sent to it.
    Ready,
    /// A process exists and is loading.
    Starting,
    /// It ended by itself and its restart is pending.
    Restarting,
    /// Registered or stopped: nothing is running, and nothing will be by itself.
    NotRunning,
    /// It ended by itself as often as its limit allows and is not started again.
    Degraded,
}

/// Where a ready instance is reached: the loopback address is not stated because there is no
/// other. Never serialised; the secret's debug output is redacted.
#[derive(Debug, Clone)]
pub struct Target {
    /// The loopback port the engine listens on. It is in no answer and no log of this crate.
    pub port: u16,
    /// The per-start secret, presented as the instance's `api.auth` says. `None`: the
    /// definition takes no credential.
    pub secret: Option<SecretValue>,
}

/// One instance at the moment of a request.
#[derive(Debug, Clone)]
pub struct Backend {
    /// Its state.
    pub state: BackendState,
    /// Where it is reached. `None` unless it is ready.
    pub target: Option<Target>,
    /// What it speaks, as its `service.json` states.
    pub api: ServiceApi,
    /// The engine's adapter in the release, when the release has one for it. `None`: it has
    /// none, and `api` is the statement.
    pub adapter: Option<AdapterDefinition>,
}

/// The instances, as the server knows them. Asked once per request, never cached.
///
/// The five questions after `lookup` are M6's (D-F11-70); each has the answer of a backend of
/// M3, which loads nothing and holds nothing.
pub trait Backends: Send + Sync {
    /// The instance `service` now. `None`: nothing is registered under that id.
    fn lookup(&self, service: ServiceId) -> Option<Backend>;

    /// The named workflow of this instance, from the same verified release as its
    /// registration. No filesystem lookup. A declared workflow must be available.
    fn workflow(&self, _service: ServiceId, _path: &str) -> Option<std::sync::Arc<[u8]>> {
        None
    }

    /// Starts `service` and answers at once with a ticket that completes when the start has
    /// ended, ready or failed (F10, D-F10-94).
    fn load(&self, _service: ServiceId) -> LoadTicket {
        LoadTicket::done(Err(LoadFailure { code: None }))
    }

    /// Stops `service` and answers at once with a ticket that completes when its release has
    /// (F10, D-F10-93).
    fn unload(&self, _service: ServiceId) -> ReleaseTicket {
        ReleaseTicket::done(Released { observed: true })
    }

    /// What the instances hold, per device (F10, D-F10-92), as their owner last saw it.
    fn held(&self) -> HeldMemory {
        HeldMemory::default()
    }

    /// The claim of `service` as its record holds it. `None`: its definition claims nothing.
    fn claim(&self, _service: ServiceId) -> Option<MemoryClaim> {
        None
    }

    /// What the machine has free now on each of `devices`, for the administrator's view only.
    fn free(&self, devices: &[String]) -> Vec<DeviceFree> {
        devices
            .iter()
            .map(|device| DeviceFree {
                device: device.clone(),
                free_bytes: None,
            })
            .collect()
    }
}
