// SPDX-License-Identifier: Apache-2.0
//! Match the hardware probe to the verified runtime's *own* device indices.

use std::collections::BTreeMap;
use std::io::Read;
use std::path::Path;
use std::time::Duration;

use fire_engines::{Capture, Confine, LaunchSpec, Limits};
use fire_state::{RelPath, StateDir, StateLock};
use fire_types::action::UnpackManifest;

use fire_types::profile::{BackendStatus, GpuFacts, GpuKind, GpuVendor};

use super::policy::{BrainSpec, Variant};

#[derive(Debug, PartialEq, Eq)]
pub(super) struct Offload {
    pub device: String,
    pub layers: u32,
}

fn budget(gpu: &GpuFacts, ram: u64, minimum: &str) -> Option<u64> {
    let api = gpu.driver.vulkan_api.as_deref()?;
    if gpu.backends.vulkan != BackendStatus::Ok
        || !matches!(
            gpu.vendor,
            GpuVendor::Nvidia | GpuVendor::Amd | GpuVendor::Intel
        )
        || !api.split('.').all(|v| v.parse::<u32>().is_ok())
        || fire_kb::predicate::compare_versions(api, minimum).is_lt()
    {
        return None;
    }
    let heap = gpu
        .memory_heaps
        .iter()
        .filter(|heap| heap.device_local)
        .filter_map(|heap| Some(heap.budget_bytes?.saturating_sub(heap.usage_bytes?)))
        .max();
    match gpu.kind {
        GpuKind::Discrete => heap
            .into_iter()
            .chain(gpu.vram_free_bytes)
            .min()
            .or(gpu.vram_total_bytes),
        GpuKind::Integrated => Some(ram.min(heap.or(gpu.shared_memory_bytes).unwrap_or(ram))),
        GpuKind::Unknown | GpuKind::Virtual => None,
    }
}

fn layers(free: u64, model: &BrainSpec, bytes: u64) -> u32 {
    let room = free.saturating_sub(model.memory_reserve_bytes).min(bytes);
    let fraction = u128::from(room) * u128::from(model.max_layers) / u128::from(bytes.max(1));
    u32::try_from(fraction).unwrap_or_default()
}

fn hardware(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    ![
        "llvmpipe",
        "lavapipe",
        "swiftshader",
        "software",
        "cpu",
        "basic render",
        "warp rasterizer",
        "virtio",
    ]
    .iter()
    .any(|id| lower.contains(id))
}

fn devices<'a>(text: &'a str, prefix: &str) -> Vec<(&'a str, &'a str)> {
    text.lines()
        .filter_map(|line| {
            let (id, description) = line.trim().split_once(':')?;
            let digits = id.strip_prefix(prefix)?;
            let name = description.trim();
            (!name.is_empty()
                && !digits.is_empty()
                && (digits == "0" || !digits.starts_with('0'))
                && digits.bytes().all(|c| c.is_ascii_digit())
                && digits.parse::<u16>().is_ok())
            .then_some((id, name))
        })
        .collect()
}

fn select(
    gpus: &[GpuFacts],
    ram: u64,
    variant: &Variant,
    model: &BrainSpec,
    bytes: u64,
    text: &str,
) -> Option<Offload> {
    let devices = devices(text, &variant.device_prefix);
    let matches = |gpu: &GpuFacts, description: &str| {
        let Some(name) = gpu.name.as_deref().map(str::trim) else {
            return false;
        };
        if name.is_empty() || !hardware(name) {
            return false;
        }
        let description = description.to_ascii_lowercase();
        description
            .strip_prefix(&name.to_ascii_lowercase())
            .is_some_and(|rest| rest.is_empty() || rest.starts_with(" ("))
    };
    let mut choices = Vec::new();
    for (device, description) in &devices {
        if !hardware(description) {
            continue;
        }
        let mut physical = gpus.iter().filter(|gpu| matches(gpu, description));
        let Some(gpu) = physical.next() else { continue };
        // Require uniqueness in *both* directions. The loader's enumeration can
        // include another driver's view of the same board or miss a physical card.
        if physical.next().is_some()
            || devices.iter().filter(|(id, _)| id == device).count() != 1
            || devices
                .iter()
                .filter(|(_, name)| matches(gpu, name))
                .count()
                != 1
        {
            continue;
        }
        let Some(free) = budget(gpu, ram, &variant.min_vulkan) else {
            continue;
        };
        let count = layers(free, model, bytes);
        if count > 0 {
            choices.push(Offload {
                device: (*device).to_owned(),
                layers: count,
            });
        }
    }
    choices.into_iter().max_by_key(|pick| pick.layers)
}

