// SPDX-License-Identifier: Apache-2.0
//! Residency (spec F11, A-F11-28 … A-F11-30; D-F11-70 … D-F11-79), over the stand-in engine
//! with claims and budgets the test states.
//!
//! The machine is the test's own `Backends`: an instance it loads becomes ready on the stand-in
//! engine the test started, and what it holds is the claims the test gave. A load and an unload
//! are completed by the test, as events — the test waits for the event of a load being asked,
//! never for a length of time — or at once where the test says so.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::process::{Command, Stdio};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant};

use fire_router::{
    Backend, BackendState, Backends, ClientStream, Completion, DataRequest, Limits, LoadFailure,
    LoadOutcome, LoadTicket, ReleaseTicket, Released, Router, Target,
};
use fire_standin_engine::{KEY_ENV, Listening, SERVED_PREFIX, binary};
use fire_state::SecretValue;
use fire_types::endpoint::{
    ActiveConfig, ActiveResidency, ActiveSlot, DeviceBudget, RefusalReason, UnloadCause,
};
use fire_types::ids::KbRef;
use fire_types::kb::MemoryPool;
use fire_types::service::{
    ClaimedMemory, DeviceHeld, HeldClaim, HeldMemory, MemoryClaim, Route, ServiceState, StartError,
};
use fire_types::{MachineId, RunId, SCHEMA_VERSION, ServiceId, Timestamp};
use serde_json::{Value, json};

const SECRET: &str = "the-engines-own-secret-of-this-test";
const SOON: Duration = Duration::from_secs(30);

// ── the stand-in engine ──────────────────────────────────────────────────────

fn engine() -> Listening {
    let mut command = Command::new(binary());
    command
        .args(["--lifetime-s", "300"])
        .env(KEY_ENV, SECRET)
        .stderr(Stdio::null());
    Listening::start(command)
}

// ── a client ─────────────────────────────────────────────────────────────────

#[derive(Default)]
struct Client {
    status: Option<u16>,
    headers: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl ClientStream for Client {
    fn begin(
        &mut self,
        status: u16,
        headers: &[(&str, &str)],
        _content_length: Option<u64>,
    ) -> io::Result<()> {
        self.status = Some(status);
        for (name, value) in headers {
            self.headers.insert((*name).to_owned(), (*value).to_owned());
        }
        Ok(())
    }

    fn write(&mut self, bytes: &[u8]) -> io::Result<()> {
        self.body.extend_from_slice(bytes);
        Ok(())
    }

    fn is_gone(&mut self) -> bool {
        false
    }
}

impl Client {
    fn document(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    fn reason(&self) -> Option<String> {
        self.document()["error"]["reason"]
            .as_str()
            .map(str::to_owned)
    }
}

// ── the machine, as the test says it is ──────────────────────────────────────

/// What the test is told the router asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Asked {
    Load(ServiceId),
    Unload(ServiceId),
}

#[derive(Default)]
struct Instance {
    state: Option<BackendState>,
    claim: Option<MemoryClaim>,
    /// Starting, ready, or stopping and not yet released.
    held: bool,
}

#[derive(Default)]
struct Machine {
    port: u16,
    instances: Mutex<BTreeMap<ServiceId, Instance>>,
    loads: Mutex<BTreeMap<ServiceId, Completion<LoadOutcome>>>,
    unloads: Mutex<BTreeMap<ServiceId, Completion<Released>>>,
    /// Loads and unloads completed at once, as asked.
    at_once: Mutex<bool>,
    failing: Mutex<BTreeSet<ServiceId>>,
    told: Mutex<Option<mpsc::Sender<Asked>>>,
    asked: Mutex<Vec<Asked>>,
    /// Shut, `held()` waits at it: the request holding the load token is kept in the middle of
    /// making room.
    held_gate: Gate,
    /// Shut, `lookup()` waits at it: a request is kept on its way, before it has looked.
    lookup_gate: Gate,
    /// Shut, `load()` waits at it once the instance is starting and the load has been told,
    /// before its ticket is handed back: the router has asked, and does not hold the ticket yet.
    load_gate: Gate,
}

/// A gate a question of the machine waits at while it is shut, saying so when one arrives: the
/// event a test waits for, never a length of time.
#[derive(Default)]
struct Gate {
    shut: Mutex<bool>,
    opened: Condvar,
    arrived: Mutex<Option<mpsc::Sender<()>>>,
}

impl Gate {
    /// Shuts the gate; the receiver is told each time a question arrives at it.
    fn shut(&self) -> mpsc::Receiver<()> {
        let (arrived, arrivals) = mpsc::channel();
        *self.arrived.lock().unwrap() = Some(arrived);
        *self.shut.lock().unwrap() = true;
        arrivals
    }

    fn open(&self) {
        *self.shut.lock().unwrap() = false;
        self.opened.notify_all();
    }

