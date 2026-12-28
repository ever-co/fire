// SPDX-License-Identifier: Apache-2.0
//! A way through the file system, opened once and held (spec F04, D-F04-169).
//!
//! The helper never checks a path and then uses the path again: between the two, a program
//! running as the person could put a link or a junction where a checked folder was. Instead it
//! opens every folder on the way, from the volume's root down, without following a link, keeps
//! each one open, and reads or names only what it opened.
//!
//! - **Windows.** Each part is opened by its full path with `FILE_FLAG_OPEN_REPARSE_POINT`, so a
//!   link or a junction is opened as itself and refused, and the final path the system gives each
//!   part must be its parent's joined with its name: a part reached through anything that resolves
//!   elsewhere — or named by a short name — is refused. A way the helper only reads through
//!   ([`Hold::Read`]) shares every part for deletion too, because what is read is read from the
//!   handles: a folder renamed afterwards changes nothing read, and the machine's other programs
//!   are not kept from their own folders. A way to a path the helper will *name* after the check —
//!   a firewall rule's program ([`Hold::Named`]) — holds the folder it was opened at and every
//!   part below it without delete sharing, so that nobody can rename, move or delete any of them
//!   until the helper lets go. The folders above that one are the person's and the system's: they
//!   are opened as themselves and their final paths checked, but held against nobody, because any
//!   indexer or sync client of the machine may have one of them open for deletion, and refusing
//!   then would refuse for no reason; [`HeldFile::still_named`] checks after the use that the
//!   name still leads to the held file.
//! - **Linux and macOS.** Each part is opened `openat` its parent's descriptor with `O_NOFOLLOW`,
//!   and everything is read through the descriptors, so a folder renamed afterwards changes
//!   nothing the helper reads.
//!
//! Every file is read with a bound: one byte more than the bound is the most that is read.

use std::collections::BTreeMap;
use std::ffi::{OsStr, OsString};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Component, Path, PathBuf};

/// Why a way could not be held.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WayError {
    /// A part of the way is not there.
    Missing(String),
    /// A part is a link or a junction, is not what it should be, or could not be opened.
    Refused(String),
}

impl std::fmt::Display for WayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Missing(why) | Self::Refused(why) => f.write_str(why),
        }
    }
}

impl From<WayError> for String {
    fn from(error: WayError) -> Self {
        error.to_string()
    }
}

/// The bounds of [`Way::read_tree`].
#[derive(Debug, Clone, Copy)]
pub(crate) struct TreeBounds {
    /// One file.
    pub(crate) file_bytes: u64,
    /// Every file together.
    pub(crate) total_bytes: u64,
    /// How many files and folders.
    pub(crate) entries: usize,
}

/// How deep a tree [`Way::read_tree`] walks.
const MOST_DEPTH: usize = 32;

/// What the helper does with what it opens through a way.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Hold {
    /// The path is named after the check — a firewall rule's program: nobody may rename, move or
    /// delete any part of the way while it is held.
    Named,
    /// It is only read, from the handles: whoever else has a part open is let be.
    Read,
}

/// A folder reached from the volume's root through no link or junction, with every folder on
/// the way held open until this is dropped.
#[derive(Debug)]
pub(crate) struct Way {
    /// The path as it was walked.
    path: PathBuf,
    /// The final path the system gives the folder (Windows); the walked path elsewhere.
    resolved: PathBuf,
    /// Every folder on the way, this one last.
    held: Vec<File>,
    /// How the parts are held.
    hold: Hold,
}

/// A file reached through a [`Way`], held with the way to it.
#[derive(Debug)]
pub(crate) struct HeldFile {
    /// The way to the folder that holds it. Held, never read.
    _way: Way,
    file: File,
    resolved: PathBuf,
}

