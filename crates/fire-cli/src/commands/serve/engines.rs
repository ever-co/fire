// SPDX-License-Identifier: Apache-2.0
//! The engines `fire serve` owns (spec F12, D-F12-39 and D-F12-42 to D-F12-45).
//!
//! One thread holds the state root's lock and the supervisor for as long as the server lives.
//! It starts what the configuration names when it begins, looks at every instance on its own
//! clock so that one that ended is seen and started again within its limit, answers the
//! router's question about an instance, and stops everything when it is told to or when
//! nobody is left to tell it. It is one thread and not a pool because on Linux an engine is
//! ended with the thread that started it (spec F10, D-F10-40).
//!
//! The thread lives here, in the command, and not in the server crate: that crate still links
//! nothing that can start a process and never names the lock. What it is handed is the
//! router, and inside it the [`Backends`] of this module — questions and answers over a
//! channel. Since M6 a load of an instance loaded on demand, and an unload, are asked this way
//! too, each answered at once with a ticket the thread completes when it is done (D-F12-100;
//! D-F12-40 amended).

use std::collections::BTreeMap;
use std::io;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use fire_engines::{Purpose, ReleaseFiles, Supervisor, SupervisorError};
use fire_kb::Kb;
use fire_router::{
    Backend, BackendState, Backends, Completion, LoadFailure, LoadOutcome, LoadTicket,
    ReleaseTicket, Released, Target,
};
use fire_server::ServedModel;
use fire_state::{StateDir, StateLock};
use fire_types::ServiceId;
use fire_types::endpoint::ActiveConfig;
use fire_types::ids::KbRef;
use fire_types::measure::{DeviceFree, ProcessSample};
use fire_types::service::{
    AdapterDefinition, DeviceHeld, HeldClaim, HeldMemory, MemoryClaim, ServiceApi, ServiceState,
    ServiceStatus,
};
use serde::Serialize;

/// How often the thread looks at its instances, and how long a request waits for its answer.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pace {
    /// Between two looks at every instance.
    pub(crate) tend: Duration,
    /// How long a request waits for the thread before it is answered from what the thread
    /// last said.
    pub(crate) answer: Duration,
}

impl Default for Pace {
    fn default() -> Self {
        Self {
            tend: Duration::from_millis(500),
            answer: Duration::from_secs(2),
        }
    }
}

/// One configured slot, as the server's first line states it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct SlotReport {
    /// The slot.
    pub(crate) slot: String,
    /// The model a client names.
    pub(crate) model: String,
    /// The instance the configuration names for it.
    pub(crate) service_id: ServiceId,
    /// Whether the slot is started with the server and kept loaded.
    pub(crate) resident: bool,
    /// Whether its engine was started, became ready and was proven.
    pub(crate) serving: bool,
    /// Why not, in one fixed word. Absent when it is serving.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) reason: Option<String>,
    /// For a build of a model nobody has run: where it is from on the hub and its licence as
    /// the tier states it (spec F12, D-F12-144). Absent for every curated model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) untested: Option<fire_types::Untested>,
}

/// The configuration names an instance nobody registered.
const NOT_REGISTERED: &str = "NOT_REGISTERED";
/// The slot is loaded on demand: not started with the server; a request loads it (D-F12-100).
pub(crate) const ON_DEMAND: &str = "ON_DEMAND";

/// The fixed word for a start that failed: the start's own code, or the kind of the refusal.
/// Never the error's text, which may hold a path.
fn reason(error: &SupervisorError) -> String {
    if let Some(failure) = error.start_failure() {
        return failure.code.as_str().to_owned();
    }
    match error {
        SupervisorError::Unknown(_) => NOT_REGISTERED,
        SupervisorError::Release(_) => "RELEASE_UNREADABLE",
        SupervisorError::Launch(_) => "LAUNCH_FAILED",
        _ => "START_FAILED",
    }
    .to_owned()
}

// ── the release, as far as a start needs it ──────────────────────────────────

