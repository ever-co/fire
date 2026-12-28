// SPDX-License-Identifier: Apache-2.0
//! Reads what this machine is (spec F02).
//!
//! `fire-probe` produces exactly one value, [`MachineProfile`], and consumes none. It opens no
//! socket, needs no administrator rights, changes no setting, and writes nothing except — in a
//! [`ProbeDepth::Full`] probe, and only when the volume holds no large file to read instead — one
//! temporary file that it removes before returning.
//!
//! It reports **facts, never conclusions**. There is no threshold, no class and no "enough" in
//! this crate: those live in the knowledge base (`classes/rules.yaml`), which evaluates its rules
//! over this document. [`MachineProfile::summary`] is the block the knowledge-base client derives;
//! the probe always leaves it empty.
//!
//! A fact that could not be read is `null` **and** carries an entry in
//! [`MachineProfile::unknown`] saying why. Nothing is silently missing.
//!
//! ```no_run
//! let options = fire_probe::ProbeOptions::new("0.1.0");
//! let profile = fire_probe::probe(&options)?;
//! println!("{}", profile.profile_hash);
//! # Ok::<(), fire_probe::ProbeError>(())
//! ```

#![deny(unsafe_code)]

pub mod cards;
pub mod collect;
pub mod container_gpus;
pub mod cpu;
pub mod engines;
pub mod gpu;
pub mod ident;
pub mod installed;
pub mod isolate;
pub mod libraries;
pub mod measure;
pub mod memory_now;
pub mod models;
pub mod os;
pub mod paths;
pub mod scan;
pub mod text;
pub mod tool;

use std::path::PathBuf;

use fire_types::facts::{UnknownReason, WarningCode};
use fire_types::{MachineId, MachineProfile, ProbeDepth, ScanSpec, Timestamp, Warning};

use crate::collect::Collector;

/// The `schema` field every profile carries.
pub use fire_types::profile::PROFILE_SCHEMA;
pub use memory_now::{SystemMemory, system_memory};
pub use os::{boot, free_space};

/// What the probe could not do. Nothing a device does produces one of these: a device that
/// refuses to answer is an entry in `unknown[]` (spec F02, D-F02-25).
#[derive(Debug, thiserror::Error)]
pub enum ProbeError {
    /// The scan specification cannot be used.
    #[error("the scan specification is not usable: {reason}")]
    InvalidScanSpec {
        /// What is wrong with it.
        reason: String,
    },
    /// This build runs under instruction translation, so every processor fact would describe the
    /// emulation. The caller must run the native build (spec F02, D-F02-27).
    #[error(
        "this build runs under instruction translation, so the processor facts would describe \
         the emulated processor; run the build made for this machine's architecture"
    )]
    Translated,
    /// The document could not be written where the caller asked for it.
    #[error("the profile could not be written to {path}: {reason}")]
    Output {
        /// Where the caller asked for it.
        path: String,
        /// Why it failed.
        reason: String,
    },
}

/// Something that can say what the machine was doing over a window (spec F02).
///
/// The probe takes no such reading itself: the one reading of the machine's load is F10's
/// (`LoadSample`, D-F10-24), in the crate that also samples an engine, and that crate reads
/// this one. So the caller hands the probe a sampler, and the probe begins a window before
/// each measurement and ends it after. A sampler names the measuring program's own share, so
/// that a measurement that keeps every processor busy is not read as a busy machine.
pub trait LoadSampler: std::fmt::Debug + Send + Sync {
    /// Begins a window now. The closure it returns ends the window and gives the sample.
    fn begin(&self) -> Box<dyn FnOnce() -> fire_types::measure::LoadSample>;
}

/// What the caller wants probed.
#[derive(Debug, Clone)]
pub struct ProbeOptions {
    /// Facts only, or facts and measurements.
    pub depth: ProbeDepth,
    /// The version of Fire doing the probing, recorded in the document.
    pub probe_version: String,
    /// The machine, when a state root exists to take the id from.
    pub machine_id: Option<MachineId>,
    /// Where to look for engines and model files. The probe holds no path of its own.
    pub scan: ScanSpec,
    /// Fire's state root, so its volume can be found and the measurement has somewhere to put
    /// its one temporary file.
    pub state_root: Option<PathBuf>,
    /// The model store, so its volume is the one that is measured.
    pub model_store: Option<PathBuf>,
    /// Who says how busy the machine was while each measurement ran. `None`: nobody does,
    /// and a measurement then carries no load — absent, not idle.
    pub load: Option<std::sync::Arc<dyn LoadSampler>>,
    /// The graphics allocation test: `None`, the default, never runs it. It takes most of the
    /// user's graphics memory for a moment, and the share is the caller's (spec F02, D-F02-48).
    pub gpu_allocation: Option<measure::gpu_allocation::GpuAllocation>,
    /// Who allocates for that test; `None` is the Vulkan allocator. A test hands in a stand-in.
    pub allocator: Option<std::sync::Arc<dyn measure::gpu_allocation::GpuAllocator>>,
}

