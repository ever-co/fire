// SPDX-License-Identifier: Apache-2.0
//! The swap (spec F17, D-F17-40): the programs a method lists, replaced in the install's own
//! folder, the previous ones kept in `update/previous/<version>/`, and a failure part-way put
//! back as it was.
//!
//! Every change goes through [`Files`], so the Windows rule — a running program may be renamed,
//! never deleted or overwritten — is tested on every system with [`FakeFiles`].

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use crate::error::{Reason, Result, UpdateError};
use crate::install::Family;

/// The file operations a swap makes.
pub trait Files {
    /// Reads a file.
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>>;
    /// Writes a new file, flushed, executable.
    fn write_new(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()>;
    /// Renames, replacing what is at `to` where the system allows it.
    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()>;
    /// Removes a file.
    fn remove(&self, path: &Path) -> std::io::Result<()>;
    /// Whether a file is there.
    fn exists(&self, path: &Path) -> bool;
}

/// The real file system.
#[derive(Debug, Clone, Copy, Default)]
pub struct RealFiles;

impl Files for RealFiles {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        std::fs::read(path)
    }

    fn write_new(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        use std::io::Write as _;
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut file = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .open(path)?;
        file.write_all(bytes)?;
        file.sync_all()?;
        drop(file);
        make_executable(path)
    }

    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::rename(from, to)
    }

    fn remove(&self, path: &Path) -> std::io::Result<()> {
        std::fs::remove_file(path)
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }
}

/// Sets a program's mode to `rwxr-xr-x` on Linux and macOS; nothing elsewhere.
pub fn make_executable(path: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

/// One program the swap replaces.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Replacement {
    /// Its name in the install's folder, `fire` or `fire.exe`.
    pub name: String,
    /// The new bytes, as staged and checked.
    pub staged: PathBuf,
}

/// What a swap is asked.
#[derive(Debug, Clone)]
pub struct SwapRequest<'a> {
    /// The install's folder.
    pub folder: &'a Path,
    /// The programs replaced.
    pub replacements: &'a [Replacement],
    /// Where the previous programs are kept: `update/previous/<running version>/`.
    pub previous: &'a Path,
    /// The release's sequence, in the new files' names.
    pub sequence: u64,
    /// The running version, in the aside files' names on Windows.
    pub running_version: &'a str,
    /// The rule of which system.
    pub family: Family,
}

/// What was done, in order, so it can be undone.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Done {
    /// A `.new` file was written and is still there.
    Wrote(PathBuf),
    /// Windows: the old program was renamed aside.
    Aside { target: PathBuf, aside: PathBuf },
    /// The new program was renamed into place; `previous` holds the old bytes when there were
    /// some.
    Placed {
        target: PathBuf,
        previous: Option<PathBuf>,
    },
}

/// Swaps the programs (D-F17-40). The previous ones are copied first; then, per file, the new
/// bytes go into `.<name>.<sequence>.new` and are renamed over the old name (Linux, macOS) or the
/// old file is renamed aside to `.<name>.<old version>.old` first (Windows). A failure part-way
/// puts back what was done and is `SWAP_FAILED`; the folder is then as it was.
pub fn swap(files: &dyn Files, request: &SwapRequest<'_>) -> Result<()> {
    for replacement in request.replacements {
        let current = request.folder.join(&replacement.name);
        if files.exists(&current) {
            let bytes = files.read(&current).map_err(|e| failed(&current, &e))?;
            let kept = request.previous.join(&replacement.name);
            files
                .write_new(&kept, &bytes)
                .map_err(|e| failed(&kept, &e))?;
        }
    }
    let mut done = Vec::new();
    match replace_all(files, request, &mut done) {
        Ok(()) => Ok(()),
        Err(error) => {
            undo(files, request, &done);
            Err(error)
        }
    }
}

fn replace_all(files: &dyn Files, request: &SwapRequest<'_>, done: &mut Vec<Done>) -> Result<()> {
    for replacement in request.replacements {
        let target = request.folder.join(&replacement.name);
        let new = request
            .folder
            .join(format!(".{}.{}.new", replacement.name, request.sequence));
        let bytes = files
            .read(&replacement.staged)
            .map_err(|e| failed(&replacement.staged, &e))?;
        files
            .write_new(&new, &bytes)
            .map_err(|e| failed(&new, &e))?;
        done.push(Done::Wrote(new.clone()));
        let existed = files.exists(&target);
        if request.family == Family::Windows && existed {
            let aside = aside_name(request.folder, &replacement.name, request.running_version);
            files
                .rename(&target, &aside)
                .map_err(|e| failed(&target, &e))?;
            done.push(Done::Aside {
                target: target.clone(),
                aside,
            });
        }
        files.rename(&new, &target).map_err(|e| failed(&new, &e))?;
        done.retain(|step| step != &Done::Wrote(new.clone()));
        done.push(Done::Placed {
            target,
            previous: existed.then(|| request.previous.join(&replacement.name)),
        });
    }
    Ok(())
}