/// The knowledge base in use, read through its client: the body of a probe, and an engine's
/// adapter. A release other than the one in use is not read: a service registered under
/// release N whose probe has a body is not started once the knowledge base has moved on, and
/// says so (`RELEASE_UNREADABLE`).
struct Held(Option<Kb>);

impl Held {
    fn open(root: &Path) -> Self {
        Self(Kb::open(root).ok())
    }

    fn release(&self) -> Option<&fire_kb::Release> {
        self.0
            .as_ref()
            .and_then(|kb| kb.release().ok())
            .map(std::convert::AsRef::as_ref)
    }

    /// The engine's adapter in the release in use. `None`: the release has none for it, and
    /// the instance's own `api` is the statement (spec F11, D-F11-13).
    fn adapter(&self, engine: &KbRef) -> Option<AdapterDefinition> {
        let entry = self
            .release()?
            .adapters()
            .items
            .iter()
            .find(|entry| entry.engine == engine.as_str())?;
        let object = entry.adapter.clone().into_iter().collect();
        serde_json::from_value(serde_json::Value::Object(object)).ok()
    }
}

impl ReleaseFiles for Held {
    fn body(&self, release: u64, path: &str) -> io::Result<Vec<u8>> {
        let missing = |what: String| io::Error::new(io::ErrorKind::NotFound, what);
        let held = self
            .release()
            .ok_or_else(|| missing("no knowledge base is synced".to_owned()))?;
        if held.release() != release {
            return Err(missing(format!(
                "the knowledge base in use is release {}, not release {release}",
                held.release()
            )));
        }
        held.file(path)
            .map(<[u8]>::to_vec)
            .ok_or_else(|| missing("the release has no such file".to_owned()))
    }

    fn artifact(&self, release: u64, artifact: &str) -> io::Result<Vec<u8>> {
        let missing = |what: String| io::Error::new(io::ErrorKind::NotFound, what);
        let held = self
            .release()
            .ok_or_else(|| missing("no knowledge base is synced".to_owned()))?;
        if held.release() != release {
            return Err(missing(format!(
                "the knowledge base in use is release {}, not release {release}",
                held.release()
            )));
        }
        // A file a probe's form sends: shipped in the bundle, and checked against its pin
        // (spec F10, D-F10-97).
        let entry = held
            .artifact(artifact)
            .ok_or_else(|| missing("the release pins no such artifact".to_owned()))?;
        let bytes = entry
            .bundle_path
            .as_deref()
            .and_then(|path| held.file(path))
            .ok_or_else(|| missing("the artifact is not shipped in the release".to_owned()))?;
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
}

// ── the question and the answer ──────────────────────────────────────────────

/// What changes about an instance: its state, and where it is reached while it is ready.
type Now = (BackendState, Option<Target>);
/// What the thread last said: of each instance for a request, and of every instance for
/// the control plane.
#[derive(Default)]
struct Said {
    now: BTreeMap<ServiceId, Now>,
    services: Vec<ServiceStatus>,
    /// What the instances hold (spec F10, D-F10-92).
    held: HeldMemory,
    /// What each running instance's process held when the thread last looked (spec F10,
    /// D-F10-108; F18, D-F18-49).
    samples: BTreeMap<ServiceId, ProcessSample>,
    /// The thread is in the middle of a load or an unload: a question sent now would be answered
    /// only once that has ended, so it is answered from this word at once (D-F12-100).
    busy: bool,
}

/// The thread's last word, written by it after every look and read by anyone.
type Last = Arc<Mutex<Said>>;

/// What the control plane is told of the engines (D-F12-47): the thread's last word, read
/// without asking the thread, so that a status never waits for an engine that is starting.
struct Told {
    slots: Vec<SlotReport>,
    last: Last,
}

impl fire_server::Engines for Told {
    fn services(&self) -> Vec<ServiceStatus> {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .services
            .clone()
    }