    /// Passes the gate, waiting while it is shut.
    fn pass(&self) {
        let mut shut = self.shut.lock().unwrap();
        if *shut {
            if let Some(arrived) = self.arrived.lock().unwrap().as_ref() {
                let _ = arrived.send(());
            }
            while *shut {
                shut = self.opened.wait(shut).unwrap();
            }
        }
    }
}

impl Machine {
    fn new(port: u16) -> (Arc<Self>, mpsc::Receiver<Asked>) {
        let (told, events) = mpsc::channel();
        let machine = Self {
            port,
            told: Mutex::new(Some(told)),
            ..Self::default()
        };
        (Arc::new(machine), events)
    }

    fn add(&self, service: ServiceId, state: BackendState, claim: Option<MemoryClaim>) {
        self.instances.lock().unwrap().insert(
            service,
            Instance {
                held: matches!(state, BackendState::Ready | BackendState::Starting),
                state: Some(state),
                claim,
            },
        );
    }

    fn at_once(&self, yes: bool) {
        *self.at_once.lock().unwrap() = yes;
    }

    fn tell(&self, asked: Asked) {
        self.asked.lock().unwrap().push(asked);
        if let Some(told) = self.told.lock().unwrap().as_ref() {
            let _ = told.send(asked);
        }
    }

    fn asked(&self) -> Vec<Asked> {
        self.asked.lock().unwrap().clone()
    }

    /// Ends the load of `service`, ready or failed.
    fn finish_load(&self, service: ServiceId, ready: bool) {
        {
            let mut instances = self.instances.lock().unwrap();
            let instance = instances.get_mut(&service).unwrap();
            instance.state = Some(if ready {
                BackendState::Ready
            } else {
                BackendState::NotRunning
            });
            instance.held = ready;
        }
        let completion = self.loads.lock().unwrap().remove(&service).unwrap();
        completion.complete(if ready {
            Ok(())
        } else {
            Err(LoadFailure {
                code: Some(StartError::ExitedBeforeReady),
            })
        });
    }

    /// Completes the release of `service`: its memory is given back now.
    fn release(&self, service: ServiceId, observed: bool) {
        self.instances
            .lock()
            .unwrap()
            .get_mut(&service)
            .unwrap()
            .held = false;
        let completion = self.unloads.lock().unwrap().remove(&service).unwrap();
        completion.complete(Released { observed });
    }
}

impl Backends for Machine {
    fn lookup(&self, service: ServiceId) -> Option<Backend> {
        self.lookup_gate.pass();
        let instances = self.instances.lock().unwrap();
        let state = instances.get(&service)?.state?;
        Some(Backend {
            state,
            target: (state == BackendState::Ready).then(|| Target {
                port: self.port,
                secret: Some(SecretValue::new(SECRET)),
            }),
            api: serde_json::from_value(
                json!({ "adapter": "passthrough", "routes": ["chat"], "auth": "bearer" }),
            )
            .unwrap(),
            adapter: Some(
                serde_json::from_value(json!({
                    "kind": "passthrough", "routes": ["chat"], "path_prefix": SERVED_PREFIX
                }))
                .unwrap(),
            ),
        })
    }

    fn load(&self, service: ServiceId) -> LoadTicket {
        let (ticket, completion) = LoadTicket::new();
        {
            let mut instances = self.instances.lock().unwrap();
            let instance = instances.get_mut(&service).unwrap();
            instance.state = Some(BackendState::Starting);
            instance.held = true;
        }
        self.loads.lock().unwrap().insert(service, completion);
        self.tell(Asked::Load(service));
        self.load_gate.pass();
        if *self.at_once.lock().unwrap() {
            let ready = !self.failing.lock().unwrap().contains(&service);
            self.finish_load(service, ready);
        }
        ticket
    }

    fn unload(&self, service: ServiceId) -> ReleaseTicket {
        let (ticket, completion) = ReleaseTicket::new();
        {
            let mut instances = self.instances.lock().unwrap();
            let instance = instances.get_mut(&service).unwrap();
            // Stopped; its memory is held until the release says it was given back.
            instance.state = Some(BackendState::NotRunning);
        }
        self.unloads.lock().unwrap().insert(service, completion);
        self.tell(Asked::Unload(service));
        if *self.at_once.lock().unwrap() {
            self.release(service, true);
        }
        ticket
    }

    fn held(&self) -> HeldMemory {
        self.held_gate.pass();
        let mut held = HeldMemory::default();
        for (service, instance) in self.instances.lock().unwrap().iter() {
            if !instance.held {
                continue;
            }
            let Some(claim) = &instance.claim else {
                held.unclaimed.push(*service);
                continue;
            };
            for part in &claim.0 {
                if !held
                    .devices
                    .iter()
                    .any(|device| device.device == part.device)
                {
                    held.devices.push(DeviceHeld {
                        device: part.device.clone(),
                        held_bytes: 0,
                        claims: Vec::new(),
                    });
                }
                let device = held
                    .devices
                    .iter_mut()
                    .find(|device| device.device == part.device)
                    .unwrap();
                device.held_bytes += part.bytes;
                device.claims.push(HeldClaim {
                    service_id: *service,
                    bytes: part.bytes,
                });
            }
        }
        held
    }

