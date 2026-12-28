// SPDX-License-Identifier: Apache-2.0
//! Resolve an ordered, signed live policy against this machine and the signed indices.

use std::path::{Component, Path};

use fire_brain::knowledge::compiled;
use fire_brain::{BrainCatalogue, BrainKind, BrainSelection};
use fire_kb::Release;
use fire_store::LiveMedia;
use fire_types::kb::{ArtifactPin, PinKind};
use fire_types::profile::MachineProfile;
use serde::Deserialize;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Policy {
    schema: String,
    brains: Vec<BrainSpec>,
    variants: Vec<Variant>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BrainSpec {
    pub id: String,
    pub model: String,
    pub memory_reserve_bytes: u64,
    pub max_layers: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum Backend {
    Cpu,
    Vulkan,
}

impl Backend {
    pub(super) const fn name(self) -> &'static str {
        match self {
            Self::Cpu => "cpu",
            Self::Vulkan => "vulkan",
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Variant {
    pub backend: Backend,
    os: String,
    arch: String,
    pub artifact: String,
    #[serde(default, deserialize_with = "listed_models")]
    pub models: Option<Vec<String>>,
    pub binary: String,
    pub args: Vec<String>,
    #[serde(default)]
    pub probe_args: Vec<String>,
    #[serde(default)]
    pub device_prefix: String,
    #[serde(default)]
    pub min_vulkan: String,
}

// Omission is the v1 all-models contract. Explicit null must not widen a filter.
fn listed_models<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<Option<Vec<String>>, D::Error> {
    Vec::<String>::deserialize(input).map(Some)
}

impl Variant {
    fn valid_device_parameters(&self) -> bool {
        let Some((major, minor)) = self.min_vulkan.split_once('.') else {
            return false;
        };
        let prefix = self.device_prefix.as_bytes();
        prefix.len() <= 32
            && prefix.first().is_some_and(u8::is_ascii_alphabetic)
            && prefix
                .iter()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            && !major.starts_with('0')
            && [major, minor].iter().all(|field| {
                field.bytes().all(|b| b.is_ascii_digit()) && field.parse::<u32>().is_ok()
            })
    }

    fn supports(&self, artifact: &str) -> bool {
        self.models
            .as_ref()
            .is_none_or(|ids| ids.iter().any(|id| id == artifact))
    }

    fn valid(&self) -> bool {
        let path = Path::new(&self.binary);
        let once = |key| self.args.iter().filter(|arg| arg.as_str() == key).count() == 1;
        let base = ["{host}", "{port}", "{alias}", "{model}"];
        let gpu = ["{layers}", "{device}"];
        let plain = |arg: &String| !arg.contains(['{', '}', '\0']);
        !self.binary.is_empty()
            && !self.binary.contains(['\\', ':', '\0'])
            && path.components().all(|c| matches!(c, Component::Normal(_)))
            && base.into_iter().all(once)
            && self.args.iter().all(|arg| {
                plain(arg)
                    || base.contains(&arg.as_str())
                    || (self.backend == Backend::Vulkan && gpu.contains(&arg.as_str()))
            })
            && match self.backend {
                Backend::Cpu => {
                    self.probe_args.is_empty()
                        && self.min_vulkan.is_empty()
                        && self.device_prefix.is_empty()
                }
                Backend::Vulkan => {
                    !self.probe_args.is_empty()
                        && self.probe_args.iter().all(plain)
                        && self.valid_device_parameters()
                        && gpu.into_iter().all(once)
                }
            }
    }
}

#[derive(Clone)]
pub(super) struct Runtime {
    pub variant: Variant,
    pub pin: ArtifactPin,
}

pub(super) struct Plan {
    pub model: BrainSpec,
    pub weights: ArtifactPin,
    pub runtimes: Vec<Runtime>,
}

fn enough_ram(available: Option<u64>, weights: u64, reserve: u64) -> bool {
    weights > 0
        && reserve > 0
        && available.is_some_and(|ram| ram.saturating_sub(reserve) >= weights)
}

/// The automatic setup brain has no interactive licence or account gate.
fn automatic(pin: &ArtifactPin) -> bool {
    pin.gated == Some(false)
        && pin.requires_acceptance == Some(false)
        && pin.restricted.as_deref() == Some("none")
}

/// Keep signed order within a backend. Require an independent CPU route for every
/// declared model even when some of this machine's optional archives are absent.
fn ordered_variants(
    mut variants: Vec<Variant>,
    brains: &[BrainSpec],
) -> Result<Vec<Variant>, &'static str> {
    variants.retain(|v| v.os == std::env::consts::OS && v.arch == std::env::consts::ARCH);
    let mut seen = std::collections::BTreeSet::new();
    for variant in &variants {
        if !variant.valid() || !seen.insert((variant.backend.name(), variant.artifact.clone())) {
            return Err("invalid or duplicate signed launcher");
        }
        if let Some(models) = &variant.models
            && (models.is_empty()
                || models.iter().enumerate().any(|(i, id)| {
                    models[..i].contains(id) || !brains.iter().any(|brain| &brain.model == id)
                }))
        {
            return Err("invalid model list for runtime");
        }
    }
    if brains.iter().any(|brain| {
        !variants
            .iter()
            .any(|v| v.backend == Backend::Cpu && v.supports(&brain.model))
    }) {
        return Err("missing CPU launcher for live brain");
    }
    variants.sort_by_key(|v| v.backend == Backend::Cpu);
    Ok(variants)
}

fn runtimes(
    variants: Vec<Variant>,
    brains: &[BrainSpec],
    release: &Release,
    media: &LiveMedia,
) -> Result<Vec<Runtime>, &'static str> {
    let mut available = Vec::new();
    for variant in ordered_variants(variants, brains)? {
        let pin = &release
            .signed_artifact(&variant.artifact)
            .ok_or("unsigned live runtime")?
            .pin;
        if !automatic(pin) || !matches!(pin.kind, PinKind::EngineArchive | PinKind::RuntimeArchive)
        {
            return Err("invalid runtime pin");
        }
        match media.present(pin) {
            Ok(true) => available.push(Runtime {
                variant,
                pin: pin.clone(),
            }),
            Ok(false) => {}
            Err(_) => {
                crate::output::print_note(&format!(
                    "fire live rejected corrupt archive {}",
                    pin.id
                ));
            }
        }
    }
    Ok(available)
}

fn eligible_for(runtimes: &[Runtime], model: &str) -> Vec<Runtime> {
    runtimes
        .iter()
        .filter(|runtime| runtime.variant.supports(model))
        .cloned()
        .collect()
}

impl Plan {
    pub(super) fn read(
        release: &Release,
        media: &LiveMedia,
        selection: &BrainSelection,
        profile: &MachineProfile,
    ) -> Result<Self, &'static str> {
        let bytes = release
            .file("files/brains/live.json")
            .ok_or("no signed live policy")?;
        let policy: Policy = serde_json::from_slice(bytes).map_err(|_| "invalid live policy")?;
        if policy.schema != "ever-fire/live-brain@1" {
            return Err("unsupported live policy version");
        }
        let index = serde_json::to_value(release.brains()).map_err(|_| "invalid brain index")?;
        let catalogue = BrainCatalogue::from_json(&compiled::brains(&index))
            .map_err(|_| "invalid brain catalogue")?;
        let facts = fire_server::documents::brain::profile_facts(profile, &catalogue);
        let runtimes = runtimes(policy.variants, &policy.brains, release, media)?;
        if !runtimes.iter().any(|r| r.variant.backend == Backend::Cpu) {
            return Err("missing CPU archive");
        }
        for model in policy.brains {
            if selection
                .brain_id
                .as_ref()
                .is_some_and(|id| id != &model.id)
            {
                continue;
            }
            let entry = catalogue.get(&model.id).ok_or("unknown live brain")?;
            let listed = entry
                .extra
                .get("artifacts")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|list| list.iter().any(|id| id == &model.model));
            if !listed || entry.choice() != Some(BrainKind::Local) || model.max_layers == 0 {
                return Err("live brain differs from the signed catalogue");
            }
            let pin = &release
                .signed_artifact(&model.model)
                .ok_or("unsigned live weights")?
                .pin;
            if !automatic(pin) || pin.kind != PinKind::ModelFile {
                return Err("invalid model pin");
            }
            let eligible = eligible_for(&runtimes, &model.model);
            if eligible.iter().any(|r| r.variant.backend == Backend::Cpu)
                && entry.meets(&facts) == Some(true)
                && enough_ram(
                    profile.memory.available_bytes,
                    pin.bytes,
                    model.memory_reserve_bytes,
                )
                && media.present(pin).map_err(|_| "invalid live weights")?
            {
                return Ok(Self {
                    model,
                    weights: pin.clone(),
                    runtimes: eligible,
                });
            }
        }
        Err("no provisioned local model meets the machine minimums")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn minimums_require_known_headroom_without_overflow() {
        assert!(enough_ram(Some(7), 5, 2));
        for free in [None, Some(0), Some(6)] {
            assert!(!enough_ram(free, 5, 2));
        }
        assert!(!enough_ram(Some(u64::MAX), u64::MAX, 1));
    }

    #[test]
    fn signed_variants_are_ordered_per_model_and_require_cpu_coverage() {
        let entry = |name: &str| BrainSpec {
            id: format!("brain.{name}"),
            model: name.to_owned(),
            memory_reserve_bytes: 1,
            max_layers: 1,
        };
        let brains = [entry("small"), entry("large")];
        let cpu = json!({
            "backend":"cpu", "os":std::env::consts::OS, "arch":std::env::consts::ARCH,
            "artifact":"cpu", "binary":"bin/engine",
            "args":["{model}", "{host}", "{port}", "{alias}"]
        });
        let mut gpu = cpu.clone();
        gpu["backend"] = json!("vulkan");
        gpu["artifact"] = json!("primary");
        gpu["args"] = json!([
            "{model}", "{host}", "{port}", "{alias}", "{device}", "{layers}"
        ]);
        gpu["probe_args"] = json!(["--list-devices"]);
        gpu["device_prefix"] = json!("Vulkan-GPU_");
        gpu["min_vulkan"] = json!("1.2");
        gpu["models"] = json!(["large"]);
        let mut other = gpu.clone();
        other["artifact"] = json!("secondary");
        other["models"] = json!(["small", "large"]);
        let decode =
            |row: &serde_json::Value| serde_json::from_value::<Variant>(row.clone()).unwrap();
        let mut malformed = decode(&gpu);
        for prefix in [
            "",
            "-VK",
            "0GPU",
            "GP U",
            "GPU:",
            "abcdefghijklmnopqrstuvwxyz1234567",
        ] {
            prefix.clone_into(&mut malformed.device_prefix);
            assert!(!malformed.valid(), "{prefix}");
        }
        let mut malformed = decode(&gpu);
        for version in ["1", ".2", "0.1", "1.2.3", "1.+2", "1.unknown"] {
            version.clone_into(&mut malformed.min_vulkan);
            assert!(!malformed.valid(), "{version}");
        }
        let variants =
            ordered_variants(vec![decode(&cpu), decode(&gpu), decode(&other)], &brains).unwrap();
        let matching = |model| {
            variants
                .iter()
                .filter(|v| v.supports(model))
                .map(|v| v.artifact.as_str())
                .collect::<Vec<_>>()
        };
        assert_eq!(matching("small"), ["secondary", "cpu"]);
        assert_eq!(matching("large"), ["primary", "secondary", "cpu"]);
        assert!(ordered_variants(vec![decode(&cpu), decode(&gpu), decode(&gpu)], &brains).is_err());
        for invalid in [json!([]), json!(["other"]), json!(["large", "large"])] {
            other["models"] = invalid;
            assert!(ordered_variants(vec![decode(&cpu), decode(&other)], &brains).is_err());
        }
        other["models"] = json!(null);
        assert!(serde_json::from_value::<Variant>(other).is_err());
        let mut restricted = decode(&cpu);
        restricted.models = Some(vec!["small".to_owned()]);
        assert!(ordered_variants(vec![restricted, decode(&gpu)], &brains).is_err());
    }

    #[test]
    fn unknown_switch_placeholders_and_uncontained_paths_are_rejected() {
        let mut variant: Variant = serde_json::from_value(json!({
            "backend": "cpu", "os": "linux", "arch":"x86_64", "artifact":"test",
            "binary":"bin/engine", "args":["{model}", "{host}", "{port}", "{alias}"]
        }))
        .unwrap();
        assert!(variant.valid());
        for path in ["", "/tmp/file", "../file", "x/../y", "x\\..\\y", "C:/file"] {
            variant.binary = path.to_owned();
            assert!(!variant.valid(), "{path}");
        }
        variant.binary = "bin/engine".to_owned();
        variant.args.push("{command}".to_owned());
        assert!(!variant.valid());
    }
}
