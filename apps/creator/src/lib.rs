// SPDX-License-Identifier: Apache-2.0
//! Signed, offline-capable USB image creation for Ever Fire Live (F23).
#![forbid(unsafe_code)]

mod cache;
mod drive;
mod layout;
mod manifest;
mod media;

pub use drive::{Drive, drives};
pub use layout::Plan;
pub use manifest::{Asset, Extra, Kind, Manifest};

use serde::Serialize;
use std::fs::File;
use std::io::{Error, Result};
use std::path::{Path, PathBuf};

const MIB: u64 = 1 << 20;
pub const BASE: u64 = 5 << 30;
pub const MIN: u64 = 16_000_000_000;
pub const RESERVE: u64 = 4 << 30;
const LIMIT: u64 = 2 << 40;

#[derive(Clone, Serialize, Debug)]
pub struct Progress {
    pub phase: &'static str,
    pub done: u64,
    pub total: u64,
}
impl Progress {
    fn new(phase: &'static str, done: u64, total: u64) -> Self {
        Self { phase, done, total }
    }
}

pub enum Destination {
    Image {
        path: PathBuf,
        capacity: u64,
    },
    Usb {
        id: String,
        confirmation: String,
        backup: bool,
    },
}

/// Only the signature verifier can construct this value. Keep exactly the release the user
/// reviewed even if its JSON, signature or directory changes before the final command.
#[derive(Clone, Serialize)]
#[serde(transparent)]
pub struct VerifiedRelease(Manifest, #[serde(skip)] PathBuf);
impl std::ops::Deref for VerifiedRelease {
    type Target = Manifest;
    fn deref(&self) -> &Manifest {
        &self.0
    }
}

pub fn open_manifest(path: &Path) -> Result<VerifiedRelease> {
    let folder = path
        .parent()
        .ok_or_else(|| Error::other("Missing release folder"))?;
    Ok(VerifiedRelease(Manifest::load(path)?, folder.to_owned()))
}

impl VerifiedRelease {
    pub fn create(
        &self,
        cache: &Path,
        request: Destination,
        extras: &[String],
        offline: bool,
        update: &mut dyn FnMut(Progress),
    ) -> Result<Plan> {
        let (drive, capacity) = match &request {
            Destination::Image { capacity, path } => {
                if path.extension().and_then(|s| s.to_str()) != Some("img") || path.try_exists()? {
                    return Err(Error::other(
                        "Choose a new .img file. Existing files are protected",
                    ));
                }
                (None, *capacity)
            }
            Destination::Usb {
                id,
                confirmation,
                backup,
            } => {
                let drive = drive::resolve(drives()?, id, confirmation, *backup)?;
                let capacity = drive.capacity;
                (Some(drive), capacity)
            }
        };
        let plan = self.plan(capacity, extras)?;
        if !offline {
            std::fs::create_dir_all(cache)?;
        }
        let mut files = plan
            .assets
            .iter()
            .map(|asset| cache::cached(&self.1, cache, asset, offline, update))
            .collect::<Result<Vec<_>>>()?;
        media::inspect_base(&plan, &mut files[0])?;
        let (mut output, sparse) = match (request, drive) {
            (Destination::Image { path, .. }, None) => {
                let out = File::options()
                    .read(true)
                    .write(true)
                    .create_new(true)
                    .open(path)?;
                if !out.metadata()?.is_file() {
                    return Err(Error::other("Expected a new regular file"));
                }
                out.set_len(capacity)?;
                (out, true)
            }
            (Destination::Usb { .. }, Some(d)) => (drive::open(&d)?, false),
            _ => return Err(Error::other("Unexpected destination")),
        };
        plan.write_to(&mut output, &mut files, sparse, update)?;
        update(Progress::new("Verified", 1, 1));
        Ok(plan)
    }
}

fn lower_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests;