    fn models(&self) -> Vec<ServedModel> {
        let said = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        self.slots
            .iter()
            .map(|slot| {
                let state = said.now.get(&slot.service_id).map(|(state, _)| *state);
                // The endpoint's own word for a request that names the model now; for one
                // that was never started, what kept it from being started.
                let reason = match (state, &slot.reason) {
                    (Some(BackendState::Ready), _) => None,
                    (Some(BackendState::Starting), _) => Some("STARTING".to_owned()),
                    (Some(BackendState::Restarting), _) => Some("RESTARTING".to_owned()),
                    (Some(BackendState::Degraded), _) => Some("DEGRADED".to_owned()),
                    (Some(BackendState::NotRunning) | None, Some(first)) => Some(first.clone()),
                    (Some(BackendState::NotRunning) | None, None) => Some("NOT_RUNNING".to_owned()),
                };
                ServedModel {
                    slot: slot.slot.clone(),
                    model: slot.model.clone(),
                    service_id: slot.service_id,
                    resident: slot.resident,
                    serving: reason.is_none(),
                    reason,
                    untested: slot.untested.clone(),
                }
            })
            .collect()
    }

    fn samples(&self) -> Vec<(ServiceId, ProcessSample)> {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .samples
            .iter()
            .map(|(id, sample)| (*id, sample.clone()))
            .collect()
    }
}

/// What never changes about an instance once it is registered.
#[derive(Debug, Clone)]
struct Known {
    api: ServiceApi,
    adapter: Option<AdapterDefinition>,
    /// Its claim, as its record holds it (spec F11, D-F11-70).
    claim: Option<MemoryClaim>,
}

enum Ask {
    /// What is this instance now?
    Lookup(ServiceId, mpsc::SyncSender<Option<Now>>),
    /// Start it; complete the ticket when the start has ended (D-F12-100).
    Load(ServiceId, Completion<LoadOutcome>),
    /// Stop it and wait for its release; complete the ticket then (D-F12-100).
    Unload(ServiceId, Completion<Released>),
    /// What do the instances hold?
    Held(mpsc::SyncSender<HeldMemory>),
    /// What does the machine have free now on these devices?
    Free(Vec<String>, mpsc::SyncSender<Vec<DeviceFree>>),
    /// Stop everything and end.
    Stop,
}

/// The instances, as a request thread sees them: it asks the owning thread and waits a
/// bounded time. An answer that does not come — the thread is in the middle of starting an
/// instance again — is what that thread last said of the instance, so that a restart of one
/// engine does not take another out of service; an instance it never spoke of is not running.
struct Asking {
    asks: mpsc::Sender<Ask>,
    wait: Duration,
    known: BTreeMap<ServiceId, Known>,
    last: Last,
}

impl Asking {
    /// What the thread last said, read by `read`, when the thread is busy with a load or an
    /// unload; `None` when it is free to answer (D-F12-100).
    fn while_busy<T>(&self, read: impl FnOnce(&Said) -> T) -> Option<T> {
        let said = self.last.lock().unwrap_or_else(PoisonError::into_inner);
        said.busy.then(|| read(&said))
    }
}

impl Backends for Asking {
    fn lookup(&self, service: ServiceId) -> Option<Backend> {
        let known = self.known.get(&service)?;
        let now = self
            .while_busy(|said| said.now.get(&service).cloned())
            .unwrap_or_else(|| {
                let (reply, answer) = mpsc::sync_channel(1);
                // A question the thread is not there to take is answered like one it did not
                // get to.
                let _ = self.asks.send(Ask::Lookup(service, reply));
                answer.recv_timeout(self.wait).unwrap_or_else(|_| {
                    self.last
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .now
                        .get(&service)
                        .cloned()
                })
            });
        let (state, target) = now.unwrap_or((BackendState::NotRunning, None));
        Some(Backend {
            state,
            target,
            api: known.api.clone(),
            adapter: known.adapter.clone(),
        })
    }

    fn load(&self, service: ServiceId) -> LoadTicket {
        if !self.known.contains_key(&service) {
            return LoadTicket::done(Err(LoadFailure { code: None }));
        }
        let (ticket, completion) = LoadTicket::new();
        // A thread that is not there drops the completion with the ask: nobody loaded it.
        let _ = self.asks.send(Ask::Load(service, completion));
        ticket
    }

