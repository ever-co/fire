// SPDX-License-Identifier: Apache-2.0
//! The run's own model endpoint (spec F09, D-F09-56; spec F11, D-F11-26).
//!
//! From the benchmark state on, a run serves the configuration it is proving on a loopback
//! port the system chooses: F12's server with F11's router mounted on it, opened by a key the
//! run makes in memory and that is gone with it. What a client of Fire would ask — a
//! generation — the run asks there, as a client, and not of the engine's own port.
//!
//! **Who owns the engines.** The executor does, on the thread that carries the run, and
//! nothing here does. The router's view of an instance is what the executor *said* of it:
//! where it listens and the secret of its start, written into a map when a start gives them
//! and taken out when the instance stops. The server's threads read that map. No handle to
//! the supervisor leaves the executor, so there is no second owner to keep in step.
//!
//! **A plan of several slots** (spec F09, D-F09-124, D-F09-125): the endpoint is given the
//! plan's budgets, so its router holds a residency manager over the run's slots. A load or an
//! unload the manager decides is an ask on a queue, answered at once with its ticket; the
//! executor's thread carries the asks while a client of the endpoint waits
//! (`fire_recipe::exec::while_serving`), and completes the tickets.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fire_agent::execute;
use fire_engines::Upstream;
use fire_kb::Release;
use fire_recipe::exec::{Asked, EngineAsk, Loader, RunEndpoint, Through};
use fire_router::keys::RunKey;
use fire_router::{
    Backend, BackendState, Backends, LoadFailure, LoadTicket, ReleaseTicket, Released, Router,
    Target,
};
use fire_server::{BuildInfo, DataPlane, Limits, Server, ServerConfig, ServerHandle};
use fire_state::RunHandle;
use fire_types::action::Action;
use fire_types::endpoint::DeviceBudget;
use fire_types::recipe::{HttpMethod, HttpRequest};
use fire_types::service::{AdapterDefinition, HeldMemory, MemoryClaim, ServiceApi};
use fire_types::{KbRef, Plan, ServiceId, Timestamp};

use crate::build_info;
use crate::exit::CliError;

/// What never changes about an instance once it is registered: what it speaks, its adapter,
/// and its claim (spec F11, D-F11-70).
type Known = (ServiceApi, Option<AdapterDefinition>, Option<MemoryClaim>);

/// What the owner of the engines last said of each instance, and what never changes about
/// one once it is registered.
struct Said {
    targets: Mutex<BTreeMap<ServiceId, Target>>,
    known: Mutex<BTreeMap<ServiceId, Known>>,
    /// What the instances hold, as the executor last said it (D-F09-125).
    held: Mutex<HeldMemory>,
    /// Where the loads and unloads the manager asks are put, for the executor's thread.
    asks: Mutex<Sender<EngineAsk>>,
}

impl Said {
    fn new(asks: Sender<EngineAsk>) -> Self {
        Self {
            targets: Mutex::default(),
            known: Mutex::default(),
            held: Mutex::default(),
            asks: Mutex::new(asks),
        }
    }

    fn knows(&self, service: ServiceId) -> bool {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&service)
    }

    /// Puts `ask` on the executor's queue. `false`: nobody is there to take it.
    fn ask(&self, ask: EngineAsk) -> bool {
        self.asks
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .send(ask)
            .is_ok()
    }
}

