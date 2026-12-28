// SPDX-License-Identifier: Apache-2.0
//! A local brain under evaluation: its catalogue entry, its files checked against the release's
//! pins, and its sidecar (spec F09, D-F09-135).
//!
//! Nothing about the brain is taken from the person who runs the evaluation that the release
//! can say itself. The release's brain catalogue names the weight files a brain runs from; each
//! file handed over must have the size and the SHA-256 of that pin, or it is refused before the
//! sidecar is started; and the sidecar's archive must be one of the release's pins as well. Only
//! a checked file becomes the [`Artifact`] receipt `fire-brain`'s sidecar starts from.
//!
//! What the release does not say yet is how the sidecar is started: the knowledge base writes no
//! service definition for it (its runtime article says so). The launch arguments are therefore
//! the caller's, given as data — `{model}`, `{host}` and `{port}` filled by `fire-brain` — and
//! printed into the report; none is written here.

use std::fmt::Write as _;
use std::fs::File;
use std::io::Read as _;
use std::path::Path;

use fire_brain::{Artifact, BrainKind};
use fire_brain::{BrainCatalogue, BrainEntry};
use fire_kb::Release;
use sha2::{Digest as _, Sha256};

/// Why a local brain cannot be evaluated as asked.
#[derive(Debug, thiserror::Error)]
pub enum LocalError {
    /// The release's catalogue could not be read.
    #[error("the release's brain catalogue cannot be read: {0}")]
    Catalogue(String),
    /// The brain is not in it.
    #[error("the release's brain catalogue has no `{0}`")]
    NoSuchBrain(String),
    /// It is not a brain that runs on this machine.
    #[error("`{0}` is not a local brain: it is not reached through a sidecar on this machine")]
    NotLocal(String),
    /// The files handed over are not the files its entry names.
    #[error("`{brain}` runs from {named:?}, and {given} files were given")]
    Files {
        /// The brain.
        brain: String,
        /// The pins its entry names.
        named: Vec<String>,
        /// How many files were given.
        given: usize,
    },
    /// The entry names a pin the release does not have.
    #[error("the release has no pin `{0}`")]
    NoSuchPin(String),
    /// A file could not be read.
    #[error("{} cannot be read: {reason}", .path.display())]
    Unreadable {
        /// The file.
        path: std::path::PathBuf,
        /// What the system said.
        reason: String,
    },
    /// A file is not the pin's.
    #[error(
        "{} is not the pin `{pin}`: it has {bytes} bytes and SHA-256 {sha256}, and the pin states \
         {pin_bytes} bytes and {pin_sha256}",
        .path.display()
    )]
    NotThePin {
        /// The file.
        path: std::path::PathBuf,
        /// The pin.
        pin: String,
        /// The file's size.
        bytes: u64,
        /// The file's digest.
        sha256: String,
        /// The pin's size.
        pin_bytes: u64,
        /// The pin's digest.
        pin_sha256: String,
    },
    /// An archive is none of the release's pins.
    #[error("{} is none of the release's pins (SHA-256 {sha256})", .path.display())]
    NoPinHasIt {
        /// The file.
        path: std::path::PathBuf,
        /// Its digest.
        sha256: String,
    },
}

/// A file's size and lower-case SHA-256.
pub fn digest_of(path: &Path) -> Result<(u64, String), LocalError> {
    let unreadable = |error: std::io::Error| LocalError::Unreadable {
        path: path.to_path_buf(),
        reason: error.to_string(),
    };
    let mut file = File::open(path).map_err(unreadable)?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 20];
    let mut bytes = 0_u64;
    loop {
        let read = file.read(&mut buffer).map_err(unreadable)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
        bytes += read as u64;
    }
    let sha256 = hasher
        .finalize()
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        });
    Ok((bytes, sha256))
}

/// The brain's entry in the release's catalogue.
pub fn entry(release: &Release, brain: &str) -> Result<BrainEntry, LocalError> {
    let index = serde_json::to_value(release.brains())
        .map_err(|error| LocalError::Catalogue(error.to_string()))?;
    let catalogue = BrainCatalogue::from_json(&fire_brain::knowledge::compiled::brains(&index))
        .map_err(|error| LocalError::Catalogue(error.to_string()))?;
    catalogue
        .get(brain)
        .cloned()
        .ok_or_else(|| LocalError::NoSuchBrain(brain.to_owned()))
}

