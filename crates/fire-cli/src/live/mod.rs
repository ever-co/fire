// SPDX-License-Identifier: Apache-2.0
//! The installed signed release decides which private sidecar can answer on live
//! media (spec F22). Construction probes and reads metadata. First use verifies
//! weights, unpacks the engine and starts the child. The planner owns the lifetime.

#[cfg(all(test, target_os = "linux"))]
mod comparison;
mod gpu;
mod http;
mod policy;
#[cfg(all(test, target_os = "linux"))]
mod recovery;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use fire_brain::{
    Artifact, Brain, BrainCall, BrainError, BrainFuture, BrainInfo, BrainKind, BrainOutput,
    BrainSelection, LaunchTemplate, LocalBrain, NoBrain, Sidecar, SidecarHandle, block_on,
};
use fire_kb::Kb;
use fire_probe::ProbeOptions;
use fire_store::LiveMedia;
use fire_types::profile::GpuFacts;
use tempfile::TempDir;

use self::policy::{Backend, Plan, Runtime};

pub(crate) fn enabled() -> bool {
    std::env::var_os("FIRE_LIVE_ROOT").is_some()
}

pub(crate) fn media() -> Result<Option<LiveMedia>, &'static str> {
    let Some(root) = std::env::var_os("FIRE_LIVE_ROOT") else {
        return Ok(None);
    };
    let extras = std::env::var_os("FIRE_LIVE_EXTRAS").map(PathBuf::from);
    LiveMedia::new(Path::new(&root), extras)
        .map(Some)
        .map_err(|_| "invalid live directories")
}

pub(crate) fn selection(config: &fire_types::Config) -> BrainSelection {
    BrainSelection::chosen(config).unwrap_or_else(|| {
        if enabled() {
            BrainSelection::of(BrainKind::Local)
        } else {
            BrainSelection::none()
        }
    })
}

/// A diagnostic must fail if there was no answer. Ordinary planning can continue
/// through the same deterministic defaults as a deliberate no-brain selection.
pub(crate) fn open(
    root: &Path,
    selection: &BrainSelection,
    diagnostic: bool,
) -> Result<Box<dyn Brain>, &'static str> {
    let media = media()?.ok_or("no live media")?;
    let kb = Kb::open(root).map_err(|_| "cannot open installed knowledge base")?;
    let release = kb.release().map_err(|_| "no verified release")?;
    let options =
        ProbeOptions::new(crate::build_info::VERSION).with_folders(Some(root.to_path_buf()), None);
    let profile = fire_probe::probe(&options).map_err(|_| "machine probe failed")?;
    let plan = Plan::read(release, &media, selection, &profile)?;
    Ok(Box::new(LiveBrain {
        media,
        plan,
        diagnostic,
        ram: profile.memory.available_bytes.unwrap_or_default(),
        gpus: profile.gpus,
        run: Mutex::new(Run::default()),
    }))
}

struct LiveBrain {
    media: LiveMedia,
    plan: Plan,
    diagnostic: bool,
    ram: u64,
    gpus: Vec<GpuFacts>,
    run: Mutex<Run>,
}

#[derive(Default)]
struct Run {
    // Drop the child before removing its private executable and any private weights.
    session: Option<Session>,
    weights: Option<Weights>,
    next: usize,
    exhausted: bool,
}

struct Weights {
    path: PathBuf,
    _scratch: TempDir,
}

struct Session {
    child: SidecarHandle,
    brain: LocalBrain,
    backend: Backend,
    layers: u32,
    artifact: String,
    _scratch: TempDir,
}

/// Resolve only the executable attested by this unpack. A probe consumes its
/// own check. Verify again before starting the long-lived sidecar.
fn verified_program(
    folder: &Path,
    manifest: &fire_types::action::UnpackManifest,
    binary: &str,
) -> Option<fire_engines::VerifiedProgram> {
    let dir = fire_state::StateDir::new(folder.parent()?);
    let runtime = fire_state::RelPath::new(folder.file_name()?.to_str()?).ok()?;
    fire_engines::VerifiedProgram::verify(&dir, &runtime, manifest, binary).ok()
}

fn private() -> Result<TempDir, &'static str> {
    let mut builder = tempfile::Builder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o700));
    }
    builder
        .prefix("ever-fire-")
        .tempdir()
        .map_err(|_| "cannot create scratch folder")
}

