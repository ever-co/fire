// SPDX-License-Identifier: Apache-2.0
//! Local telemetry while `fire serve` runs (spec F18, D-F18-2 … D-F18-5, D-F18-15, D-F18-23).
//!
//! One thread: every `telemetry.sample_seconds` it takes a sample, sends it as the `sample`
//! event, and — while this process holds the state root's lock, which is when Fire writes
//! anything (D-F18-8) — keeps it, writes each finished minute with the model endpoint's requests
//! of that minute, prunes at the day's turn and at start, and hands what is queued to the
//! sender when it is due. The endpoint's timings reach it through [`Usage`], the sink the
//! router is given (`AR-F11-40`).

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use fire_kb::Kb;
use fire_state::{StateDir, StateLock};
use fire_telemetry::events::note;
use fire_telemetry::sample::Steady;
use fire_telemetry::share::document::{self, Context};
use fire_telemetry::share::{ReleaseFacts, send};
use fire_telemetry::store::{Appended, TelemetryStore};
use fire_telemetry::{ProcessShares, Sampler, SystemReader, Totals, UsageSink, day};
use fire_types::endpoint::RequestTiming;
use fire_types::telemetry::{
    CpuReading, DeviceReading, MemoryReading, Minute, ModelMinute, Sample, ServiceReading,
    StorageReading, TelemetryEventKind,
};
use fire_types::{Config, Object, TelemetrySettings, Timestamp};
use serde_json::json;

use crate::commands::share::{NetTransport, endpoint};

/// What the server reads of this run: the newest sample, the counters, the last minute.
#[derive(Debug, Default)]
pub(crate) struct LiveTelemetry {
    usage: Arc<UsageSink>,
    latest: Mutex<Option<Sample>>,
    last: Mutex<Vec<ModelMinute>>,
}

impl LiveTelemetry {
    pub(crate) fn new() -> Self {
        Self::default()
    }

    /// The sink the router hands its timings to.
    pub(crate) fn sink(&self) -> Arc<dyn fire_router::TimingSink> {
        Arc::new(Usage(Arc::clone(&self.usage)))
    }
}