impl Backends for Said {
    fn lookup(&self, service: ServiceId) -> Option<Backend> {
        let (api, adapter, _) = self
            .known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&service)?
            .clone();
        let target = self
            .targets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&service)
            .cloned();
        Some(Backend {
            state: if target.is_some() {
                BackendState::Ready
            } else {
                BackendState::NotRunning
            },
            target,
            api,
            adapter,
        })
    }

    fn load(&self, service: ServiceId) -> LoadTicket {
        if !self.knows(service) {
            return LoadTicket::done(Err(LoadFailure { code: None }));
        }
        let (ticket, completion) = LoadTicket::new();
        // An executor that is not there drops the completion with the ask: nobody loaded it.
        self.ask(EngineAsk::Load {
            service,
            done: Box::new(move |outcome| {
                completion.complete(outcome.map_err(|code| LoadFailure { code }));
            }),
        });
        ticket
    }

    fn unload(&self, service: ServiceId) -> ReleaseTicket {
        if !self.knows(service) {
            return ReleaseTicket::done(Released { observed: true });
        }
        let (ticket, completion) = ReleaseTicket::new();
        self.ask(EngineAsk::Unload {
            service,
            done: Box::new(move |observed| completion.complete(Released { observed })),
        });
        ticket
    }

    fn held(&self) -> HeldMemory {
        self.held
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn claim(&self, service: ServiceId) -> Option<MemoryClaim> {
        self.known
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&service)?
            .2
            .clone()
    }
}

/// Where the endpoint stands.
enum Open {
    /// The run has not reached the state that opens it.
    NotYet,
    /// It is serving.
    Serving {
        server: ServerHandle,
        router: Arc<Router>,
        /// The model each instance serves, as the endpoint names it.
        models: BTreeMap<ServiceId, KbRef>,
        /// The instances the endpoint loads on demand (D-F09-124).
        on_demand: Vec<ServiceId>,
    },
    /// It could not be opened. A run cannot prove itself without it.
    Failed(String),
    /// The run has ended.
    Closed,
}

/// The run's own model endpoint.
pub(crate) struct Endpoint<'a> {
    root: &'a Path,
    release: &'a Release,
    plan: &'a Plan,
    actions: &'a [Action],
    handle: &'a RunHandle<'a>,
    /// What the plan may hold on each device: the residency manager's budget (D-F09-124).
    devices: Vec<DeviceBudget>,
    key: RunKey,
    said: Arc<Said>,
    /// The asks the manager made, for the executor's thread to carry (D-F09-125).
    asked: Mutex<Receiver<EngineAsk>>,
    open: RefCell<Open>,
}

/// The engine's adapter in the release. `None`: the release has none for it, and the
/// instance's own `api` is the statement (spec F11, D-F11-13).
fn adapter_of(release: &Release, engine: &KbRef) -> Option<AdapterDefinition> {
    let entry = release
        .adapters()
        .items
        .iter()
        .find(|entry| entry.engine == engine.as_str())?;
    let object = entry.adapter.clone().into_iter().collect();
    serde_json::from_value(serde_json::Value::Object(object)).ok()
}