    fn claim(&self, service: ServiceId) -> Option<MemoryClaim> {
        self.instances.lock().unwrap().get(&service)?.claim.clone()
    }
}

// ── the configuration ────────────────────────────────────────────────────────

// Wrapped as `Machine::add` takes a claim: an instance may claim nothing.
#[allow(clippy::unnecessary_wraps)]
fn ram(bytes: u64) -> Option<MemoryClaim> {
    Some(MemoryClaim(vec![ClaimedMemory {
        device: "ram".to_owned(),
        pool: MemoryPool::Ram,
        bytes,
        floor: None,
    }]))
}

struct Slot {
    service: ServiceId,
    model: &'static str,
    resident: bool,
}

fn slot(model: &'static str, resident: bool) -> Slot {
    Slot {
        service: ServiceId::generate(),
        model,
        resident,
    }
}

fn active(slots: &[&Slot], budget: Option<u64>, idle_unload_s: Option<u64>) -> ActiveConfig {
    ActiveConfig {
        schema_version: SCHEMA_VERSION,
        machine_id: MachineId::generate(),
        run_id: RunId::generate(),
        kb_release: 7,
        at: Timestamp::now(),
        slots: slots
            .iter()
            .map(|slot| ActiveSlot {
                slot: "text".to_owned(),
                engine: KbRef::from("engine.standin"),
                model: KbRef::from(slot.model),
                artifact: KbRef::from("artifact.standin-model"),
                service_id: slot.service,
                context: Some(4096),
                sequences: 4,
                resident: slot.resident,
                knobs: fire_types::tuning::Configuration::new(),
            })
            .collect(),
        residency: idle_unload_s.map(|idle| ActiveResidency {
            idle_unload_s: Some(idle),
        }),
        devices: budget
            .map(|bytes| {
                vec![DeviceBudget {
                    device: "ram".to_owned(),
                    budget_bytes: bytes,
                }]
            })
            .unwrap_or_default(),
    }
}

fn limits() -> Limits {
    Limits {
        client_poll: Duration::from_millis(40),
        ..Limits::default()
    }
}

fn chat(router: &Router, model: &str) -> Client {
    let body = format!(r#"{{"model":"{model}","messages":[{{"role":"user","content":"hello"}}]}}"#);
    let mut client = Client::default();
    router.handle(
        &DataRequest {
            route: Route::Chat,
            method: fire_types::endpoint::RouteMethod::Post,
            job: None,
            content: false,
            key_id: None,
            content_type: Some("application/json"),
            accept: Some("application/json"),
            body: body.as_bytes(),
        },
        &mut client,
    );
    client
}

fn next(events: &mpsc::Receiver<Asked>) -> Asked {
    events
        .recv_timeout(SOON)
        .expect("the router asked something")
}

/// Waits for the view to say something of an instance: an event with a deadline.
fn until(
    router: &Router,
    service: ServiceId,
    what: impl Fn(&fire_types::endpoint::InstanceResidency) -> bool,
) {
    let deadline = Instant::now() + SOON;
    loop {
        let view = router.residency();
        let instance = view
            .instances
            .iter()
            .find(|instance| instance.service_id == service)
            .unwrap();
        if what(instance) {
            return;
        }
        assert!(Instant::now() < deadline, "never: {instance:?}");
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn card<'a>(cards: &'a Value, model: &str) -> &'a Value {
    cards["data"]
        .as_array()
        .unwrap()
        .iter()
        .find(|card| card["id"] == model)
        .unwrap()
}

fn models(router: &Router) -> Value {
    let mut client = Client::default();
    router.handle(
        &DataRequest {
            route: Route::Models,
            method: fire_types::endpoint::RouteMethod::Get,
            job: None,
            content: false,
            key_id: None,
            content_type: None,
            accept: None,
            body: b"",
        },
        &mut client,
    );
    client.document()
}

// ── A-F11-28 ─────────────────────────────────────────────────────────────────

#[test]
fn a_cold_model_is_loaded_by_its_first_request() {
    let engine = engine();
    let (machine, events) = Machine::new(engine.port());
    let speech = slot("model.speech", false);
    machine.add(speech.service, BackendState::NotRunning, ram(400));
    let router = Router::new(
        Some(active(&[&speech], Some(1000), None)),
        Arc::clone(&machine) as Arc<dyn Backends>,
        limits(),
    );
    std::thread::scope(|scope| {
        let request = scope.spawn(|| chat(&router, "model.speech"));
        assert_eq!(next(&events), Asked::Load(speech.service));
        // While it loads, the view says so and the request is in flight.
        let view = router.residency();
        assert_eq!(view.instances[0].state, ServiceState::Starting);
        assert_eq!(view.instances[0].in_flight, 1);
        assert_eq!(view.devices[0].held_bytes, 400);
        machine.finish_load(speech.service, true);
        let answered = request.join().unwrap();
        assert_eq!(answered.status, Some(200));
        assert_eq!(answered.headers["fire-source"], "engine");
    });
    let timing = router.timings().pop().unwrap();
    assert!(timing.load_wait_ms.is_some(), "{timing:?}");
    // The next request finds it ready and asks nothing.
    let again = chat(&router, "model.speech");
    assert_eq!(again.status, Some(200));
    assert_eq!(router.timings().pop().unwrap().load_wait_ms, None);
    assert_eq!(machine.asked(), vec![Asked::Load(speech.service)]);
}

#[test]
fn two_loads_run_one_after_the_other() {
    let engine = engine();
    let (machine, events) = Machine::new(engine.port());
    let (speech, image) = (slot("model.speech", false), slot("model.image", false));
    machine.add(speech.service, BackendState::NotRunning, ram(400));
    machine.add(image.service, BackendState::NotRunning, ram(400));
    let router = Router::new(
        Some(active(&[&speech, &image], Some(1000), None)),
        Arc::clone(&machine) as Arc<dyn Backends>,
        limits(),
    );
    std::thread::scope(|scope| {
        let first = scope.spawn(|| chat(&router, "model.speech"));
        assert_eq!(next(&events), Asked::Load(speech.service));
        let second = scope.spawn(|| chat(&router, "model.image"));
        // The second request is in flight, waiting: its load is not asked while the first runs.
        until(&router, image.service, |instance| instance.in_flight == 1);
        assert_eq!(machine.asked(), vec![Asked::Load(speech.service)]);
        machine.finish_load(speech.service, true);
        assert_eq!(next(&events), Asked::Load(image.service));
        machine.finish_load(image.service, true);
        assert_eq!(first.join().unwrap().status, Some(200));
        assert_eq!(second.join().unwrap().status, Some(200));
    });
}

#[test]
fn the_least_recently_used_idle_model_is_unloaded_and_no_busy_or_resident_one() {
    let engine = engine();
    let (machine, events) = Machine::new(engine.port());
    machine.at_once(true);
    let text = slot("model.text", true);
    let (one, two, three) = (
        slot("model.one", false),
        slot("model.two", false),
        slot("model.three", false),
    );
    machine.add(text.service, BackendState::Ready, ram(300));
    for on_demand in [&one, &two, &three] {
        machine.add(on_demand.service, BackendState::NotRunning, ram(300));
    }
    let router = Router::new(
        Some(active(&[&text, &one, &two, &three], Some(1000), None)),
        Arc::clone(&machine) as Arc<dyn Backends>,
        limits(),
    );
    // One, then two, then one again: two is the least recently used.
    assert_eq!(chat(&router, "model.one").status, Some(200));
    assert_eq!(chat(&router, "model.two").status, Some(200));
    assert_eq!(chat(&router, "model.one").status, Some(200));
    while events.try_recv().is_ok() {}

    // Three needs room: two goes, and neither the resident model nor one.
    assert_eq!(chat(&router, "model.three").status, Some(200));
    assert_eq!(next(&events), Asked::Unload(two.service));
    assert_eq!(next(&events), Asked::Load(three.service));
    let view = router.residency();
    let unloaded = view
        .instances
        .iter()
        .find(|instance| instance.service_id == two.service)
        .unwrap()
        .unloaded
        .clone()
        .unwrap();
    assert_eq!(unloaded.cause, UnloadCause::Room);
    assert_eq!(unloaded.for_model.unwrap().as_str(), "model.three");

    // Two again, with one busy: the idle one, three, goes though one was used before it.
    let busy = router.using(one.service);
    assert_eq!(chat(&router, "model.two").status, Some(200));
    assert_eq!(next(&events), Asked::Unload(three.service));
    assert_eq!(next(&events), Asked::Load(two.service));
    drop(busy);
    assert!(
        !machine.asked().contains(&Asked::Unload(text.service)),
        "a resident model is never unloaded for room"
    );
}

#[test]
fn a_busy_candidate_is_no_room_with_retry_after() {
    let engine = engine();
    let (machine, _events) = Machine::new(engine.port());
    machine.at_once(true);
    let (one, two) = (slot("model.one", false), slot("model.two", false));
    machine.add(one.service, BackendState::NotRunning, ram(400));
    machine.add(two.service, BackendState::NotRunning, ram(400));
    let router = Router::new(
        Some(active(&[&one, &two], Some(600), None)),
        Arc::clone(&machine) as Arc<dyn Backends>,
        limits(),
    );
    assert_eq!(chat(&router, "model.one").status, Some(200));
    let busy = router.using(one.service);
    let refused = chat(&router, "model.two");
    assert_eq!(refused.status, Some(503));
    assert_eq!(refused.reason().as_deref(), Some("NO_ROOM"));
    assert!(refused.headers.contains_key("retry-after"));
    assert!(!machine.asked().contains(&Asked::Unload(one.service)));
    let view = router.residency();
    assert_eq!(view.instances[1].load_refused, Some(RefusalReason::NoRoom));
    // Once it is idle, the same request unloads it.
    drop(busy);
    assert_eq!(chat(&router, "model.two").status, Some(200));
    assert!(machine.asked().contains(&Asked::Unload(one.service)));
}

#[test]
fn nothing_to_unload_is_memory_not_available() {
    let engine = engine();
    let (machine, _events) = Machine::new(engine.port());
    machine.at_once(true);
    let (text, one) = (slot("model.text", true), slot("model.one", false));
    machine.add(text.service, BackendState::Ready, ram(400));
    machine.add(one.service, BackendState::NotRunning, ram(400));
    let router = Router::new(
        Some(active(&[&text, &one], Some(600), None)),
        Arc::clone(&machine) as Arc<dyn Backends>,
        limits(),
    );
    let refused = chat(&router, "model.one");
    assert_eq!(refused.status, Some(503));
    assert_eq!(refused.reason().as_deref(), Some("MEMORY_NOT_AVAILABLE"));
    assert!(!refused.headers.contains_key("retry-after"));
    assert_eq!(
        machine.asked(),
        Vec::<Asked>::new(),
        "nothing was loaded or unloaded"
    );
}

#[test]
fn a_claim_is_released_when_the_supervisor_says_so() {
    let engine = engine();
    let (machine, events) = Machine::new(engine.port());
    let (one, two) = (slot("model.one", false), slot("model.two", false));
    machine.add(one.service, BackendState::NotRunning, ram(400));
    machine.add(two.service, BackendState::NotRunning, ram(400));
    let router = Router::new(
        Some(active(&[&one, &two], Some(600), None)),
        Arc::clone(&machine) as Arc<dyn Backends>,
        limits(),
    );
    std::thread::scope(|scope| {
        let first = scope.spawn(|| chat(&router, "model.one"));
        assert_eq!(next(&events), Asked::Load(one.service));
        machine.finish_load(one.service, true);
        assert_eq!(first.join().unwrap().status, Some(200));

        let second = scope.spawn(|| chat(&router, "model.two"));
        assert_eq!(next(&events), Asked::Unload(one.service));
        // Stopped, and not yet released: still held, and two is not loaded.
        until(&router, one.service, |instance| {
            instance.state == ServiceState::Stopping
        });
        assert_eq!(router.residency().devices[0].held_bytes, 400);
        assert_eq!(
            machine.asked(),
            vec![Asked::Load(one.service), Asked::Unload(one.service)]
        );
        machine.release(one.service, false);
        assert_eq!(next(&events), Asked::Load(two.service));
        machine.finish_load(two.service, true);
        assert_eq!(second.join().unwrap().status, Some(200));
    });
    // A release that was not seen says so.
    let view = router.residency();
    assert_eq!(
        view.instances[0].notes,
        vec![fire_types::endpoint::ResidencyNote::ReleaseUnobserved]
    );
}

#[test]
fn an_idle_model_is_unloaded_and_loaded_again() {
    let engine = engine();
    let (machine, events) = Machine::new(engine.port());
    machine.at_once(true);
    let one = slot("model.one", false);
    machine.add(one.service, BackendState::NotRunning, ram(400));
    let router = Router::new(
        Some(active(&[&one], Some(1000), Some(60))),
        Arc::clone(&machine) as Arc<dyn Backends>,
        limits(),
    );
    assert_eq!(chat(&router, "model.one").status, Some(200));
    assert_eq!(next(&events), Asked::Load(one.service));
    // Not yet idle long enough: nothing.
    router.tick(Instant::now() + Duration::from_secs(30));
    assert!(events.try_recv().is_err());
    assert!(router.residency().instances[0].idle_since.is_some());
    // Past `idle_unload_s` (the clock is the test's): unloaded, cold again.
    router.tick(Instant::now() + Duration::from_secs(61));
    assert_eq!(next(&events), Asked::Unload(one.service));
    until(&router, one.service, |instance| {
        instance.state == ServiceState::Stopped
            && instance
                .unloaded
                .as_ref()
                .is_some_and(|unloaded| unloaded.cause == UnloadCause::Idle)
    });
    assert_eq!(card(&models(&router), "model.one")["fire"]["state"], "cold");
    assert_eq!(router.residency().devices[0].held_bytes, 0);
    // And the next request loads it again.
    assert_eq!(chat(&router, "model.one").status, Some(200));
    assert_eq!(next(&events), Asked::Load(one.service));
}

// ── A-F11-29 ─────────────────────────────────────────────────────────────────

#[test]
fn a_load_past_cold_wait_is_loading() {
    let engine = engine();
    let (machine, events) = Machine::new(engine.port());
    let one = slot("model.one", false);
    machine.add(one.service, BackendState::NotRunning, ram(400));
    let router = Router::new(
        Some(active(&[&one], Some(1000), None)),
        Arc::clone(&machine) as Arc<dyn Backends>,
        Limits {
            cold_wait: Duration::from_millis(300),
            ..limits()
        },
    );
    let refused = chat(&router, "model.one");
    assert_eq!(refused.status, Some(503));
    assert_eq!(refused.reason().as_deref(), Some("LOADING"));
    assert!(refused.headers.contains_key("retry-after"));
    // The load goes on without the request: it is not asked again.
    assert_eq!(next(&events), Asked::Load(one.service));
    machine.finish_load(one.service, true);
    assert_eq!(chat(&router, "model.one").status, Some(200));
    assert_eq!(machine.asked(), vec![Asked::Load(one.service)]);
}

#[test]
fn a_failed_load_answers_every_waiting_request() {
    let engine = engine();
    let (machine, events) = Machine::new(engine.port());
    let one = slot("model.one", false);
    machine.add(one.service, BackendState::NotRunning, ram(400));
    let router = Router::new(
        Some(active(&[&one], Some(1000), None)),
        Arc::clone(&machine) as Arc<dyn Backends>,
        limits(),
    );
    std::thread::scope(|scope| {
        let first = scope.spawn(|| chat(&router, "model.one"));
        assert_eq!(next(&events), Asked::Load(one.service));
        let second = scope.spawn(|| chat(&router, "model.one"));
        // Both are in flight: from here the failure is the answer of each, wherever the second
        // has got to — waiting on the load, waiting for its turn, or not yet looking (D-F11-75).
        until(&router, one.service, |instance| instance.in_flight == 2);
        machine.finish_load(one.service, false);
        for answered in [first.join().unwrap(), second.join().unwrap()] {
            assert_eq!(answered.status, Some(503));
            assert_eq!(answered.reason().as_deref(), Some("LOAD_FAILED"));
            // The start's own code is the admin's, never the client's.
            assert!(!String::from_utf8_lossy(&answered.body).contains("EXITED_BEFORE_READY"));
        }
    });
    // One load for both.
    assert_eq!(machine.asked(), vec![Asked::Load(one.service)]);
    let view = router.residency();
    assert_eq!(
        view.instances[0].load_refused,
        Some(RefusalReason::LoadFailed)
    );
    assert_eq!(
        view.instances[0].start_error,
        Some(StartError::ExitedBeforeReady)
    );
    // Degraded after its limit (the supervisor's to say): a request is told so at once.
    machine
        .instances
        .lock()
        .unwrap()
        .get_mut(&one.service)
        .unwrap()
        .state = Some(BackendState::Degraded);
    let refused = chat(&router, "model.one");
    assert_eq!(refused.reason().as_deref(), Some("DEGRADED"));
    assert_eq!(machine.asked().len(), 1);
}

/// D-F11-75, the M6 cascade's race: a request counted in flight that has not yet looked when its
/// instance's load fails — on a busy machine it can be that slow — is answered by the failure,
/// and never asks for a second load of its own (which nobody would complete, so that it waited
/// out `cold_wait`). The two requests are held where the race put them, at gates of the fake
/// machine: the first in the middle of making room, holding the token, the second before its
/// first look.
#[test]
fn a_request_on_its_way_when_the_load_fails_is_answered_by_the_failure() {
    let engine = engine();
    let (machine, events) = Machine::new(engine.port());
    let one = slot("model.one", false);
    machine.add(one.service, BackendState::NotRunning, ram(400));
    let router = Router::new(
        Some(active(&[&one], Some(1000), None)),
        Arc::clone(&machine) as Arc<dyn Backends>,
        // Bounded so that a regression fails in seconds rather than ten minutes; the fixed code
        // never waits on it.
        Limits {
            cold_wait: Duration::from_secs(30),
            ..limits()
        },
    );
    let making_room = machine.held_gate.shut();
    std::thread::scope(|scope| {
        let first = scope.spawn(|| chat(&router, "model.one"));
        making_room
            .recv_timeout(SOON)
            .expect("the first holds the token");
        let looking = machine.lookup_gate.shut();
        let second = scope.spawn(|| chat(&router, "model.one"));
        looking
            .recv_timeout(SOON)
            .expect("the second is on its way, and has not looked");
        machine.held_gate.open();
        assert_eq!(next(&events), Asked::Load(one.service));
        machine.finish_load(one.service, false);
        assert_eq!(
            first.join().unwrap().reason().as_deref(),
            Some("LOAD_FAILED")
        );
        machine.lookup_gate.open();
        let answered = second.join().unwrap();
        assert_eq!(answered.status, Some(503));
        assert_eq!(answered.reason().as_deref(), Some("LOAD_FAILED"));
    });
    assert_eq!(machine.asked(), vec![Asked::Load(one.service)]);
}

/// Lets a load held at the gate go, and ends it as failed if nothing ended it: what a test
/// that fails half-way leaves, so that its requests end and it does not wait at its own gate.
struct LetGo<'a>(&'a Machine, ServiceId);

impl Drop for LetGo<'_> {
    fn drop(&mut self) {
        self.0.load_gate.open();
        let pending = self.0.loads.lock().unwrap().contains_key(&self.1);
        if pending {
            self.0.finish_load(self.1, false);
        }
    }
}

