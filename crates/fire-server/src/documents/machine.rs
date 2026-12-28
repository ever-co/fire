// SPDX-License-Identifier: Apache-2.0
//! `GET /fire/v1/machine`: the machine profile (spec F12, D-F12-22).
//!
//! The document `fire probe --json` prints, from the same call with the same options: a fast
//! probe that measures nothing and writes nothing, told where the state root and the model store
//! are so that it can say which volume holds each, and given the install's machine id.

use std::path::{Path, PathBuf};

use fire_probe::ProbeOptions;
use fire_state::{RelPath, StateDir, layout};
use fire_types::{Config, MachineProfile, ProbeDepth};

use crate::error::ApiError;
use crate::route::Reader;
use crate::view::ReadView;

/// Probes this machine at fast depth, as `fire probe` does.
pub fn machine(view: &ReadView) -> Result<MachineProfile, ApiError> {
    let root = view.root();
    let install = fire_state::inspect(root)
        .ok()
        .and_then(|inspection| inspection.install);
    let options = ProbeOptions::new(view.build().version.clone())
        .with_depth(ProbeDepth::Fast)
        .with_folders(Some(root.to_path_buf()), model_store(root))
        .with_machine_id(install.map(|install| install.machine_id));
    Ok(fire_probe::probe(&options)?)
}

/// The settings, when the state root has some that can be read.
pub(crate) fn settings(root: &Path) -> Option<Config> {
    let path = RelPath::new(layout::files::CONFIG).ok()?;
    StateDir::new(root).read_json(&path).ok()?
}

/// The model store the settings name, so its volume is the one that is described.
fn model_store(root: &Path) -> Option<PathBuf> {
    settings(root)?.models_dir.map(PathBuf::from)
}

/// The reader behind `GET /fire/v1/machine`.
pub(crate) struct MachineReader;

impl Reader for MachineReader {
    type Document = MachineProfile;

    fn read(&self, view: &ReadView) -> Result<MachineProfile, ApiError> {
        machine(view)
    }
}