/// The pins a brain's entry says it runs from.
pub fn artifacts_of(entry: &BrainEntry) -> Vec<String> {
    entry
        .extra
        .get("artifacts")
        .and_then(serde_json::Value::as_array)
        .map(|list| {
            list.iter()
                .filter_map(serde_json::Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

/// Checks a file against the release's pin of that id, and gives its receipt.
pub fn checked(release: &Release, pin: &str, path: &Path) -> Result<Artifact, LocalError> {
    let entry = release
        .artifact(pin)
        .ok_or_else(|| LocalError::NoSuchPin(pin.to_owned()))?;
    let (bytes, sha256) = digest_of(path)?;
    if bytes != entry.pin.bytes || !sha256.eq_ignore_ascii_case(&entry.pin.sha256) {
        return Err(LocalError::NotThePin {
            path: path.to_path_buf(),
            pin: pin.to_owned(),
            bytes,
            sha256,
            pin_bytes: entry.pin.bytes,
            pin_sha256: entry.pin.sha256.clone(),
        });
    }
    Ok(Artifact::new(pin, path))
}

/// The local brain's weight files, each checked against its pin, in the order its entry names
/// them.
pub fn weights(
    release: &Release,
    brain: &str,
    files: &[&Path],
) -> Result<(BrainEntry, Vec<Artifact>), LocalError> {
    let entry = entry(release, brain)?;
    if entry.choice() != Some(BrainKind::Local) {
        return Err(LocalError::NotLocal(brain.to_owned()));
    }
    let named = artifacts_of(&entry);
    if named.is_empty() || named.len() != files.len() {
        return Err(LocalError::Files {
            brain: brain.to_owned(),
            named,
            given: files.len(),
        });
    }
    let checked = named
        .iter()
        .zip(files)
        .map(|(pin, path)| checked(release, pin, path))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((entry, checked))
}

/// The id of the release's pin a file is, found by its size and digest.
pub fn pin_of(release: &Release, path: &Path) -> Result<String, LocalError> {
    let (bytes, sha256) = digest_of(path)?;
    release
        .artifacts()
        .iter()
        .find(|entry| entry.pin.bytes == bytes && entry.pin.sha256.eq_ignore_ascii_case(&sha256))
        .map(|entry| entry.pin.id.clone())
        .ok_or_else(|| LocalError::NoPinHasIt {
            path: path.to_path_buf(),
            sha256,
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fixtures::{self, sync_release};

    #[test]
    fn a_digest_is_the_files_size_and_its_lower_case_sha256() {
        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("abc");
        std::fs::write(&path, b"abc").unwrap();
        assert_eq!(
            digest_of(&path).unwrap(),
            (
                3,
                "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad".to_owned()
            )
        );
    }

    #[test]
    fn the_release_names_the_local_brains_weights_and_refuses_a_file_that_is_not_its_pin() {
        let root = tempfile::tempdir().unwrap();
        let synced =
            sync_release(&fixtures::release_dir(fixtures::GATE_RELEASE), root.path()).unwrap();
        let release = synced.kb.release().unwrap();
        let qwen = entry(release, "brain.qwen3-5-4b").unwrap();
        assert_eq!(artifacts_of(&qwen), ["qwen3-5-4b.gguf.q4-k-m"]);

        let folder = tempfile::tempdir().unwrap();
        let path = folder.path().join("weights.gguf");
        std::fs::write(&path, b"not the model").unwrap();
        let refused = weights(release, "brain.qwen3-5-4b", &[path.as_path()]).unwrap_err();
        assert!(matches!(refused, LocalError::NotThePin { .. }), "{refused}");
        assert!(matches!(
            weights(release, "brain.qwen3-5-4b", &[]),
            Err(LocalError::Files { .. })
        ));
        assert!(matches!(
            weights(release, "brain.ever-api", &[path.as_path()]),
            Err(LocalError::NotLocal(_))
        ));
        assert!(matches!(
            entry(release, "brain.nobody"),
            Err(LocalError::NoSuchBrain(_))
        ));
        assert!(matches!(
            pin_of(release, &path),
            Err(LocalError::NoPinHasIt { .. })
        ));
    }
}
