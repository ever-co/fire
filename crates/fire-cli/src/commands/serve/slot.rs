// SPDX-License-Identifier: Apache-2.0
//! The engines of `fire serve`, as the router, the control plane and the `Host` share them
//! (spec F12, D-F12-39, D-F12-68).
//!
//! The thread that owns the supervisor ([`Engines`]) is started for what `active.json` names. A
//! run the page carries stops it before the run's first start — the run's plan replaces the
//! configuration, and two copies of one model in memory are what no memory plan allows for — and
//! when the run, or an undo, ends, `active.json` is read again and what it names now is started,
//! as at start. The router and the control plane hold this slot, not the thread, so they see the
//! engines of now.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};
use std::time::Instant;

use fire_router::{Backend, Backends, LoadTicket, ReleaseTicket, Router};
use fire_server::ServedModel;
use fire_state::{RelPath, StateDir, StateLock, layout};
use fire_types::ServiceId;
use fire_types::endpoint::{ActiveConfig, ResidencyView};
use fire_types::measure::DeviceFree;
use fire_types::service::{HeldMemory, MemoryClaim, ServiceStatus};

use super::engines::{Engines, Pace, SlotReport};
use crate::build_info;
use crate::exit::CliError;

/// The engines of now: none, or the thread started for the configuration of now.
pub(crate) struct EngineSlot {
    root: PathBuf,
    port: u16,
    asked: &'static AtomicBool,
    router: OnceLock<Arc<Router>>,
    current: Mutex<Option<Engines>>,
}

impl EngineSlot {
    /// Starts what `active` names, when it names a slot: the lock is taken here with the port the
    /// server listens on (D-F12-42), and kept by this process from then on (D-F12-60).
    pub(crate) fn start(
        root: &Path,
        port: u16,
        active: Option<&ActiveConfig>,
        asked: &'static AtomicBool,
    ) -> Result<Arc<Self>, CliError> {
        let slot = Arc::new(Self {
            root: root.to_path_buf(),
            port,
            asked,
            router: OnceLock::new(),
            current: Mutex::new(None),
        });
        if let Some(active) = active.filter(|active| !active.slots.is_empty()) {
            let lock = slot.lock()?;
            let engines = Engines::start(
                root,
                lock,
                active,
                fire_engines::Limits::default(),
                Pace::default(),
                asked,
            )
            .map_err(|error| CliError {
                code: crate::exit::ExitCode::Failed,
                message: format!("the engines could not be started: {error}"),
                holder_pid: None,
                reason: None,
            })?;
            *slot.engines() = Some(engines);
        }
        Ok(slot)
    }

    /// The router of the server, told of the configuration whenever it is read again; and the
    /// engines' second thread, the ticker, which calls the router's tick every `tend` until the
    /// server is asked to end (spec F12, D-F12-101). It holds the router weakly and nothing else.
    pub(crate) fn attach(&self, router: Arc<Router>) {
        let ticking: Weak<Router> = Arc::downgrade(&router);
        let _ = self.router.set(router);
        let asked = self.asked;
        let tend = Pace::default().tend;
        let _ = std::thread::Builder::new()
            .name("fire-serve-ticker".to_owned())
            .spawn(move || {
                while !asked.load(Ordering::SeqCst) {
                    std::thread::park_timeout(tend);
                    let Some(router) = ticking.upgrade() else {
                        return;
                    };
                    router.tick(Instant::now());
                }
            });
    }

    /// The router of the server, once it is attached.
    pub(crate) fn router(&self) -> Option<Arc<Router>> {
        self.router.get().cloned()
    }

    /// The instances of now, for a question asked outside the lock: a question to the thread
    /// waits a bounded time, and a stop or a reload must not wait behind it.
    fn now(&self) -> Option<Arc<dyn Backends>> {
        self.engines().as_ref().map(Engines::backends)
    }

