// SPDX-License-Identifier: Apache-2.0
//! The graphics allocation test, off by default (spec F02, D-F02-48, Q-F02-5).
//!
//! It proves a device's reported budget by allocating a share of it, so it takes most of the
//! user's graphics memory for about a second. That is why it runs only when the caller asks, only
//! at `full` depth, with the share the caller names — how much of a budget to prove is a threshold,
//! and the probe holds none — and why the work sits behind [`GpuAllocator`]: the tests hand in a
//! recording stand-in, and the real allocator is never reached by the test suite.

use fire_types::facts::UnknownReason;
use fire_types::{DeviceId, GpuFacts, Measurement, MeasurementKind, MeasurementUnit};

/// What the caller asks the allocation test to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuAllocation {
    /// The share of each device's budget to allocate, in per cent (1 to 100).
    pub share_percent: u8,
}

/// What one device's allocation came to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Allocated {
    /// The bytes that were allocated and freed again.
    pub bytes: u64,
    /// Whether the target was reached; `false` when an allocation failed first.
    pub reached: bool,
}

/// Allocates device memory on one graphics processor and frees it again.
pub trait GpuAllocator: std::fmt::Debug + Send + Sync {
    /// Allocates up to `bytes` on `gpu`, frees all of it, and says how much it got.
    fn allocate(&self, gpu: &GpuFacts, bytes: u64) -> Result<Allocated, UnknownReason>;
}

/// The bytes the driver says this process may use on a device now: the budget of its
/// device-local heaps, where the cross-vendor reader read one.
pub fn budget(gpu: &GpuFacts) -> Option<u64> {
    let local: Vec<u64> = gpu
        .memory_heaps
        .iter()
        .filter(|heap| heap.device_local)
        .map(|heap| heap.budget_bytes)
        .collect::<Option<Vec<u64>>>()?;
    (!local.is_empty()).then(|| local.iter().sum())
}

/// Runs the test on every device with a budget, and returns one measurement per device that
/// answered and, for each that did not, why.
pub fn run(
    gpus: &[GpuFacts],
    allocator: &dyn GpuAllocator,
    request: GpuAllocation,
    on_ac: Option<bool>,
) -> (Vec<Measurement>, Vec<(DeviceId, UnknownReason)>) {
    let share = u64::from(request.share_percent.clamp(1, 100));
    let mut measured = Vec::new();
    let mut failed = Vec::new();
    for gpu in gpus {
        let Some(budget) = budget(gpu) else {
            failed.push((gpu.id.clone(), UnknownReason::ApiAbsent));
            continue;
        };
        let wanted = budget / 100 * share;
        let started = std::time::Instant::now();
        match allocator.allocate(gpu, wanted) {
            Ok(allocated) => measured.push(Measurement {
                kind: MeasurementKind::GpuAllocation,
                device_id: Some(gpu.id.clone()),
                #[allow(clippy::cast_precision_loss, reason = "a byte count as a measurement")]
                value: allocated.bytes as f64,
                unit: MeasurementUnit::Bytes,
                on_ac,
                duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                note: (!allocated.reached).then(|| {
                    format!("stopped before {share} per cent of the budget: an allocation failed")
                }),
                load: None,
            }),
            Err(reason) => failed.push((gpu.id.clone(), reason)),
        }
    }
    (measured, failed)
}

/// The real allocator: device-local memory through the Vulkan loader (spec F02, D-F02-48).
#[cfg(any(target_os = "windows", target_os = "linux"))]
#[derive(Debug, Default)]
pub struct VulkanAllocator;

