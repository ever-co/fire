// SPDX-License-Identifier: Apache-2.0
//! Memory read bandwidth (spec F02, D-F02-24).
//!
//! Decode reads every active weight once per token, so this number bounds how fast a model can
//! generate on the processor — and on a shared-memory machine, on the graphics processor too.
//!
//! The kernel is read-dominated on purpose, the buffer is several times the last-level cache so
//! that it cannot sit in it, and every loop result goes through a barrier the optimiser cannot
//! see through, so the loads are really performed.

// A rate is a fraction of real numbers; counting bytes and seconds into one means a cast.
#![allow(clippy::cast_precision_loss)]

use std::hint::black_box;
use std::time::{Duration, Instant};

/// The smallest buffer the measurement uses, whatever the cache says.
const MIN_BYTES: u64 = 64 * 1024 * 1024;
/// The largest, so that the probe never takes a noticeable share of a small machine's memory.
const MAX_BYTES: u64 = 256 * 1024 * 1024;
/// How long one pass must last before its number is trusted.
const MIN_PASS: Duration = Duration::from_millis(60);
/// How many passes are taken; the best is reported, because a slower pass means something else
/// ran, not that the machine is slower.
const PASSES: usize = 3;

/// What the measurement found.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bandwidth {
    /// Gigabytes per second, decimal, as memory is always quoted.
    pub gbps: f64,
    /// How many threads reached it.
    pub threads: usize,
    /// How long the whole measurement took.
    pub duration: Duration,
}

/// How large a buffer to read, from the cache size and the memory the machine has.
pub fn buffer_bytes(last_level_cache_bytes: Option<u64>, total_memory_bytes: u64) -> u64 {
    let wanted = last_level_cache_bytes
        .unwrap_or(0)
        .saturating_mul(8)
        .max(MIN_BYTES);
    let affordable = (total_memory_bytes / 16).max(16 * 1024 * 1024);
    wanted.min(MAX_BYTES).min(affordable)
}

/// Measures read bandwidth, single-threaded and then across the processor.
pub fn measure(
    last_level_cache_bytes: Option<u64>,
    total_memory_bytes: u64,
    threads: usize,
) -> Option<Bandwidth> {
    let started = Instant::now();
    let bytes = buffer_bytes(last_level_cache_bytes, total_memory_bytes);
    let elements = usize::try_from(bytes / 8).ok()?;
    if elements < 1024 {
        return None;
    }
    let buffer: Vec<u64> = (0..elements as u64).collect();

    let single = best_of(PASSES, || one_pass(&buffer, 1));
    let threads = threads.clamp(1, 64);
    let parallel = if threads > 1 {
        best_of(PASSES, || one_pass(&buffer, threads))
    } else {
        0.0
    };

    let (gbps, used) = if parallel > single {
        (parallel, threads)
    } else {
        (single, 1)
    };
    (gbps > 0.0).then_some(Bandwidth {
        gbps,
        threads: used,
        duration: started.elapsed(),
    })
}

fn best_of(passes: usize, mut pass: impl FnMut() -> f64) -> f64 {
    let mut best: f64 = 0.0;
    for _ in 0..passes {
        best = best.max(pass());
    }
    best
}

/// One pass over the whole buffer, repeated until it has run long enough to time.
fn one_pass(buffer: &[u64], threads: usize) -> f64 {
    let bytes_per_round = std::mem::size_of_val(buffer) as f64;
    let started = Instant::now();
    let mut rounds = 0u32;
    while started.elapsed() < MIN_PASS {
        black_box(sum(buffer, threads));
        rounds += 1;
        if rounds > 1_000 {
            break;
        }
    }
    let elapsed = started.elapsed().as_secs_f64();
    if elapsed <= 0.0 || rounds == 0 {
        return 0.0;
    }
    bytes_per_round * f64::from(rounds) / elapsed / 1_000_000_000.0
}

/// Reads every element of the buffer. The sum is returned so nothing can be elided.
fn sum(buffer: &[u64], threads: usize) -> u64 {
    if threads <= 1 {
        return buffer
            .iter()
            .fold(0u64, |total, value| total.wrapping_add(black_box(*value)));
    }
    let chunk = buffer.len().div_ceil(threads);
    std::thread::scope(|scope| {
        let handles: Vec<_> = buffer
            .chunks(chunk)
            .map(|part| {
                scope.spawn(move || {
                    part.iter()
                        .fold(0u64, |total, value| total.wrapping_add(black_box(*value)))
                })
            })
            .collect();
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap_or(0))
            .fold(0u64, u64::wrapping_add)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_buffer_is_several_times_the_cache_and_never_a_large_share_of_memory() {
        // A machine with a large cache gets a large buffer, up to the cap.
        assert_eq!(
            buffer_bytes(Some(32 * 1024 * 1024), 64 * 1024 * 1024 * 1024),
            MAX_BYTES
        );
        // A machine with a small cache still gets at least the floor.
        assert_eq!(
            buffer_bytes(Some(1024 * 1024), 64 * 1024 * 1024 * 1024),
            MIN_BYTES
        );
        // A small machine gets a buffer it can afford.
        let small = buffer_bytes(Some(32 * 1024 * 1024), 512 * 1024 * 1024);
        assert_eq!(small, 32 * 1024 * 1024);
    }

    #[test]
    fn this_machine_measures_a_plausible_bandwidth() {
        let threads = std::thread::available_parallelism().map_or(1, std::num::NonZero::get);
        let bandwidth = measure(Some(8 * 1024 * 1024), 8 * 1024 * 1024 * 1024, threads)
            .expect("every machine can read its own memory");
        // Wide bounds on purpose: this asserts the measurement works, not what the machine is.
        assert!(
            bandwidth.gbps > 0.5 && bandwidth.gbps < 10_000.0,
            "{} GB/s is not a plausible figure",
            bandwidth.gbps
        );
        assert!(bandwidth.threads >= 1);
        assert!(bandwidth.duration < Duration::from_secs(10));
    }
}