    fn unload(&self, service: ServiceId) -> ReleaseTicket {
        if !self.known.contains_key(&service) {
            return ReleaseTicket::done(Released { observed: true });
        }
        let (ticket, completion) = ReleaseTicket::new();
        let _ = self.asks.send(Ask::Unload(service, completion));
        ticket
    }

    fn held(&self) -> HeldMemory {
        if let Some(held) = self.while_busy(|said| said.held.clone()) {
            return held;
        }
        let (reply, answer) = mpsc::sync_channel(1);
        let _ = self.asks.send(Ask::Held(reply));
        answer.recv_timeout(self.wait).unwrap_or_else(|_| {
            self.last
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .held
                .clone()
        })
    }

    fn claim(&self, service: ServiceId) -> Option<MemoryClaim> {
        self.known.get(&service)?.claim.clone()
    }

    fn free(&self, devices: &[String]) -> Vec<DeviceFree> {
        let unread = || {
            devices
                .iter()
                .map(|device| DeviceFree {
                    device: device.clone(),
                    free_bytes: None,
                })
                .collect()
        };
        // Busy with a load, the machine's figures would measure that load: none is read.
        if self.while_busy(|_| ()).is_some() {
            return unread();
        }
        let (reply, answer) = mpsc::sync_channel(1);
        let _ = self.asks.send(Ask::Free(devices.to_vec(), reply));
        answer.recv_timeout(self.wait).unwrap_or_else(|_| unread())
    }
}

/// What the instances hold, with `id` counted as starting: written down before its start, so
/// that a question answered from what the thread last said counts it (D-F12-100).
fn held_with(mut held: HeldMemory, id: ServiceId, claim: Option<&MemoryClaim>) -> HeldMemory {
    let Some(claim) = claim else {
        if !held.unclaimed.contains(&id) {
            held.unclaimed.push(id);
        }
        return held;
    };
    for part in &claim.0 {
        let place = held
            .devices
            .iter()
            .position(|device| device.device == part.device)
            .unwrap_or_else(|| {
                held.devices.push(DeviceHeld {
                    device: part.device.clone(),
                    held_bytes: 0,
                    claims: Vec::new(),
                });
                held.devices.len() - 1
            });
        let device = &mut held.devices[place];
        if device.claims.iter().any(|claim| claim.service_id == id) {
            continue;
        }
        device.held_bytes = device.held_bytes.saturating_add(part.bytes);
        device.claims.push(HeldClaim {
            service_id: id,
            bytes: part.bytes,
        });
    }
    held
}

/// What the machine has free now on each of `devices`: main memory from the probe's system
/// reading, a card from its free memory (spec F02, D-F02-70). Unknown is absent.
fn free_now(devices: &[String]) -> Vec<DeviceFree> {
    let cards = if devices
        .iter()
        .any(|device| device != fire_types::RAM_DEVICE)
    {
        fire_probe::os::free_gpu_memory()
            .into_iter()
            .map(|(device, bytes)| (device.to_string(), bytes))
            .collect()
    } else {
        BTreeMap::new()
    };
    devices
        .iter()
        .map(|device| DeviceFree {
            device: device.clone(),
            free_bytes: if device == fire_types::RAM_DEVICE {
                fire_probe::system_memory().available_bytes
            } else {
                cards.get(device).copied()
            },
        })
        .collect()
}

/// An instance at this moment, as the router needs it. `None`: nobody has the id.
fn now(supervisor: &mut Supervisor<'_>, id: ServiceId) -> Option<Now> {
    let status = supervisor.status(id)?;
    let state = match status.state {
        ServiceState::Ready => BackendState::Ready,
        ServiceState::Starting => BackendState::Starting,
        ServiceState::Degraded => BackendState::Degraded,
        ServiceState::Exited if supervisor.restart_pending(id) => BackendState::Restarting,
        ServiceState::Registered
        | ServiceState::Stopping
        | ServiceState::Stopped
        | ServiceState::Exited => BackendState::NotRunning,
    };
    let target = supervisor.upstream(id).map(|upstream| Target {
        port: upstream.port,
        secret: upstream.secret,
    });
    Some((state, target))
}

// ── the thread ───────────────────────────────────────────────────────────────

/// What the thread says once it has started what is configured.
struct Opened {
    slots: Vec<SlotReport>,
    known: BTreeMap<ServiceId, Known>,
}

/// The engines of a running `fire serve`. Dropping it stops them.
pub(crate) struct Engines {
    asks: mpsc::Sender<Ask>,
    thread: Option<JoinHandle<()>>,
    slots: Vec<SlotReport>,
    backends: Arc<Asking>,
    told: Arc<Told>,
}

impl Engines {
    /// Opens the supervisor on a thread of its own, starts every instance `active` names as
    /// kept loaded, and returns when each of those starts has ended one way or the other.
    ///
    /// The lock is the caller's to take, so that a root another command holds is refused
    /// before anything else happens; it is held by the thread from here on.
    pub(crate) fn start(
        root: &Path,
        lock: Arc<StateLock>,
        active: &ActiveConfig,
        limits: fire_engines::Limits,
        pace: Pace,
        cancel: &'static AtomicBool,
    ) -> io::Result<Self> {
        let (asks, asked) = mpsc::channel();
        let (opened, opening) = mpsc::sync_channel(1);
        let last: Last = Arc::default();
        let thread = {
            let (root, active, last) = (root.to_path_buf(), active.clone(), Arc::clone(&last));
            std::thread::Builder::new()
                .name("fire-serve-engines".to_owned())
                .spawn(move || {
                    own(
                        &root, &lock, &active, limits, pace, cancel, &asked, &opened, &last,
                    );
                })?
        };
        let Opened { slots, known } = opening
            .recv()
            .map_err(|_| io::Error::other("the thread that owns the engines ended"))?;
        let told = Arc::new(Told {
            slots: slots.clone(),
            last: Arc::clone(&last),
        });
        let backends = Arc::new(Asking {
            asks: asks.clone(),
            wait: pace.answer,
            known,
            last,
        });
        Ok(Self {
            asks,
            thread: Some(thread),
            slots,
            backends,
            told,
        })
    }