#[cfg(any(target_os = "windows", target_os = "linux"))]
impl GpuAllocator for VulkanAllocator {
    fn allocate(&self, gpu: &GpuFacts, bytes: u64) -> Result<Allocated, UnknownReason> {
        let id = |text: &Option<String>| {
            text.as_deref()
                .and_then(crate::text::hex)
                .and_then(|value| u32::try_from(value).ok())
        };
        let (Some(vendor), Some(device)) = (id(&gpu.pci.vendor_id), id(&gpu.pci.device_id)) else {
            return Err(UnknownReason::NotApplicable);
        };
        crate::gpu::ffi::vulkan::allocate(vendor, device, bytes)
            .map(|(bytes, reached)| Allocated { bytes, reached })
            .ok_or(UnknownReason::ApiFailed)
    }
}

/// No allocator on a platform without the cross-vendor loader.
#[cfg(not(any(target_os = "windows", target_os = "linux")))]
#[derive(Debug, Default)]
pub struct VulkanAllocator;

#[cfg(not(any(target_os = "windows", target_os = "linux")))]
impl GpuAllocator for VulkanAllocator {
    fn allocate(&self, _gpu: &GpuFacts, _bytes: u64) -> Result<Allocated, UnknownReason> {
        Err(UnknownReason::NotImplementedOnPlatform)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::GpuMemoryHeap;
    use std::sync::Mutex;

    /// A stand-in that records what it was asked and allocates nothing.
    #[derive(Debug, Default)]
    struct Recording {
        asked: Mutex<Vec<(DeviceId, u64)>>,
        cap: Option<u64>,
    }

    impl GpuAllocator for Recording {
        fn allocate(&self, gpu: &GpuFacts, bytes: u64) -> Result<Allocated, UnknownReason> {
            self.asked.lock().unwrap().push((gpu.id.clone(), bytes));
            let got = self.cap.map_or(bytes, |cap| cap.min(bytes));
            Ok(Allocated {
                bytes: got,
                reached: got == bytes,
            })
        }
    }

    fn card(budget: Option<u64>) -> GpuFacts {
        GpuFacts {
            id: DeviceId::gpu_pci("0000:01:00.0"),
            memory_heaps: vec![
                GpuMemoryHeap {
                    size_bytes: 8 << 30,
                    device_local: true,
                    budget_bytes: budget,
                    usage_bytes: Some(0),
                },
                GpuMemoryHeap {
                    size_bytes: 16 << 30,
                    device_local: false,
                    budget_bytes: Some(16 << 30),
                    usage_bytes: Some(0),
                },
            ],
            ..GpuFacts::default()
        }
    }

    #[test]
    fn the_callers_share_of_the_budget_is_asked_for_and_recorded_in_bytes() {
        let allocator = Recording::default();
        let (measured, failed) = run(
            &[card(Some(8 << 30))],
            &allocator,
            GpuAllocation { share_percent: 80 },
            Some(true),
        );
        assert_eq!(failed.len(), 0);
        let asked = allocator.asked.lock().unwrap();
        assert_eq!(asked[0].1, (8u64 << 30) / 100 * 80);
        assert_eq!(measured[0].kind, MeasurementKind::GpuAllocation);
        assert_eq!(measured[0].unit, MeasurementUnit::Bytes);
        assert_eq!(measured[0].note, None);
    }

    #[test]
    fn an_allocation_that_stops_early_says_so() {
        let allocator = Recording {
            cap: Some(1 << 30),
            ..Recording::default()
        };
        let (measured, _) = run(
            &[card(Some(8 << 30))],
            &allocator,
            GpuAllocation { share_percent: 50 },
            None,
        );
        assert_eq!(measured[0].value, f64::from(1u32 << 30));
        assert!(measured[0].note.is_some());
    }

    #[test]
    fn a_device_with_no_budget_is_not_asked_and_says_why() {
        let allocator = Recording::default();
        let (measured, failed) = run(
            &[card(None)],
            &allocator,
            GpuAllocation { share_percent: 80 },
            None,
        );
        assert_eq!(measured.len(), 0);
        assert_eq!(failed[0].1, UnknownReason::ApiAbsent);
        assert_eq!(allocator.asked.lock().unwrap().len(), 0);
    }
}