/// How many requests the router counts in flight on `service` now.
fn in_flight(router: &Router, service: ServiceId) -> u32 {
    router
        .residency()
        .instances
        .iter()
        .find(|instance| instance.service_id == service)
        .map_or(0, |instance| instance.in_flight)
}

/// D-F11-54: a request that arrives while the router's own load of its instance is being
/// asked — the instance already says it is starting, and the load's ticket is not yet in the
/// router's hands — joins that load and is answered by it. It was refused `STARTING` at once:
/// on a loaded machine the moment between the two is long enough for a request to fall in,
/// which is how `a_failed_load_answers_every_waiting_request` failed in the pipeline. Held
/// there by a gate of the fake machine, for a load that ends ready and for one that fails.
#[test]
fn a_request_while_the_load_is_being_asked_joins_that_load() {
    for ready in [true, false] {
        let engine = engine();
        let (machine, events) = Machine::new(engine.port());
        let one = slot("model.one", false);
        machine.add(one.service, BackendState::NotRunning, ram(400));
        let router = Router::new(
            Some(active(&[&one], Some(1000), None)),
            Arc::clone(&machine) as Arc<dyn Backends>,
            // Bounded, so that a regression fails in seconds; the fixed code never waits on it.
            Limits {
                cold_wait: Duration::from_secs(30),
                ..limits()
            },
        );
        let asking = machine.load_gate.shut();
        std::thread::scope(|scope| {
            // Whatever fails below, the load is let go and ended, so that the requests end and
            // the test fails instead of waiting at its own gate.
            let _let_go = LetGo(&machine, one.service);
            let first = scope.spawn(|| chat(&router, "model.one"));
            assert_eq!(next(&events), Asked::Load(one.service));
            asking
                .recv_timeout(SOON)
                .expect("the load is asked, and its ticket not handed back");
            // The second finds the instance starting, and the load not yet in the ledger: it is
            // seen in flight beside the first, or it was answered at once.
            let second = scope.spawn(|| chat(&router, "model.one"));
            let deadline = Instant::now() + SOON;
            while !second.is_finished() && in_flight(&router, one.service) < 2 {
                assert!(
                    Instant::now() < deadline,
                    "the second request was never counted"
                );
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(
                !second.is_finished(),
                "the second request was answered before the load ended: {:?}",
                second.join().unwrap().reason()
            );
            machine.load_gate.open();
            machine.finish_load(one.service, ready);
            for answered in [first.join().unwrap(), second.join().unwrap()] {
                if ready {
                    assert_eq!(answered.status, Some(200));
                } else {
                    assert_eq!(answered.reason().as_deref(), Some("LOAD_FAILED"));
                }
            }
        });
        // One load for both.
        assert_eq!(machine.asked(), vec![Asked::Load(one.service)]);
    }
}

/// D-F11-75: a request that arrives once a failed load has been answered is a new request: it
/// asks for the load again, and is served when that one ends ready.
#[test]
fn a_request_after_a_failed_load_asks_for_it_again() {
    let engine = engine();
    let (machine, events) = Machine::new(engine.port());
    let one = slot("model.one", false);
    machine.add(one.service, BackendState::NotRunning, ram(400));
    let router = Router::new(
        Some(active(&[&one], Some(1000), None)),
        Arc::clone(&machine) as Arc<dyn Backends>,
        limits(),
    );
    std::thread::scope(|scope| {
        let first = scope.spawn(|| chat(&router, "model.one"));
        assert_eq!(next(&events), Asked::Load(one.service));
        machine.finish_load(one.service, false);
        assert_eq!(
            first.join().unwrap().reason().as_deref(),
            Some("LOAD_FAILED")
        );
        let again = scope.spawn(|| chat(&router, "model.one"));
        assert_eq!(next(&events), Asked::Load(one.service));
        machine.finish_load(one.service, true);
        assert_eq!(again.join().unwrap().status, Some(200));
    });
    assert_eq!(
        machine.asked(),
        vec![Asked::Load(one.service), Asked::Load(one.service)]
    );
}

#[test]
fn a_resident_model_starting_is_still_starting_at_once() {
    let engine = engine();
    let (machine, _events) = Machine::new(engine.port());
    let text = slot("model.text", true);
    machine.add(text.service, BackendState::Starting, ram(400));
    let router = Router::new(
        Some(active(&[&text], Some(1000), None)),
        Arc::clone(&machine) as Arc<dyn Backends>,
        limits(),
    );
    let began = Instant::now();
    let refused = chat(&router, "model.text");
    assert_eq!(refused.reason().as_deref(), Some("STARTING"));
    assert!(began.elapsed() < Duration::from_secs(5));
    // A resident model not running is not loaded by a request.
    machine
        .instances
        .lock()
        .unwrap()
        .get_mut(&text.service)
        .unwrap()
        .state = Some(BackendState::NotRunning);
    assert_eq!(
        chat(&router, "model.text").reason().as_deref(),
        Some("NOT_RUNNING")
    );
    assert_eq!(machine.asked(), Vec::<Asked>::new());
}

// ── A-F11-30 ─────────────────────────────────────────────────────────────────

#[test]
fn the_list_shows_cold_and_loads_nothing() {
    let engine = engine();
    let (machine, _events) = Machine::new(engine.port());
    let (text, one) = (slot("model.text", true), slot("model.one", false));
    machine.add(text.service, BackendState::Ready, ram(300));
    machine.add(one.service, BackendState::NotRunning, ram(300));
    let router = Router::new(
        Some(active(&[&text, &one], Some(1000), None)),
        Arc::clone(&machine) as Arc<dyn Backends>,
        limits(),
    );
    let cards = models(&router);
    assert_eq!(card(&cards, "model.text")["fire"]["state"], "ready");
    assert_eq!(card(&cards, "model.text")["fire"]["residency"], "resident");
    // The routes its model serves: those of its slot that its engine lists (D-F11-57).
    assert_eq!(
        card(&cards, "model.text")["fire"]["routes"],
        serde_json::json!(["chat"])
    );
    assert_eq!(card(&cards, "model.one")["fire"]["state"], "cold");
    assert_eq!(card(&cards, "model.one")["fire"]["residency"], "on_demand");
    assert_eq!(
        machine.asked(),
        Vec::<Asked>::new(),
        "the list loads nothing"
    );
}

#[test]
fn an_active_config_of_m3_loads_nothing_on_demand() {
    let engine = engine();
    let (machine, _events) = Machine::new(engine.port());
    let (text, one) = (slot("model.text", true), slot("model.one", false));
    machine.add(text.service, BackendState::Ready, ram(300));
    machine.add(one.service, BackendState::NotRunning, ram(300));
    let m3 = active(&[&text, &one], None, None);
    // The file as M3 wrote it: no `devices`, no `residency`.
    let written = serde_json::to_value(&m3).unwrap();
    assert!(written.get("devices").is_none() && written.get("residency").is_none());
    let router = Router::new(
        Some(m3),
        Arc::clone(&machine) as Arc<dyn Backends>,
        limits(),
    );
    let cards = models(&router);
    // Byte for byte the M3 card: no `residency` member, and `unavailable`, not `cold`.
    assert_eq!(
        card(&cards, "model.one")["fire"],
        json!({ "slot": "text", "state": "unavailable", "context": 4096, "sequences": 4 })
    );
    assert_eq!(
        card(&cards, "model.text")["fire"],
        json!({ "slot": "text", "state": "ready", "context": 4096, "sequences": 4 })
    );
    let refused = chat(&router, "model.one");
    assert_eq!(refused.reason().as_deref(), Some("MEMORY_NOT_AVAILABLE"));
    assert_eq!(chat(&router, "model.text").status, Some(200));
    assert_eq!(machine.asked(), Vec::<Asked>::new());
    // The view says there is no budget.
    assert_eq!(router.residency().devices.len(), 0);
}

// ── the admin's two acts (D-F11-74) ──────────────────────────────────────────

#[test]
fn a_resident_model_unloaded_by_hand_stays_down_until_loaded_by_hand() {
    let engine = engine();
    let (machine, events) = Machine::new(engine.port());
    machine.at_once(true);
    let (text, one) = (slot("model.text", true), slot("model.one", false));
    machine.add(text.service, BackendState::Ready, ram(300));
    machine.add(one.service, BackendState::NotRunning, ram(300));
    let router = Router::new(
        Some(active(&[&text, &one], Some(1000), None)),
        Arc::clone(&machine) as Arc<dyn Backends>,
        limits(),
    );
    router.unload("model.text").unwrap();
    assert_eq!(next(&events), Asked::Unload(text.service));
    assert_eq!(
        chat(&router, "model.text").reason().as_deref(),
        Some("NOT_RUNNING")
    );
    let view = router.residency();
    assert_eq!(
        view.instances[0].unloaded.as_ref().unwrap().cause,
        UnloadCause::ByHand
    );
    assert_eq!(
        card(&models(&router), "model.text")["fire"]["state"],
        "unavailable"
    );

    router.load("model.text").unwrap();
    assert_eq!(next(&events), Asked::Load(text.service));
    assert_eq!(chat(&router, "model.text").status, Some(200));

    // An on-demand model loaded by hand, and unloaded by hand: cold again.
    router.load("model.one").unwrap();
    assert_eq!(next(&events), Asked::Load(one.service));
    router.unload("model.one").unwrap();
    assert_eq!(next(&events), Asked::Unload(one.service));
    assert_eq!(card(&models(&router), "model.one")["fire"]["state"], "cold");
    // An unload of a model not loaded changes nothing.
    router.unload("model.one").unwrap();
    assert!(events.try_recv().is_err());
    assert_eq!(
        router.load("model.none"),
        Err(RefusalReason::ModelNotConfigured)
    );
}
