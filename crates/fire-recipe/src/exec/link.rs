// SPDX-License-Identifier: Apache-2.0
//! A link inside Fire's roots to a model's stored file (spec F04, D-F04-85, D-F04-130).
//!
//! On Linux and macOS a symbolic link to the stored file's absolute path. On Windows a hard
//! link, which needs no privilege, and only within one volume: a symbolic link there needs a
//! privilege or a developer setting, which Fire neither asks for nor changes. Whether a file on
//! Windows is the stored file under a second name is told from three figures every name of one
//! file shares — its length, its creation time and its last write — read through the standard
//! library, so the executor keeps no system call of its own.

use std::path::{Component, Path};

/// What the result line calls the link this system makes.
pub const KIND: &str = if cfg!(windows) { "hard" } else { "symbolic" };

/// What is at the place a link goes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Standing {
    /// Nothing.
    Absent,
    /// The link, naming the same file: in place.
    Same,
    /// Something else.
    Other,
}

/// Whether two absolute paths are on one volume, as far as their written form says: the same
/// drive or share on Windows. Elsewhere a symbolic link crosses any file system, so always.
pub fn one_volume(source: &Path, target: &Path) -> bool {
    if !cfg!(windows) {
        return true;
    }
    same_prefix(source, target)
}

/// Whether two paths begin with the same drive or share, letter case aside.
pub fn same_prefix(source: &Path, target: &Path) -> bool {
    let prefix = |path: &Path| match path.components().next() {
        Some(Component::Prefix(prefix)) => {
            Some(prefix.as_os_str().to_string_lossy().to_ascii_lowercase())
        }
        _ => None,
    };
    prefix(source) == prefix(target)
}

/// The three figures every name of one file shares.
fn identity(path: &Path) -> Option<(u64, std::time::SystemTime, std::time::SystemTime)> {
    let metadata = std::fs::metadata(path).ok()?;
    Some((
        metadata.len(),
        metadata.created().ok()?,
        metadata.modified().ok()?,
    ))
}

/// What is at `target` now, as against a link to `source`.
pub fn standing(source: &Path, target: &Path) -> Standing {
    let Ok(metadata) = std::fs::symlink_metadata(target) else {
        return Standing::Absent;
    };
    let same = if cfg!(windows) {
        metadata.is_file() && identity(target).is_some() && identity(target) == identity(source)
    } else {
        metadata.file_type().is_symlink()
            && std::fs::read_link(target).is_ok_and(|named| named == source)
    };
    if same {
        Standing::Same
    } else {
        Standing::Other
    }
}

/// Makes the link, and the folder above it when it is missing.
pub fn make(source: &Path, target: &Path) -> std::io::Result<()> {
    if let Some(folder) = target.parent() {
        std::fs::create_dir_all(folder)?;
    }
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(source, target)
    }
    #[cfg(not(unix))]
    {
        std::fs::hard_link(source, target)
    }
}

/// Whether the undo may remove what is at `path` (D-F04-130): `Ok(false)` when nothing is
/// there; `Ok(true)` for a symbolic link (Linux, macOS), or on Windows a file with the three
/// figures of the stored file `stored`; `Err` for anything else — which is left, and never
/// followed.
pub fn removable(path: &Path, stored: Option<&Path>) -> Result<bool, String> {
    let metadata = match std::fs::symlink_metadata(path) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(error) => return Err(error.kind().to_string()),
    };
    if cfg!(windows) {
        let Some(stored) = stored.filter(|stored| stored.is_file()) else {
            return Err(
                "the model's stored file is gone, so the file at the link is its bytes' only name"
                    .to_owned(),
            );
        };
        if metadata.is_file() && identity(path).is_some() && identity(path) == identity(stored) {
            Ok(true)
        } else {
            Err("what is at the link's place is not the model's stored file".to_owned())
        }
    } else if metadata.file_type().is_symlink() {
        Ok(true)
    } else {
        Err("what is at the link's place is not a link".to_owned())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_drives_are_two_volumes_and_one_drive_is_one() {
        if cfg!(windows) {
            assert!(same_prefix(Path::new(r"C:\a\b"), Path::new(r"c:\x")));
            assert!(!same_prefix(Path::new(r"C:\a\b"), Path::new(r"D:\a\b")));
            assert!(!same_prefix(
                Path::new(r"C:\a"),
                Path::new(r"\\server\share\a")
            ));
            assert!(!one_volume(
                Path::new(r"C:\store\m"),
                Path::new(r"E:\models\m")
            ));
        } else {
            // No prefixes: one volume as far as the paths say, and a symbolic link crosses any.
            assert!(same_prefix(Path::new("/a/b"), Path::new("/c")));
            assert!(one_volume(Path::new("/a"), Path::new("/mnt/other/b")));
        }
    }

    #[test]
    fn a_link_is_made_found_in_place_and_removed_without_its_file() {
        let folder = tempfile::tempdir().unwrap();
        let source = folder.path().join("store").join("model.bin");
        std::fs::create_dir_all(source.parent().unwrap()).unwrap();
        std::fs::write(&source, b"the model's bytes").unwrap();
        let target = folder
            .path()
            .join("models")
            .join("linked")
            .join("model.bin");

        assert_eq!(standing(&source, &target), Standing::Absent);
        assert_eq!(removable(&target, Some(&source)), Ok(false));
        make(&source, &target).unwrap();
        assert_eq!(standing(&source, &target), Standing::Same);
        assert_eq!(std::fs::read(&target).unwrap(), b"the model's bytes");
        assert_eq!(removable(&target, Some(&source)), Ok(true));
        std::fs::remove_file(&target).unwrap();
        assert_eq!(std::fs::read(&source).unwrap(), b"the model's bytes");

        // A file of its own at the place is something else, and the undo leaves it.
        std::fs::write(&target, b"somebody's file").unwrap();
        assert_eq!(standing(&source, &target), Standing::Other);
        assert!(removable(&target, Some(&source)).is_err());
        assert_eq!(std::fs::read(&target).unwrap(), b"somebody's file");
    }
}
