// SPDX-License-Identifier: Apache-2.0
//! The sampler (spec F18, D-F18-2): one [`Sample`] per tick, from readers the server hands in.
//!
//! Every reader is a trait, so the tests use fakes and this crate reads nothing of the machine
//! itself: the device figures come from F02's readers (`AR-F02-40`), the processes' from F10's
//! sample (`AR-F10-40`), the processor and memory from the counters the probe reads. **A figure
//! a reader did not give is absent, never nought.** One tick has a budget of wall time; a
//! reader that is still going when it is spent has its figure left out of that tick, and a
//! reader that would start after it is spent is not asked.

use std::collections::BTreeMap;
use std::time::Duration;

use fire_types::measure::ProcessSample;
use fire_types::service::ServiceStatus;
use fire_types::telemetry::{
    CpuReading, DeviceReading, MemoryReading, Minute, Sample, ServiceReading, StorageReading,
};
use fire_types::{ServiceId, Timestamp};

/// The processor and main memory.
pub trait SystemReader: Send {
    /// One reading. Either half is `None` when it could not be read.
    fn read(&mut self) -> (Option<CpuReading>, Option<MemoryReading>);
}

/// The graphics processors, each by F02's stable id (`AR-F02-40`).
pub trait DeviceReader: Send {
    /// One reading per device that gave a figure.
    fn read(&mut self) -> Vec<DeviceReading>;
}

/// The running instances and their processes (`AR-F10-40`).
pub trait ServiceReader: Send {
    /// One reading per instance.
    fn read(&mut self) -> Vec<ServiceReading>;
}

/// The volume the model store is on (D-F18-23).
pub trait StorageReader: Send {
    /// Its free space. `None`: it could not be read.
    fn read(&mut self) -> Option<StorageReading>;
}

/// A monotonic clock: what a tick's budget is measured on. A fake one moves when a test says.
pub trait Monotonic: Send {
    /// The time since an arbitrary start that never goes back.
    fn elapsed(&self) -> Duration;
}

/// The real monotonic clock.
#[derive(Debug, Clone, Copy)]
pub struct Steady(std::time::Instant);

impl Steady {
    /// Starts it now.
    pub fn start() -> Self {
        Self(std::time::Instant::now())
    }
}

impl Monotonic for Steady {
    fn elapsed(&self) -> Duration {
        self.0.elapsed()
    }
}

/// The default budget of one tick (D-F18-2).
pub const TICK_BUDGET: Duration = Duration::from_millis(200);

/// The readers, and the budget a tick has.
pub struct Sampler {
    system: Option<Box<dyn SystemReader>>,
    devices: Option<Box<dyn DeviceReader>>,
    services: Option<Box<dyn ServiceReader>>,
    storage: Option<Box<dyn StorageReader>>,
    clock: Box<dyn Monotonic>,
    budget: Duration,
    replayed: bool,
}

impl std::fmt::Debug for Sampler {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sampler")
            .field("budget", &self.budget)
            .field("replayed", &self.replayed)
            .finish_non_exhaustive()
    }
}

impl Sampler {
    /// A sampler with no reader: each `with_*` adds one.
    pub fn new(clock: Box<dyn Monotonic>) -> Self {
        Self {
            system: None,
            devices: None,
            services: None,
            storage: None,
            clock,
            budget: TICK_BUDGET,
            replayed: false,
        }
    }

    /// Reads the processor and memory with `reader`.
    #[must_use]
    pub fn with_system(mut self, reader: Box<dyn SystemReader>) -> Self {
        self.system = Some(reader);
        self
    }

    /// Reads the devices with `reader`. `replayed`: its figures are recorded readings played
    /// back (`--telemetry-replay`), and every sample says so.
    #[must_use]
    pub fn with_devices(mut self, reader: Box<dyn DeviceReader>, replayed: bool) -> Self {
        self.devices = Some(reader);
        self.replayed = replayed;
        self
    }

    /// Reads the instances with `reader`.
    #[must_use]
    pub fn with_services(mut self, reader: Box<dyn ServiceReader>) -> Self {
        self.services = Some(reader);
        self
    }