impl LiveBrain {
    fn weights(&self) -> Result<Weights, &'static str> {
        let scratch = private()?;
        crate::output::print_note(&format!("fire live verifying {}", self.plan.model.id));
        let path = self
            .media
            .weights(&self.plan.weights, &scratch.path().join("weights"))
            .map_err(|_| "model verification failed")?;
        Ok(Weights {
            path,
            _scratch: scratch,
        })
    }

    fn start(&self, runtime: &Runtime, weights: &Path) -> Result<Session, &'static str> {
        let variant = &runtime.variant;
        let scratch = private()?;
        let archive = scratch.path().join("archive");
        self.media
            .archive(&runtime.pin, &archive)
            .map_err(|_| "engine verification failed")?;
        let (folder, manifest) =
            fire_recipe::exec::unpack_sidecar(&archive, &runtime.pin, scratch.path())
                .map_err(|_| "engine extraction failed")?;
        let binary = folder.join(&variant.binary);
        if !binary.symlink_metadata().is_ok_and(|meta| meta.is_file())
            || !binary
                .canonicalize()
                .is_ok_and(|path| path.starts_with(&folder))
        {
            return Err("engine executable is missing or outside its archive");
        }
        let model = &self.plan.model;
        let offload = match variant.backend {
            Backend::Cpu => gpu::Offload {
                device: String::new(),
                layers: 0,
            },
            Backend::Vulkan => gpu::probe(
                &folder,
                &manifest,
                &self.gpus,
                self.ram,
                variant,
                model,
                self.plan.weights.bytes,
            )
            .ok_or("no usable Vulkan device in engine probe")?,
        };
        let args = variant.args.iter().map(|arg| match arg.as_str() {
            "{alias}" => model.model.clone(),
            "{device}" => offload.device.clone(),
            "{layers}" => offload.layers.to_string(),
            _ => arg.clone(),
        });
        let server = Sidecar::new(
            Artifact::new(&variant.artifact, &folder),
            Artifact::new(&model.model, weights),
            LaunchTemplate::new(&variant.binary, args),
            &folder,
        );
        let checked = verified_program(&folder, &manifest, &variant.binary)
            .ok_or("sidecar executable did not match its unpack manifest")?;
        let mut child = server.start().map_err(|_| "cannot start sidecar")?;
        drop(checked);
        if !http::ready(&mut child) {
            return Err("sidecar did not become ready");
        }
        let brain = LocalBrain::on(
            &child,
            &model.id,
            &model.model,
            Arc::new(http::SidecarHttp(child.port())),
        );
        Ok(Session {
            child,
            brain,
            backend: variant.backend,
            layers: offload.layers,
            artifact: variant.artifact.clone(),
            _scratch: scratch,
        })
    }

    fn answer(&self, run: &mut Run, call: &BrainCall) -> Result<BrainOutput, BrainError> {
        if run.weights.is_none() && !run.exhausted {
            match self.weights() {
                Ok(weights) => run.weights = Some(weights),
                Err(message) => {
                    crate::output::print_note(&format!("fire live {message}"));
                    run.exhausted = true;
                    return Err(BrainError::unavailable(message));
                }
            }
        }
        while let Some(weights) = &run.weights {
            if run.session.is_none() {
                let Some(runtime) = self.plan.runtimes.get(run.next) else {
                    break;
                };
                run.next += 1;
                if runtime.variant.backend == Backend::Vulkan
                    && !gpu::possible(&self.gpus, self.ram, &runtime.variant)
                {
                    continue;
                }
                match self.start(runtime, &weights.path) {
                    Ok(session) => run.session = Some(session),
                    Err(message) => {
                        crate::output::print_note(&format!(
                            "fire live {} failed ({message})",
                            runtime.variant.backend.name()
                        ));
                        continue;
                    }
                }
            }
            let Some(session) = &mut run.session else {
                break;
            };
            if session.child.is_running() {
                match block_on(session.brain.decide(call.clone())) {
                    Ok(output) => {
                        crate::output::print_note(&format!(
                            "fire live {} backend={} layers={} validated runtime={}",
                            self.plan.model.id,
                            session.backend.name(),
                            session.layers,
                            session.artifact
                        ));
                        return Ok(output);
                    }
                    Err(error) => {
                        crate::output::print_note(&format!(
                            "fire live {} failed ({})",
                            session.backend.name(),
                            error.code()
                        ));
                        if run.next == self.plan.runtimes.len() {
                            run.session = None;
                            run.exhausted = true;
                            return Err(error);
                        }
                    }
                }
            }
            // Reap the failed process before attempting any other runtime.
            run.session = None;
        }
        run.exhausted = true;
        Err(BrainError::unavailable("no working local sidecar"))
    }
}

impl Brain for LiveBrain {
    fn info(&self) -> BrainInfo {
        if let Ok(run) = self.run.lock() {
            if let Some(session) = &run.session {
                return session.brain.info();
            }
            if run.exhausted && !self.diagnostic {
                return BrainInfo::none();
            }
        }
        BrainInfo::local(&self.plan.model.id, &self.plan.model.model)
    }

    fn decide(&self, mut call: BrainCall) -> BrainFuture<'_> {
        Box::pin(async move {
            // A cold CPU on constrained hardware can spend over a minute on prefill.
            // Preserve a caller's explicit shorter or longer budget.
            if call.deadline == fire_brain::brain::DEFAULT_DEADLINE {
                call.deadline = std::time::Duration::from_secs(240);
            }
            let mut run = self
                .run
                .lock()
                .map_err(|_| BrainError::unavailable("local brain stopped"))?;
            if run.exhausted && run.weights.is_none() && !self.diagnostic {
                return block_on(NoBrain::new().decide(call));
            }
            let result = self.answer(&mut run, &call);
            if let Err(error) = &result
                && !self.diagnostic
            {
                crate::output::print_note(&format!(
                    "fire live {} unavailable ({}), using KB defaults",
                    self.plan.model.id,
                    error.code()
                ));
                run.weights = None;
                return block_on(NoBrain::new().decide(call));
            }
            result
        })
    }
}
