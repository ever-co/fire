// SPDX-License-Identifier: Apache-2.0
//! Measuring (spec F10, D-F10-23, D-F10-24, D-F10-25): what a process holds, and what the
//! machine was doing over a stated window.
//!
//! This module reports and does not interpret. There is no threshold for "busy" here and no
//! subtraction of one sample from another: a sample states figures, the counter each came
//! from, and nothing where the system gave nothing. A figure that could not be read is
//! absent; it is never nought.

use std::time::{Duration, Instant};

use fire_probe::SystemMemory;
use fire_types::Timestamp;
use fire_types::measure::{LoadSample, ProcessSample, ProcessSources, SampleScope};

use crate::os::{CounterNames, Counters, MachineTime, host};

/// A sample of one process from the system's counters, each figure with its source.
pub(crate) fn process_sample(counters: Counters) -> ProcessSample {
    let names: CounterNames = host::COUNTER_NAMES;
    let source = |figure: Option<u64>, name: &str| figure.map(|_| name.to_owned());
    ProcessSample {
        at: Timestamp::now(),
        // The engine's own process, on every system: no system's counters here are summed
        // over what a process started, and a sum that missed a child would look whole.
        scope: SampleScope::Process,
        resident_bytes: counters.resident_bytes,
        resident_peak_bytes: counters.resident_peak_bytes,
        private_bytes: counters.private_bytes,
        cpu_ms: counters.cpu_ms,
        source: ProcessSources {
            resident_bytes: source(counters.resident_bytes, names.resident_bytes),
            resident_peak_bytes: source(counters.resident_peak_bytes, names.resident_peak_bytes),
            private_bytes: source(counters.private_bytes, names.private_bytes),
            cpu_ms: source(counters.cpu_ms, names.cpu_ms),
        },
    }
}

/// The beginning of a window: when it began, and what the counters said then.
#[derive(Debug, Clone, Copy)]
pub struct LoadMark {
    began: Instant,
    machine: Option<MachineTime>,
    /// The processor time the named instance had used, when one was named and could be read.
    process_cpu_ms: Option<u64>,
}

/// How long ago the window `mark` began.
pub(crate) fn elapsed(mark: &LoadMark) -> Duration {
    mark.began.elapsed()
}

/// Marks the beginning of a window. `process_cpu_ms` is what the named instance's process
/// has used so far; `None` when no instance is named or its time could not be read.
pub(crate) fn begin(process_cpu_ms: Option<u64>) -> LoadMark {
    LoadMark {
        began: Instant::now(),
        machine: host::machine_time(),
        process_cpu_ms,
    }
}

/// Ends the window `mark` began. `process_cpu_ms` is the named instance's processor time
/// now; `shortest` is the shortest window that still gives percentages.
pub(crate) fn end(
    mark: &LoadMark,
    process_cpu_ms: Option<u64>,
    memory: SystemMemory,
    shortest: Duration,
) -> LoadSample {
    let window = mark.began.elapsed();
    let window_ms = u64::try_from(window.as_millis()).unwrap_or(u64::MAX);
    let logical_processors = std::thread::available_parallelism()
        .ok()
        .and_then(|count| u32::try_from(count.get()).ok())
        .unwrap_or(1);

    let cpu_busy_percent = mark
        .machine
        .zip(host::machine_time())
        .filter(|_| window >= shortest)
        .and_then(|(before, after)| busy_percent(before, after));
    let cpu_other_percent = cpu_busy_percent
        .zip(mark.process_cpu_ms.zip(process_cpu_ms))
        .map(|(busy, (before, after))| {
            let own = share_percent(after.saturating_sub(before), window_ms, logical_processors);
            (busy - own).max(0.0)
        });

    LoadSample {
        at: Timestamp::now(),
        window_ms,
        logical_processors,
        cpu_busy_percent,
        cpu_other_percent,
        memory_total_bytes: memory.total_bytes,
        memory_available_bytes: memory.available_bytes,
    }
}

/// The share of all processors' time between two readings that was not idle, in per cent.
/// `None`: the counter did not move, so nothing can be said.
// A reading is a count of time far below the size at which a float stops being exact, and
// the result is a percentage read by a person.
#[allow(clippy::cast_precision_loss)]
fn busy_percent(before: MachineTime, after: MachineTime) -> Option<f64> {
    let total = after
        .total
        .checked_sub(before.total)
        .filter(|total| *total > 0)?;
    let idle = after.idle.saturating_sub(before.idle).min(total);
    Some(((total - idle) as f64 / total as f64 * 100.0).clamp(0.0, 100.0))
}