/// The name a Windows program is renamed aside to: `.<name>.<old version>.old`.
pub fn aside_name(folder: &Path, name: &str, old_version: &str) -> PathBuf {
    folder.join(format!(".{name}.{old_version}.old"))
}

/// Puts back what was done, newest first. Each step is tried; a step that fails leaves the
/// previous copy in `update/previous/` to restore from.
fn undo(files: &dyn Files, request: &SwapRequest<'_>, done: &[Done]) {
    for step in done.iter().rev() {
        match step {
            Done::Wrote(path) => {
                let _ = files.remove(path);
            }
            Done::Aside { target, aside } => {
                let _ = files.rename(aside, target);
            }
            Done::Placed { target, previous } => {
                if request.family == Family::Windows {
                    // The new program is not running: it goes, and the aside step puts the old
                    // one back.
                    let _ = files.remove(target);
                } else if let Some(previous) = previous {
                    if let Ok(bytes) = files.read(previous) {
                        let restore = target.with_file_name(format!(
                            ".{}.restore",
                            target
                                .file_name()
                                .map(|n| n.to_string_lossy())
                                .unwrap_or_default()
                        ));
                        if files.write_new(&restore, &bytes).is_ok() {
                            let _ = files.rename(&restore, target);
                        }
                    }
                } else {
                    let _ = files.remove(target);
                }
            }
        }
    }
}

/// Puts the previous release's programs back after a probation failed (D-F17-41): the same
/// swap, from `update/previous/<version>/` into the install's folder.
pub fn restore(files: &dyn Files, request: &SwapRequest<'_>) -> Result<()> {
    swap(files, request)
}

fn failed(path: &Path, error: &std::io::Error) -> UpdateError {
    UpdateError::refused(
        Reason::SwapFailed,
        format!(
            "{} could not be changed ({error}); what was replaced was put back",
            path.display()
        ),
    )
}

/// A file system in memory that keeps the Windows rule for files marked running: they may be
/// renamed, never removed or written over. Its failures are scripted.
#[derive(Debug, Clone, Default)]
pub struct FakeFiles {
    state: Arc<Mutex<FakeState>>,
}

#[derive(Debug, Default)]
struct FakeState {
    files: BTreeMap<PathBuf, Vec<u8>>,
    running: Vec<PathBuf>,
    fail_on: Option<PathBuf>,
}

impl FakeFiles {
    /// An empty file system.
    pub fn new() -> Self {
        Self::default()
    }

    /// Puts a file.
    pub fn put(&self, path: &Path, bytes: &[u8]) {
        self.lock().files.insert(path.to_path_buf(), bytes.to_vec());
    }

    /// Marks a file as a running program.
    pub fn running(&self, path: &Path) {
        self.lock().running.push(path.to_path_buf());
    }

    /// Any operation on `path` fails.
    pub fn fail_on(&self, path: &Path) {
        self.lock().fail_on = Some(path.to_path_buf());
    }

    /// The file at `path`.
    pub fn get(&self, path: &Path) -> Option<Vec<u8>> {
        self.lock().files.get(path).cloned()
    }

    /// Every path, in order.
    pub fn paths(&self) -> Vec<PathBuf> {
        self.lock().files.keys().cloned().collect()
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn denied(path: &Path) -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        format!("{} is denied", path.display()),
    )
}

