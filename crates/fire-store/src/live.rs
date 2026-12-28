// SPDX-License-Identifier: Apache-2.0
//! The two ordered sources of content on a live installation (spec F22). No media
//! inventory is trusted. The KB supplies the digest, length and use of every file.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use fire_types::ActionCode;
use fire_types::kb::ArtifactPin;

use crate::folder::copy_hashed_as;
use crate::store::{StoreError, check_file, digest_of};

/// An immutable image and, optionally, the creator's writable preload directory.
#[derive(Debug, Clone)]
pub struct LiveMedia {
    base: PathBuf,
    extras: Option<PathBuf>,
}

fn invalid(message: &str) -> StoreError {
    StoreError::new(ActionCode::DigestMismatch, message)
}

pub(crate) fn regular(path: &Path) -> Result<Option<u64>, StoreError> {
    match fs::symlink_metadata(path) {
        Ok(meta) if meta.is_file() => Ok(Some(meta.len())),
        Ok(_) => Err(invalid("a live blob must be a regular file")),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(invalid("cannot inspect the live blob")),
    }
}

impl LiveMedia {
    /// The launcher opts in with an absolute image root. Extras alone never enable it.
    pub fn new(root: &Path, extras: Option<PathBuf>) -> Result<Self, StoreError> {
        let base = root.join("blobs");
        if !base.is_absolute() || extras.as_ref().is_some_and(|path| !path.is_absolute()) {
            return Err(invalid("live content directories must be absolute"));
        }
        Ok(Self { base, extras })
    }

    /// A candidate for adoption. Size alone is never permission to use these bytes.
    pub(crate) fn find(&self, pin: &ArtifactPin) -> Result<Option<PathBuf>, StoreError> {
        let digest = digest_of(pin)?;
        for root in std::iter::once(&self.base).chain(&self.extras) {
            let path = root.join(digest.as_str());
            if let Some(size) = regular(&path)? {
                if size != pin.bytes {
                    return Err(StoreError::new(
                        ActionCode::SizeMismatch,
                        "wrong live blob size",
                    ));
                }
                return Ok(Some(path));
            }
        }
        Ok(None)
    }

    /// Whether a candidate of the expected length is present. No hashing or launch here.
    pub fn present(&self, pin: &ArtifactPin) -> Result<bool, StoreError> {
        Ok(self.find(pin)?.is_some())
    }

    /// Read immutable weights in place. Writable extras always get a verified private
    /// snapshot, so replacing a preload cannot change what the sidecar subsequently opens.
    pub fn weights(&self, pin: &ArtifactPin, snapshot: &Path) -> Result<PathBuf, StoreError> {
        let path = self
            .find(pin)?
            .ok_or_else(|| invalid("missing live weights"))?;
        if path.parent() == Some(&self.base) {
            check_file(&path, pin.bytes, &digest_of(pin)?, &AtomicBool::new(false))?;
            Ok(path)
        } else {
            Self::copy(pin, &path, snapshot)?;
            Ok(snapshot.to_path_buf())
        }
    }

    /// Snapshot an engine archive into a private, previously unused name. Only a
    /// successful return permits unpacking. The scratch owner removes failed copies.
    pub fn archive(&self, pin: &ArtifactPin, snapshot: &Path) -> Result<(), StoreError> {
        let path = self
            .find(pin)?
            .ok_or_else(|| invalid("missing live engine"))?;
        Self::copy(pin, &path, snapshot)
    }

    fn copy(pin: &ArtifactPin, source: &Path, snapshot: &Path) -> Result<(), StoreError> {
        copy_hashed_as(
            source,
            snapshot,
            &digest_of(pin)?,
            &AtomicBool::new(false),
            "a live blob",
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const DIGEST: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn pin() -> ArtifactPin {
        serde_json::from_value(json!({
            "id": "test.model", "kind": "model-file", "urls": ["https://example.org/a"],
            "bytes": 3, "sha256": DIGEST, "licence": "MIT", "supply_chain": "hashed-archive"
        }))
        .unwrap()
    }

    #[test]
    fn only_immutable_weights_are_used_in_place() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().join("base");
        fs::create_dir(&base).unwrap();
        let media = LiveMedia {
            base: base.clone(),
            extras: Some(dir.path().to_path_buf()),
        };
        let path = base.join(DIGEST);
        let copy = dir.path().join("snapshot");
        assert!(!media.present(&pin()).unwrap());
        fs::write(dir.path().join(DIGEST), b"abc").unwrap();
        assert_eq!(media.weights(&pin(), &copy).unwrap(), copy);
        assert!(media.archive(&pin(), &copy).is_err(), "never overwrite");
        fs::write(&path, b"abc").unwrap();
        assert_eq!(media.weights(&pin(), &copy).unwrap(), path);
        fs::write(&path, b"abd").unwrap();
        assert_eq!(
            media.weights(&pin(), &copy).unwrap_err().code,
            ActionCode::DigestMismatch
        );
        assert!(media.archive(&pin(), &dir.path().join("bad")).is_err());
        fs::write(&path, b"ab").unwrap();
        assert_eq!(
            media.present(&pin()).unwrap_err().code,
            ActionCode::SizeMismatch
        );
    }

    #[cfg(unix)]
    #[test]
    fn refuse_links_before_reading_them() {
        let dir = tempfile::tempdir().unwrap();
        let media = LiveMedia {
            base: dir.path().to_path_buf(),
            extras: None,
        };
        fs::write(dir.path().join("a"), b"abc").unwrap();
        std::os::unix::fs::symlink("a", dir.path().join(DIGEST)).unwrap();
        assert!(media.present(&pin()).is_err());
    }
}