impl Way {
    /// Opens the folder at the absolute `path`, part by part from the volume's root. The folder
    /// itself, and everything opened below it, is held as `hold` says; the folders above it are
    /// read (D-F04-169).
    pub(crate) fn open(path: &Path, hold: Hold) -> Result<Self, WayError> {
        if !path.is_absolute() {
            return Err(WayError::Refused("it is not an absolute path".to_owned()));
        }
        let mut base = PathBuf::new();
        let mut names = Vec::new();
        for part in path.components() {
            match part {
                Component::Prefix(_) | Component::RootDir => base.push(part),
                Component::Normal(name) => names.push(name.to_owned()),
                Component::CurDir | Component::ParentDir => {
                    return Err(WayError::Refused("the path holds `.` or `..`".to_owned()));
                }
            }
        }
        let above = if names.is_empty() { hold } else { Hold::Read };
        let root = os::open_volume_root(&base, above)?;
        let resolved = os::resolved(&root, &base)?;
        let mut way = Self {
            path: base,
            resolved,
            held: vec![root],
            hold: above,
        };
        let last = names.len();
        for (at, name) in names.into_iter().enumerate() {
            if at + 1 == last {
                way.hold = hold;
            }
            way = way.child_folder(&name)?;
        }
        Ok(way)
    }

    /// The path as it was walked.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }

    /// The folder `relative` under this one, with this way held as well.
    pub(crate) fn folder(&self, relative: &Path) -> Result<Self, WayError> {
        let mut way = self.duplicate()?;
        for name in normal_parts(relative)? {
            way = way.child_folder(&name)?;
        }
        Ok(way)
    }

    /// The file `relative` under this one, opened as itself and held with the way to it, as the
    /// way is held.
    pub(crate) fn file(&self, relative: &Path) -> Result<HeldFile, WayError> {
        let mut names = normal_parts(relative)?;
        let Some(leaf) = names.pop() else {
            return Err(WayError::Refused("the path names no file".to_owned()));
        };
        let mut way = self.duplicate()?;
        for name in names {
            way = way.child_folder(&name)?;
        }
        let path = way.path.join(&leaf);
        let file = os::open_child(way.last(), &path, &leaf, os::Kind::File(self.hold))?;
        let metadata = file
            .metadata()
            .map_err(|error| refused(&path, &error.to_string()))?;
        if !metadata.is_file() {
            return Err(refused(&path, "it is not a file"));
        }
        let resolved = os::check_resolved(&file, &way.resolved, &leaf, &path)?;
        Ok(HeldFile {
            _way: way,
            file,
            resolved,
        })
    }

    /// Every file under this folder, by its path relative to it with `/`, each read within its
    /// bound. A link anywhere under it is refused, not followed.
    pub(crate) fn read_tree(
        &self,
        bounds: TreeBounds,
    ) -> Result<BTreeMap<String, Vec<u8>>, WayError> {
        let mut out = BTreeMap::new();
        let mut walked = Walked {
            entries: 0,
            bytes: 0,
        };
        self.read_into(bounds, "", 0, &mut walked, &mut out)?;
        Ok(out)
    }

    fn read_into(
        &self,
        bounds: TreeBounds,
        prefix: &str,
        depth: usize,
        walked: &mut Walked,
        out: &mut BTreeMap<String, Vec<u8>>,
    ) -> Result<(), WayError> {
        if depth > MOST_DEPTH {
            return Err(refused(
                &self.path,
                "the tree is deeper than the helper reads",
            ));
        }
        for name in os::names(self.last(), &self.path)? {
            walked.entries += 1;
            if walked.entries > bounds.entries {
                return Err(refused(
                    &self.path,
                    "the tree holds more entries than allowed",
                ));
            }
            let text = name
                .to_str()
                .ok_or_else(|| refused(&self.path, "a name is not text"))?
                .to_owned();
            let relative = format!("{prefix}{text}");
            let path = self.path.join(&name);
            let opened = os::open_child(self.last(), &path, &name, os::Kind::File(Hold::Read))?;
            let metadata = opened
                .metadata()
                .map_err(|error| refused(&path, &error.to_string()))?;
            if metadata.is_dir() {
                drop(opened);
                let child = self.duplicate()?.child_folder(&name)?;
                child.read_into(bounds, &format!("{relative}/"), depth + 1, walked, out)?;
            } else if metadata.is_file() {
                os::check_resolved(&opened, &self.resolved, &name, &path)?;
                let left = bounds.total_bytes.saturating_sub(walked.bytes);
                let bound = bounds.file_bytes.min(left);
                let bytes = bounded(&opened, bound)
                    .map_err(|error| refused(&path, &error.to_string()))?
                    .ok_or_else(|| refused(&path, "the file is larger than allowed"))?;
                walked.bytes += bytes.len() as u64;
                out.insert(relative, bytes);
            } else {
                return Err(refused(&path, "it is neither a file nor a folder"));
            }
        }
        Ok(())
    }