    /// Every configured slot, with whether it is serving.
    pub(crate) fn slots(&self) -> &[SlotReport] {
        &self.slots
    }

    /// The instances, for the router.
    pub(crate) fn backends(&self) -> Arc<dyn Backends> {
        Arc::clone(&self.backends) as Arc<dyn Backends>
    }

    /// The instances and the models, for the control plane.
    pub(crate) fn told(&self) -> Arc<dyn fire_server::Engines> {
        Arc::clone(&self.told) as Arc<dyn fire_server::Engines>
    }

    fn halt(&mut self) {
        let _ = self.asks.send(Ask::Stop);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Drop for Engines {
    fn drop(&mut self) {
        self.halt();
    }
}

/// The thread: everything that touches the supervisor happens here.
// Its whole life — the starts, the answers, the looks, the end — in one place, where the order of
// each against the others can be read.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn own(
    root: &Path,
    lock: &StateLock,
    active: &ActiveConfig,
    limits: fire_engines::Limits,
    pace: Pace,
    cancel: &AtomicBool,
    asked: &mpsc::Receiver<Ask>,
    opened: &mpsc::SyncSender<Opened>,
    last: &Last,
) {
    let dir = StateDir::new(root);
    let release = Held::open(root);
    let mut supervisor = Supervisor::open(&dir, lock, &release, Purpose::Serve, limits);
    // An instance that runs as a container is served on Linux only (spec F10, D-F10-106):
    // there the runtime's own program is reached as a run's steps reach it.
    #[cfg(target_os = "linux")]
    supervisor.run_containers_with(fire_recipe::exec::InstanceContainers(
        &crate::system::RealContainers,
    ));

    let mut slots = Vec::new();
    let mut known = BTreeMap::new();
    for slot in &active.slots {
        let id = slot.service_id;
        let outcome = match supervisor.record(id) {
            None => Err(NOT_REGISTERED.to_owned()),
            Some(record) => {
                known.insert(
                    id,
                    Known {
                        api: record.spec.api.clone(),
                        adapter: release.adapter(&record.spec.engine),
                        claim: record.spec.claim.clone(),
                    },
                );
                if slot.resident {
                    supervisor
                        .start(id, cancel)
                        .map(|_| ())
                        .map_err(|error| reason(&error))
                } else {
                    Err(ON_DEMAND.to_owned())
                }
            }
        };
        slots.push(SlotReport {
            slot: slot.slot.clone(),
            model: slot.model.as_str().to_owned(),
            service_id: id,
            resident: slot.resident,
            serving: outcome.is_ok(),
            reason: outcome.err(),
            untested: release
                .release()
                .and_then(|release| release.untested(slot.artifact.as_str())),
        });
    }
    let ids: Vec<ServiceId> = known.keys().copied().collect();
    let remember = |supervisor: &mut Supervisor<'_>| {
        let mut now_of = BTreeMap::new();
        for id in &ids {
            if let Some(seen) = now(supervisor, *id) {
                now_of.insert(*id, seen);
            }
        }
        let said = Said {
            now: now_of,
            services: supervisor.list(),
            held: supervisor.held(),
            samples: ids
                .iter()
                .filter_map(|id| supervisor.sample(*id).map(|sample| (*id, sample)))
                .collect(),
            busy: false,
        };
        *last.lock().unwrap_or_else(PoisonError::into_inner) = said;
    };
    remember(&mut supervisor);
    if opened.send(Opened { slots, known }).is_err() {
        return;
    }

