// SPDX-License-Identifier: Apache-2.0
//! Staging (spec F17, D-F17-39): the files a method needs, downloaded into
//! `update/staged/<sequence>/` and checked as they arrive — no more bytes than listed, then the
//! digest (D-F17-37, row 9).

use std::path::PathBuf;

use fire_state::{RelPath, StateDir, StateLock};
use fire_types::ReleaseArtifact;

use crate::error::{Reason, Result, UpdateError};
use crate::release::sha256_hex;
use crate::source::ReleaseSource;

/// The folder a sequence is staged in.
pub fn staged_dir(dir: &StateDir, sequence: u64) -> Result<PathBuf> {
    Ok(dir.path(&RelPath::new(&format!(
        "{}/{sequence}",
        crate::records::STAGED
    ))?))
}

/// Fetches each of `files` of the release `tag` into the staged folder of `sequence`, each held
/// to its size and digest. A file that fails is removed; the folder is left for the caller to
/// remove with the attempt.
pub fn stage(
    source: &dyn ReleaseSource,
    dir: &StateDir,
    lock: &StateLock,
    tag: &str,
    sequence: u64,
    files: &[ReleaseArtifact],
) -> Result<PathBuf> {
    let rel = RelPath::new(&format!("{}/{sequence}", crate::records::STAGED))?;
    let folder = dir.ensure_dir(lock, &rel)?;
    for file in files {
        let bytes = source.fetch(tag, &file.file, file.bytes)?;
        if bytes.len() as u64 != file.bytes {
            return Err(UpdateError::refused(
                Reason::SizeMismatch,
                format!(
                    "{} is {} bytes; the release lists {}",
                    file.file,
                    bytes.len(),
                    file.bytes
                ),
            ));
        }
        if sha256_hex(&bytes) != file.sha256 {
            return Err(UpdateError::refused(
                Reason::DigestMismatch,
                format!(
                    "{} is not the file the release lists: its digest differs",
                    file.file
                ),
            ));
        }
        let path = folder.join(&file.file);
        std::fs::write(&path, &bytes)
            .map_err(|error| fire_state::StateError::io("write", &path, error))?;
        crate::swap::make_executable(&path)
            .map_err(|error| fire_state::StateError::io("set the mode of", &path, error))?;
    }
    Ok(folder)
}

/// Removes the staged folder of `sequence`, when there is one.
pub fn clear(dir: &StateDir, sequence: u64) -> Result<()> {
    let folder = staged_dir(dir, sequence)?;
    fire_state::atomic::remove_folder(&folder)
        .map_err(|error| fire_state::StateError::io("remove", &folder, error))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::FolderSource;
    use fire_types::ArtifactKind;

    fn artifact(name: &str, bytes: &[u8]) -> ReleaseArtifact {
        ReleaseArtifact {
            kind: ArtifactKind::Cli,
            target: "x86_64-unknown-linux-gnu".to_owned(),
            os: "linux".to_owned(),
            arch: "x86_64".to_owned(),
            file: name.to_owned(),
            bytes: bytes.len() as u64,
            sha256: sha256_hex(bytes),
        }
    }

    #[test]
    fn a_file_is_staged_only_when_its_size_and_digest_are_the_listed_ones() {
        let release = tempfile::tempdir().unwrap();
        std::fs::write(release.path().join("fire-x"), b"good").unwrap();
        let state = tempfile::tempdir().unwrap();
        let dir = StateDir::new(state.path());
        let lock = StateLock::acquire(state.path(), "test", "0").unwrap();
        let source = FolderSource::new(release.path());

        let folder = stage(
            &source,
            &dir,
            &lock,
            "t",
            12,
            &[artifact("fire-x", b"good")],
        )
        .unwrap();
        assert_eq!(std::fs::read(folder.join("fire-x")).unwrap(), b"good");

        // Listed smaller than it is: refused before it is read whole.
        let short = artifact("fire-x", b"goo");
        assert_eq!(
            stage(&source, &dir, &lock, "t", 13, &[short])
                .unwrap_err()
                .reason(),
            Some(Reason::SizeMismatch)
        );
        // The same size, another digest.
        let other = artifact("fire-x", b"bad!");
        assert_eq!(
            stage(&source, &dir, &lock, "t", 14, &[other])
                .unwrap_err()
                .reason(),
            Some(Reason::DigestMismatch)
        );
        clear(&dir, 12).unwrap();
        assert!(!staged_dir(&dir, 12).unwrap().exists());
    }
}
