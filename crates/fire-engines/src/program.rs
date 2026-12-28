// SPDX-License-Identifier: Apache-2.0
//! A program that may be started: one that was checked against its unpack manifest (spec F10,
//! D-F10-5 and D-F10-10; spec F04, D-F04-33).
//!
//! **What the check is and is not.** It catches a damaged, half-unpacked or changed install.
//! It does not defend against a program running as the same user, which can rewrite the
//! manifest too; nothing in user scope does.

use std::fs::{self, File};
use std::io::{self, Read};
use std::path::{Path, PathBuf};

use fire_state::{RelPath, StateDir, StateError};
use fire_types::action::{UnpackManifest, UnpackedFile, UnpackedLink};
use sha2::{Digest, Sha256};

/// A program under the state root whose bytes were compared with its unpack manifest.
///
/// There is one way to make one — [`VerifiedProgram::verify`] — and [`crate::launch`] uses it
/// up: a path alone starts nothing, and a check is good for one launch. On Windows the file
/// is held open from the check until the process exists, so that nothing can write to it or
/// replace it in between; the other systems offer no such hold, and the check is made as
/// late as it can be.
#[derive(Debug)]
pub struct VerifiedProgram {
    path: PathBuf,
    stored: RelPath,
    /// Held so that the checked bytes stay the bytes: opened without sharing for writing or
    /// deleting. Never read after the check.
    #[cfg(windows)]
    _held: File,
}

/// How a file differs from what its manifest says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Mismatch {
    /// The file is not there.
    Missing,
    /// It is there and is not an ordinary file: a folder, or a link to somewhere else.
    NotAFile,
    /// Its size is not the manifest's.
    Size {
        /// The size the manifest states, in bytes.
        expected: u64,
        /// The size on disk, in bytes.
        found: u64,
    },
    /// The program's SHA-256 is not the manifest's.
    Digest,
    /// The manifest lists a symbolic link and what is there is not one (D-F04-185).
    NotALink,
    /// A symbolic link holds other text than was unpacked, or text that does not name a file
    /// the same manifest lists in the same folder: an absolute path, one that climbs out, a
    /// name of nothing listed, or links that end in a cycle (D-F04-185).
    LinkTarget,
}

impl Mismatch {
    /// How it differs, in words.
    pub fn said(&self) -> String {
        match self {
            Self::Missing => "it is not there".to_owned(),
            Self::NotAFile => "it is not an ordinary file".to_owned(),
            Self::Size { expected, found } => {
                format!("it is {found} bytes, and {expected} were unpacked")
            }
            Self::Digest => "its SHA-256 is not the one that was unpacked".to_owned(),
            Self::NotALink => "it is not the symbolic link that was unpacked".to_owned(),
            Self::LinkTarget => {
                "the link holds other text, or text that names no listed file beside it".to_owned()
            }
        }
    }
}

