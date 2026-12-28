// SPDX-License-Identifier: Apache-2.0
//! `service` and `http_check`: this crate resolves, the supervisor acts (spec F04, D-F04-35
//! and D-F04-36).
//!
//! A recipe names a service **definition**; `register` makes an **instance** of it, and every
//! later action of the run that names the definition means that instance. Starting, stopping
//! and asking an instance are the supervisor's (F10): this module hands it a resolved
//! instance, a cancel flag and nothing else, and never creates a process or opens a
//! connection of its own. The port an engine listens on and the secret it is started with
//! are the supervisor's too. Neither is in an action, in a journal line or in anything this
//! module writes.

use std::collections::BTreeMap;
use std::io;
use std::time::Duration;

use fire_engines::{
    FormValue, NotSeen, Purpose, ReleaseFiles, RequestBody, Supervisor, SupervisorError,
};
use fire_kb::Release;
use fire_net::loopback::{self, LoopbackError, LoopbackLimits, LoopbackMethod, LoopbackRequest};
use fire_state::{StateDir, StateLock};
use fire_types::action::{Action, JsonTest, ResolvedHttpExpect};
use fire_types::recipe::{
    ArtifactRef, HttpMethod, HttpRequest, MultipartValue, ServiceOp, Written,
};
use fire_types::service::{HeldMemory, Lifecycle, ServiceSpec, ServiceState, Switch};
use fire_types::{
    ActionCode, JournalKind, KbRef, Object, OwnedKind, OwnershipChange, RunId, ServiceId,
    StepResult, UndoAction, UndoRecord,
};
use serde_json::{Value, json};

use super::inverse::failed;
use super::recorder::History;
use super::{End, Executor, Hands, object, placed, stopped};
use crate::effects::Stopped;

/// The folder the supervisor keeps an instance in, relative to the state root.
const SERVICES: &str = "services";
/// The names an instance is written down under, in the `result` line of its `register`.
const SERVICE_ID: &str = "service_id";
const DEFINITION: &str = "definition";
const SLOT: &str = "slot";
/// The name under which a check's result says that it was asked of the run's own endpoint.
const THROUGH: &str = "through";
/// The name under which a service action's result says which operation it was.
const OP: &str = "op";
/// The name under which an `unregister` says which instance is gone.
const UNREGISTERED: &str = "unregistered";

/// The files of the verified release a run was resolved from, as a start reads them: the
/// body of a probe, by the path the release's manifest lists it under, and nothing else.
pub(crate) struct ReleaseOf<'a>(pub(crate) &'a Release);

impl ReleaseFiles for ReleaseOf<'_> {
    fn body(&self, release: u64, path: &str) -> io::Result<Vec<u8>> {
        if release != self.0.release() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the instance was registered from another release than the one this run holds",
            ));
        }
        self.0.file(path).map(<[u8]>::to_vec).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::NotFound,
                "the release's manifest lists no such file",
            )
        })
    }

    fn artifact(&self, release: u64, artifact: &str) -> io::Result<Vec<u8>> {
        if release != self.0.release() {
            return Err(io::Error::new(
                io::ErrorKind::NotFound,
                "the instance was registered from another release than the one this run holds",
            ));
        }
        shipped(self.0, artifact)
    }
}

/// The bytes of an artifact the release ships in its bundle, checked against its pin (spec
/// F04, D-F04-152; F10, D-F10-97): a file a form sends.
pub(crate) fn shipped(release: &Release, artifact: &str) -> io::Result<Vec<u8>> {
    let missing = |why: &str| io::Error::new(io::ErrorKind::NotFound, why.to_owned());
    let entry = release
        .artifact(artifact)
        .ok_or_else(|| missing("the release pins no such artifact"))?;
    let path = entry
        .bundle_path
        .as_deref()
        .ok_or_else(|| missing("the artifact is not shipped in the release"))?;
    let bytes = release
        .file(path)
        .ok_or_else(|| missing("the release's manifest lists no such file"))?;
    if bytes.len() as u64 != entry.pin.bytes
        || !fire_kb::verify::sha256_hex(bytes).eq_ignore_ascii_case(&entry.pin.sha256)
    {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the shipped file is not the one its pin names",
        ));
    }
    Ok(bytes.to_vec())
}

/// No release: what a stop and an unregister read of one.
struct NoRelease;

impl ReleaseFiles for NoRelease {
    fn body(&self, _release: u64, _path: &str) -> io::Result<Vec<u8>> {
        Err(io::Error::new(
            io::ErrorKind::NotFound,
            "no release is held: nothing is started here",
        ))
    }
}

static NO_RELEASE: NoRelease = NoRelease;

/// The run's own model endpoint, as the executor is told of it (spec F09, D-F09-56).
///
/// The executor owns the supervisor, and nobody else does. What a router in front of the
/// run's instances needs of one — where it listens, and the secret it was started with — the
/// executor **says** here, on its own thread, each time a start gives them and each time an
/// instance stops. So a router reaches an engine without reaching the supervisor: it is
/// handed what the owner said, and holds no handle to anything that starts or stops one.
pub trait RunEndpoint {
    /// An instance of this run, as it is now: where it listens and the secret of this start
    /// when it is ready, and `None` when nothing of it is running.
    fn serving(&self, service: ServiceId, upstream: Option<&fire_engines::Upstream>);

    /// Where a check of the instance `service` is asked.
    fn asked(&self, service: ServiceId, request: &HttpRequest) -> Asked;

    /// What the run's instances hold now, as the supervisor says it after each start and stop:
    /// what the endpoint's residency manager fits a load against (spec F09, D-F09-125).
    fn holding(&self, _held: &HeldMemory) {}

    /// The next load or unload the endpoint's residency manager asks of the engines the
    /// executor owns, waited for at most `wait` (D-F09-125). `None`: none was asked.
    fn take_ask(&self, _wait: Duration) -> Option<EngineAsk> {
        None
    }

    /// For an instance the endpoint loads on demand: its load through the endpoint's residency
    /// manager, as the admin's load is (the token, the fit, the room), to be run on a thread of
    /// its own while the executor carries the asks it makes (D-F09-129). `None`: the endpoint
    /// does not load this instance.
    fn loader(&self, _service: ServiceId) -> Option<Loader> {
        None
    }
}

/// What the run's own endpoint asks of the engines the executor owns (spec F09, D-F09-125): the
/// executor carries it out on its own thread, and hands the outcome to `done`, which completes
/// the ticket the endpoint answered with.
pub enum EngineAsk {
    /// Start the instance; `done` is told the start's code when it failed.
    Load {
        /// The instance.
        service: ServiceId,
        /// Told how the start ended.
        done: Box<dyn FnOnce(Result<(), Option<fire_types::service::StartError>>) + Send>,
    },
    /// Stop the instance and wait for its release; `done` is told whether the release was seen.
    Unload {
        /// The instance.
        service: ServiceId,
        /// Told whether the memory was seen given back.
        done: Box<dyn FnOnce(bool) + Send>,
    },
}