    /// Reads the model store's volume with `reader`.
    #[must_use]
    pub fn with_storage(mut self, reader: Box<dyn StorageReader>) -> Self {
        self.storage = Some(reader);
        self
    }

    /// Sets the budget of one tick.
    #[must_use]
    pub const fn with_budget(mut self, budget: Duration) -> Self {
        self.budget = budget;
        self
    }

    /// Takes one tick at `at`, of a sampler whose period is `interval_ms`.
    pub fn tick(&mut self, at: Timestamp, interval_ms: u64) -> Sample {
        let start = self.clock.elapsed();
        let budget = self.budget;
        let clock = &*self.clock;
        // A reader runs only while the budget lasts, and its figure counts only if it ended
        // within it.
        let within = |read: &mut dyn FnMut() -> bool| -> bool {
            if clock.elapsed().saturating_sub(start) >= budget {
                return false;
            }
            read() && clock.elapsed().saturating_sub(start) <= budget
        };

        let (mut cpu, mut memory) = (None, None);
        if let Some(reader) = self.system.as_mut() {
            let mut got = (None, None);
            if within(&mut || {
                got = reader.read();
                true
            }) {
                (cpu, memory) = got;
            }
        }
        let mut devices = Vec::new();
        if let Some(reader) = self.devices.as_mut() {
            let mut got = Vec::new();
            if within(&mut || {
                got = reader.read();
                true
            }) {
                devices = got;
            }
        }
        let mut services = Vec::new();
        if let Some(reader) = self.services.as_mut() {
            let mut got = Vec::new();
            if within(&mut || {
                got = reader.read();
                true
            }) {
                services = got;
            }
        }
        let mut storage = None;
        if let Some(reader) = self.storage.as_mut() {
            let mut got = None;
            if within(&mut || {
                got = reader.read();
                true
            }) {
                storage = got;
            }
        }
        Sample {
            at,
            interval_ms,
            cpu: cpu.filter(|reading| reading.busy_percent.is_some()),
            memory: memory.filter(|reading| {
                reading.total_bytes.is_some() || reading.available_bytes.is_some()
            }),
            devices,
            services,
            storage: storage.filter(|reading| reading.models_free_bytes.is_some()),
            replayed: self.replayed && self.devices.is_some(),
        }
    }
}

/// Each instance's figures from the process samples its owner keeps (spec F18, D-F18-49; F10,
/// D-F10-108): `resident_bytes` from the newest sample, and `cpu_percent` — the share of one
/// logical processor's time — from two samples of the same process. A sample older than
/// `max_age_ms` is not this tick's, and gives neither figure.
#[derive(Debug, Clone, Default)]
pub struct ProcessShares {
    /// Each instance's last sample counted: its moment and its processor time.
    last: BTreeMap<ServiceId, (i128, u64)>,
}

impl ProcessShares {
    /// One reading per instance of `statuses`, from `samples`, at `now`.
    pub fn readings(
        &mut self,
        statuses: Vec<ServiceStatus>,
        samples: &BTreeMap<ServiceId, ProcessSample>,
        now: Timestamp,
        max_age_ms: u64,
    ) -> Vec<ServiceReading> {
        let fresh = |sample: &&ProcessSample| {
            let age = now.unix_millis() - sample.at.unix_millis();
            age >= 0 && age <= i128::from(max_age_ms)
        };
        let readings = statuses
            .into_iter()
            .map(|status| {
                let id = status.service_id;
                let sample = samples.get(&id).filter(fresh);
                let cpu_percent = sample.and_then(|sample| {
                    let now_ms = sample.cpu_ms?;
                    let (then_at, then_ms) = *self.last.get(&id)?;
                    share(then_at, then_ms, sample.at.unix_millis(), now_ms)
                });
                if let Some(sample) = sample
                    && let Some(cpu_ms) = sample.cpu_ms
                {
                    self.last.insert(id, (sample.at.unix_millis(), cpu_ms));
                }
                ServiceReading {
                    id,
                    model: Some(status.model.as_str().to_owned()),
                    state: status.state,
                    resident_bytes: sample.and_then(|sample| sample.resident_bytes),
                    cpu_percent,
                }
            })
            .collect::<Vec<_>>();
        // An instance no longer listed is forgotten.
        self.last
            .retain(|id, _| readings.iter().any(|reading| reading.id == *id));
        readings
    }
}