    /// The folder `name` directly under this one.
    fn child_folder(mut self, name: &OsStr) -> Result<Self, WayError> {
        let path = self.path.join(name);
        let folder = os::open_child(self.last(), &path, name, os::Kind::Folder(self.hold))?;
        let metadata = folder
            .metadata()
            .map_err(|error| refused(&path, &error.to_string()))?;
        if !metadata.is_dir() {
            return Err(refused(&path, "it is not a folder"));
        }
        self.resolved = os::check_resolved(&folder, &self.resolved, name, &path)?;
        self.path = path;
        self.held.push(folder);
        Ok(self)
    }

    fn last(&self) -> &File {
        // A way always holds its volume's root.
        &self.held[self.held.len() - 1]
    }

    fn duplicate(&self) -> Result<Self, WayError> {
        let held = self
            .held
            .iter()
            .map(File::try_clone)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| refused(&self.path, &error.to_string()))?;
        Ok(Self {
            path: self.path.clone(),
            resolved: self.resolved.clone(),
            held,
            hold: self.hold,
        })
    }
}

impl HeldFile {
    /// The file's path as the system resolves it (Windows), without the `\\?\` marker; the walked
    /// path elsewhere. What a firewall rule names.
    pub(crate) fn resolved(&self) -> PathBuf {
        os::plain(&self.resolved)
    }

    /// Whether the file's path, looked up again now, still leads to this file: what the helper
    /// checks after it has named the path, for the folders above the held way (Windows; on Linux
    /// and macOS nothing is named by path).
    pub(crate) fn still_named(&self) -> bool {
        os::leads_to(&os::plain(&self.resolved), &self.resolved)
    }

    /// The file's bytes from its start, at most `bound` of them; `None` when it is longer.
    pub(crate) fn read(&self, bound: u64) -> std::io::Result<Option<Vec<u8>>> {
        (&self.file).seek(SeekFrom::Start(0))?;
        bounded(&self.file, bound)
    }

    /// The open file from its start, to copy from.
    pub(crate) fn reader(&self) -> std::io::Result<&File> {
        (&self.file).seek(SeekFrom::Start(0))?;
        Ok(&self.file)
    }
}

/// What a tree's walk has met so far.
struct Walked {
    entries: usize,
    bytes: u64,
}

/// Reads `reader` whole within `bound` bytes: at most one byte more is read. `None`: it is longer.
pub(crate) fn bounded(reader: impl Read, bound: u64) -> std::io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    reader
        .take(bound.saturating_add(1))
        .read_to_end(&mut bytes)?;
    Ok((bytes.len() as u64 <= bound).then_some(bytes))
}

fn refused(path: &Path, why: &str) -> WayError {
    WayError::Refused(format!("{}: {why}", path.display()))
}

/// The parts of a relative path: plain names only.
fn normal_parts(relative: &Path) -> Result<Vec<OsString>, WayError> {
    relative
        .components()
        .map(|part| match part {
            Component::Normal(name) => Ok(name.to_owned()),
            _ => Err(WayError::Refused(format!(
                "`{}` is not a path under the folder",
                relative.display()
            ))),
        })
        .collect()
}