impl<'a> Endpoint<'a> {
    /// An endpoint for a run, not yet open. Its key is made here, in memory.
    pub(crate) fn new(
        root: &'a Path,
        release: &'a Release,
        (plan, devices): (&'a Plan, Vec<DeviceBudget>),
        actions: &'a [Action],
        handle: &'a RunHandle<'a>,
    ) -> Result<Self, CliError> {
        let (asks, asked) = mpsc::channel();
        Ok(Self {
            root,
            release,
            plan,
            actions,
            handle,
            devices,
            key: RunKey::new()?,
            said: Arc::new(Said::new(asks)),
            asked: Mutex::new(asked),
            open: RefCell::new(Open::NotYet),
        })
    }

    /// Opens the endpoint, once: the configuration the run is proving — the plan's slots with
    /// the instances the run registered — behind a router, on a port the system chooses.
    pub(crate) fn open(&self) {
        if !matches!(*self.open.borrow(), Open::NotYet) {
            return;
        }
        let opened = self.bind().unwrap_or_else(Open::Failed);
        *self.open.borrow_mut() = opened;
    }

    fn bind(&self) -> Result<Open, String> {
        let journal = self
            .handle
            .read_journal()
            .map_err(|error| error.to_string())?
            .0;
        let instances = execute::instances(self.actions, &journal);
        // The router reads the slots and their instances, and no knob of a tuning. A plan of
        // several slots gives it the plan's budgets, so it holds a residency manager over the
        // run's slots; nothing ticks in a run, so no slot is unloaded for being idle (D-F09-124).
        let mut active = execute::active_config(
            self.plan,
            Timestamp::now(),
            &instances,
            &std::collections::BTreeMap::new(),
            self.devices.clone(),
        );
        active.residency = None;
        let on_demand = active
            .slots
            .iter()
            .filter(|slot| !slot.resident && !active.devices.is_empty())
            .map(|slot| slot.service_id)
            .collect();
        // A video is measured as a job, which needs a store (D-F09-124; F11, D-F11-98).
        let jobs = active.slots.iter().any(|slot| slot.slot == "video");
        {
            let mut known = self
                .said
                .known
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            for instance in &instances {
                known.insert(
                    instance.service_id,
                    (
                        instance.spec.api.clone(),
                        adapter_of(self.release, &instance.spec.engine),
                        instance.spec.claim.clone(),
                    ),
                );
            }
        }
        let models = active
            .slots
            .iter()
            .map(|slot| (slot.service_id, slot.model.clone()))
            .collect();
        let mut router = Router::new(
            Some(active),
            Arc::clone(&self.said) as Arc<dyn Backends>,
            fire_router::Limits::default(),
        );
        if jobs {
            router = router.with_jobs(self.root);
        }
        let router = Arc::new(router);
        // Bound with exclusive use of the port, as every listener of Fire is.
        let listener =
            fire_engines::net::loopback_listener(0).map_err(|error| error.to_string())?;
        let server = Server::bind_on(
            listener,
            ServerConfig {
                root: self.root.to_path_buf(),
                port: 0,
                build: BuildInfo {
                    version: build_info::VERSION.to_owned(),
                    commit: build_info::COMMIT.to_owned(),
                    target: build_info::TARGET.to_owned(),
                    profile: build_info::PROFILE.to_owned(),
                    channel: build_info::channel(),
                },
                limits: Limits::default(),
                log: None,
            },
        )
        .map_err(|error| CliError::from(error).message)?
        .with_data_plane(DataPlane {
            router: Arc::clone(&router),
            run_key: Some(self.key.clone()),
            // This server owns no engine: the executor does, and says of them what the
            // router needs. Its control plane is told of none.
            engines: Arc::new(fire_server::NoEngines),
        })
        .spawn()
        .map_err(|error| error.to_string())?;
        Ok(Open::Serving {
            server,
            router,
            models,
            on_demand,
        })
    }

    /// Where a client asks for `service`'s model: the endpoint's port, the run's key and the
    /// model's name. `None`: the endpoint is not serving, or the instance is not one it
    /// serves.
    pub(crate) fn through_of(&self, service: ServiceId) -> Option<(u16, String, KbRef)> {
        match &*self.open.borrow() {
            Open::Serving { server, models, .. } => Some((
                server.port(),
                self.key.text().expose().to_owned(),
                models.get(&service)?.clone(),
            )),
            _ => None,
        }
    }

    /// The endpoint's router, for a client that runs on a thread of its own (D-F09-125).
    /// `None`: the endpoint is not serving.
    pub(crate) fn router(&self) -> Option<Arc<Router>> {
        match &*self.open.borrow() {
            Open::Serving { router, .. } => Some(Arc::clone(router)),
            _ => None,
        }
    }

    /// Whether the endpoint loads `service` on demand (D-F09-124).
    pub(crate) fn on_demand(&self, service: ServiceId) -> bool {
        match &*self.open.borrow() {
            Open::Serving { on_demand, .. } => on_demand.contains(&service),
            _ => false,
        }
    }

    /// How many instances other than `service` are ready now: the engines a measurement of it
    /// had beside it (the knowledge base's D-K07-30; spec F09, D-F09-126).
    pub(crate) fn beside(&self, service: ServiceId) -> u32 {
        let targets = self
            .said
            .targets
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let others = targets.keys().filter(|held| **held != service).count();
        u32::try_from(others).unwrap_or(u32::MAX)
    }

    /// Closes the endpoint: the run has ended, and its key ends with it.
    pub(crate) fn close(&self) {
        if let Open::Serving { server, .. } = self.open.replace(Open::Closed) {
            server.stop();
        }
    }
}

impl RunEndpoint for Endpoint<'_> {
    fn serving(&self, service: ServiceId, upstream: Option<&Upstream>) {
        let mut targets = self
            .said
            .targets
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        match upstream {
            Some(upstream) => {
                targets.insert(
                    service,
                    Target {
                        port: upstream.port,
                        secret: upstream.secret.clone(),
                    },
                );
            }
            None => {
                targets.remove(&service);
            }
        }
    }