/// The processor time between two samples over the wall time between them, as a share of one
/// logical processor, per cent. `None` when no time passed between them, or the processor time
/// went back (another process under the same instance).
#[allow(clippy::cast_precision_loss)]
fn share(then_at: i128, then_ms: u64, now_at: i128, now_ms: u64) -> Option<f64> {
    let wall = now_at - then_at;
    if wall <= 0 || now_ms < then_ms {
        return None;
    }
    // Both counts are far below where a double stops holding them exactly.
    Some((now_ms - then_ms) as f64 / wall as f64 * 100.0)
}

/// The system half of a minute (D-F18-3): the mean of each figure over the samples that gave
/// it, the last total of memory, and the last free space of the model store's volume. A figure
/// no sample gave is absent.
pub fn summarise(at: Timestamp, samples: &[&Sample]) -> Minute {
    let busy = mean(samples.iter().filter_map(|sample| sample.cpu?.busy_percent));
    let available = mean_u64(
        samples
            .iter()
            .filter_map(|sample| sample.memory?.available_bytes),
    );
    let total = samples
        .iter()
        .rev()
        .find_map(|sample| sample.memory?.total_bytes);
    let mut ids: Vec<&fire_types::DeviceId> = Vec::new();
    for sample in samples {
        for device in &sample.devices {
            if !device.id_not_stable && !ids.contains(&&device.id) {
                ids.push(&device.id);
            }
        }
    }
    let devices = ids
        .into_iter()
        .map(|id| {
            let of = || {
                samples
                    .iter()
                    .flat_map(|sample| sample.devices.iter())
                    .filter(move |device| device.id == *id)
            };
            DeviceReading {
                id: id.clone(),
                id_not_stable: false,
                utilization_percent: mean(of().filter_map(|device| device.utilization_percent)),
                memory_used_bytes: mean_u64(of().filter_map(|device| device.memory_used_bytes)),
                memory_total_bytes: of()
                    .filter_map(|device| device.memory_total_bytes)
                    .next_back(),
                temperature_celsius: mean(of().filter_map(|device| device.temperature_celsius)),
                power_watts: mean(of().filter_map(|device| device.power_watts)),
            }
        })
        .collect();
    let free = samples
        .iter()
        .rev()
        .find_map(|sample| sample.storage?.models_free_bytes);
    Minute {
        at,
        samples: u32::try_from(samples.len()).unwrap_or(u32::MAX),
        cpu: busy.map(|busy| CpuReading {
            busy_percent: Some(busy),
        }),
        memory: (available.is_some() || total.is_some()).then_some(MemoryReading {
            total_bytes: total,
            available_bytes: available,
        }),
        devices,
        storage: free.map(|free| StorageReading {
            models_free_bytes: Some(free),
        }),
        usage: Vec::new(),
    }
}

#[allow(clippy::cast_precision_loss)]
fn mean(values: impl Iterator<Item = f64>) -> Option<f64> {
    let (sum, count) = values.fold((0.0, 0_u32), |(sum, count), value| (sum + value, count + 1));
    (count > 0).then(|| sum / f64::from(count))
}