impl ProbeOptions {
    /// A fast probe with the bridge scan specification (spec F02, Q-F02-6).
    pub fn new(probe_version: impl Into<String>) -> Self {
        Self {
            depth: ProbeDepth::Fast,
            probe_version: probe_version.into(),
            machine_id: None,
            scan: scan::builtin_fallback(),
            state_root: None,
            model_store: None,
            load: None,
            gpu_allocation: None,
            allocator: None,
        }
    }

    /// The same options, with the graphics allocation test asked for at `full` depth, and the
    /// allocator to run it with (`None`: the Vulkan allocator). Off unless this is called
    /// (spec F02, D-F02-48).
    #[must_use]
    pub fn with_gpu_allocation(
        mut self,
        request: measure::gpu_allocation::GpuAllocation,
        allocator: Option<std::sync::Arc<dyn measure::gpu_allocation::GpuAllocator>>,
    ) -> Self {
        self.gpu_allocation = Some(request);
        self.allocator = allocator;
        self
    }

    /// The same options, with every measurement taken under a sampled load.
    #[must_use]
    pub fn with_load(mut self, sampler: std::sync::Arc<dyn LoadSampler>) -> Self {
        self.load = Some(sampler);
        self
    }

    /// The same options at the given depth.
    #[must_use]
    pub fn with_depth(mut self, depth: ProbeDepth) -> Self {
        self.depth = depth;
        self
    }

    /// The same options with a scan specification of the caller's own.
    #[must_use]
    pub fn with_scan(mut self, scan: ScanSpec) -> Self {
        self.scan = scan;
        self
    }

    /// The same options, looking for the shared libraries the release's scan specifications name
    /// (spec F02, D-F02-83). None given: `found` is left out of the document.
    #[must_use]
    pub fn with_libraries(
        mut self,
        libraries: Vec<fire_types::inventory::LibraryScanSpec>,
    ) -> Self {
        self.scan.libraries = libraries;
        self
    }

    /// The same options with the folders whose volumes Fire cares about.
    #[must_use]
    pub fn with_folders(
        mut self,
        state_root: Option<PathBuf>,
        model_store: Option<PathBuf>,
    ) -> Self {
        self.state_root = state_root;
        self.model_store = model_store;
        self
    }

    /// The same options with the machine id of an initialised state root.
    #[must_use]
    pub fn with_machine_id(mut self, machine_id: Option<MachineId>) -> Self {
        self.machine_id = machine_id;
        self
    }
}

/// Reads the machine.
///
/// Returns a complete document, with every fact this build could not read listed in
/// `unknown[]`. See [`ProbeError`] for the three things that stop it.
pub fn probe(options: &ProbeOptions) -> Result<MachineProfile, ProbeError> {
    validate(&options.scan)?;

    let started = std::time::Instant::now();
    let mut collector = Collector::new();
    let mut parts = os::read_facts(&mut collector, options);

    if parts.cpu.emulated == Some(true) {
        return Err(ProbeError::Translated);
    }

    parts.gpus = gpu::assemble(&mut collector, parts.adapters, &parts.libraries);
    os::vulkan_loader(&mut parts.os, &parts.libraries, &mut collector);
    let (engines, stores) = scan::run(&mut collector, &options.scan);
    scan::note_skipped(&mut collector, &options.scan);
    let found = scan::found_by_the_release(
        libraries::found(&mut collector, &options.scan.libraries),
        &options.scan,
        &engines,
        &stores,
    );

    let mut profile = MachineProfile {
        schema: PROFILE_SCHEMA.to_owned(),
        schema_version: fire_types::SCHEMA_VERSION,
        captured_at: Timestamp::now(),
        probe_version: options.probe_version.clone(),
        depth: options.depth,
        machine_id: options.machine_id,
        profile_hash: String::new(),
        os: parts.os,
        cpu: parts.cpu,
        memory: parts.memory,
        gpus: parts.gpus,
        ignored_adapters: parts.ignored_adapters,
        accelerators: parts.accelerators,
        storage: parts.storage,
        power: parts.power,
        network: parts.network,
        engines,
        model_stores: stores,
        scan_spec_source: options.scan.source,
        found,
        measurements: None,
        unknown: Vec::new(),
        warnings: Vec::new(),
        summary: None,
    };

    if options.depth == ProbeDepth::Full {
        let taken = measure::run(&mut collector, &mut profile, options);
        profile.measurements = Some(taken);
    } else {
        for fact in [
            "memory.measured_bandwidth_gbps",
            "network.download_mbps",
            "measurements",
        ] {
            collector.unknown(fact, UnknownReason::NotMeasured);
        }
    }

    if started.elapsed() > budget(options.depth) {
        collector.warn(
            Warning::new(WarningCode::ProbeBudgetExceeded).with_detail(format!(
                "the {} probe took {} ms",
                options.depth.as_str(),
                started.elapsed().as_millis()
            )),
        );
    }

    let (unknown, warnings) = collector.finish();
    profile.unknown = unknown;
    profile.warnings = warnings;
    profile.profile_hash = ident::profile_hash(&profile);
    Ok(profile)
}