/// What an error opening a part says: missing, or refused with the reason.
fn open_error(path: &Path, error: &std::io::Error, link: bool) -> WayError {
    if error.kind() == std::io::ErrorKind::NotFound {
        WayError::Missing(format!("{} is not there", path.display()))
    } else if link {
        refused(path, "it is a link")
    } else {
        refused(path, &error.to_string())
    }
}

#[cfg(windows)]
mod os {
    //! Each part opened by its full path, as itself, and held without delete sharing.

    use std::ffi::{OsStr, OsString};
    use std::fs::{File, OpenOptions};
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    use super::{Hold, WayError, open_error, refused};

    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_SHARE_READ: u32 = 0x1;
    const FILE_SHARE_WRITE: u32 = 0x2;
    const FILE_SHARE_DELETE: u32 = 0x4;

    /// What is opened.
    #[derive(Debug, Clone, Copy)]
    pub(super) enum Kind {
        Folder(Hold),
        File(Hold),
    }

    /// The system's answer when another program's open of the same part does not share what is
    /// asked here.
    const ERROR_SHARING_VIOLATION: i32 = 32;
    /// How often an open that met another program's open is tried again, and how long apart: a
    /// scanner or an indexer holds a folder for moments, not for long.
    const SHARING_TRIES: u32 = 20;
    const SHARING_PAUSE: std::time::Duration = std::time::Duration::from_millis(25);

    fn open(path: &Path, kind: Kind) -> Result<File, WayError> {
        // A way that is named is never shared for deletion: a held part cannot be renamed. A
        // way that is only read shares everything; what is read comes from the handles.
        let share = match kind {
            Kind::Folder(Hold::Named) | Kind::File(Hold::Named) => {
                FILE_SHARE_READ | FILE_SHARE_WRITE
            }
            Kind::Folder(Hold::Read) | Kind::File(Hold::Read) => {
                FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE
            }
        };
        let mut tries = 0;
        let file = loop {
            let opened = OpenOptions::new()
                .read(true)
                .share_mode(share)
                .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_BACKUP_SEMANTICS)
                .open(path);
            match opened {
                Err(error)
                    if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION)
                        && tries < SHARING_TRIES =>
                {
                    tries += 1;
                    std::thread::sleep(SHARING_PAUSE);
                }
                other => break other.map_err(|error| open_error(path, &error, false))?,
            }
        };
        let metadata = file
            .metadata()
            .map_err(|error| refused(path, &error.to_string()))?;
        // A link or a junction is opened as itself: it is refused here, never followed.
        if metadata.file_type().is_symlink() {
            return Err(refused(path, "it is a link or a junction"));
        }
        Ok(file)
    }

    pub(super) fn open_volume_root(base: &Path, hold: Hold) -> Result<File, WayError> {
        open(base, Kind::Folder(hold))
    }

    /// By its full path: every folder before it is held, so the path still leads through them.
    pub(super) fn open_child(
        _parent: &File,
        path: &Path,
        _name: &OsStr,
        kind: Kind,
    ) -> Result<File, WayError> {
        open(path, kind)
    }

    pub(super) fn names(_folder: &File, path: &Path) -> Result<Vec<OsString>, WayError> {
        // By path: the folder is held without delete sharing, so the path still leads to it.
        let entries = std::fs::read_dir(path).map_err(|error| refused(path, &error.to_string()))?;
        entries
            .map(|entry| {
                entry
                    .map(|entry| entry.file_name())
                    .map_err(|error| refused(path, &error.to_string()))
            })
            .collect()
    }

    fn final_of(file: &File, path: &Path) -> Result<PathBuf, WayError> {
        crate::sys::final_path(file).map_err(|error| refused(path, &error.to_string()))
    }

    pub(super) fn resolved(root: &File, base: &Path) -> Result<PathBuf, WayError> {
        final_of(root, base)
    }

    /// The final path of `opened` must be its parent's joined with its name, compared without
    /// regard to case. Answers it.
    pub(super) fn check_resolved(
        opened: &File,
        parent: &Path,
        name: &OsStr,
        path: &Path,
    ) -> Result<PathBuf, WayError> {
        let found = final_of(opened, path)?;
        let expected = parent.join(name);
        let same =
            found.to_string_lossy().to_lowercase() == expected.to_string_lossy().to_lowercase();
        if same {
            Ok(found)
        } else {
            Err(refused(
                path,
                "it resolves to another place than the path names",
            ))
        }
    }

    /// Whether `path`, looked up now and following whatever is on it, ends at `resolved`.
    pub(super) fn leads_to(path: &Path, resolved: &Path) -> bool {
        let Ok(file) = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(path)
        else {
            return false;
        };
        crate::sys::final_path(&file).is_ok_and(|found| {
            found.to_string_lossy().to_lowercase() == resolved.to_string_lossy().to_lowercase()
        })
    }

    /// `\\?\C:\x` as `C:\x`, `\\?\UNC\host\share\x` as `\\host\share\x`.
    pub(super) fn plain(resolved: &Path) -> PathBuf {
        let text = resolved.to_string_lossy();
        if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
            PathBuf::from(format!(r"\\{rest}"))
        } else if let Some(rest) = text.strip_prefix(r"\\?\") {
            PathBuf::from(rest)
        } else {
            resolved.to_path_buf()
        }
    }
}