/// Why a file is not a program that may be started.
#[derive(Debug, thiserror::Error)]
pub enum VerifyError {
    /// The manifest does not list the file. A file that is merely under the state root, or
    /// one that Fire wrote itself, is not a program.
    #[error("`{program}` is not a file of the unpacked artifact")]
    NotListed {
        /// The path as it was asked for.
        program: String,
    },
    /// The manifest lists the file and does not mark it as a program.
    #[error("`{program}` is not marked as a program by the artifact it came from")]
    NotExecutable {
        /// The path as it was asked for.
        program: String,
    },
    /// The system would hand the file to its command interpreter instead of running it.
    /// Refused whatever the manifest says: an interpreter reads arguments as commands.
    #[error("`{program}` is a script the system would hand to its command interpreter")]
    Interpreted {
        /// The path as it was asked for.
        program: String,
    },
    /// A path of the manifest is not a path inside the unpacked folder.
    #[error(transparent)]
    Path(#[from] StateError),
    /// What is on disk is not what was unpacked (`MANIFEST_MISMATCH`). The sentence says how
    /// (D-F10-129).
    #[error("`{file}` is not the file that was unpacked: {}", why.said())]
    Mismatch {
        /// The file, relative to the unpacked folder.
        file: String,
        /// How it differs.
        why: Mismatch,
    },
    /// A file could not be read, so nothing is known about it. This is not a match.
    #[error("`{file}` could not be read")]
    Unreadable {
        /// The file, relative to the unpacked folder.
        file: String,
        /// What the system said.
        #[source]
        source: io::Error,
    },
}

impl VerifyError {
    /// Whether this is `MANIFEST_MISMATCH`: the install is not what was unpacked, as opposed
    /// to a file that was never eligible.
    pub const fn is_mismatch(&self) -> bool {
        matches!(self, Self::Mismatch { .. })
    }
}

impl VerifiedProgram {
    /// Checks `program` — a path of `manifest`, relative to the unpacked `folder` — and every
    /// other file the manifest lists.
    ///
    /// The program must be listed and marked as a program. The size of every listed file and
    /// the program's digest must be the manifest's.
    pub fn verify(
        dir: &StateDir,
        folder: &RelPath,
        manifest: &UnpackManifest,
        program: &str,
    ) -> Result<Self, VerifyError> {
        let named = || program.to_owned();
        // A program may be a listed link: it is then the file the link ends at, by the manifest's
        // word and not by following the link on disk (D-F04-185).
        let entry = match manifest.files.iter().find(|file| file.path == program) {
            Some(entry) => entry,
            None if manifest.links.iter().any(|link| link.path == program) => {
                ends_at(manifest, program)
                    .map_err(|(file, why)| VerifyError::Mismatch { file, why })?
            }
            None => return Err(VerifyError::NotListed { program: named() }),
        };
        if !entry.executable {
            return Err(VerifyError::NotExecutable { program: named() });
        }
        if cfg!(windows) && is_interpreted(program) {
            return Err(VerifyError::Interpreted { program: named() });
        }

        for file in &manifest.files {
            let path = dir.path(&folder.join(&file.path)?);
            let found = size_of_file(&path, &file.path)?;
            if found != file.bytes {
                return Err(VerifyError::Mismatch {
                    file: file.path.clone(),
                    why: Mismatch::Size {
                        expected: file.bytes,
                        found,
                    },
                });
            }
        }

        // Every link's own text first, then the chains (D-F04-185).
        for link in &manifest.links {
            check_link_text(dir, folder, link)?;
        }
        for link in &manifest.links {
            check_link_chain(manifest, link)?;
        }

        // What is opened, hashed and started is the file itself, never a link to it.
        let stored = folder.join(&entry.path)?;
        let path = dir.path(&stored);
        let held = held_as_listed(&path, entry, program)?;
        // Only Windows keeps the file open while it is started.
        #[cfg(not(windows))]
        drop(held);
        Ok(Self {
            path,
            stored,
            #[cfg(windows)]
            _held: held,
        })
    }

    /// The program's file relative to the state root, with forward slashes: what a record
    /// names it by.
    pub fn stored(&self) -> &RelPath {
        &self.stored
    }