/// Verify the program against the unpack manifest immediately before the probe.
/// Its working directory, logs and lock are private to this one disposable runtime.
fn enumerate(folder: &Path, manifest: &UnpackManifest, variant: &Variant) -> Option<String> {
    const LIMIT: u64 = 64 * 1024;
    let root = folder.parent()?;
    let dir = StateDir::new(root);
    let lock = StateLock::acquire(root, "probe", crate::build_info::VERSION).ok()?;
    let program = super::verified_program(folder, manifest, &variant.binary)?;
    let spec = LaunchSpec {
        args: variant.probe_args.clone(),
        env: BTreeMap::new(),
        interpreter: BTreeMap::new(),
        folder: RelPath::new("probe").ok()?,
        log: RelPath::new("devices.log").ok()?,
        capture: Capture::Bounded { keep_bytes: LIMIT },
        confine: Confine::GpuProbe,
        run_as: None,
    };
    let mut child = fire_engines::launch(&dir, &lock, program, &spec, &Limits::default()).ok()?;
    let exit = child.wait_or_end(Duration::from_secs(10)).ok()?;
    let captured = child.captured()?;
    if exit.code != Some(0)
        || !captured.written
        || captured.bytes > LIMIT
        || captured.dropped_bytes != 0
        || captured.cut_lines != 0
    {
        return None;
    }
    let mut text = String::new();
    let size = std::fs::File::open(dir.path(&spec.log))
        .ok()?
        .take(LIMIT + 1)
        .read_to_string(&mut text)
        .ok()?;
    (size <= 65_536).then_some(text)
}

pub(super) fn possible(gpus: &[GpuFacts], ram: u64, variant: &Variant) -> bool {
    gpus.iter()
        .any(|gpu| budget(gpu, ram, &variant.min_vulkan).is_some())
}

pub(super) fn probe(
    folder: &Path,
    manifest: &UnpackManifest,
    gpus: &[GpuFacts],
    ram: u64,
    variant: &Variant,
    model: &BrainSpec,
    bytes: u64,
) -> Option<Offload> {
    select(
        gpus,
        ram,
        variant,
        model,
        bytes,
        &enumerate(folder, manifest, variant)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn card() -> GpuFacts {
        let mut gpu = GpuFacts {
            vendor: GpuVendor::Amd,
            kind: GpuKind::Discrete,
            vram_free_bytes: Some(5),
            name: Some("Adapter".to_owned()),
            ..GpuFacts::default()
        };
        gpu.driver.vulkan_api = Some("1.3.2".to_owned());
        gpu.backends.vulkan = BackendStatus::Ok;
        gpu
    }

    #[test]
    fn memory_bounds_and_api_floor_are_conservative() {
        let model = BrainSpec {
            id: String::new(),
            model: String::new(),
            max_layers: 32,
            memory_reserve_bytes: 3,
        };
        assert_eq!(layers(3, &model, 4), 0);
        assert_eq!(layers(5, &model, 4), 16);
        assert_eq!(layers(u64::MAX, &model, 4), 32);
        let mut gpu = card();
        assert_eq!(budget(&gpu, 99, "1.4"), None);
        assert_eq!(budget(&gpu, 99, "1.2"), Some(5));
        gpu.kind = GpuKind::Integrated;
        gpu.shared_memory_bytes = Some(10);
        assert_eq!(budget(&gpu, 6, "1.2"), Some(6));
        gpu.kind = GpuKind::Virtual;
        assert_eq!(budget(&gpu, 88, "1.2"), None);
    }

    #[test]
    fn only_a_unique_physical_match_can_supply_a_device_index() {
        let variant: Variant = serde_json::from_value(json!({
            "backend":"vulkan", "os":"linux", "arch":"x86_64", "artifact":"test",
            "binary":"bin/engine", "args": [], "device_prefix":"VK", "min_vulkan":"1.2"
        }))
        .unwrap();
        let model = BrainSpec {
            id: String::new(),
            model: String::new(),
            max_layers: 32,
            memory_reserve_bytes: 3,
        };
        let pick = |cards: &[GpuFacts], listing| select(cards, 10, &variant, &model, 4, listing);
        let listed = "noise\n VK0: llvmpipe (CPU)\n VK3: Adapter (4096 MiB)";
        assert_eq!(
            pick(&[card()], listed),
            Some(Offload {
                device: "VK3".to_owned(),
                layers: 16
            })
        );
        assert_eq!(pick(&[card(), card()], listed), None);
        assert_eq!(pick(&[card()], "VK0: lavapipe"), None);
        assert_eq!(pick(&[card()], "VK0 arg: Adapter"), None);
        for rejected in [
            "VK0: Different adapter",
            "VK0: Adapter Pro",
            "VK0: Adapter (software)",
            "VK0: Adapter (SwiftShader)",
            "VK0: Adapter (CPU)",
            "VK0: Adapter (one)\nVK1: Adapter (two)",
            "VK2: Adapter\nVK2: Other",
            "VK2: Adapter\nVK2: lavapipe",
            "VK02: Adapter",
        ] {
            assert_eq!(pick(&[card()], rejected), None, "{rejected}");
        }
        let mut stale = card();
        stale.driver.vulkan_api = None;
        assert_eq!(pick(&[card(), stale], listed), None);
        assert!(pick(&[card()], "VK1: ADAPTER (2048 MiB)").is_some());
    }
}