impl std::fmt::Debug for EngineAsk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Load { service, .. } => f.debug_tuple("Load").field(service).finish(),
            Self::Unload { service, .. } => f.debug_tuple("Unload").field(service).finish(),
        }
    }
}

/// A load through the run's own endpoint, made where the executor cannot wait for it itself.
/// `Err`: why the endpoint did not load it.
pub type Loader = Box<dyn FnOnce() -> Result<(), String> + Send>;

/// Runs `work` — a client of the run's own endpoint — on a thread of its own, and carries the
/// loads and unloads the endpoint asks on this thread until it is done (spec F09, D-F09-125). The
/// executor's thread is the one that starts engines, so a client that waited for a load on it
/// would wait for ever. `slice` is how long it waits for an ask at a time
/// ([`crate::Limits::ask_slice`]).
pub fn while_serving<T: Send>(
    engines: &mut dyn Engaged,
    (cancel, slice): (&std::sync::atomic::AtomicBool, Duration),
    work: impl FnOnce() -> T + Send,
) -> T {
    std::thread::scope(|scope| {
        let client = scope.spawn(work);
        while !client.is_finished() {
            engines.pump(slice, cancel);
        }
        // What was asked as the client ended is carried too.
        while engines.pump(Duration::ZERO, cancel) {}
        client
            .join()
            .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
    })
}

/// Where an `http_check` is asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// Of the instance, on its own port, with its own secret: a path only the engine has.
    Instance,
    /// Of the run's own model endpoint, as a client of Fire would ask it.
    Endpoint(Through),
    /// It is a request for the model endpoint, and the endpoint is not there to take it. The
    /// check fails with the reason: it is never asked of the instance instead.
    Unavailable(String),
}

/// A request that goes through the run's own model endpoint.
#[derive(Clone, PartialEq, Eq)]
pub struct Through {
    /// The loopback port the endpoint listens on.
    pub port: u16,
    /// The key the run made for itself, presented as a client presents one.
    pub key: String,
    /// The model the request names: the slot's, as the endpoint serves it.
    pub model: KbRef,
}

impl std::fmt::Debug for Through {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Through")
            .field("model", &self.model)
            .finish_non_exhaustive()
    }
}

/// The engines of one call of the executor: the supervisor, opened by the first action that
/// needs it and shut down when the call ends, and the instance this run registered for each
/// definition and slot (spec F09, D-F09-54).
pub(crate) struct Engines<'s> {
    dir: &'s StateDir,
    lock: &'s StateLock,
    files: &'s dyn ReleaseFiles,
    limits: fire_engines::Limits,
    supervisor: Option<Supervisor<'s>>,
    instances: BTreeMap<(String, String), ServiceId>,
    /// The run's own model endpoint, when the run has one.
    endpoint: Option<&'s dyn RunEndpoint>,
    /// What each start of this call measured of the instance's load (D-F10-25).
    loads: BTreeMap<ServiceId, fire_types::measure::LoadReport>,
    /// The run's way to a container runtime, handed to the supervisor for an instance that
    /// runs as a container (spec F10, D-F10-101).
    containers: Option<&'s dyn crate::Containers>,
    /// The readings of free memory the run was handed, which the supervisor checks a claim
    /// against before a start (spec F10, D-F10-140). `None`: the probe's.
    memory: Option<&'s dyn crate::FreeMemory>,
}

/// The cards' free memory of a run's readings, as the supervisor asks for it.
struct CardsOf<'m>(&'m dyn crate::FreeMemory);

impl fire_engines::DeviceMemoryReader for CardsOf<'_> {
    fn free(&self) -> Result<BTreeMap<String, u64>, String> {
        self.0.cards()
    }
}

/// The engines of a call, as the run's own work in a state sees them (D-F09-68): which
/// instances this run holds, and a window over the machine's load with an instance's own
/// share taken out — and, for a tuning, an instance started from another configuration of
/// itself, put back, and its record replaced by the configuration kept (spec F06, D-F06-41;
/// spec F10, D-F10-61). No handle to the supervisor leaves the executor: every start goes
/// through the one it owns, and is said to the run's own endpoint as an action's start is.
pub trait Engaged {
    /// The instances this run registered, by their slot.
    fn instances(&self) -> Vec<(String, ServiceId)>;
    /// Begins a window over the machine's load, naming the instance whose own share is
    /// taken out of it.
    fn load_begin(&mut self, of: Option<ServiceId>) -> fire_engines::LoadMark;
    /// Ends the window `mark` began.
    fn load_end(
        &mut self,
        mark: &fire_engines::LoadMark,
        of: Option<ServiceId>,
    ) -> fire_types::measure::LoadSample;
    /// What the start of `of` in this call measured of its load. `None`: it was not
    /// started in this call.
    fn load_report(&self, of: ServiceId) -> Option<fire_types::measure::LoadReport>;
    /// What the record of `of` holds now. `None`: no such instance.
    fn spec(&mut self, of: ServiceId) -> Option<ServiceSpec>;
    /// Stops `of` and starts it again, once, from `spec` in place of its record: a trial of a
    /// tuning. `spec` is placed already (`placed`). `Err`: the start failed or was refused,
    /// with its code and what was found; nothing of it runs.
    fn trial(
        &mut self,
        of: ServiceId,
        spec: &ServiceSpec,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<fire_types::measure::LoadReport, (ActionCode, String)>;
    /// Stops `of` and starts it again from its record.
    fn restart(
        &mut self,
        of: ServiceId,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<fire_types::measure::LoadReport, (ActionCode, String)>;
    /// Stops `of` and replaces its record with `spec`, placed already. The caller has written
    /// down what the record held, with its inverse, first.
    fn retune(&mut self, of: ServiceId, spec: ServiceSpec) -> Result<(), String>;
    /// Carries the next load or unload the run's own endpoint asks, waiting at most `wait` for
    /// one (spec F09, D-F09-125). `false`: none was asked.
    fn pump(&mut self, wait: Duration, cancel: &std::sync::atomic::AtomicBool) -> bool;
    /// Whether `of` is ready now.
    fn ready(&mut self, of: ServiceId) -> bool;
    /// Stops `of` and waits for its release: the unload of a slot loaded on demand (D-F09-126,
    /// D-F09-127). `Ok`: whether the release was seen; `Err`: the stop failed.
    fn unload(&mut self, of: ServiceId) -> Result<bool, String>;
}

impl Engines<'_> {
    /// A start of `of` as a trial or a restart: what it measured, kept as an action's start
    /// keeps it, and said to the run's own endpoint.
    fn started(
        &mut self,
        of: ServiceId,
        done: Result<fire_engines::Started, SupervisorError>,
    ) -> Result<fire_types::measure::LoadReport, (ActionCode, String)> {
        let answer = match done {
            Ok(started) => {
                self.loads.insert(of, started.load.clone());
                Ok(started.load)
            }
            Err(error) => {
                let (code, detail, _) = refused(&error);
                Err((code, detail))
            }
        };
        self.tell(of);
        answer
    }
}

impl Engaged for Engines<'_> {
    fn spec(&mut self, of: ServiceId) -> Option<ServiceSpec> {
        self.supervisor()
            .record(of)
            .map(|record| record.spec.clone())
    }