#[allow(
    clippy::cast_precision_loss,
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss
)]
fn mean_u64(values: impl Iterator<Item = u64>) -> Option<u64> {
    mean(values.map(|value| value as f64)).map(|value| value.round() as u64)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    /// A clock that moves only when a fake reader says it took a while.
    #[derive(Clone, Default)]
    struct FakeClock(Arc<AtomicU64>);

    impl FakeClock {
        fn spend(&self, ms: u64) {
            self.0.fetch_add(ms, Ordering::SeqCst);
        }
    }

    impl Monotonic for FakeClock {
        fn elapsed(&self) -> Duration {
            Duration::from_millis(self.0.load(Ordering::SeqCst))
        }
    }

    struct System(FakeClock, u64);

    impl SystemReader for System {
        fn read(&mut self) -> (Option<CpuReading>, Option<MemoryReading>) {
            self.0.spend(self.1);
            (
                Some(CpuReading {
                    busy_percent: Some(12.5),
                }),
                // The system gave no available memory, only the total.
                Some(MemoryReading {
                    total_bytes: Some(32 << 30),
                    available_bytes: None,
                }),
            )
        }
    }

    struct Devices(FakeClock, u64);

    impl DeviceReader for Devices {
        fn read(&mut self) -> Vec<DeviceReading> {
            self.0.spend(self.1);
            vec![DeviceReading {
                id: serde_json::from_value(serde_json::json!("gpu:pci:0000:01:00.0")).unwrap(),
                id_not_stable: false,
                utilization_percent: Some(80.0),
                memory_used_bytes: Some(1 << 30),
                memory_total_bytes: Some(12 << 30),
                temperature_celsius: None,
                power_watts: None,
            }]
        }
    }

    struct Storage(FakeClock, u64);

    impl StorageReader for Storage {
        fn read(&mut self) -> Option<StorageReading> {
            self.0.spend(self.1);
            Some(StorageReading {
                models_free_bytes: Some(5 << 30),
            })
        }
    }

    fn at() -> Timestamp {
        "2026-11-16T10:04:10.000Z".parse().unwrap()
    }

    #[test]
    fn a1_a_tick_writes_only_the_figures_given() {
        let clock = FakeClock::default();
        let mut sampler = Sampler::new(Box::new(clock.clone()))
            .with_system(Box::new(System(clock.clone(), 5)))
            .with_devices(Box::new(Devices(clock.clone(), 20)), false)
            .with_storage(Box::new(Storage(clock, 1)));
        let sample = sampler.tick(at(), 10_000);
        assert_eq!(sample.cpu.unwrap().busy_percent, Some(12.5));
        let memory = sample.memory.unwrap();
        assert_eq!(memory.available_bytes, None, "absent, never nought");
        assert_eq!(sample.devices.len(), 1);
        assert_eq!(sample.devices[0].temperature_celsius, None);
        assert_eq!(sample.storage.unwrap().models_free_bytes, Some(5 << 30));
        assert_eq!(sample.services.len(), 0);
        assert!(!sample.replayed);
        let written = serde_json::to_value(&sample).unwrap();
        assert!(written["memory"].get("available_bytes").is_none());
        assert!(written.get("services").is_none());
    }

    #[test]
    fn a1_a_reader_past_the_budget_leaves_its_figure_absent_and_the_tick_on_time() {
        let clock = FakeClock::default();
        // The devices take 250 ms of a 200 ms budget: their figure is left out, and the
        // storage reader after them is not asked at all.
        let mut sampler = Sampler::new(Box::new(clock.clone()))
            .with_system(Box::new(System(clock.clone(), 5)))
            .with_devices(Box::new(Devices(clock.clone(), 250)), false)
            .with_storage(Box::new(Storage(clock.clone(), 1)));
        let sample = sampler.tick(at(), 10_000);
        assert!(sample.cpu.is_some());
        assert_eq!(sample.devices.len(), 0);
        assert_eq!(sample.storage, None);
        assert_eq!(
            clock.elapsed(),
            Duration::from_millis(255),
            "storage was not asked"
        );
    }

    fn status(id: ServiceId) -> ServiceStatus {
        serde_json::from_value(serde_json::json!({
            "service_id": id, "definition": "service.llama-server", "engine": "engine.llama-cpp",
            "slot": "text", "model": "model.qwen3-8b", "state": "ready",
            "since": "2026-11-16T10:00:00.000Z", "restarts": 0, "upstream_auth": "none",
            "log": "services/x/engine.log"
        }))
        .unwrap()
    }

    fn process(at: &str, resident: u64, cpu_ms: u64) -> ProcessSample {
        serde_json::from_value(serde_json::json!({
            "at": at, "scope": "process", "resident_bytes": resident, "cpu_ms": cpu_ms,
            "source": { "resident_bytes": "WorkingSetSize", "cpu_ms": "times" }
        }))
        .unwrap()
    }

    /// A-F18-23 (D-F18-49): resident memory from the newest sample, the processor share from two
    /// samples of the same process, and nothing from a sample older than a tick.
    #[test]
    fn a23_an_engines_memory_and_processor_share_from_its_samples() {
        let id = ServiceId::generate();
        let mut shares = ProcessShares::default();
        let now = |text: &str| -> Timestamp { text.parse().unwrap() };
        let samples = |sample: ProcessSample| BTreeMap::from([(id, sample)]);

        // The first sample: memory, and no share yet — one sample is no window.
        let first = shares.readings(
            vec![status(id)],
            &samples(process("2026-11-16T10:00:00.000Z", 900 << 20, 1_000)),
            now("2026-11-16T10:00:00.400Z"),
            10_000,
        );
        assert_eq!(first[0].resident_bytes, Some(900 << 20));
        assert_eq!(first[0].cpu_percent, None);
        assert_eq!(first[0].model.as_deref(), Some("model.qwen3-8b"));

        // Ten seconds later, 2.5 seconds of processor time: a quarter of one processor.
        let second = shares.readings(
            vec![status(id)],
            &samples(process("2026-11-16T10:00:10.000Z", 950 << 20, 3_500)),
            now("2026-11-16T10:00:10.300Z"),
            10_000,
        );
        assert_eq!(second[0].resident_bytes, Some(950 << 20));
        assert_eq!(second[0].cpu_percent, Some(25.0));

        // A sample older than the tick (the owner was loading): neither figure.
        let stale = shares.readings(
            vec![status(id)],
            &samples(process("2026-11-16T10:00:10.000Z", 950 << 20, 3_500)),
            now("2026-11-16T10:00:30.000Z"),
            10_000,
        );
        assert_eq!(stale[0].resident_bytes, None);
        assert_eq!(stale[0].cpu_percent, None);
        assert_eq!(stale[0].state, fire_types::ServiceState::Ready);

        // No sample at all: the instance is listed with no figure, never nought.
        let none = shares.readings(
            vec![status(id)],
            &BTreeMap::new(),
            now("2026-11-16T10:01:00.000Z"),
            10_000,
        );
        assert_eq!(none[0].resident_bytes, None);
        let written = serde_json::to_value(&none[0]).unwrap();
        assert!(written.get("cpu_percent").is_none());
        // A processor time that went back gives no share.
        assert_eq!(share(0, 5_000, 1_000, 4_000), None);
        assert_eq!(share(1_000, 0, 1_000, 10), None);
    }

    #[test]
    fn a_replayed_device_reading_is_marked() {
        let clock = FakeClock::default();
        let mut sampler =
            Sampler::new(Box::new(clock.clone())).with_devices(Box::new(Devices(clock, 1)), true);
        assert!(sampler.tick(at(), 10_000).replayed);
    }

    #[test]
    fn a_minute_is_the_mean_of_what_its_samples_gave() {
        let clock = FakeClock::default();
        let mut sampler = Sampler::new(Box::new(clock.clone()))
            .with_system(Box::new(System(clock.clone(), 1)))
            .with_devices(Box::new(Devices(clock, 1)), false);
        let one = sampler.tick(at(), 10_000);
        let mut two = sampler.tick(at(), 10_000);
        two.cpu = Some(CpuReading {
            busy_percent: Some(37.5),
        });
        two.devices[0].utilization_percent = None;
        let minute = summarise(at(), &[&one, &two]);
        assert_eq!(minute.samples, 2);
        assert_eq!(minute.cpu.unwrap().busy_percent, Some(25.0));
        assert_eq!(minute.devices[0].utilization_percent, Some(80.0));
        assert_eq!(minute.devices[0].power_watts, None);
        assert_eq!(minute.memory.unwrap().available_bytes, None);
    }
}