impl fire_server::Live for LiveTelemetry {
    fn latest(&self) -> Option<Sample> {
        self.latest
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn totals(&self) -> Vec<(String, Totals)> {
        self.usage.totals()
    }

    fn last_minute(&self) -> Vec<ModelMinute> {
        self.last
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }
}

/// The router's sink: each timing counted into its model's minute.
struct Usage(Arc<UsageSink>);

impl fire_router::TimingSink for Usage {
    fn record(&self, timing: RequestTiming) {
        self.0.record(&timing);
    }
}

/// The processor and memory, over the window since the last tick.
struct Machine(Option<fire_engines::LoadMark>);

impl SystemReader for Machine {
    fn read(&mut self) -> (Option<CpuReading>, Option<MemoryReading>) {
        let ended = self.0.take().map(|mark| fire_engines::machine_load(&mark));
        self.0 = Some(fire_engines::machine_window());
        let Some(load) = ended else {
            // The first tick has no window behind it: memory only.
            let memory = fire_probe::system_memory();
            return (
                None,
                Some(MemoryReading {
                    total_bytes: memory.total_bytes,
                    available_bytes: memory.available_bytes,
                }),
            );
        };
        (
            Some(CpuReading {
                busy_percent: load.cpu_busy_percent,
            }),
            Some(MemoryReading {
                total_bytes: load.memory_total_bytes,
                available_bytes: load.memory_available_bytes,
            }),
        )
    }
}

/// The instances the server's starter owns, with what their processes held when the thread
/// that owns them last looked (spec F18, D-F18-49; F10, D-F10-108).
struct Services {
    engines: Arc<dyn fire_server::Engines>,
    shares: ProcessShares,
    /// The longest a sample may be old and still be this tick's: the sampler's period.
    period_ms: Arc<AtomicU64>,
}

impl fire_telemetry::ServiceReader for Services {
    fn read(&mut self) -> Vec<ServiceReading> {
        let samples: BTreeMap<_, _> = self.engines.samples().into_iter().collect();
        self.shares.readings(
            self.engines.services(),
            &samples,
            Timestamp::now(),
            self.period_ms.load(Ordering::SeqCst),
        )
    }
}

/// The cards, through F02's readers opened once (spec F18, D-F18-47), or recorded readings
/// played back (D-F18-48).
struct CardReader(fire_probe::cards::Cards);

impl fire_telemetry::DeviceReader for CardReader {
    fn read(&mut self) -> Vec<DeviceReading> {
        self.0.read()
    }
}

/// The volume the model store is on.
struct Store(PathBuf);

impl fire_telemetry::StorageReader for Store {
    fn read(&mut self) -> Option<StorageReading> {
        fire_probe::free_space(&self.0).map(|free| StorageReading {
            models_free_bytes: Some(free),
        })
    }
}

/// The settings as `config.json` holds them now.
fn settings(dir: &StateDir) -> (TelemetrySettings, Config) {
    let config: Config = fire_state::RelPath::new(fire_state::layout::files::CONFIG)
        .ok()
        .and_then(|path| dir.read_json(&path).ok().flatten())
        .unwrap_or_default();
    (config.telemetry, config)
}

/// The lock this process holds on `root`, if it holds it now.
fn held(root: &std::path::Path) -> Option<Arc<StateLock>> {
    crate::writer::held().filter(|lock| crate::writer::same(lock.root(), root))
}

fn data(value: serde_json::Value) -> Object {
    match value {
        serde_json::Value::Object(map) => map,
        _ => Object::new(),
    }
}

/// The sampler's thread, stopped when asked.
pub(crate) struct Sampling {
    stop: Arc<AtomicBool>,
    thread: std::thread::JoinHandle<()>,
}

impl Sampling {
    /// Stops the thread and waits for it: its last tick ends first.
    pub(crate) fn stop(self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.thread.join();
    }
}

/// Mounts `kept` on `server` and starts the sampler's thread for the state root at `root`.
/// `replay`: recorded card readings stand in for the machine's cards (D-F18-48).
pub(crate) fn start(
    server: fire_server::Server,
    root: &std::path::Path,
    kept: &Arc<LiveTelemetry>,
    engines: &Arc<super::slot::EngineSlot>,
    replay: Option<fire_probe::cards::Replay>,
) -> (fire_server::Server, Sampling) {
    let server = server.with_telemetry(Arc::clone(kept) as Arc<dyn fire_server::Live>);
    let stop = Arc::new(AtomicBool::new(false));
    let thread = spawn(
        root.to_path_buf(),
        Arc::clone(kept),
        server.events(),
        Arc::clone(engines) as Arc<dyn fire_server::Engines>,
        Arc::clone(&stop),
        replay,
    );
    (server, Sampling { stop, thread })
}

/// Starts the thread; it ends when `stop` is set.
pub(crate) fn spawn(
    root: PathBuf,
    live: Arc<LiveTelemetry>,
    events: fire_server::Events,
    engines: Arc<dyn fire_server::Engines>,
    stop: Arc<AtomicBool>,
    replay: Option<fire_probe::cards::Replay>,
) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || run(&root, &live, &events, engines, &stop, replay))
}