/// What `cpu_ms` of processor time is of `window_ms` on `processors` processors, in per cent.
#[allow(clippy::cast_precision_loss)]
fn share_percent(cpu_ms: u64, window_ms: u64, processors: u32) -> f64 {
    let whole = window_ms.saturating_mul(u64::from(processors)).max(1);
    (cpu_ms as f64 / whole as f64 * 100.0).clamp(0.0, 100.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_removed_counter_is_absent_and_has_no_source() {
        let sample = process_sample(Counters {
            resident_bytes: Some(10),
            resident_peak_bytes: None,
            private_bytes: Some(4),
            cpu_ms: None,
        });
        assert_eq!(sample.resident_peak_bytes, None);
        assert_eq!(sample.cpu_ms, None);
        assert_eq!(sample.source.resident_peak_bytes, None);
        assert_eq!(sample.source.cpu_ms, None);
        assert!(sample.source.resident_bytes.is_some() && sample.source.private_bytes.is_some());
        assert_eq!(sample.unsourced(), Vec::<&str>::new());
        let json = serde_json::to_value(&sample).unwrap();
        assert!(json.get("cpu_ms").is_none(), "absent, not nought: {json}");
    }

    #[test]
    fn the_percentages_are_plain_arithmetic() {
        let before = MachineTime {
            idle: 100,
            total: 200,
        };
        let after = MachineTime {
            idle: 150,
            total: 400,
        };
        assert_eq!(busy_percent(before, after), Some(75.0));
        assert_eq!(
            busy_percent(before, before),
            None,
            "a counter that did not move"
        );
        // One processor of four, busy for the whole window.
        assert!((share_percent(1000, 1000, 4) - 25.0).abs() < 1e-9);
    }

    #[test]
    fn a_window_too_short_gives_no_percentage() {
        let mark = begin(Some(0));
        let sample = end(
            &mark,
            Some(0),
            SystemMemory::default(),
            Duration::from_secs(60),
        );
        assert_eq!(sample.cpu_busy_percent, None);
        assert_eq!(sample.cpu_other_percent, None);
        assert_eq!(sample.memory_available_bytes, None, "unknown stays unknown");
        assert!(sample.logical_processors >= 1);
    }

    #[test]
    fn a_window_of_this_machine_has_its_figures() {
        let mark = begin(None);
        std::thread::sleep(Duration::from_millis(300));
        let sample = end(
            &mark,
            None,
            fire_probe::system_memory(),
            Duration::from_millis(200),
        );
        assert!(sample.window_ms >= 300);
        assert_eq!(sample.cpu_other_percent, None, "no instance was named");
        if cfg!(any(windows, target_os = "linux")) {
            let busy = sample
                .cpu_busy_percent
                .expect("the machine's processor time");
            assert!((0.0..=100.0).contains(&busy));
            assert!(sample.memory_available_bytes.is_some());
        }
    }
}

/// A window of the whole machine's load, begun now and naming no program (spec F18, D-F18-2,
/// `AR-F10-40`): the telemetry sampler begins one at each tick and ends it at the next, so a
/// percentage covers the sampler's period and no tick waits for a window.
pub fn machine_window() -> LoadMark {
    begin(None)
}

/// Ends a window [`machine_window`] began: the machine's processor and memory over it. A window
/// shorter than the shortest that gives a percentage has none.
pub fn machine_load(mark: &LoadMark) -> LoadSample {
    end(
        mark,
        None,
        fire_probe::system_memory(),
        crate::Limits::default().load_window_min,
    )
}

/// The machine's load over a window of this program's own work: the sampler a probe is handed, so
/// that each of its measurements carries what the machine was doing while it ran (spec F02). The
/// program that measures is the one whose share is named: `cpu_other_percent` is every other
/// program's. The window is the measurement's own, lengthened to the shortest that gives a
/// percentage when the measurement was shorter.
#[derive(Debug, Clone, Copy, Default)]
pub struct MachineLoad;

impl fire_probe::LoadSampler for MachineLoad {
    fn begin(&self) -> Box<dyn FnOnce() -> LoadSample> {
        let mark = begin(host::own_cpu_ms());
        Box::new(move || {
            // A measurement can be over sooner than the shortest window that gives a
            // percentage (D-F10-24). The window is then lengthened to that: the rest of it
            // is this program doing nothing, which is not in what other programs used.
            let shortest = crate::Limits::default().load_window_min;
            let left = shortest.saturating_sub(elapsed(&mark));
            if !left.is_zero() {
                std::thread::sleep(left);
            }
            end(
                &mark,
                host::own_cpu_ms(),
                fire_probe::system_memory(),
                shortest,
            )
        })
    }
}