    fn trial(
        &mut self,
        of: ServiceId,
        spec: &ServiceSpec,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<fire_types::measure::LoadReport, (ActionCode, String)> {
        let done = self.supervisor().restart_as(of, spec, cancel);
        self.started(of, done)
    }

    fn restart(
        &mut self,
        of: ServiceId,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<fire_types::measure::LoadReport, (ActionCode, String)> {
        let done = self.supervisor().restart(of, cancel);
        self.started(of, done)
    }

    fn retune(&mut self, of: ServiceId, spec: ServiceSpec) -> Result<(), String> {
        let done = self.supervisor().retune(of, spec);
        self.tell(of);
        done.map_err(|error| error.to_string())
    }

    fn instances(&self) -> Vec<(String, ServiceId)> {
        self.instances
            .iter()
            .map(|((_, slot), id)| (slot.clone(), *id))
            .collect()
    }

    fn load_begin(&mut self, of: Option<ServiceId>) -> fire_engines::LoadMark {
        self.supervisor().load_begin(of)
    }

    fn load_end(
        &mut self,
        mark: &fire_engines::LoadMark,
        of: Option<ServiceId>,
    ) -> fire_types::measure::LoadSample {
        self.supervisor().load_end(mark, of)
    }

    fn load_report(&self, of: ServiceId) -> Option<fire_types::measure::LoadReport> {
        self.loads.get(&of).cloned()
    }

    fn pump(&mut self, wait: Duration, cancel: &std::sync::atomic::AtomicBool) -> bool {
        let Some(endpoint) = self.endpoint else {
            std::thread::sleep(wait);
            return false;
        };
        let Some(ask) = endpoint.take_ask(wait) else {
            return false;
        };
        match ask {
            EngineAsk::Load { service, done } => {
                // A start of the supervisor's like any other: its readiness, its proof, and what
                // it measured of the load (D-F09-125).
                let outcome = match self.supervisor().load(service, cancel) {
                    Ok(started) => {
                        self.loads.insert(service, started.load);
                        Ok(())
                    }
                    Err(error) => Err(error.start_failure().map(|failure| failure.code)),
                };
                self.tell(service);
                done(outcome);
            }
            EngineAsk::Unload { service, done } => {
                let observed = self
                    .supervisor()
                    .unload(service)
                    .is_ok_and(|released| released.observed);
                self.tell(service);
                done(observed);
            }
        }
        true
    }

    fn ready(&mut self, of: ServiceId) -> bool {
        self.supervisor().upstream(of).is_some()
    }

    fn unload(&mut self, of: ServiceId) -> Result<bool, String> {
        let released = self.supervisor().unload(of);
        self.tell(of);
        released
            .map(|released| released.observed)
            .map_err(|error| error.to_string())
    }
}

impl<'s> Engines<'s> {
    /// The engines of a run, with the instances its journal says it registered.
    pub(crate) fn new(
        dir: &'s StateDir,
        lock: &'s StateLock,
        files: &'s dyn ReleaseFiles,
        limits: fire_engines::Limits,
        history: &History,
    ) -> Self {
        let mut instances = BTreeMap::new();
        for line in &history.journal {
            if line.kind != JournalKind::Result || line.result != Some(StepResult::Ok) {
                continue;
            }
            let text = |name: &str| line.outputs.get(name).and_then(Value::as_str);
            let id = |name: &str| text(name).and_then(|id| id.parse::<ServiceId>().ok());
            if let (Some(service), Some(definition), Some(slot)) =
                (id(SERVICE_ID), text(DEFINITION), text(SLOT))
            {
                instances.insert((definition.to_owned(), slot.to_owned()), service);
            }
            if let Some(gone) = id(UNREGISTERED) {
                instances.retain(|_, held| *held != gone);
            }
        }
        Self {
            dir,
            lock,
            files,
            limits,
            supervisor: None,
            instances,
            endpoint: None,
            loads: BTreeMap::new(),
            containers: None,
            memory: None,
        }
    }

    /// The same engines, saying what they start and stop to the run's own model endpoint.
    pub(crate) fn telling(mut self, endpoint: Option<&'s dyn RunEndpoint>) -> Self {
        self.endpoint = endpoint;
        self
    }

    /// Says how the instance `id` is now to the run's own endpoint.
    fn tell(&mut self, id: ServiceId) {
        if let Some(endpoint) = self.endpoint {
            let upstream = self.supervisor().upstream(id);
            endpoint.serving(id, upstream.as_ref());
            endpoint.holding(&self.supervisor().held());
        }
    }

    /// Engines outside any run: for the inverse of a service action, applied by an undo.
    pub(crate) fn detached(dir: &'s StateDir, lock: &'s StateLock) -> Self {
        Self {
            dir,
            lock,
            files: &NO_RELEASE,
            limits: fire_engines::Limits::default(),
            supervisor: None,
            instances: BTreeMap::new(),
            endpoint: None,
            loads: BTreeMap::new(),
            containers: None,
            memory: None,
        }
    }

    /// The supervisor of this call. It is opened here, by the first action that needs one:
    /// a run with no service never opens it.
    fn supervisor(&mut self) -> &mut Supervisor<'s> {
        let (dir, lock, files, limits) = (self.dir, self.lock, self.files, self.limits.clone());
        let containers = self.containers;
        let memory = self.memory;
        self.supervisor.get_or_insert_with(|| {
            let mut supervisor = Supervisor::open(dir, lock, files, Purpose::Run, limits);
            if let Some(containers) = containers {
                supervisor.run_containers_with(super::InstanceContainers(containers));
            }
            if let Some(memory) = memory {
                supervisor.read_memory_with(move || {
                    let (total_bytes, available_bytes) = memory.system();
                    fire_engines::SystemMemory {
                        total_bytes,
                        available_bytes,
                    }
                });
                supervisor.read_card_memory_with(CardsOf(memory));
            }
            supervisor
        })
    }

    /// The same engines, reading free memory through the run's readings (spec F10, D-F10-140).
    pub(crate) fn measuring(mut self, memory: Option<&'s dyn crate::FreeMemory>) -> Self {
        self.memory = memory;
        self
    }

    /// The same engines, with a way to a container runtime (spec F10, D-F10-101).
    pub(crate) fn reaching(mut self, containers: Option<&'s dyn crate::Containers>) -> Self {
        self.containers = containers;
        self
    }

    /// Stops every instance this call started. A run stops what it started before it ends,
    /// however it ends.
    pub(crate) fn shutdown(&mut self) {
        if let Some(supervisor) = self.supervisor.as_mut() {
            supervisor.shutdown();
        }
        if let Some(endpoint) = self.endpoint {
            for id in self.instances.values() {
                endpoint.serving(*id, None);
            }
            endpoint.holding(&HeldMemory::default());
        }
    }

    fn instance(&self, definition: &KbRef, slot: &str) -> Option<ServiceId> {
        self.instances
            .get(&(definition.as_str().to_owned(), slot.to_owned()))
            .copied()
    }

    /// The inverse of a service action: a stop for a start, an unregister for a register.
    /// One that finds no such instance has nothing to undo, and that is a success.
    pub(crate) fn inverse(
        &mut self,
        operation: ServiceOp,
        service: ServiceId,
    ) -> Result<(), String> {
        let supervisor = self.supervisor();
        let done = match operation {
            ServiceOp::Stop => supervisor.stop(service),
            ServiceOp::Unregister => supervisor.unregister(service),
            _ => return Err(failed("only a stop and an unregister are inverses")),
        };
        match done {
            Ok(()) | Err(SupervisorError::Unknown(_)) => {
                if operation == ServiceOp::Unregister {
                    self.instances.retain(|_, held| *held != service);
                }
                Ok(())
            }
            Err(error) => Err(failed(&error.to_string())),
        }
    }

    /// Unregisters every instance `run` registered that none of `undo` names: what a call
    /// that ended between a register and its undo record left behind (D-F04-59).
    pub(crate) fn sweep(
        &mut self,
        run: RunId,
        undo: &[UndoRecord],
    ) -> Result<Vec<ServiceId>, String> {
        let named: Vec<ServiceId> = undo
            .iter()
            .filter_map(|record| match &record.action {
                UndoAction::Service { service, .. } => Some(*service),
                _ => None,
            })
            .collect();
        let supervisor = self.supervisor();
        let unaccounted: Vec<ServiceId> = supervisor
            .list()
            .into_iter()
            .map(|status| status.service_id)
            .filter(|id| !named.contains(id))
            .filter(|id| {
                supervisor
                    .record(*id)
                    .is_some_and(|record| record.run_id == run)
            })
            .collect();
        for id in &unaccounted {
            self.inverse(ServiceOp::Unregister, *id)?;
        }
        Ok(unaccounted)
    }
}

/// Unregisters every instance `run` registered that none of its undo records names, and says
/// which. An undo calls this before it replays the run's records: a process that ended
/// between a register and its undo record leaves an instance only its own record accounts
/// for (spec F04, D-F04-59).
pub fn unregister_unaccounted(
    dir: &StateDir,
    lock: &StateLock,
    run: RunId,
    undo: &[UndoRecord],
) -> Result<Vec<ServiceId>, String> {
    let mut engines = Engines::detached(dir, lock);
    let swept = engines.sweep(run, undo);
    engines.shutdown();
    swept
}

/// Why the supervisor did not do what it was asked, as an action's failure. A start that
/// failed is its own closed list of codes; everything else is the recipe's, the state root's
/// or the system's.
fn refused(error: &SupervisorError) -> (ActionCode, String, Object) {
    let mut outputs = Object::new();
    let code = match error {
        SupervisorError::Start(failure) => {
            // How the process ended, the system's code, what was claimed: figures and
            // identifiers. The port and the secret are not among them.
            outputs.insert("start".to_owned(), json!(failure));
            ActionCode::from(failure.code)
        }
        SupervisorError::Unknown(_) => ActionCode::ParamUnresolved,
        SupervisorError::State(_) | SupervisorError::Folder(_) => ActionCode::WriteFailed,
        SupervisorError::Launch(_) => ActionCode::SpawnRefused,
        _ => ActionCode::RecipeInvalid,
    };
    (code, error.to_string(), outputs)
}

fn failure(error: &SupervisorError) -> End {
    let (code, detail, outputs) = refused(error);
    let mut end = End::failed(code, detail);
    end.outputs.extend(outputs);
    end
}

/// Carries a `service` action out.
pub(crate) fn service(
    executor: &Executor<'_>,
    engines: &mut Engines<'_>,
    action: &Action,
    what: (ServiceOp, &KbRef, &str, Option<&ServiceSpec>),
    step: u64,
    hands: &mut Hands<'_>,
) -> Result<End, Stopped> {
    let (op, definition, slot, spec) = what;
    if op == ServiceOp::Register {
        return register(
            executor,
            engines,
            action,
            (definition, slot, spec),
            step,
            hands,
        );
    }
    let Some(id) = engines.instance(definition, slot) else {
        return Ok(End::failed(
            ActionCode::ParamUnresolved,
            "this run registered no instance of the definition for the slot",
        ));
    };
    // The operation is in the result too: an event is the reading of one line.
    let held = object(&[(SERVICE_ID, json!(id)), (OP, json!(op))]);
    let end = match op {
        ServiceOp::Start | ServiceOp::Restart => start(engines, action, op, id, step, hands)?,
        ServiceOp::Stop => {
            // Already in the state asked for: nothing runs, and nothing is done.
            if engines.supervisor().upstream(id).is_none() {
                return Ok(End::already(held));
            }
            match engines.supervisor().stop(id) {
                Ok(()) => End::ok(held, None),
                Err(error) => failure(&error),
            }
        }
        ServiceOp::Unregister => match engines.supervisor().unregister(id) {
            Ok(()) => {
                engines.instances.retain(|_, found| *found != id);
                End::ok(object(&[(UNREGISTERED, json!(id))]), None)
            }
            Err(error) => failure(&error),
        },
        ServiceOp::Register => End::failed(
            ActionCode::RecipeInvalid,
            "a register is not made of an instance",
        ),
    };
    // Whatever the operation left of the instance is said to the run's own endpoint.
    engines.tell(id);
    Ok(end)
}

/// `register`: a new instance of a definition, with every value concrete.
fn register(
    executor: &Executor<'_>,
    engines: &mut Engines<'_>,
    action: &Action,
    what: (&KbRef, &str, Option<&ServiceSpec>),
    step: u64,
    hands: &mut Hands<'_>,
) -> Result<End, Stopped> {
    let (definition, slot, spec) = what;
    let Some(spec) = spec else {
        return Ok(End::failed(
            ActionCode::RecipeInvalid,
            "the action states nothing to register",
        ));
    };
    // What an instance's own record does not carry is read from the definition once more,
    // in the verified release: whether Fire runs the process at all, and whether the
    // program is one that replaces its own files.
    match crate::class::definition(executor.setup.release, &spec.engine, definition) {
        Err(why) => return Ok(End::failed(ActionCode::RecipeInvalid, why)),
        Ok(found) => {
            if found.lifecycle != Lifecycle::Managed {
                return Ok(End::failed(
                    ActionCode::LifecycleNotBuilt,
                    "the definition's process is not one Fire starts, and this build starts no other",
                ));
            }
            let updates_itself = found
                .hardening
                .as_ref()
                .is_some_and(|hardening| hardening.self_update == Some(Switch::On));
            if updates_itself {
                return Ok(End::failed(
                    ActionCode::HardeningRefused,
                    "the definition's program replaces its own files, so it would not stay the artifact that was pinned",
                ));
            }
        }
    }
    // Every stored file becomes the path the store answers, now that the file is there
    // (D-F04-45). One the store does not hold is a refusal: nothing stands in its place.
    let spec = match placed(executor.setup.dir, executor.setup.release, spec) {
        Ok(spec) => spec,
        Err(finding) => return Ok(End::failed(finding.code, finding.detail)),
    };
    // The five writes in their order (D-F04-21): the supervisor hands out an id that is
    // nothing yet, the undo record and the ownership line name it, and only then is the
    // instance made. A process that ends between the record and the instance leaves a
    // record that names nothing; its inverse, an unregister of an id nobody has, succeeds
    // and changes nothing.
    let id = engines.supervisor().reserve();
    let record = hands
        .recorder
        .undo(
            action,
            step,
            UndoAction::Service {
                operation: ServiceOp::Unregister,
                service: id,
            },
            None,
        )
        .map_err(stopped)?;
    hands
        .recorder
        .owned(
            OwnedKind::Dir,
            &format!("{SERVICES}/{id}"),
            OwnershipChange::Created,
        )
        .map_err(stopped)?;
    if let Err(error) = engines.supervisor().register_as(
        id,
        spec,
        executor.setup.run,
        executor.setup.release.release(),
    ) {
        // Nothing was made, so nothing of the action is left for an undo to find.
        hands.recorder.reverted(&record).map_err(stopped)?;
        return Ok(failure(&error));
    }
    engines
        .instances
        .insert((definition.as_str().to_owned(), slot.to_owned()), id);
    Ok(End::ok(
        object(&[
            (SERVICE_ID, json!(id)),
            (DEFINITION, json!(definition)),
            (SLOT, json!(slot)),
            (OP, json!(ServiceOp::Register)),
        ]),
        Some(record.seq),
    ))
}

/// `start` and `restart`: through the supervisor, with the run's cancel.
fn start(
    engines: &mut Engines<'_>,
    action: &Action,
    op: ServiceOp,
    id: ServiceId,
    step: u64,
    hands: &mut Hands<'_>,
) -> Result<End, Stopped> {
    let held = object(&[(SERVICE_ID, json!(id)), (OP, json!(op))]);
    // Already in the state asked for: the instance is ready, and nothing is done.
    if op == ServiceOp::Start && engines.supervisor().upstream(id).is_some() {
        return Ok(End::already(held));
    }
    let record = hands
        .recorder
        .undo(
            action,
            step,
            UndoAction::Service {
                operation: ServiceOp::Stop,
                service: id,
            },
            None,
        )
        .map_err(stopped)?;
    let cancel = hands.cancel.flag();
    let supervisor = engines.supervisor();
    let done = if op == ServiceOp::Restart {
        supervisor.restart(id, cancel)
    } else {
        supervisor.start(id, cancel)
    };
    let error = match done {
        Ok(started) => {
            engines.loads.insert(id, started.load.clone());
            let mut outputs = held;
            outputs.insert("proven".to_owned(), json!(started.proven));
            outputs.insert(
                "loopback_checked".to_owned(),
                json!(started.loopback_checked),
            );
            // More than one: a port was taken by another program between the choice and
            // the engine's bind. How often, never which.
            if started.port_attempts > 1 {
                outputs.insert("port_attempts".to_owned(), json!(started.port_attempts));
            }
            return Ok(End::ok(outputs, Some(record.seq)));
        }
        Err(error) => error,
    };
    let mut end = failure(&error);
    end.outputs.extend(held);
    // The supervisor ended what it had started before it answered. The inverse is applied
    // all the same, through the same supervisor, and journalled: nothing of the action is
    // left for an undo to find.
    match engines.inverse(ServiceOp::Stop, id) {
        Ok(()) => hands.recorder.reverted(&record).map_err(stopped)?,
        Err(reason) => {
            end.outputs.insert("left".to_owned(), json!(reason));
            end.undo_ref = Some(record.seq);
        }
    }
    Ok(end)
}

/// Carries an `http_check` out: one request to the instance this run registered, on the
/// loopback address and the port the supervisor holds for it, with the instance's secret.
pub(crate) fn http_check(
    executor: &Executor<'_>,
    engines: &mut Engines<'_>,
    of: (&KbRef, &str),
    request: &HttpRequest,
    expect: &ResolvedHttpExpect,
    cancel: &std::sync::atomic::AtomicBool,
) -> End {
    let (definition, slot) = of;
    let unmet = |detail: &str| End::failed(ActionCode::CheckFailed, detail);
    let Some(id) = engines.instance(definition, slot) else {
        return End::failed(
            ActionCode::ParamUnresolved,
            "this run registered no instance of the definition for the slot",
        );
    };
    // The check is made of the process the run started (D-F04-119): the status tends the
    // instance first, so an end since the start is seen here, and so is a restart.
    if let Some(status) = engines.supervisor().status(id) {
        if matches!(status.state, ServiceState::Exited | ServiceState::Degraded) {
            let mut end = unmet("the engine's process ended after it was started");
            if let Some(exit) = &status.last_exit {
                end.outputs.insert("exit".to_owned(), json!(exit));
            }
            return end;
        }
        if status.restarts > 0 {
            let mut end = unmet("the engine was started again after it ended by itself");
            end.outputs
                .insert("restarts".to_owned(), json!(status.restarts));
            return end;
        }
    }
    // An instance the run's own endpoint loads on demand, unloaded since: it is loaded through
    // the endpoint's manager first, as a request would load it (spec F09, D-F09-129).
    let mut loaded = false;
    if engines.supervisor().upstream(id).is_none()
        && let Some(loader) = engines.endpoint.and_then(|endpoint| endpoint.loader(id))
    {
        let slice = executor.setup.limits.ask_slice;
        if let Err(why) = while_serving(engines, (cancel, slice), loader) {
            return unmet(&format!(
                "the instance is loaded on demand, and the run's own endpoint did not load it: \
                 {why}"
            ));
        }
        loaded = true;
    }
    let Some(upstream) = engines.supervisor().upstream(id) else {
        return unmet("the instance is not ready, so there is nothing to ask");
    };
    let mut end = asked_of(executor, engines, (id, &upstream), request, expect, cancel);
    if loaded {
        end.outputs.insert(LOADED.to_owned(), json!(true));
    }
    end
}

/// The name under which a check's result says that its instance was loaded on demand for it.
const LOADED: &str = "loaded";

/// A check of the instance `id`, ready at `upstream`: asked of the run's own endpoint or of the
/// instance, as [`RunEndpoint::asked`] says.
fn asked_of(
    executor: &Executor<'_>,
    engines: &Engines<'_>,
    (id, upstream): (ServiceId, &fire_engines::Upstream),
    request: &HttpRequest,
    expect: &ResolvedHttpExpect,
    cancel: &std::sync::atomic::AtomicBool,
) -> End {
    let body = match check_body(executor, request) {
        Ok(body) => body,
        Err(end) => return end,
    };
    // A form is asked of the instance: a form through the model endpoint is the router's to
    // read (spec F11), and the check proves the engine.
    let asked = match engines.endpoint {
        Some(endpoint) if request.multipart.is_none() => endpoint.asked(id, request),
        _ => Asked::Instance,
    };
    let through = match asked {
        Asked::Instance => None,
        Asked::Endpoint(through) => Some(through),
        Asked::Unavailable(reason) => return End::failed(ActionCode::CheckFailed, reason),
    };
    let (port, bearer, body) = match &through {
        None => (
            upstream.port,
            upstream
                .secret
                .as_ref()
                .map(fire_state::SecretValue::expose),
            body,
        ),
        Some(through) => {
            let Ok(Value::Object(mut asks)) = serde_json::from_slice::<Value>(&body.bytes) else {
                return End::failed(
                    ActionCode::RecipeInvalid,
                    "the body of a request to the model endpoint is not a JSON object",
                );
            };
            asks.insert("model".to_owned(), json!(through.model));
            let named = RequestBody::json(serde_json::to_vec(&asks).unwrap_or_default());
            (through.port, Some(through.key.as_str()), named)
        }
    };
    send(
        executor,
        (port, bearer),
        through.is_some(),
        (request, &body),
        expect,
        cancel,
    )
}

/// What a check sends: a file of the verified release, or a form of written values, artifacts
/// the release ships (D-F04-152) and the text of files of the release (D-F04-167), and nothing
/// else. `Err`: the check's end.
fn check_body(executor: &Executor<'_>, request: &HttpRequest) -> Result<RequestBody, End> {
    if let Some(parts) = &request.multipart {
        let mut form = Vec::with_capacity(parts.len());
        for (name, value) in parts {
            let value = match value {
                MultipartValue::Written(written) => FormValue::written(written),
                MultipartValue::Artifact(sent) => {
                    let shipped_bytes = match &sent.artifact {
                        ArtifactRef::Id(id) => shipped(executor.setup.release, id.as_str())
                            .map(|bytes| (id.as_str().to_owned(), bytes)),
                        // Refused by the check of the recipe; never reached.
                        ArtifactRef::Param(_) => Err(io::Error::from(io::ErrorKind::NotFound)),
                    };
                    match shipped_bytes {
                        Ok((name, bytes)) => FormValue::File { name, bytes },
                        Err(_) => {
                            return Err(End::failed(
                                ActionCode::RecipeInvalid,
                                "the release ships no such artifact for the request's form, or \
                                 not the one its pin names",
                            ));
                        }
                    }
                }
                // The text of a file of the release, as it is: a plain field (D-F04-167).
                MultipartValue::Text(text) => match executor.setup.release.file(&text.text_ref) {
                    None => {
                        return Err(End::failed(
                            ActionCode::RecipeInvalid,
                            "the release's manifest lists no such file for the request's form",
                        ));
                    }
                    Some(bytes) => match std::str::from_utf8(bytes) {
                        Ok(text) => FormValue::Text(text.to_owned()),
                        Err(_) => {
                            return Err(End::failed(
                                ActionCode::RecipeInvalid,
                                "a file the request's form sends as a field is not UTF-8 text",
                            ));
                        }
                    },
                },
            };
            form.push((name.clone(), value));
        }
        Ok(fire_engines::form(&form))
    } else {
        match &request.body_ref {
            None => Ok(RequestBody::default()),
            Some(path) => match executor.setup.release.file(path) {
                Some(bytes) => Ok(RequestBody::json(bytes.to_vec())),
                None => Err(End::failed(
                    ActionCode::RecipeInvalid,
                    "the release's manifest lists no such file for the request's body",
                )),
            },
        }
    }
    // A request the model endpoint serves is asked of the run's own endpoint, as a client of
    // Fire would ask it: with the run's key, and naming the slot's model. Anything else is a
    // path only the engine has, and is asked of the instance.
}

/// Sends one check and compares its answer. `through`: it is asked of the run's own model
/// endpoint, and its result says so.
fn send(
    executor: &Executor<'_>,
    to: (u16, Option<&str>),
    through: bool,
    asks: (&HttpRequest, &RequestBody),
    expect: &ResolvedHttpExpect,
    cancel: &std::sync::atomic::AtomicBool,
) -> End {
    let ((port, bearer), (request, body)) = (to, asks);
    let unmet = |detail: &str| End::failed(ActionCode::CheckFailed, detail);
    let limits = &executor.setup.limits;
    let asked = LoopbackRequest {
        method: match request.method {
            HttpMethod::Get => LoopbackMethod::Get,
            HttpMethod::Head => LoopbackMethod::Head,
            HttpMethod::Post => LoopbackMethod::Post,
        },
        path: &request.path,
        bearer,
        content_type: body.content_type.as_deref(),
        accept: None,
        body: &body.bytes,
    };
    let bounds = LoopbackLimits {
        connect: limits.check_connect,
        total: limits.check_total,
        body_bytes: usize::try_from(limits.check_body_bytes).unwrap_or(usize::MAX),
    };
    // An answer that is not JSON — audio, an image — is compared by its media type and its
    // least length, read no further than that (D-F04-152).
    if let Some(expected) = &expect.body {
        return send_for_body(
            port,
            (&asked, body),
            &bounds,
            (expected, expect.status),
            through,
            cancel,
        );
    }
    // The run's cancel is looked at while the answer is waited for: a check can sit for as
    // long as a generation takes, and a run that was stopped does not wait that out.
    let answer = match loopback::ask_unless(port, &asked, &bounds, cancel) {
        Ok(answer) => answer,
        Err(LoopbackError::Cancelled) => {
            return End::failed(
                ActionCode::Cancelled,
                "the run was stopped while the check waited for its answer",
            );
        }
        // What went wrong with the connection is not repeated: it would name the port.
        Err(_) => {
            return unmet(if through {
                "the run's own model endpoint did not answer the request within the time a \
                 check has"
            } else {
                "the instance did not answer the request within the time a check has"
            });
        }
    };
    let mut said = object(&[("status", json!(answer.status))]);
    if through {
        // The journal says which way the request went, and never where to.
        said.insert(THROUGH.to_owned(), json!("endpoint"));
    }
    match compare(expect, answer.status, &answer.body, limits.capture_chars) {
        Ok(()) => End::ok(said, None),
        Err(detail) => {
            let mut end = unmet(&detail);
            end.outputs.extend(said);
            end
        }
    }
}

/// A check whose answer is not JSON: sent, and compared by the answer's media type and its
/// least length (D-F04-152). The body is never repeated: what came is said by its type and size.
fn send_for_body(
    port: u16,
    (asked, body): (&LoopbackRequest<'_>, &RequestBody),
    bounds: &LoopbackLimits,
    (expected, status): (&fire_types::recipe::BodyExpect, u16),
    through: bool,
    cancel: &std::sync::atomic::AtomicBool,
) -> End {
    let unmet = |detail: &str| End::failed(ActionCode::CheckFailed, detail);
    let seen = match fire_engines::ask_for_body(
        port,
        (asked, body),
        bounds,
        expected.min_bytes,
        Some(cancel),
    ) {
        Ok(seen) => seen,
        Err(NotSeen::Cancelled) => {
            return End::failed(
                ActionCode::Cancelled,
                "the run was stopped while the check waited for its answer",
            );
        }
        Err(NotSeen::NoAnswer) => {
            return unmet(if through {
                "the run's own model endpoint did not answer the request within the time a \
                 check has"
            } else {
                "the instance did not answer the request within the time a check has"
            });
        }
    };
    let mut said = object(&[("status", json!(seen.status))]);
    if through {
        said.insert(THROUGH.to_owned(), json!("endpoint"));
    }
    let missed = if seen.status != status {
        Some(format!(
            "the status was {}, and {} was expected",
            seen.status, status
        ))
    } else if !fire_engines::body_holds(expected, &seen) {
        Some(format!(
            "the answer was `{}` and at least {} bytes of it arrived as far as was read, and \
             `{}` of at least {} bytes was expected",
            seen.content_type.as_deref().unwrap_or("no stated type"),
            seen.bytes,
            expected.content_type,
            expected.min_bytes
        ))
    } else {
        None
    };
    match missed {
        None => End::ok(said, None),
        Some(detail) => {
            let mut end = unmet(&detail);
            end.outputs.extend(said);
            end
        }
    }
}

/// Whether an answer is what the check expects, or what was expected and what came instead.
/// The answer's body is never repeated: one member of it is, cut short.
fn compare(
    expect: &ResolvedHttpExpect,
    status: u16,
    body: &[u8],
    cut: usize,
) -> Result<(), String> {
    if status != expect.status {
        return Err(format!(
            "the status was {status}, and {} was expected",
            expect.status
        ));
    }
    let (Some(path), Some(test)) = (&expect.path, &expect.test) else {
        return Ok(());
    };
    let Ok(answer) = serde_json::from_slice::<Value>(body) else {
        return Err("the answer is not JSON, or is longer than is read of an answer".to_owned());
    };
    // A word in one of several members (D-F04-118): the first member that is text and holds
    // one is enough; one that is absent or not text is passed over.
    if let JsonTest::ContainsAny(words) = test {
        let read: Vec<&Value> = std::iter::once(path)
            .chain(&expect.or_paths)
            .filter_map(|path| member(&answer, path))
            .collect();
        if read.is_empty() {
            return Err(format!(
                "the answer has none of the members `{path}` and the {} read with it",
                expect.or_paths.len()
            ));
        }
        return if read
            .iter()
            .filter_map(|found| found.as_str())
            .any(|text| fire_types::recipe::holds_a_word(text, words))
        {
            Ok(())
        } else {
            Err(format!(
                "`{path}` was {}, and one of {} was expected in it or in a member read with it",
                shown(read[0], cut),
                shown(&json!(words), cut)
            ))
        };
    }
    let Some(found) = member(&answer, path) else {
        return Err(format!("the answer has no member `{path}`"));
    };
    let ordered = |bound: &serde_json::Number, holds: fn(f64, f64) -> bool| {
        found
            .as_f64()
            .zip(bound.as_f64())
            .is_some_and(|(found, bound)| holds(found, bound))
    };
    let (holds, wanted) = match test {
        JsonTest::NonEmpty => (!is_empty(found), "something".to_owned()),
        JsonTest::Eq(written) => (equals(found, written), shown(&json!(written), cut)),
        JsonTest::Gte(least) => (
            ordered(least, |found, least| found >= least),
            format!("at least {least}"),
        ),
        JsonTest::Lte(most) => (
            ordered(most, |found, most| found <= most),
            format!("at most {most}"),
        ),
        // Answered above, before the one member was read.
        JsonTest::ContainsAny(_) => (false, String::new()),
    };
    if holds {
        Ok(())
    } else {
        Err(format!(
            "`{path}` was {}, and {wanted} was expected",
            shown(found, cut)
        ))
    }
}

/// The member of `answer` at a dotted path with optional array positions: `a.b[0].c`, or
/// `a.b.0.c`.
fn member<'a>(answer: &'a Value, path: &str) -> Option<&'a Value> {
    let mut found = answer;
    for part in path.split('.') {
        let (name, positions) = part.split_once('[').unwrap_or((part, ""));
        if !name.is_empty() {
            found = match found {
                Value::Array(items) => items.get(name.parse::<usize>().ok()?)?,
                other => other.get(name)?,
            };
        }
        for position in positions.split('[').filter(|position| !position.is_empty()) {
            found = found.get(position.strip_suffix(']')?.parse::<usize>().ok()?)?;
        }
    }
    Some(found)
}

