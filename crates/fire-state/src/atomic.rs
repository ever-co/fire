// SPDX-License-Identifier: Apache-2.0
//! Atomic replacement of a file (spec F01, D-F01-14).
//!
//! The bytes go to a new temporary file in the same folder, are flushed to the disk, and the
//! temporary file is renamed over the target. A reader sees the old file or the new one, never a
//! mixture.

use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::{Result, StateError};

/// How a file is created.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AtomicOptions {
    /// Create the file readable and writable by its owner only (mode `0600` on Linux and macOS).
    ///
    /// On Windows this changes nothing yet: the file gets the access list of its folder (spec
    /// F01, §4).
    pub owner_only: bool,
}

/// Suffix of the temporary files this module creates.
const TEMP_SUFFIX: &str = ".tmp";

static COUNTER: AtomicU64 = AtomicU64::new(0);

/// Replaces `path` with `bytes` atomically.
pub fn write_atomic(path: &Path, bytes: &[u8], options: AtomicOptions) -> Result<()> {
    let temp = write_temp(path, bytes, options)?;
    commit(&temp, path)
}

/// Writes `bytes` to a new temporary file beside `path` and flushes it to the disk.
pub(crate) fn write_temp(path: &Path, bytes: &[u8], options: AtomicOptions) -> Result<PathBuf> {
    let temp = temp_path(path)?;
    let written = create_new(&temp, options).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_all()
    });
    if let Err(source) = written {
        let _ = fs::remove_file(&temp);
        return Err(StateError::io("write", &temp, source));
    }
    Ok(temp)
}

/// Renames a flushed temporary file over its target and makes the rename durable.
pub(crate) fn commit(temp: &Path, path: &Path) -> Result<()> {
    if let Err(source) = rename_replacing(temp, path) {
        let _ = fs::remove_file(temp);
        return Err(StateError::io("replace", path, source));
    }
    if let Some(folder) = path.parent() {
        sync_folder(folder).map_err(|source| StateError::io("flush", folder, source))?;
    }
    Ok(())
}

/// Removes temporary files that a crashed writer left in `folder`. Returns how many.
///
/// Only call while holding the single-writer lock: a live writer's file looks the same.
pub(crate) fn sweep_temps(folder: &Path) -> usize {
    let Ok(entries) = fs::read_dir(folder) else {
        return 0;
    };
    entries
        .filter_map(std::result::Result::ok)
        .filter(|entry| {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            name.starts_with('.') && name.ends_with(TEMP_SUFFIX)
        })
        .filter(|entry| fs::remove_file(entry.path()).is_ok())
        .count()
}

/// `.<target>.<pid>.<n>.tmp`, in the target's folder so the rename never crosses volumes.
fn temp_path(path: &Path) -> Result<PathBuf> {
    let name = path
        .file_name()
        .ok_or_else(|| StateError::InvalidPath {
            path: path.to_string_lossy().into_owned(),
            reason: "the path has no file name",
        })?
        .to_string_lossy();
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let temp = format!(".{name}.{}.{n}{TEMP_SUFFIX}", std::process::id());
    Ok(path.with_file_name(temp))
}

fn create_new(path: &Path, options: AtomicOptions) -> io::Result<File> {
    let mut open = OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    if options.owner_only {
        use std::os::unix::fs::OpenOptionsExt;
        open.mode(0o600);
    }
    #[cfg(not(unix))]
    let _ = options;
    open.open(path)
}

/// Renames `from` over `to`, replacing it.
///
/// On Windows the rename fails while another process holds the target open without sharing it;
/// such holders (a reader, security software) let go quickly, so the rename is retried for up to
/// one second.
fn rename_replacing(from: &Path, to: &Path) -> io::Result<()> {
    const ATTEMPTS: u32 = if cfg!(windows) { 50 } else { 1 };
    let mut attempt = 1;
    loop {
        match fs::rename(from, to) {
            Ok(()) => return Ok(()),
            Err(error) if attempt < ATTEMPTS && is_sharing_conflict(&error) => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(error) => return Err(error),
        }
    }
}

fn is_sharing_conflict(error: &io::Error) -> bool {
    // Access denied (5), sharing violation (32), lock violation (33).
    error.kind() == io::ErrorKind::PermissionDenied
        || matches!(error.raw_os_error(), Some(5 | 32 | 33))
}

/// Removes `folder` and everything in it. A folder that is not there is removed already.
///
/// On Windows the removal fails while another process holds the folder, or a file in it, open
/// without sharing it — security software looking at a file just written does — and the standard
/// library gives up after a few dozen yields, which a crowded machine runs through at once. Such
/// holders let go quickly, so the removal is retried for up to one second, as a rename is; what
/// a failed attempt already removed stays removed.
pub fn remove_folder(folder: &Path) -> io::Result<()> {
    const ATTEMPTS: u32 = if cfg!(windows) { 50 } else { 1 };
    // The folder is not empty (145): a file in it was removed while a holder still had it open.
    let held = |error: &io::Error| is_sharing_conflict(error) || error.raw_os_error() == Some(145);
    let mut attempt = 1;
    loop {
        match fs::remove_dir_all(folder) {
            Ok(()) => return Ok(()),
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) if attempt < ATTEMPTS && held(&error) => {
                attempt += 1;
                std::thread::sleep(std::time::Duration::from_millis(20));
            }
            Err(error) => return Err(error),
        }
    }
}