/// What a probe of each depth is budgeted (spec F02, D-F02-2). Going over raises a warning; it
/// never stops the probe (Q-F02-14).
const fn budget(depth: ProbeDepth) -> std::time::Duration {
    match depth {
        ProbeDepth::Fast => std::time::Duration::from_millis(1_000),
        ProbeDepth::Full => std::time::Duration::from_secs(15),
    }
}

fn validate(scan: &ScanSpec) -> Result<(), ProbeError> {
    for store in &scan.stores {
        if store.kind.as_str().is_empty() {
            return Err(ProbeError::InvalidScanSpec {
                reason: "a store has no kind".to_owned(),
            });
        }
        if store.max_depth == 0 {
            return Err(ProbeError::InvalidScanSpec {
                reason: format!("store {} may not be scanned zero levels deep", store.kind),
            });
        }
    }
    for engine in &scan.engines {
        if engine.id.as_str().is_empty() {
            return Err(ProbeError::InvalidScanSpec {
                reason: "an engine has no id".to_owned(),
            });
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::{StoreLayout, StoreScanSpec};

    #[test]
    fn a_fast_probe_of_this_machine_produces_a_document() {
        let profile = probe(&ProbeOptions::new("0.0.0-test")).unwrap();
        assert_eq!(profile.schema, PROFILE_SCHEMA);
        assert_eq!(profile.depth, ProbeDepth::Fast);
        assert_eq!(profile.profile_hash.len(), 64);
        assert!(profile.measurements.is_none());
        assert!(profile.cpu.cores.logical >= 1);
        assert!(profile.memory.total_bytes > 0);
    }

    #[test]
    fn the_probe_never_fills_the_derived_summary() {
        for depth in [ProbeDepth::Fast, ProbeDepth::Full] {
            let profile = probe(&ProbeOptions::new("0.0.0-test").with_depth(depth)).unwrap();
            assert!(profile.summary.is_none(), "{}", depth.as_str());
        }
    }

    #[test]
    fn the_hash_is_stable_across_two_probes_of_the_same_machine() {
        let first = probe(&ProbeOptions::new("0.0.0-test")).unwrap();
        let second = probe(&ProbeOptions::new("0.0.0-test")).unwrap();
        assert_eq!(first.profile_hash, second.profile_hash);
        assert_ne!(first.captured_at, second.captured_at);
    }

    #[test]
    fn an_unusable_scan_specification_is_the_callers_error() {
        let mut scan = ScanSpec::empty();
        let mut store = StoreScanSpec::new("store.example", StoreLayout::FlatFiles, &["~/x"]);
        store.max_depth = 0;
        scan.stores.push(store);
        let options = ProbeOptions::new("0.0.0-test").with_scan(scan);
        assert!(matches!(
            probe(&options),
            Err(ProbeError::InvalidScanSpec { .. })
        ));
    }

    #[test]
    fn a_probe_with_nothing_to_scan_reports_no_store_rather_than_guessing() {
        let options = ProbeOptions::new("0.0.0-test").with_scan(ScanSpec::empty());
        let profile = probe(&options).unwrap();
        assert_eq!(profile.model_stores.len(), 0);
        assert_eq!(profile.engines.len(), 0);
    }
}