    /// The program's full path. For the launcher only.
    pub(crate) fn path(&self) -> &Path {
        &self.path
    }
}

/// The file at `path` — an entry of a manifest, named `named` — opened itself, never through a
/// link, and held while its size and its digest are compared with the entry's.
fn held_as_listed(path: &Path, entry: &UnpackedFile, named: &str) -> Result<File, VerifyError> {
    let unreadable = |source| VerifyError::Unreadable {
        file: named.to_owned(),
        source,
    };
    let mut held = open_held(path).map_err(unreadable)?;
    // The size again, of the very file that is hashed and held.
    let found = held.metadata().map_err(unreadable)?.len();
    if found != entry.bytes {
        return Err(VerifyError::Mismatch {
            file: named.to_owned(),
            why: Mismatch::Size {
                expected: entry.bytes,
                found,
            },
        });
    }
    let digest = sha256_hex(&mut held).map_err(unreadable)?;
    if !digest.eq_ignore_ascii_case(entry.sha256.as_str()) {
        return Err(VerifyError::Mismatch {
            file: named.to_owned(),
            why: Mismatch::Digest,
        });
    }
    Ok(held)
}

/// Checks a file an instance is handed as an argument or an environment value — `file`, a
/// path of `manifest`, relative to the unpacked `folder` — as a program is checked, except
/// that it need not be one (spec F10, D-F10-120): the manifest lists it, or lists it as a link
/// that ends at a file it lists, and that file has the size and the digest the manifest
/// states. What it reads is the file itself, never a link to it.
///
/// # Errors
///
/// `NotListed` for a file the manifest does not list, `Mismatch` for one that is not what was
/// unpacked (changed bytes, a link where a file was, a link that does not end where it did),
/// `Unreadable` for one that cannot be read.
pub fn verify_file(
    dir: &StateDir,
    folder: &RelPath,
    manifest: &UnpackManifest,
    file: &str,
) -> Result<(), VerifyError> {
    let entry = match manifest.files.iter().find(|listed| listed.path == file) {
        Some(entry) => entry,
        None => match manifest.links.iter().find(|link| link.path == file) {
            Some(_) => {
                // The text of every link on the way, each read without following it, then
                // where the chain ends (D-F04-185), so that a second link retargeted behind the
                // first is not let through.
                let mut at = file.to_owned();
                for _ in 0..=manifest.links.len() {
                    let Some(link) = manifest.links.iter().find(|link| link.path == at) else {
                        break;
                    };
                    check_link_text(dir, folder, link)?;
                    at = sibling(&link.path, &link.target);
                }
                ends_at(manifest, file)
                    .map_err(|(file, why)| VerifyError::Mismatch { file, why })?
            }
            None => {
                return Err(VerifyError::NotListed {
                    program: file.to_owned(),
                });
            }
        },
    };
    let path = dir.path(&folder.join(&entry.path)?);
    // The listed file itself, an ordinary file: a link standing in its place is not followed,
    // whatever it points to.
    size_of_file(&path, &entry.path)?;
    held_as_listed(&path, entry, file).map(drop)
}

/// The file an unpacked folder, or a folder Fire built, accounts for itself in (spec F04,
/// D-F04-32, D-F04-151).
pub const MANIFEST: &str = ".fire-manifest.json";

/// The folder whose manifest accounts for `program` — the nearest folder above it that holds
/// one, as a start finds it (D-F10-48) — with the program's path inside it and the manifest.
/// `None`: no folder above it holds a manifest that can be read.
pub fn manifest_above(dir: &StateDir, program: &str) -> Option<(RelPath, String, UnpackManifest)> {
    let bin = RelPath::new(program).ok()?;
    let mut folder = bin.as_str();
    while let Some((above, _)) = folder.rsplit_once('/') {
        folder = above;
        let Ok(unpacked) = RelPath::new(folder) else {
            continue;
        };
        let Ok(Some(manifest)) = unpacked
            .join(MANIFEST)
            .map_err(|_| ())
            .and_then(|file| dir.read_json::<UnpackManifest>(&file).map_err(|_| ()))
        else {
            continue;
        };
        let inside = bin.as_str()[folder.len() + 1..].to_owned();
        return Some((unpacked, inside, manifest));
    }
    None
}

/// One file of a manifest that is not on disk as the manifest says (spec F15, D-F15-55).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Difference {
    /// The file, relative to the folder, with forward slashes.
    pub file: String,
    /// How it differs. `None`: it could not be read, so nothing is known of it.
    pub why: Option<Mismatch>,
}

/// What a whole check of a folder found (spec F15, D-F15-56).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderCheck {
    /// How many files the manifest lists.
    pub files: u64,
    /// How many bytes were read to hash them.
    pub bytes: u64,
    /// Every file that differs, in the manifest's order.
    pub differs: Vec<Difference>,
}