#[allow(clippy::needless_pass_by_value, clippy::too_many_lines)]
fn run(
    root: &std::path::Path,
    live: &LiveTelemetry,
    events: &fire_server::Events,
    engines: Arc<dyn fire_server::Engines>,
    stop: &AtomicBool,
    replay: Option<fire_probe::cards::Replay>,
) {
    let dir = StateDir::new(root);
    // The volume the model store is on: the setting's folder, or the state root's.
    let models = settings(&dir)
        .1
        .models_dir
        .map_or_else(|| root.to_path_buf(), PathBuf::from);
    // The cards' sources are opened here, once, on the thread that asks them (D-F18-47).
    let (cards, replayed) = match replay {
        Some(replay) => (fire_probe::cards::Cards::of(vec![Box::new(replay)]), true),
        None => (fire_probe::cards::Cards::open(), false),
    };
    let period_ms = Arc::new(AtomicU64::new(10_000));
    let mut sampler = Sampler::new(Box::new(Steady::start()))
        .with_system(Box::new(Machine(None)))
        .with_devices(Box::new(CardReader(cards)), replayed)
        .with_services(Box::new(Services {
            engines,
            shares: ProcessShares::default(),
            period_ms: Arc::clone(&period_ms),
        }))
        .with_storage(Box::new(Store(models)));
    let mut store = TelemetryStore::new(&dir);
    let mut minute_samples: Vec<Sample> = Vec::new();
    let mut pruned_on: Option<String> = None;
    let mut last_send_check: Option<i128> = None;
    while !stop.load(Ordering::SeqCst) {
        let settings = settings(&dir).0;
        let now = Timestamp::now();
        let interval_ms = u64::from(settings.sample_seconds.max(1)) * 1000;
        period_ms.store(interval_ms, Ordering::SeqCst);
        let sample = sampler.tick(now, interval_ms);
        // Live only: no `id`, so a reader's place in the stream is the runs' (D-F18-39).
        let _ = events.publish_live(fire_server::events::SAMPLE, &sample);
        *live.latest.lock().unwrap_or_else(PoisonError::into_inner) = Some(sample.clone());

        if let Some(lock) = held(root) {
            // At start and at the day's turn: what is past its window goes.
            let today = day::day_of(now);
            if pruned_on.as_deref() != Some(today.as_str()) {
                let _ = store.prune(&lock, now, &settings);
                pruned_on = Some(today);
            }
            if let Ok(Appended::Capped { first: true }) =
                store.append_sample(&lock, &sample, &settings)
            {
                let _ = note(
                    &dir,
                    &lock,
                    TelemetryEventKind::Service,
                    data(json!({ "samples": "capped", "day": day::day_of(now) })),
                );
            }
            // Each minute that ended: its samples summarised, with the endpoint's requests.
            let this_minute = day::minute_of(now);
            let mut finished: Vec<(Timestamp, Vec<ModelMinute>)> =
                live.usage.drain_before(this_minute);
            let earlier: Vec<Timestamp> = minute_samples
                .iter()
                .map(|sample| day::minute_of(sample.at))
                .filter(|minute| *minute < this_minute)
                .collect();
            for minute in earlier {
                if !finished.iter().any(|(at, _)| *at == minute) {
                    finished.push((minute, Vec::new()));
                }
            }
            finished.sort_by_key(|(at, _)| *at);
            finished.dedup_by_key(|(at, _)| *at);
            for (at, usage) in finished {
                let of: Vec<&Sample> = minute_samples
                    .iter()
                    .filter(|sample| day::minute_of(sample.at) == at)
                    .collect();
                let minute = Minute {
                    usage: usage.clone(),
                    ..fire_telemetry::sample::summarise(at, &of)
                };
                if matches!(
                    store.append_minute(&lock, &minute, &settings),
                    Ok(Appended::Written)
                ) {
                    let _ = note(
                        &dir,
                        &lock,
                        TelemetryEventKind::Minute,
                        data(serde_json::to_value(&minute).unwrap_or_default()),
                    );
                }
                *live.last.lock().unwrap_or_else(PoisonError::into_inner) = usage;
            }
            minute_samples.retain(|kept| day::minute_of(kept.at) >= this_minute);
            minute_samples.push(sample);

            // The sender: looked at every five minutes, sending when something is queued and its
            // back-off allows (D-F18-15).
            let due =
                last_send_check.is_none_or(|last| now.unix_millis() - last >= 5 * day::MINUTE_MS);
            if due {
                last_send_check = Some(now.unix_millis());
                share_when_due(&dir, &lock, now);
            }
        }

        // The next tick, or the end: the flag is looked at every tenth of a second.
        let mut waited = 0;
        while waited < interval_ms && !stop.load(Ordering::SeqCst) {
            std::thread::sleep(Duration::from_millis(100));
            waited += 100;
        }
    }
}

/// Sends what is queued when the switch in force is on and was shown — the person's, or an
/// attachment's decision over it (spec F19, D-F19-25) — an ingest is named and the back-off
/// allows; writes the `sharing` event of an exchange.
fn share_when_due(dir: &StateDir, lock: &StateLock, now: Timestamp) {
    let Ok(sharing) = document::sharing(dir) else {
        return;
    };
    if !sharing.results || sharing.shown_at.is_none() {
        return;
    }
    let Ok(endpoint) = endpoint(sharing.endpoint.as_deref()) else {
        return;
    };
    let Ok(state) = fire_telemetry::share::receipts::state(dir) else {
        return;
    };
    if state.next_attempt.is_some_and(|next| next > now) {
        return;
    }
    let release = Kb::open(dir.root())
        .ok()
        .and_then(|kb| kb.release().ok().cloned());
    let context = Context {
        dir,
        endpoint: Ok(endpoint.clone()),
        sharing,
        facts: release
            .as_deref()
            .map(|release| release as &dyn ReleaseFacts),
        now,
    };
    let Ok(queue) = document::queue(&context) else {
        return;
    };
    if queue.queued.is_empty() {
        return;
    }
    let preview = send::preview(&queue);
    let Ok(sent) = send::send(
        dir,
        lock,
        &NetTransport::new(),
        &endpoint,
        &preview,
        &send::recorded_at(&queue),
        now,
    ) else {
        return;
    };
    for receipt in &sent.receipts {
        let (accepted, rejected) = receipt
            .answer
            .as_ref()
            .map_or((0, receipt.records.len()), |answer| {
                (answer.accepted.len(), answer.rejected.len())
            });
        let _ = note(
            dir,
            lock,
            TelemetryEventKind::Sharing,
            data(json!({
                "receipt_id": receipt.receipt_id,
                "accepted": accepted,
                "rejected": rejected,
            })),
        );
    }
}