impl Files for FakeFiles {
    fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        self.get(path)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "not there"))
    }

    fn write_new(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        let mut state = self.lock();
        if state.fail_on.as_deref() == Some(path) || state.running.iter().any(|p| p == path) {
            return Err(denied(path));
        }
        state.files.insert(path.to_path_buf(), bytes.to_vec());
        Ok(())
    }

    fn rename(&self, from: &Path, to: &Path) -> std::io::Result<()> {
        let mut state = self.lock();
        if state.fail_on.as_deref() == Some(from) || state.fail_on.as_deref() == Some(to) {
            return Err(denied(from));
        }
        // A running program cannot be written over; it can itself be renamed.
        if state.running.iter().any(|p| p == to) {
            return Err(denied(to));
        }
        let bytes = state
            .files
            .remove(from)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, "not there"))?;
        state.files.insert(to.to_path_buf(), bytes);
        for running in &mut state.running {
            if running == from {
                *running = to.to_path_buf();
            }
        }
        Ok(())
    }

    fn remove(&self, path: &Path) -> std::io::Result<()> {
        let mut state = self.lock();
        if state.running.iter().any(|p| p == path) {
            return Err(denied(path));
        }
        state.files.remove(path);
        Ok(())
    }

    fn exists(&self, path: &Path) -> bool {
        self.lock().files.contains_key(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request<'a>(
        folder: &'a Path,
        replacements: &'a [Replacement],
        previous: &'a Path,
        family: Family,
    ) -> SwapRequest<'a> {
        SwapRequest {
            folder,
            replacements,
            previous,
            sequence: 12,
            running_version: "0.7.0-edge.10",
            family,
        }
    }

    fn setup(names: &[&str]) -> (FakeFiles, Vec<Replacement>) {
        let files = FakeFiles::new();
        let mut replacements = Vec::new();
        for name in names {
            files.put(
                &Path::new("/inst").join(name),
                format!("old {name}").as_bytes(),
            );
            let staged = Path::new("/staged").join(name);
            files.put(&staged, format!("new {name}").as_bytes());
            replacements.push(Replacement {
                name: (*name).to_owned(),
                staged,
            });
        }
        (files, replacements)
    }

    #[test]
    fn the_swap_replaces_exactly_the_listed_programs_and_keeps_the_previous_ones() {
        for family in [Family::Unix, Family::Windows] {
            let (files, replacements) = setup(&["fire", "fire-helper"]);
            files.put(Path::new("/inst/notes.txt"), b"mine");
            let previous = Path::new("/state/update/previous/0.7.0-edge.10");
            swap(
                &files,
                &request(Path::new("/inst"), &replacements, previous, family),
            )
            .unwrap();
            assert_eq!(files.get(Path::new("/inst/fire")).unwrap(), b"new fire");
            assert_eq!(
                files.get(Path::new("/inst/fire-helper")).unwrap(),
                b"new fire-helper"
            );
            assert_eq!(files.get(Path::new("/inst/notes.txt")).unwrap(), b"mine");
            assert_eq!(files.get(&previous.join("fire")).unwrap(), b"old fire");
            assert_eq!(
                files.get(&previous.join("fire-helper")).unwrap(),
                b"old fire-helper"
            );
            // No `.new` file is left.
            assert!(
                !files
                    .paths()
                    .iter()
                    .any(|p| p.to_string_lossy().ends_with(".new")),
                "{:?}",
                files.paths()
            );
        }
    }

    #[test]
    fn on_windows_the_running_program_is_renamed_aside_never_written_over() {
        let (files, replacements) = setup(&["fire.exe"]);
        files.running(Path::new("/inst/fire.exe"));
        let previous = Path::new("/p");
        // The rule of Linux and macOS — rename over the running file — is refused here.
        assert_eq!(
            swap(
                &files,
                &request(Path::new("/inst"), &replacements, previous, Family::Unix),
            )
            .unwrap_err()
            .reason(),
            Some(Reason::SwapFailed)
        );
        assert_eq!(
            files.get(Path::new("/inst/fire.exe")).unwrap(),
            b"old fire.exe"
        );
        // Windows': the old one aside, the new one in place.
        swap(
            &files,
            &request(Path::new("/inst"), &replacements, previous, Family::Windows),
        )
        .unwrap();
        assert_eq!(
            files.get(Path::new("/inst/fire.exe")).unwrap(),
            b"new fire.exe"
        );
        let aside = aside_name(Path::new("/inst"), "fire.exe", "0.7.0-edge.10");
        assert_eq!(files.get(&aside).unwrap(), b"old fire.exe");
    }

    #[test]
    fn a_failure_part_way_leaves_the_folder_as_it_was() {
        for family in [Family::Unix, Family::Windows] {
            let (files, replacements) = setup(&["fire", "fire-launch"]);
            files.fail_on(&Path::new("/inst").join(".fire-launch.12.new"));
            let before: Vec<(PathBuf, Vec<u8>)> = ["fire", "fire-launch"]
                .iter()
                .map(|n| {
                    let p = Path::new("/inst").join(n);
                    let bytes = files.get(&p).unwrap();
                    (p, bytes)
                })
                .collect();
            let error = swap(
                &files,
                &request(Path::new("/inst"), &replacements, Path::new("/p"), family),
            )
            .unwrap_err();
            assert_eq!(error.reason(), Some(Reason::SwapFailed));
            for (path, bytes) in before {
                assert_eq!(
                    files.get(&path).unwrap(),
                    bytes,
                    "{family:?} {}",
                    path.display()
                );
            }
            let inst: Vec<_> = files
                .paths()
                .into_iter()
                .filter(|p| p.starts_with("/inst"))
                .collect();
            assert_eq!(inst.len(), 2, "{family:?}: {inst:?}");
        }
    }
}