#[cfg(unix)]
mod os {
    //! Each part opened `openat` its parent's descriptor, never following a link.

    use std::ffi::{OsStr, OsString};
    use std::fs::File;
    use std::os::unix::ffi::OsStrExt;
    use std::path::{Path, PathBuf};

    use rustix::fs::{Dir, Mode, OFlags, openat};

    use super::{Hold, WayError, open_error, refused};

    /// What is opened. How it is held changes nothing here: what is read or named is what the
    /// descriptors hold.
    #[derive(Debug, Clone, Copy)]
    pub(super) enum Kind {
        Folder(Hold),
        File(Hold),
    }

    pub(super) fn open_volume_root(base: &Path, _hold: Hold) -> Result<File, WayError> {
        openat(
            rustix::fs::CWD,
            base,
            OFlags::RDONLY | OFlags::DIRECTORY | OFlags::CLOEXEC,
            Mode::empty(),
        )
        .map(File::from)
        .map_err(|error| open_error(base, &std::io::Error::from(error), false))
    }

    pub(super) fn open_child(
        parent: &File,
        path: &Path,
        name: &OsStr,
        kind: Kind,
    ) -> Result<File, WayError> {
        let kind = match kind {
            Kind::Folder(Hold::Named | Hold::Read) => OFlags::DIRECTORY,
            // A pipe would block an open for reading; a file is not one.
            Kind::File(Hold::Named | Hold::Read) => OFlags::NONBLOCK,
        };
        openat(
            parent,
            name,
            OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | kind,
            Mode::empty(),
        )
        .map(File::from)
        .map_err(|error| {
            // `O_NOFOLLOW` on a link answers ELOOP.
            let link = error == rustix::io::Errno::LOOP;
            open_error(path, &std::io::Error::from(error), link)
        })
    }