fn is_empty(found: &Value) -> bool {
    match found {
        Value::Null => true,
        Value::String(text) => text.is_empty(),
        Value::Array(items) => items.is_empty(),
        Value::Object(members) => members.is_empty(),
        Value::Bool(_) | Value::Number(_) => false,
    }
}

fn equals(found: &Value, expected: &Written) -> bool {
    match expected {
        Written::Bool(expected) => found.as_bool() == Some(*expected),
        Written::Text(expected) => found.as_str() == Some(expected.as_str()),
        // Whole numbers digit for digit; anything else as close as a number can be read.
        Written::Number(expected) => match (found.as_i64(), expected.as_i64()) {
            (Some(found), Some(expected)) => found == expected,
            _ => found
                .as_f64()
                .zip(expected.as_f64())
                .is_some_and(|(found, expected)| (found - expected).abs() < f64::EPSILON),
        },
    }
}

/// One member of an answer as it is said in a failure: a figure, a word, or what kind of
/// thing it is. Text is cut short; a list and an object are never repeated.
fn shown(found: &Value, cut: usize) -> String {
    match found {
        Value::Null => "nothing".to_owned(),
        Value::Bool(flag) => flag.to_string(),
        Value::Number(number) => number.to_string(),
        Value::String(text) => format!("`{}`", text.chars().take(cut).collect::<String>()),
        Value::Array(_) => "a list".to_owned(),
        Value::Object(_) => "an object".to_owned(),
    }
}