    fn holding(&self, held: &HeldMemory) {
        held.clone_into(
            &mut self
                .said
                .held
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
    }

    fn take_ask(&self, wait: Duration) -> Option<EngineAsk> {
        self.asked
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .recv_timeout(wait)
            .ok()
    }

    fn loader(&self, service: ServiceId) -> Option<Loader> {
        if !self.on_demand(service) {
            return None;
        }
        let router = self.router()?;
        let model = self.through_of(service)?.2;
        let said = Arc::clone(&self.said);
        Some(Box::new(move || {
            load_through(&router, &said, service, model.as_str())
        }))
    }

    fn asked(&self, service: ServiceId, request: &HttpRequest) -> Asked {
        match &*self.open.borrow() {
            // Before the run has an endpoint, and after: the instance is asked.
            Open::NotYet | Open::Closed => Asked::Instance,
            Open::Failed(reason) => Asked::Unavailable(format!(
                "the run's own model endpoint could not be opened: {reason}"
            )),
            Open::Serving {
                server,
                router,
                models,
                ..
            } => {
                let method = match request.method {
                    HttpMethod::Get => "GET",
                    HttpMethod::Head => "HEAD",
                    HttpMethod::Post => "POST",
                };
                // A path the model endpoint serves, with the method it takes it by: what a
                // client of Fire asks. Any other path is the engine's own.
                let served = matches!(
                    router.route_of(method, &request.path),
                    fire_router::Routed::Served(_)
                );
                match models.get(&service) {
                    Some(model) if served => Asked::Endpoint(Through {
                        port: server.port(),
                        key: self.key.text().expose().to_owned(),
                        model: model.clone(),
                    }),
                    _ => Asked::Instance,
                }
            }
        }
    }
}

/// The load of `service`, the model `model`, through the router's residency manager, as the
/// admin's load is (spec F11, D-F11-74; F09, D-F09-126): it waits until the load has ended, and
/// says why the instance is not ready when it is not.
fn load_through(
    router: &Router,
    said: &Said,
    service: ServiceId,
    model: &str,
) -> Result<(), String> {
    router
        .begin_load(model)
        .and_then(|()| router.load(model))
        .map_err(|reason| reason.as_str().to_owned())?;
    let ready = said
        .targets
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains_key(&service);
    if ready {
        return Ok(());
    }
    // The view keeps why: the manager's refusal, or the start's own code.
    let view = router.residency();
    let instance = view
        .instances
        .iter()
        .find(|instance| instance.service_id == service);
    let why = instance
        .and_then(|instance| {
            let refused = instance
                .load_refused
                .map(|reason| reason.as_str().to_owned());
            refused.or_else(|| instance.start_error.map(|code| code.as_str().to_owned()))
        })
        .unwrap_or_else(|| "LOAD_FAILED".to_owned());
    Err(why)
}

impl Endpoint<'_> {
    /// A load of `service` through the endpoint's manager, for a caller that runs it on a thread
    /// of its own while the executor carries the asks (D-F09-125, D-F09-126). `None`: the
    /// endpoint does not load it.
    pub(crate) fn load_of(&self, service: ServiceId) -> Option<Loader> {
        RunEndpoint::loader(self, service)
    }
}