    pub(super) fn names(folder: &File, path: &Path) -> Result<Vec<OsString>, WayError> {
        let failed =
            |error: rustix::io::Errno| refused(path, &std::io::Error::from(error).to_string());
        let mut names = Vec::new();
        for entry in Dir::read_from(folder).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let name = OsStr::from_bytes(entry.file_name().to_bytes());
            if name != "." && name != ".." {
                names.push(name.to_owned());
            }
        }
        Ok(names)
    }

    #[allow(clippy::unnecessary_wraps)] // The Windows half's signature, which can fail.
    pub(super) fn resolved(_root: &File, base: &Path) -> Result<PathBuf, WayError> {
        Ok(base.to_path_buf())
    }

    /// Nothing is looked up by name after the walk, so the walked path is the one.
    #[allow(clippy::unnecessary_wraps)] // The Windows half's signature, which can fail.
    pub(super) fn check_resolved(
        _opened: &File,
        parent: &Path,
        name: &OsStr,
        _path: &Path,
    ) -> Result<PathBuf, WayError> {
        Ok(parent.join(name))
    }

    pub(super) fn plain(resolved: &Path) -> PathBuf {
        resolved.to_path_buf()
    }

    /// Nothing is named by path on these systems; what is held is what is used.
    pub(super) fn leads_to(_path: &Path, _resolved: &Path) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: &Path, bytes: &[u8]) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, bytes).unwrap();
    }

    fn bounds() -> TreeBounds {
        TreeBounds {
            file_bytes: 64,
            total_bytes: 256,
            entries: 16,
        }
    }

    #[test]
    fn a_way_reads_what_it_holds() {
        let root = tempfile::tempdir().unwrap();
        write(&root.path().join("kb/releases/1/manifest.json"), b"{}");
        write(&root.path().join("kb/releases/1/recipes/a.json"), b"[1]");
        let way = Way::open(root.path(), Hold::Read).unwrap();
        let release = way.folder(Path::new("kb/releases/1")).unwrap();
        let tree = release.read_tree(bounds()).unwrap();
        assert_eq!(
            tree.keys().collect::<Vec<_>>(),
            ["manifest.json", "recipes/a.json"]
        );
        assert_eq!(tree["recipes/a.json"], b"[1]");
        let manifest = release.file(Path::new("manifest.json")).unwrap();
        assert_eq!(manifest.read(2).unwrap(), Some(b"{}".to_vec()));
        assert!(manifest.resolved().ends_with("kb/releases/1/manifest.json"));
    }

    #[test]
    fn a_missing_part_is_missing_and_a_path_that_climbs_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let way = Way::open(root.path(), Hold::Read).unwrap();
        assert!(matches!(
            way.file(Path::new("engines/a.exe")),
            Err(WayError::Missing(_))
        ));
        assert!(matches!(
            way.folder(Path::new("../x")),
            Err(WayError::Refused(_))
        ));
        assert!(matches!(
            Way::open(Path::new("relative/path"), Hold::Read),
            Err(WayError::Refused(_))
        ));
        write(&root.path().join("a-file"), b"x");
        assert!(matches!(
            way.folder(Path::new("a-file")),
            Err(WayError::Refused(_))
        ));
        assert!(matches!(way.file(Path::new("")), Err(WayError::Refused(_))));
    }

    #[test]
    fn a_file_and_a_tree_are_read_within_their_bounds() {
        let root = tempfile::tempdir().unwrap();
        write(&root.path().join("one"), &[7; 64]);
        let way = Way::open(root.path(), Hold::Read).unwrap();
        let file = way.file(Path::new("one")).unwrap();
        assert_eq!(file.read(64).unwrap().map(|bytes| bytes.len()), Some(64));
        assert_eq!(file.read(63).unwrap(), None);
        assert_eq!(bounded(&[1_u8, 2, 3][..], 2).unwrap(), None);
        assert_eq!(bounded(&[1_u8, 2][..], 2).unwrap(), Some(vec![1, 2]));

        write(&root.path().join("two"), &[7; 65]);
        assert!(way.read_tree(bounds()).is_err(), "one file over its bound");
        std::fs::remove_file(root.path().join("two")).unwrap();
        for n in 0..5 {
            write(&root.path().join(format!("more-{n}")), &[7; 60]);
        }
        assert!(
            way.read_tree(bounds()).is_err(),
            "all of them over the total"
        );
    }

    /// D-F04-169, A-F04-78: a folder on a named way cannot be renamed while it is held
    /// (Windows); on a way that is only read, a folder swapped after the check for a link to
    /// another place changes nothing that is read.
    #[test]
    fn a_folder_swapped_after_the_check_is_not_what_is_read_or_named() {
        let root = tempfile::tempdir().unwrap();
        write(&root.path().join("engines/a/run.exe"), b"checked");
        write(&root.path().join("elsewhere/a/run.exe"), b"another");

        // Held against renaming from the test's own folder down; %TEMP% above it is only read.
        let named = Way::open(root.path(), Hold::Named).unwrap();
        let program = named.file(Path::new("engines/a/run.exe")).unwrap();
        assert!(program.still_named());
        let renamed = std::fs::rename(root.path().join("engines"), root.path().join("moved"));
        if cfg!(windows) {
            assert!(renamed.is_err(), "a folder of a named way was renamed");
        } else {
            std::fs::rename(root.path().join("moved"), root.path().join("engines")).unwrap();
        }
        assert!(program.resolved().ends_with("engines/a/run.exe"));
        drop(program);
        drop(named);

        let way = Way::open(root.path(), Hold::Read).unwrap();
        let held = way.file(Path::new("engines/a/run.exe")).unwrap();
        match std::fs::rename(root.path().join("engines"), root.path().join("moved")) {
            Ok(()) => {
                link_folder(&root.path().join("engines"), &root.path().join("elsewhere"));
                // The path now leads elsewhere; what the helper holds does not.
                assert_eq!(
                    std::fs::read(root.path().join("engines/a/run.exe")).unwrap(),
                    b"another"
                );
            }
            // Windows refuses to rename a folder while something below it is open, shared or
            // not: the swap cannot even start.
            Err(error) => {
                #[cfg(not(windows))]
                panic!("a folder of a way that is only read could not be renamed: {error}");
                #[cfg(windows)]
                drop(error);
            }
        }
        assert_eq!(held.read(16).unwrap(), Some(b"checked".to_vec()));
        drop(held);
        drop(way);
    }

    /// A link from `link` to the folder `target`, as an account may make one on its own folders:
    /// a junction on Windows, a symbolic link elsewhere.
    fn link_folder(link: &Path, target: &Path) {
        #[cfg(windows)]
        crate::sys::make_junction(link, target).unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(target, link).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_link_anywhere_on_the_way_is_refused() {
        let root = tempfile::tempdir().unwrap();
        write(&root.path().join("real/engines/a.exe"), b"x");
        std::os::unix::fs::symlink(root.path().join("real"), root.path().join("linked")).unwrap();
        std::os::unix::fs::symlink(
            root.path().join("real/engines/a.exe"),
            root.path().join("real/engines/b.exe"),
        )
        .unwrap();
        assert!(matches!(
            Way::open(&root.path().join("linked"), Hold::Read),
            Err(WayError::Refused(_))
        ));
        let way = Way::open(&root.path().join("real"), Hold::Read).unwrap();
        assert!(matches!(
            way.file(Path::new("engines/b.exe")),
            Err(WayError::Refused(_))
        ));
        assert!(way.read_tree(bounds()).is_err());
        assert!(way.file(Path::new("engines/a.exe")).is_ok());
    }

    /// A junction — which any account may make on its own folders — is refused on the way, at
    /// the end of it and inside a tree.
    #[cfg(windows)]
    #[test]
    fn a_junction_anywhere_on_the_way_is_refused() {
        let root = tempfile::tempdir().unwrap();
        write(&root.path().join("real/engines/a.exe"), b"x");
        crate::sys::make_junction(&root.path().join("linked"), &root.path().join("real")).unwrap();
        // The junction works: a lookup by path goes through it.
        assert!(root.path().join("linked/engines/a.exe").is_file());
        assert!(matches!(
            Way::open(&root.path().join("linked"), Hold::Read),
            Err(WayError::Refused(_))
        ));
        let way = Way::open(root.path(), Hold::Read).unwrap();
        assert!(matches!(
            way.file(Path::new("linked/engines/a.exe")),
            Err(WayError::Refused(_))
        ));
        assert!(matches!(
            way.folder(Path::new("linked")),
            Err(WayError::Refused(_))
        ));
        assert!(way.read_tree(bounds()).is_err());
        assert!(way.file(Path::new("real/engines/a.exe")).is_ok());
    }
}