/// A run's [`Containers`] as a supervisor's way to a runtime (spec F10, D-F10-101): the calls
/// of an instance go to the same runtime, the same way, as a step's, and the array of its
/// `run` is written by `container::arguments` as a step's is — detached, never pulled, labelled, its one
/// port on the loopback address only. The instance's secret is in none of its words: the array
/// names its variable, and the value goes beside it (D-F10-132).
pub struct InstanceContainers<'c>(pub &'c dyn crate::Containers);

impl fire_engines::ContainerCalls for InstanceContainers<'_> {
    fn holds(
        &self,
        runtime: fire_types::ContainerRuntime,
        reference: &str,
    ) -> Result<Option<String>, String> {
        self.0.holds(runtime, reference)
    }

    fn start(
        &self,
        runtime: fire_types::ContainerRuntime,
        container: &fire_engines::ContainerStart,
    ) -> Result<String, String> {
        let ports = [fire_types::action::PublishedPort {
            host: container.publish.0,
            container: container.publish.1,
        }];
        let args = super::container::arguments(&super::container::Spec {
            runtime,
            name: &container.name,
            labels: container
                .labels
                .iter()
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            reference: &container.reference,
            ports: &ports,
            volumes: container
                .mounts
                .iter()
                .map(|mount| super::container::Volume {
                    source: mount.source.clone(),
                    target: mount.target.clone(),
                    read_only: mount.read_only,
                })
                .collect(),
            devices: &[],
            gpus: container.gpus,
            shm_mib: container.shm_mib,
            env: container.env.clone(),
            secrets: container.secrets.keys().map(String::as_str).collect(),
            args: container.args.clone(),
            user: container.user.as_deref(),
            groups: &container.groups,
        });
        let secrets: Vec<(&str, &str)> = container
            .secrets
            .iter()
            .map(|(name, secret)| (name.as_str(), secret.expose()))
            .collect();
        self.0
            .run_detached(runtime, (&container.name, &args), &secrets)
    }

    fn inspect(
        &self,
        runtime: fire_types::ContainerRuntime,
        name: &str,
    ) -> Result<Option<fire_types::service::InspectedContainer>, String> {
        self.0.inspect(runtime, name)
    }

    fn stop(
        &self,
        runtime: fire_types::ContainerRuntime,
        name: &str,
        grace: std::time::Duration,
    ) -> Result<(), String> {
        self.0.stop(runtime, name, grace)
    }

    fn remove(&self, runtime: fire_types::ContainerRuntime, name: &str) -> Result<(), String> {
        self.0.remove(runtime, name)
    }

    fn list(
        &self,
        runtime: fire_types::ContainerRuntime,
        label: &str,
    ) -> Result<Vec<String>, String> {
        self.0.list(runtime, label)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn expecting(status: u16, path: Option<&str>, test: Option<JsonTest>) -> ResolvedHttpExpect {
        ResolvedHttpExpect {
            body: None,
            status,
            path: path.map(str::to_owned),
            test,
            or_paths: Vec::new(),
        }
    }

    /// A word is found in the member or in one read with it, in any letter case; a member that
    /// is absent or not text is passed over (D-F04-118, A-F04-56).
    #[test]
    fn a_word_is_found_in_the_answer_or_in_its_reasoning() {
        let words = || JsonTest::ContainsAny(vec!["kestrel".to_owned()]);
        let mut both = expecting(200, Some("choices[0].message.content"), Some(words()));
        both.or_paths = vec!["choices[0].message.reasoning_content".to_owned()];
        let answered = br#"{"choices":[{"message":{"content":"KESTREL."}}]}"#;
        let thought = br#"{"choices":[{"message":{"content":"","reasoning_content":"The bird is a Kestrel"}}]}"#;
        let wrong = br#"{"choices":[{"message":{"content":"Lyon","reasoning_content":"France"}}]}"#;
        let number = br#"{"choices":[{"message":{"content":7,"reasoning_content":"no city"}}]}"#;
        let none = br#"{"choices":[]}"#;
        assert_eq!(compare(&both, 200, answered, 200), Ok(()));
        assert_eq!(compare(&both, 200, thought, 200), Ok(()));
        let refused = compare(&both, 200, wrong, 200).unwrap_err();
        assert!(refused.contains("one of"), "{refused}");
        assert!(compare(&both, 200, number, 200).is_err());
        let absent = compare(&both, 200, none, 200).unwrap_err();
        assert!(absent.contains("none of the members"), "{absent}");
        // Without `or_paths` only `path` is read.
        let one = expecting(200, Some("choices[0].message.content"), Some(words()));
        assert!(compare(&one, 200, thought, 200).is_err());
        // The test agrees with F10's probe on every case.
        for body in [&answered[..], thought, wrong, number, none] {
            let probe: fire_types::recipe::HttpExpect = serde_json::from_value(json!({
                "status": 200,
                "json": {
                    "path": "choices[0].message.content",
                    "or_paths": ["choices[0].message.reasoning_content"],
                    "contains_any": ["kestrel"]
                }
            }))
            .unwrap();
            let text = std::str::from_utf8(body).unwrap();
            assert_eq!(
                compare(&both, 200, body, 200).is_ok(),
                fire_engines::holds(&probe, 200, body),
                "{text}"
            );
        }
    }

    #[test]
    fn an_answer_is_compared_and_a_failure_says_what_came_and_never_the_body() {
        let body = br#"{"usage":{"made":3},"name":"model.example","slots":[{"n":1}],"secret":"not to be shown"}"#;
        let number = |n: u64| serde_json::Number::from(n);
        // The status alone.
        assert_eq!(compare(&expecting(200, None, None), 200, b"", 200), Ok(()));
        let refused = compare(&expecting(200, None, None), 503, body, 200).unwrap_err();
        assert_eq!(refused, "the status was 503, and 200 was expected");

        // One member, each test.
        let holds = |path: &str, test: JsonTest| {
            compare(&expecting(200, Some(path), Some(test)), 200, body, 200)
        };
        assert_eq!(holds("usage.made", JsonTest::Gte(number(1))), Ok(()));
        assert_eq!(holds("usage.made", JsonTest::Lte(number(3))), Ok(()));
        assert_eq!(
            holds("usage.made", JsonTest::Eq(Written::Number(number(3)))),
            Ok(())
        );
        assert_eq!(
            holds("slots[0].n", JsonTest::Eq(Written::Number(number(1)))),
            Ok(())
        );
        assert_eq!(holds("slots.0.n", JsonTest::NonEmpty), Ok(()));
        assert_eq!(
            holds(
                "name",
                JsonTest::Eq(Written::Text("model.example".to_owned()))
            ),
            Ok(())
        );

        // What was expected and what came — and nothing else of the answer.
        let low = holds("usage.made", JsonTest::Gte(number(4))).unwrap_err();
        assert_eq!(low, "`usage.made` was 3, and at least 4 was expected");
        let other = holds(
            "name",
            JsonTest::Eq(Written::Text("model.other".to_owned())),
        )
        .unwrap_err();
        assert_eq!(
            other,
            "`name` was `model.example`, and `model.other` was expected"
        );
        let absent = holds("usage.other", JsonTest::NonEmpty).unwrap_err();
        assert_eq!(absent, "the answer has no member `usage.other`");
        // A number is not text, and a list is said to be one.
        assert!(holds("usage.made", JsonTest::Eq(Written::Text("3".to_owned()))).is_err());
        let list = holds("slots", JsonTest::Gte(number(1))).unwrap_err();
        assert_eq!(list, "`slots` was a list, and at least 1 was expected");
        for refused in [low, other, absent, list] {
            assert!(!refused.contains("not to be shown"), "{refused}");
        }
        // Text is cut short, and an answer that is not JSON says so.
        let long = format!(r#"{{"name":"{}"}}"#, "x".repeat(500));
        let cut = compare(
            &expecting(200, Some("name"), Some(JsonTest::Eq(Written::Bool(true)))),
            200,
            long.as_bytes(),
            8,
        )
        .unwrap_err();
        assert_eq!(cut, "`name` was `xxxxxxxx`, and true was expected");
        assert!(
            compare(
                &expecting(200, Some("a"), Some(JsonTest::NonEmpty)),
                200,
                b"not json",
                200
            )
            .is_err()
        );
    }
}