    let mut tend_at = Instant::now() + pace.tend;
    loop {
        match asked.recv_timeout(tend_at.saturating_duration_since(Instant::now())) {
            Ok(Ask::Lookup(id, reply)) => {
                // Looked at now, not remembered: an engine that ended a moment ago is not
                // ready in this answer.
                let _ = reply.send(now(&mut supervisor, id));
            }
            // One at a time, in the order they were asked (spec F10, D-F10-77).
            Ok(Ask::Load(id, completion)) => {
                {
                    // Written down first: while the start runs, a question is answered from what
                    // was last said, and that counts this instance as starting (D-F12-100).
                    let mut said = last.lock().unwrap_or_else(PoisonError::into_inner);
                    said.now.insert(id, (BackendState::Starting, None));
                    said.busy = true;
                    let claim = supervisor
                        .record(id)
                        .and_then(|record| record.spec.claim.clone());
                    said.held = held_with(supervisor.held(), id, claim.as_ref());
                }
                let outcome =
                    supervisor
                        .load(id, cancel)
                        .map(|_| ())
                        .map_err(|error| LoadFailure {
                            code: error.start_failure().map(|failure| failure.code),
                        });
                remember(&mut supervisor);
                completion.complete(outcome);
            }
            Ok(Ask::Unload(id, completion)) => {
                last.lock().unwrap_or_else(PoisonError::into_inner).busy = true;
                let released =
                    supervisor
                        .unload(id)
                        .map_or(Released { observed: false }, |released| Released {
                            observed: released.observed,
                        });
                remember(&mut supervisor);
                completion.complete(released);
            }
            Ok(Ask::Held(reply)) => {
                let _ = reply.send(supervisor.held());
            }
            Ok(Ask::Free(devices, reply)) => {
                let _ = reply.send(free_now(&devices));
            }
            Ok(Ask::Stop) | Err(RecvTimeoutError::Disconnected) => break,
            Err(RecvTimeoutError::Timeout) => {}
        }
        // On the thread's own clock, however many questions arrive in between.
        if Instant::now() >= tend_at {
            supervisor.tend();
            remember(&mut supervisor);
            tend_at = Instant::now() + pace.tend;
        }
    }
    supervisor.shutdown();
    // What was said of an instance while it ran is not true of it now.
    *last.lock().unwrap_or_else(PoisonError::into_inner) = Said::default();
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::expect_used)]

    use fire_types::endpoint::ActiveSlot;
    use fire_types::{MachineId, RunId, SCHEMA_VERSION, Timestamp};

    use super::*;

    /// A cancel flag nobody sets.
    static NEVER: AtomicBool = AtomicBool::new(false);

    /// A configuration that names one instance nobody registered.
    fn naming(service_id: ServiceId) -> ActiveConfig {
        ActiveConfig {
            schema_version: SCHEMA_VERSION,
            machine_id: MachineId::generate(),
            run_id: RunId::generate(),
            kb_release: 7,
            at: Timestamp::now(),
            slots: vec![ActiveSlot {
                slot: "text".to_owned(),
                engine: KbRef::from("engine.one"),
                model: KbRef::from("model.one"),
                artifact: KbRef::from("artifact.one"),
                service_id,
                context: None,
                sequences: 1,
                resident: true,
                knobs: fire_types::tuning::Configuration::new(),
            }],
            devices: Vec::new(),
            residency: None,
        }
    }

    // The tests that start an engine are the tests of the built binary
    // (`tests/serve_endpoint.rs`): the binary's own sources name no engine of a test.
    #[test]
    fn the_thread_holds_the_lock_while_it_lives_and_gives_it_back_when_it_ends() {
        let root = tempfile::tempdir().unwrap();
        let lock = Arc::new(StateLock::acquire(root.path(), "test", "0.0.0").unwrap());
        let named = ServiceId::generate();
        let pace = Pace {
            tend: Duration::from_millis(20),
            answer: Duration::from_secs(2),
        };
        let engines = Engines::start(
            root.path(),
            lock,
            &naming(named),
            fire_engines::Limits::default(),
            pace,
            &NEVER,
        )
        .unwrap();

        // What the configuration names and nobody registered is said, and is no instance.
        // The control plane is told the same, in the endpoint's words.
        let told = engines.told();
        assert_eq!(told.services().len(), 0);
        let models = told.models();
        assert_eq!(models.len(), 1);
        assert_eq!(
            (models[0].serving, models[0].reason.as_deref()),
            (false, Some(NOT_REGISTERED))
        );
        let slots = engines.slots();
        assert_eq!(slots.len(), 1);
        assert_eq!(slots[0].model, "model.one");
        assert_eq!(
            (slots[0].serving, slots[0].reason.as_deref()),
            (false, Some(NOT_REGISTERED))
        );
        let backends = engines.backends();
        assert!(backends.lookup(named).is_none());
        assert!(backends.lookup(ServiceId::generate()).is_none());

        // While the thread lives the lock is its own, through several of its looks.
        std::thread::sleep(Duration::from_millis(80));
        assert!(StateLock::acquire(root.path(), "test", "0.0.0").is_err());

        // It ends when it is dropped, and the lock is free for the next command.
        drop(engines);
        drop(StateLock::acquire(root.path(), "test", "0.0.0").unwrap());
        assert!(backends.lookup(named).is_none());
    }

    #[test]
    fn a_question_nobody_answers_is_answered_from_what_was_last_said() {
        // The owning thread is not there: the receiving end is dropped at once.
        let (asks, _) = mpsc::channel();
        let (ready, quiet) = (ServiceId::generate(), ServiceId::generate());
        let api: ServiceApi = serde_json::from_value(serde_json::json!(
            { "adapter": "passthrough", "routes": ["chat"], "auth": "bearer" }
        ))
        .unwrap();
        let known = Known {
            api,
            adapter: None,
            claim: None,
        };
        let last: Last = Arc::default();
        last.lock().unwrap().now.insert(
            ready,
            (
                BackendState::Ready,
                Some(Target {
                    port: 9,
                    secret: None,
                }),
            ),
        );
        let asking = Asking {
            asks,
            wait: Duration::from_millis(50),
            known: [(ready, known.clone()), (quiet, known)].into(),
            last,
        };
        // What the thread last said of an instance stands; one it never spoke of is not
        // running; one nobody registered is no instance.
        let answer = asking.lookup(ready).unwrap();
        assert_eq!(answer.state, BackendState::Ready);
        assert_eq!(answer.target.map(|target| target.port), Some(9));
        let answer = asking.lookup(quiet).unwrap();
        assert_eq!(answer.state, BackendState::NotRunning);
        assert!(answer.target.is_none());
        assert!(asking.lookup(ServiceId::generate()).is_none());
    }
}