/// Flushes a folder so a rename inside it survives a power loss. Windows offers no such call
/// through the standard interfaces; the rename is covered by the file system's own journal.
#[cfg(unix)]
pub(crate) fn sync_folder(folder: &Path) -> io::Result<()> {
    match File::open(folder).and_then(|handle| handle.sync_all()) {
        // Some file systems do not support flushing a folder; that is not a failed write.
        Err(error)
            if matches!(
                error.kind(),
                io::ErrorKind::InvalidInput | io::ErrorKind::Unsupported
            ) =>
        {
            Ok(())
        }
        other => other,
    }
}

#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
pub(crate) fn sync_folder(_folder: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temps_in(folder: &Path) -> usize {
        fs::read_dir(folder)
            .unwrap()
            .filter(|entry| {
                entry
                    .as_ref()
                    .unwrap()
                    .file_name()
                    .to_string_lossy()
                    .ends_with(TEMP_SUFFIX)
            })
            .count()
    }

    #[test]
    fn creates_and_replaces_without_leaving_a_temporary_file() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("config.json");

        write_atomic(&target, b"first", AtomicOptions::default()).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"first");

        write_atomic(&target, b"second, longer", AtomicOptions::default()).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"second, longer");
        assert_eq!(temps_in(folder.path()), 0);
    }

    #[test]
    fn a_write_that_never_commits_leaves_the_old_content() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("run.json");
        write_atomic(&target, b"old", AtomicOptions::default()).unwrap();

        // The process "dies" after the temporary file is flushed and before the rename.
        let temp = write_temp(&target, b"new", AtomicOptions::default()).unwrap();
        assert!(temp.exists());
        assert_eq!(fs::read(&target).unwrap(), b"old");

        // The next lock holder sweeps the leftover.
        assert_eq!(sweep_temps(folder.path()), 1);
        assert_eq!(temps_in(folder.path()), 0);
        assert_eq!(fs::read(&target).unwrap(), b"old");
    }

    #[test]
    fn the_sweep_leaves_ordinary_files_alone() {
        let folder = tempfile::tempdir().unwrap();
        fs::write(folder.path().join("fire.json"), b"{}").unwrap();
        fs::write(folder.path().join("notes.tmp"), b"not ours").unwrap();
        assert_eq!(sweep_temps(folder.path()), 0);
        assert!(folder.path().join("notes.tmp").exists());
    }

    #[test]
    fn a_missing_folder_is_an_error_not_a_panic() {
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("missing").join("x.json");
        assert!(matches!(
            write_atomic(&target, b"x", AtomicOptions::default()),
            Err(StateError::Io { .. })
        ));
    }

    #[test]
    fn a_folder_is_removed_whole_and_one_not_there_is_removed_already() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("job");
        fs::create_dir_all(folder.join("inner")).unwrap();
        fs::write(folder.join("job.json"), b"{}").unwrap();
        fs::write(folder.join("inner").join("output"), b"bytes").unwrap();
        remove_folder(&folder).unwrap();
        assert!(!folder.exists());
        remove_folder(&folder).unwrap();
    }

    /// A holder that lets go while the removal is tried is waited for; one that never does is
    /// an error once the attempts are spent, and the folder is then still there to remove.
    #[cfg(windows)]
    #[test]
    fn a_folder_held_open_for_a_moment_is_removed_once_it_is_let_go() {
        use std::os::windows::fs::OpenOptionsExt;
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("job");
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("job.json");
        fs::write(&file, b"{}").unwrap();
        // Opened sharing nothing, as a scanner may open a file just written.
        let open_unshared = || {
            OpenOptions::new()
                .read(true)
                .share_mode(0)
                .open(&file)
                .unwrap()
        };

        // Never let go: the standard library's removal gives up, and so does this one.
        let held = open_unshared();
        assert!(fs::remove_dir_all(&folder).is_err());
        assert!(remove_folder(&folder).is_err());
        assert!(file.exists());
        drop(held);

        // Let go while the removal is being tried: the folder goes.
        let held = open_unshared();
        let (started, removing) = std::sync::mpsc::channel();
        let remover = {
            let folder = folder.clone();
            std::thread::spawn(move || {
                started.send(()).unwrap();
                remove_folder(&folder)
            })
        };
        removing.recv().unwrap();
        drop(held);
        remover.join().unwrap().unwrap();
        assert!(!folder.exists());
    }

    #[cfg(unix)]
    #[test]
    fn owner_only_files_are_mode_0600_from_creation() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let target = folder.path().join("admin.token");
        write_atomic(&target, b"secret", AtomicOptions { owner_only: true }).unwrap();
        let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
    }
}