    /// The lock: this process's, or taken now and kept (D-F12-60).
    fn lock(&self) -> Result<Arc<StateLock>, CliError> {
        if let Some(lock) = crate::writer::held() {
            return Ok(lock);
        }
        let lock = Arc::new(StateLock::acquire_listening(
            &self.root,
            "serve",
            build_info::VERSION,
            self.port,
        )?);
        crate::writer::hold(Arc::clone(&lock));
        Ok(lock)
    }

    fn engines(&self) -> std::sync::MutexGuard<'_, Option<Engines>> {
        self.current.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Every configured slot, as the first line states them.
    pub(crate) fn slots(&self) -> Vec<SlotReport> {
        self.engines()
            .as_ref()
            .map(|engines| engines.slots().to_vec())
            .unwrap_or_default()
    }

    /// Stops every instance this server supervises (D-F12-68). The endpoint answers for those
    /// models that they are not running, until [`EngineSlot::reload`].
    pub(crate) fn stop(&self) {
        let stopped = self.engines().take();
        drop(stopped);
    }

    /// Reads `active.json` again and starts what it names now (D-F12-68): the new configuration
    /// after a publish, the old one otherwise, nothing when nothing is set up.
    pub(crate) fn reload(&self) {
        self.stop();
        // A process asked to end starts nothing again (D-F12-84).
        if self.asked.load(std::sync::atomic::Ordering::SeqCst) {
            return;
        }
        let active: Option<ActiveConfig> = RelPath::new(layout::files::ACTIVE)
            .ok()
            .and_then(|place| StateDir::new(&self.root).read_json(&place).ok().flatten());
        if let Some(router) = self.router.get() {
            router.set_active(active.clone());
        }
        let Some(active) = active.filter(|active| !active.slots.is_empty()) else {
            return;
        };
        let Ok(lock) = self.lock() else {
            return;
        };
        if let Ok(engines) = Engines::start(
            &self.root,
            lock,
            &active,
            fire_engines::Limits::default(),
            Pace::default(),
            self.asked,
        ) {
            *self.engines() = Some(engines);
        }
    }
}

impl Backends for EngineSlot {
    fn lookup(&self, service: ServiceId) -> Option<Backend> {
        // Taken out under the lock, asked outside it: a question to the thread waits a bounded
        // time, and a stop or a reload must not wait behind it.
        self.now()?.lookup(service)
    }

    fn workflow(&self, service: ServiceId, path: &str) -> Option<Arc<[u8]>> {
        self.now()?.workflow(service, path)
    }

    fn load(&self, service: ServiceId) -> LoadTicket {
        match self.now() {
            Some(backends) => backends.load(service),
            None => LoadTicket::done(Err(fire_router::LoadFailure { code: None })),
        }
    }

    fn unload(&self, service: ServiceId) -> ReleaseTicket {
        match self.now() {
            Some(backends) => backends.unload(service),
            None => ReleaseTicket::done(fire_router::Released { observed: true }),
        }
    }

    fn held(&self) -> HeldMemory {
        self.now()
            .map(|backends| backends.held())
            .unwrap_or_default()
    }

    fn claim(&self, service: ServiceId) -> Option<MemoryClaim> {
        self.now()?.claim(service)
    }

    fn free(&self, devices: &[String]) -> Vec<DeviceFree> {
        match self.now() {
            Some(backends) => backends.free(devices),
            None => devices
                .iter()
                .map(|device| DeviceFree {
                    device: device.clone(),
                    free_bytes: None,
                })
                .collect(),
        }
    }
}

impl fire_server::Engines for EngineSlot {
    fn services(&self) -> Vec<ServiceStatus> {
        self.engines()
            .as_ref()
            .map(|engines| engines.told().services())
            .unwrap_or_default()
    }

    fn models(&self) -> Vec<ServedModel> {
        self.engines()
            .as_ref()
            .map(|engines| engines.told().models())
            .unwrap_or_default()
    }

    fn residency(&self) -> Option<ResidencyView> {
        Some(self.router.get()?.residency())
    }

    fn samples(&self) -> Vec<(fire_types::ServiceId, fire_types::measure::ProcessSample)> {
        self.engines()
            .as_ref()
            .map(|engines| engines.told().samples())
            .unwrap_or_default()
    }
}