/// Every file `manifest` lists under `folder`, compared by its size and its SHA-256: the whole
/// check a start does not make (spec F10, Q-F10-14; F15, D-F15-56). A link is not a file of the
/// folder, and is not followed.
pub fn verify_folder(dir: &StateDir, folder: &RelPath, manifest: &UnpackManifest) -> FolderCheck {
    let mut check = FolderCheck {
        files: manifest.files.len() as u64,
        ..FolderCheck::default()
    };
    for file in &manifest.files {
        let differs = |why| Difference {
            file: file.path.clone(),
            why,
        };
        let Ok(path) = folder.join(&file.path).map(|stored| dir.path(&stored)) else {
            check.differs.push(differs(Some(Mismatch::Missing)));
            continue;
        };
        let found = match size_of_file(&path, &file.path) {
            Ok(found) => found,
            Err(VerifyError::Mismatch { why, .. }) => {
                check.differs.push(differs(Some(why)));
                continue;
            }
            Err(_) => {
                check.differs.push(differs(None));
                continue;
            }
        };
        if found != file.bytes {
            check.differs.push(differs(Some(Mismatch::Size {
                expected: file.bytes,
                found,
            })));
            continue;
        }
        let digest = File::open(&path).and_then(|mut opened| sha256_hex(&mut opened));
        check.bytes = check.bytes.saturating_add(found);
        match digest {
            Ok(digest) if digest.eq_ignore_ascii_case(file.sha256.as_str()) => {}
            Ok(_) => check.differs.push(differs(Some(Mismatch::Digest))),
            Err(_) => check.differs.push(differs(None)),
        }
    }
    // Every link's own text first; the chains only when every text is right, so that each
    // difference is said once, of the link it is about (D-F04-185).
    let mut texts_right = true;
    for link in &manifest.links {
        match check_link_text(dir, folder, link) {
            Ok(()) => {}
            Err(VerifyError::Mismatch { file, why }) => {
                texts_right = false;
                check.differs.push(Difference {
                    file,
                    why: Some(why),
                });
            }
            Err(_) => {
                texts_right = false;
                check.differs.push(Difference {
                    file: link.path.clone(),
                    why: None,
                });
            }
        }
    }
    if texts_right {
        for link in &manifest.links {
            if let Err(VerifyError::Mismatch { file, why }) = check_link_chain(manifest, link)
                && !check.differs.iter().any(|known| known.file == file)
            {
                check.differs.push(Difference {
                    file,
                    why: Some(why),
                });
            }
        }
    }
    check
}

/// Whether `target` is what a link of an unpack may hold: one plain name of an entry in the
/// same folder — no separator, never `.` or `..`, never empty (D-F04-98, D-F04-185).
fn plain_name(target: &str) -> bool {
    !target.is_empty()
        && target != "."
        && target != ".."
        && !target.contains(['/', '\\', '\0'])
        && !target.contains(':')
}

/// The path of `name` in the folder that holds `path`, both relative, with forward slashes.
fn sibling(path: &str, name: &str) -> String {
    match path.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{name}"),
        None => name.to_owned(),
    }
}

/// The file of `manifest` the listed link at `path` ends at, following listed links only, at
/// most as many as the manifest lists (D-F04-185). What is on disk is not read here. A chain
/// that breaks names the link where it breaks: the one whose text names nothing the manifest
/// lists, or is no plain name, or closes a cycle.
fn ends_at<'m>(
    manifest: &'m UnpackManifest,
    path: &str,
) -> Result<&'m UnpackedFile, (String, Mismatch)> {
    let mut at = path.to_owned();
    let mut from = path.to_owned();
    for _ in 0..=manifest.links.len() {
        if let Some(file) = manifest.files.iter().find(|file| file.path == at) {
            return Ok(file);
        }
        let link = manifest
            .links
            .iter()
            .find(|link| link.path == at)
            .ok_or_else(|| (from.clone(), Mismatch::LinkTarget))?;
        if !plain_name(&link.target) {
            return Err((link.path.clone(), Mismatch::LinkTarget));
        }
        from.clone_from(&link.path);
        at = sibling(&link.path, &link.target);
    }
    // More hops than links: a cycle, closed by the last link followed.
    Err((from, Mismatch::LinkTarget))
}

/// One listed link's own text (D-F04-185): a plain name in its folder, and on disk still a
/// symbolic link holding exactly that text. Every link's text is checked before any chain is
/// followed, so that a refusal names the link whose text is wrong and never one whose chain
/// merely runs through it.
fn check_link_text(
    dir: &StateDir,
    folder: &RelPath,
    link: &UnpackedLink,
) -> Result<(), VerifyError> {
    let mismatch = |why| VerifyError::Mismatch {
        file: link.path.clone(),
        why,
    };
    if !plain_name(&link.target) {
        return Err(mismatch(Mismatch::LinkTarget));
    }
    let path = dir.path(&folder.join(&link.path)?);
    match fs::symlink_metadata(&path) {
        Ok(found) if found.file_type().is_symlink() => {}
        Ok(_) => return Err(mismatch(Mismatch::NotALink)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            return Err(mismatch(Mismatch::Missing));
        }
        Err(source) => {
            return Err(VerifyError::Unreadable {
                file: link.path.clone(),
                source,
            });
        }
    }
    match fs::read_link(&path) {
        Ok(held) if held == Path::new(&link.target) => Ok(()),
        Ok(_) => Err(mismatch(Mismatch::LinkTarget)),
        Err(source) => Err(VerifyError::Unreadable {
            file: link.path.clone(),
            source,
        }),
    }
}

/// One listed link's chain, once every link's own text was found right: it ends, in the same
/// folder, at a file the manifest lists, through listed links only. A chain that breaks names
/// the link where it breaks. The file itself is checked as a file of the manifest.
fn check_link_chain(manifest: &UnpackManifest, link: &UnpackedLink) -> Result<(), VerifyError> {
    ends_at(manifest, &link.path)
        .map(|_| ())
        .map_err(|(file, why)| VerifyError::Mismatch { file, why })
}

/// Whether Windows would hand a file of this name to its command interpreter. The system
/// ignores case, and dots and spaces at the end of a name.
fn is_interpreted(program: &str) -> bool {
    let name = program.trim_end_matches(['.', ' ']).to_ascii_lowercase();
    [".bat", ".cmd"].iter().any(|kind| name.ends_with(kind))
}

fn size_of_file(path: &Path, file: &str) -> Result<u64, VerifyError> {
    let mismatch = |why| VerifyError::Mismatch {
        file: file.to_owned(),
        why,
    };
    // The link itself is looked at, not what it points to: a link is not what was unpacked.
    match fs::symlink_metadata(path) {
        Ok(found) if found.file_type().is_file() => Ok(found.len()),
        Ok(_) => Err(mismatch(Mismatch::NotAFile)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Err(mismatch(Mismatch::Missing)),
        Err(source) => Err(VerifyError::Unreadable {
            file: file.to_owned(),
            source,
        }),
    }
}

/// Opens the program for the check. On Windows others may read it — the system must, to run
/// it — and may neither write nor delete it while this handle lives.
fn open_held(path: &Path) -> io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        /// The system's "others may read" sharing mode, and no other.
        const SHARE_READ: u32 = 1;
        options.share_mode(SHARE_READ);
    }
    options.open(path)
}

fn sha256_hex(file: &mut File) -> io::Result<String> {
    use std::fmt::Write as _;

    let mut hasher = Sha256::new();
    let mut buffer = vec![0_u8; 1 << 16];
    loop {
        let read = file.read(&mut buffer)?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let mut hex = String::with_capacity(64);
    for byte in &hasher.finalize() {
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(hex)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_file_is_one_whatever_its_case_or_its_tail() {
        for name in [
            "run.bat",
            "bin/RUN.CMD",
            "run.Bat.",
            "run.cmd  ",
            "a/b.c/run.cmd. .",
        ] {
            assert!(is_interpreted(name), "{name}");
        }
        for name in ["run.exe", "bat", "run.bat.exe", "cmd/run", "run.command"] {
            assert!(!is_interpreted(name), "{name}");
        }
    }
}
