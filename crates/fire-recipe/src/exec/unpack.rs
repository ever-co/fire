// SPDX-License-Identifier: Apache-2.0
//! `unpack`: an archive into a new folder, whole or not at all (spec F04, D-F04-32).
//!
//! The archive is unpacked into a folder beside the destination and renamed into place when
//! every entry is written and the manifest is complete, so a stop in the middle leaves the
//! destination absent. The manifest — every file with its size, its SHA-256 and whether it
//! may be run — is written into the folder before the rename, so the folder and the account
//! of it appear together and are removed together.
//!
//! What an archive may not hold is refused with the entry's position and never its name: a
//! name out of an archive is not something to put in a journal.

use std::collections::BTreeMap;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use fire_types::ActionCode;
use fire_types::action::{UnpackManifest, UnpackedFile};
use fire_types::kb::{ArtifactPin, Sha256Hex};
use sha2::{Digest, Sha256};

use crate::effects::{Cancel, Limits};
use crate::exec::streams::{self, TOO_LARGE};
use crate::exec::zip;
use crate::subst::is_device;

mod seven;

/// The manifest's name inside an unpacked folder.
pub(crate) const MANIFEST: &str = ".fire-manifest.json";

/// What the folder an archive is being unpacked into is called, beside its destination.
const UNPACKING: &str = ".fire-unpacking";

/// The formats this build reads, as a pin states them (D-F04-32, D-F04-90, D-F04-179).
const ZIP: &str = "zip";
const SEVEN_ZIP: &str = "7z";
const TAR_GZ: &str = "tar.gz";
const TAR_ZST: &str = "tar.zst";
const TAR_XZ: &str = "tar.xz";

/// The program suffix Windows ZIP publishers use, including cross-built packages.
const PROGRAM: &str = ".exe";

/// The kind of a file, in the bits of its mode.
const KIND: u32 = 0o170_000;
const REGULAR: u32 = 0o100_000;
const FOLDER: u32 = 0o040_000;
const LINK: u32 = 0o120_000;
/// Any of the three bits that say a file may be run.
const RUNS: u32 = 0o111;

/// The folder an unpack into `dest` works in until it is complete: beside `dest`, so that the
/// rename into place stays inside one folder. An inverse that removes `dest` removes this too.
pub(crate) fn temp_of(dest: &str) -> String {
    format!("{dest}{UNPACKING}")
}

/// Why an unpack did not happen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Refusal {
    pub(crate) code: ActionCode,
    pub(crate) detail: String,
}

impl Refusal {
    fn new(code: ActionCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
        }
    }

    /// An entry the archive may not hold, by its position.
    fn entry(index: u64, why: &str) -> Self {
        Self::new(ActionCode::UnpackRefused, format!("entry {index}: {why}"))
    }

    /// The same, for an entry of the `archive`-th archive of an unpack (from nought): a further
    /// archive's entry is named by its archive and its position (D-F04-106).
    fn entry_of(archive: usize, index: u64, why: &str) -> Self {
        let refusal = Self::entry(index, why);
        if archive == 0 {
            refusal
        } else {
            Self::new(
                refusal.code,
                format!("archive {}, {}", archive + 1, refusal.detail),
            )
        }
    }
}

/// The SHA-256 of a file as it is on the disk.
pub(crate) fn hash_file(path: &Path) -> std::io::Result<String> {
    struct Hashing(Sha256);
    impl Write for Hashing {
        fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
            self.0.update(bytes);
            Ok(bytes.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let mut hashing = Hashing(Sha256::new());
    std::io::copy(&mut fs::File::open(path)?, &mut hashing)?;
    Ok(hex(&hashing.0.finalize()))
}

pub(crate) fn hex(digest: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::new();
    for byte in digest {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

/// What stands at an unpack's destination.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Standing {
    /// Nothing.
    Absent,
    /// The folder this unpack would make: its manifest names the same archive, and every
    /// file it lists is there with its size and its digest.
    InPlace {
        /// How many files the manifest lists.
        files: usize,
    },
    /// The folder this unpack made, by its manifest — the same archives, laid out the same way
    /// — with an entry that is no longer what was unpacked (D-F04-185): `MANIFEST_MISMATCH`,
    /// naming it.
    Changed {
        /// Which entry, and how, in a sentence.
        detail: String,
    },
    /// Something this crate cannot account for.
    Foreign,
}

/// What stands at `dest` (D-F04-17, D-F04-32).
#[cfg(test)]
pub(crate) fn standing(dest: &Path, pin: &ArtifactPin) -> Standing {
    standing_of_all(dest, &[pin])
}

/// What stands at `dest` for an unpack of `pins`, in order (D-F04-17, D-F04-32, D-F04-106):
/// in place only when the manifest names the same archives in the same order and every file it
/// lists is there as it was.
#[cfg(test)]
pub(crate) fn standing_of_all(dest: &Path, pins: &[&ArtifactPin]) -> Standing {
    standing_placed(dest, pins, None)
}

/// How the archives of one unpack are laid into its folder: what the step states beside the
/// archives themselves (D-F04-120, D-F04-170, D-F04-171).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Layout<'a> {
    /// Where each further archive's one folder is unpacked, relative to the folder; `""` is the
    /// folder itself (D-F04-120). `None`: every further archive is unpacked as it is.
    pub(crate) also_into: Option<&'a str>,
    /// How many of the archives, counted from the last, are laid over what the others unpacked
    /// (D-F04-170). Nought: none is.
    pub(crate) over: usize,
    /// Whether the first archive's one top folder is dropped (D-F04-171).
    pub(crate) drop_top_folder: bool,
}

/// [`standing_of_all`] for an unpack that places each further archive's one folder at
/// `also_into` (D-F04-120): in place only when the manifest says it was placed there too.
#[cfg(test)]
pub(crate) fn standing_placed(
    dest: &Path,
    pins: &[&ArtifactPin],
    also_into: Option<&str>,
) -> Standing {
    standing_laid(
        dest,
        pins,
        &Layout {
            also_into,
            ..Layout::default()
        },
    )
}

/// What stands at `dest` for an unpack of `pins`, in order, laid out as `layout` says: in place
/// only when the manifest names the same archives in the same order and the same three lists,
/// was laid out the same way, and every file it lists is there as it was (D-F04-17, D-F04-32,
/// D-F04-106, D-F04-120, D-F04-170, D-F04-171).
pub(crate) fn standing_laid(dest: &Path, pins: &[&ArtifactPin], layout: &Layout<'_>) -> Standing {
    if fs::symlink_metadata(dest).is_err() {
        return Standing::Absent;
    }
    let Some(manifest) = manifest_of(dest) else {
        return Standing::Foreign;
    };
    let digests: Vec<&str> = std::iter::once(manifest.artifact_sha256.as_str())
        .chain(manifest.also_sha256.iter().map(Sha256Hex::as_str))
        .chain(manifest.over_sha256.iter().map(Sha256Hex::as_str))
        .collect();
    let named: Vec<&str> = pins.iter().map(|pin| pin.sha256.as_str()).collect();
    let this_unpack = digests == named
        && manifest.also_into.as_deref() == layout.also_into
        && manifest.over_sha256.len() == layout.over
        && manifest.drop_top_folder == layout.drop_top_folder;
    if !this_unpack {
        return Standing::Foreign;
    }
    let changed = |detail: String| Standing::Changed { detail };
    for file in &manifest.files {
        let path = join(dest, &file.path);
        let intact = fs::metadata(&path)
            .is_ok_and(|found| found.is_file() && found.len() == file.bytes)
            && hash_file(&path).is_ok_and(|found| found == file.sha256.as_str());
        if !intact {
            return changed(format!("`{}` is not the file that was unpacked", file.path));
        }
    }
    // Each link still a link, holding what it held (D-F04-185).
    for link in &manifest.links {
        let path = join(dest, &link.path);
        let intact = fs::symlink_metadata(&path).is_ok_and(|found| found.file_type().is_symlink())
            && fs::read_link(&path).is_ok_and(|held| held == Path::new(&link.target));
        if !intact {
            return changed(format!("`{}` is not the link that was unpacked", link.path));
        }
    }
    Standing::InPlace {
        files: manifest.files.len(),
    }
}

fn join(folder: &Path, relative: &str) -> PathBuf {
    let mut path = folder.to_path_buf();
    path.extend(relative.split('/'));
    path
}

/// The account an unpack wrote into `folder`. `None`: there is none, or what is there is not
/// one.
pub(crate) fn manifest_of(folder: &Path) -> Option<UnpackManifest> {
    fs::read(folder.join(MANIFEST))
        .ok()
        .and_then(|bytes| serde_json::from_slice::<UnpackManifest>(&bytes).ok())
}

/// The unpacked folder `file` is in and the file's path inside it, both with forward
/// slashes: the nearest folder above the file that holds an unpack's account. `file` is
/// relative to `root`. `None`: no folder above it was unpacked by Fire.
pub(crate) fn unpacked_around(root: &Path, file: &str) -> Option<(String, String)> {
    let parts: Vec<&str> = file.split('/').collect();
    // What an unpack makes is under a root, never the root: the folder has two parts or more.
    (2..parts.len()).rev().find_map(|cut| {
        let folder = parts[..cut].join("/");
        join(root, &folder)
            .join(MANIFEST)
            .is_file()
            .then(|| (folder, parts[cut..].join("/")))
    })
}

/// The name of an entry as a path inside the folder, or why it may not be unpacked. `None`:
/// the entry is the folder itself.
fn clean(name: &str) -> Result<Option<String>, &'static str> {
    if name.contains(['\\', '\0']) {
        return Err("a name with a back slash in it");
    }
    if name.starts_with('/') {
        return Err("an absolute path");
    }
    let mut parts = Vec::new();
    for part in name.trim_end_matches('/').split('/') {
        match part {
            // The folder itself, as some archives list it.
            "." | "" if parts.is_empty() => {}
            "" | "." => return Err("an empty component"),
            ".." => return Err("a `..`"),
            _ if part.contains(['<', '>', ':', '"', '|', '?', '*'])
                || part.chars().any(char::is_control) =>
            {
                return Err("a character a system does not allow in a name");
            }
            _ if part.ends_with(['.', ' ']) => return Err("a name that ends in a dot or a space"),
            _ if is_device(part) => return Err("a name a system keeps for a device"),
            _ => parts.push(part),
        }
    }
    Ok((!parts.is_empty()).then(|| parts.join("/")))
}

/// Why writing an entry stopped, when it was not the disk or the archive.
enum Stop {
    Cancelled,
    TooMany,
}

/// One file being written: every block is counted, hashed and checked for a cancel.
struct Writing<'a> {
    file: fs::File,
    sha256: Sha256,
    crc32: crc32fast::Hasher,
    bytes: u64,
    room: u64,
    cancel: &'a Cancel,
    stop: Option<Stop>,
}

impl Write for Writing<'_> {
    fn write(&mut self, block: &[u8]) -> std::io::Result<usize> {
        let stop = if self.cancel.is_set() {
            Some(Stop::Cancelled)
        } else if block.len() as u64 > self.room {
            Some(Stop::TooMany)
        } else {
            None
        };
        if stop.is_some() {
            self.stop = stop;
            return Err(std::io::Error::other("stopped"));
        }
        self.file.write_all(block)?;
        self.sha256.update(block);
        self.crc32.update(block);
        self.bytes += block.len() as u64;
        self.room -= block.len() as u64;
        Ok(block.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.flush()
    }
}

/// What an entry's bytes must be, when the archive's own directory states it.
struct Stated {
    size: u64,
    crc32: Option<u32>,
}

/// The folder being filled.
struct Unpacker<'a> {
    temp: &'a Path,
    cancel: &'a Cancel,
    /// How many entries, and how many bytes, the archive may still give.
    entries: u64,
    room: u64,
    /// Every path written so far, by its spelling without regard to case: a folder or a file.
    spelled: BTreeMap<String, (String, bool)>,
    files: Vec<UnpackedFile>,
    /// The symbolic links made, each as the link holds it (D-F04-185). Empty on Windows,
    /// where a link is made as a hard link and listed among the files.
    made_links: Vec<fire_types::action::UnpackedLink>,
    /// Which archive of the unpack is being read, from nought (D-F04-106).
    archive: usize,
    /// The archive each written file came from, by its path.
    origin: BTreeMap<String, usize>,
    /// The symbolic links the archive holds, made once every file is written (D-F04-98).
    links: Vec<Link>,
    /// Where each further archive's one folder is unpacked, relative to the folder; `""` is the
    /// folder itself (D-F04-120). `None`: every archive is unpacked as it is.
    also_into: Option<String>,
    /// The one folder at the top of the archive being read, once its first entry named it:
    /// of a further archive placed elsewhere, or of the first when its top folder is dropped.
    top: Option<String>,
    /// The position of the first archive that is laid over the others (D-F04-170). An archive
    /// before it never writes over another.
    over_from: usize,
    /// Whether the first archive's one top folder is dropped (D-F04-171).
    drop_top: bool,
    done: u64,
    progress: &'a mut dyn FnMut(u64),
}

/// One symbolic link of an archive, admitted and not yet made.
struct Link {
    /// The archive of the unpack that holds it, from nought.
    archive: usize,
    /// Its position in the archive, for a refusal.
    index: u64,
    /// Its own path inside the folder.
    path: String,
    /// The plain name of the file it names, beside it.
    target: String,
}

/// Whether a link's target is a plain name of something beside it: one component, which every
/// rule an entry's name is held to allows (D-F04-98).
fn beside(target: &str) -> bool {
    !target.contains('/') && clean(target).ok().flatten().as_deref() == Some(target)
}

/// The path of `name` in the folder that holds `path`.
fn sibling(path: &str, name: &str) -> String {
    match path.rsplit_once('/') {
        Some((folder, _)) => format!("{folder}/{name}"),
        None => name.to_owned(),
    }
}

/// Makes a link as this system keeps one: a symbolic link to the plain name.
#[cfg(unix)]
fn make_link(temp: &Path, link: &Link, _: &UnpackedFile, _: &mut u64) -> std::io::Result<bool> {
    let place = join(temp, &link.path);
    if let Some(parent) = place.parent() {
        fs::create_dir_all(parent)?;
    }
    std::os::unix::fs::symlink(&link.target, place)?;
    Ok(true)
}

/// Makes a link as this system keeps one: a hard link to the file it ends at, which needs no
/// privilege; a copy where the volume cannot hold one, counted against `room`. `false`: the
/// copy would be more than the archive may unpack to.
#[cfg(not(unix))]
fn make_link(
    temp: &Path,
    link: &Link,
    file: &UnpackedFile,
    room: &mut u64,
) -> std::io::Result<bool> {
    let (place, original) = (join(temp, &link.path), join(temp, &file.path));
    if let Some(parent) = place.parent() {
        fs::create_dir_all(parent)?;
    }
    if fs::hard_link(&original, &place).is_ok() {
        return Ok(true);
    }
    if file.bytes > *room {
        return Ok(false);
    }
    fs::copy(&original, &place)?;
    *room -= file.bytes;
    Ok(true)
}

impl Unpacker<'_> {
    /// Makes every link the archive holds, once its files are written: each one ends, through
    /// other links of its folder at most, at a file the archive holds, and is listed with that
    /// file's size, digest and mark (D-F04-98). Of an unpack of several archives, a link ends
    /// through links of its own archive at a file of its own archive: no archive's link reaches
    /// into another's files (D-F04-106).
    fn link(&mut self) -> Result<(), Refusal> {
        let links = std::mem::take(&mut self.links);
        let named: BTreeMap<&str, &Link> = links
            .iter()
            .map(|link| (link.path.as_str(), link))
            .collect();
        for link in &links {
            if self.cancel.is_set() {
                return Err(Refusal::new(
                    ActionCode::Cancelled,
                    "stopped while unpacking",
                ));
            }
            let refused = |why: &str| Err(Refusal::entry_of(link.archive, link.index, why));
            let mut at = sibling(&link.path, &link.target);
            let mut hops = 0;
            while let Some(next) = named.get(at.as_str()) {
                if next.archive != link.archive {
                    return refused("a link to a file of another archive");
                }
                hops += 1;
                if hops > links.len() {
                    return refused("links that end in a cycle");
                }
                at = sibling(&next.path, &next.target);
            }
            let Some(file) = self.files.iter().find(|file| file.path == at).cloned() else {
                return refused("a link to no file the archive holds beside it");
            };
            if self.origin.get(&at) != Some(&link.archive) {
                return refused("a link to a file of another archive");
            }
            match make_link(self.temp, link, &file, &mut self.room) {
                Ok(true) => {}
                Ok(false) => {
                    return refused("more bytes than the archive may unpack to");
                }
                Err(error) => return Err(written(link.index, &error)),
            }
            // A symbolic link is listed as one, with what it holds: never as the file it names,
            // which a check would then find to be no file (D-F04-185). A hard link is a file.
            if cfg!(unix) {
                self.made_links.push(fire_types::action::UnpackedLink {
                    path: link.path.clone(),
                    target: link.target.clone(),
                });
            } else {
                self.files.push(UnpackedFile {
                    path: link.path.clone(),
                    ..file
                });
            }
            self.done += 1;
            (self.progress)(self.done);
        }
        Ok(())
    }

    /// Where what the one top folder of the archive being read holds lands, relative to the
    /// folder; `""` is the folder itself. `None`: the archive is unpacked as it is.
    fn lands_in(&self) -> Option<String> {
        match &self.also_into {
            // The first archive, its one top folder dropped: what it holds lands in the folder
            // itself (D-F04-171).
            _ if self.archive == 0 && self.drop_top => Some(String::new()),
            // A further archive, placed (D-F04-120). One laid over the others is unpacked as it
            // is, on the names as they are written (D-F04-170).
            Some(into) if self.archive > 0 && self.archive < self.over_from => Some(into.clone()),
            _ => None,
        }
    }

    /// Asked once an archive is read to its end: an archive whose one top folder's name is
    /// dropped held that folder (D-F04-120, D-F04-171). One that named nothing — no entry at
    /// all — holds no folder, and is not unpacked as an empty one.
    fn topped(&self) -> Result<(), Refusal> {
        if self.lands_in().is_some() && self.top.is_none() {
            return Err(Refusal::new(
                ActionCode::UnpackRefused,
                "the archive holds no folder at its top",
            ));
        }
        Ok(())
    }

    /// Where an entry goes. Of an archive whose one top folder is placed elsewhere (D-F04-120)
    /// or dropped (D-F04-171): that folder's name is dropped and what it holds lands where
    /// `lands_in` says; the folder itself is nothing to write (`None`), and an entry outside it is
    /// refused. Of any other archive: where it says.
    fn placed(
        &mut self,
        index: u64,
        path: String,
        folder: bool,
    ) -> Result<Option<String>, Refusal> {
        let Some(into) = self.lands_in() else {
            return Ok(Some(path));
        };
        let (first, rest) = match path.split_once('/') {
            Some((first, rest)) => (first, Some(rest)),
            None => (path.as_str(), None),
        };
        let outside = || Refusal::entry(index, "an entry outside the archive's one folder");
        match &self.top {
            Some(top) if top != first => return Err(outside()),
            Some(_) => {}
            None => self.top = Some(first.to_owned()),
        }
        match rest {
            None if folder => Ok(None),
            None => Err(outside()),
            Some(rest) if into.is_empty() => Ok(Some(rest.to_owned())),
            Some(rest) => Ok(Some(format!("{into}/{rest}"))),
        }
    }

    /// Admits one entry: counts it, reads its name, and refuses what may not be unpacked.
    /// `None`: the entry is the folder itself, and there is nothing to write.
    fn admit(&mut self, index: u64, name: &str, folder: bool) -> Result<Option<String>, Refusal> {
        if self.cancel.is_set() {
            return Err(Refusal::new(
                ActionCode::Cancelled,
                "stopped while unpacking",
            ));
        }
        if self.entries == 0 {
            return Err(Refusal::entry(
                index,
                "more entries than the archive may hold",
            ));
        }
        self.entries -= 1;
        let Some(path) = clean(name).map_err(|why| Refusal::entry(index, why))? else {
            return Ok(None);
        };
        let Some(path) = self.placed(index, path, folder)? else {
            return Ok(None);
        };
        if path.eq_ignore_ascii_case(MANIFEST) {
            return Err(Refusal::entry(index, "the manifest's own name"));
        }
        // Every folder on the way, then the entry itself. Two names that differ only by
        // letter case are one name on some systems and two on others.
        let mut prefix = String::new();
        let parts: Vec<&str> = path.split('/').collect();
        for (position, part) in parts.iter().enumerate() {
            if position > 0 {
                prefix.push('/');
            }
            prefix.push_str(part);
            let last = position + 1 == parts.len();
            let is_folder = !last || folder;
            match self.spelled.get(&prefix.to_lowercase()) {
                // An archive laid over the others may put a file in the place of a file of
                // exactly that name, and nothing else (D-F04-170): never a file whose name
                // differs in letter case, never a folder, never a link.
                Some((spelling, was_folder))
                    if self.archive >= self.over_from
                        && last
                        && spelling == &prefix
                        && was_folder != &is_folder =>
                {
                    return Err(Refusal::entry(
                        index,
                        "a folder in the place of a file, or a file in the place of a folder",
                    ));
                }
                Some((spelling, was_folder))
                    if self.archive >= self.over_from
                        && last
                        && spelling == &prefix
                        && !was_folder
                        && !is_folder =>
                {
                    if self.links.iter().any(|link| link.path == prefix) {
                        return Err(Refusal::entry(index, "a file in the place of a link"));
                    }
                    // Of an earlier archive only: a name the archive itself holds twice is
                    // refused in it as in any archive (D-F04-32).
                    if self
                        .origin
                        .get(&prefix)
                        .is_none_or(|from| *from >= self.archive)
                    {
                        return Err(Refusal::entry(
                            index,
                            "a name another entry has, or has but for letter case",
                        ));
                    }
                }
                Some((spelling, was_folder))
                    if spelling != &prefix || !was_folder || !is_folder =>
                {
                    return Err(Refusal::entry(
                        index,
                        "a name another entry has, or has but for letter case",
                    ));
                }
                Some(_) => {}
                None => {
                    self.spelled
                        .insert(prefix.to_lowercase(), (prefix.clone(), is_folder));
                }
            }
        }
        Ok(Some(path))
    }

    fn folder(&mut self, index: u64, path: &str) -> Result<(), Refusal> {
        fs::create_dir_all(join(self.temp, path)).map_err(|error| written(index, &error))?;
        self.done += 1;
        (self.progress)(self.done);
        Ok(())
    }

    /// Writes one file, counting its bytes against what the archive may give and, where the
    /// archive states them, against its own length and checksum.
    fn file(
        &mut self,
        index: u64,
        path: &str,
        executable: bool,
        bytes: &mut dyn Read,
        stated: Option<&Stated>,
    ) -> Result<(), Refusal> {
        let target = join(self.temp, path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| written(index, &error))?;
        }
        // A file an archive laid over the others replaces is taken away first, with its line of
        // the account: `admit` let the name through for a file of an earlier archive only
        // (D-F04-170). Its bytes are not kept, and the new ones are counted like any others.
        if self.origin.contains_key(path) {
            fs::remove_file(&target).map_err(|error| written(index, &error))?;
            self.files.retain(|file| file.path != path);
        }
        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&target)
            .map_err(|error| written(index, &error))?;
        let mut writing = Writing {
            file,
            sha256: Sha256::new(),
            crc32: crc32fast::Hasher::new(),
            bytes: 0,
            room: self.room,
            cancel: self.cancel,
            stop: None,
        };
        let copied = std::io::copy(bytes, &mut writing);
        match (&writing.stop, copied) {
            (Some(Stop::Cancelled), _) => {
                return Err(Refusal::new(
                    ActionCode::Cancelled,
                    "stopped while unpacking",
                ));
            }
            (Some(Stop::TooMany), _) => {
                return Err(Refusal::entry(
                    index,
                    "more bytes than the archive may unpack to",
                ));
            }
            (None, Err(error)) => return Err(written(index, &error)),
            (None, Ok(_)) => {}
        }
        let (length, crc32) = (writing.bytes, writing.crc32.clone().finalize());
        if stated.is_some_and(|stated| {
            stated.size != length || stated.crc32.is_some_and(|crc| crc != crc32)
        }) {
            return Err(Refusal::entry(
                index,
                "bytes that are not what the archive's directory states",
            ));
        }
        self.room = writing.room;
        let sha256: Sha256Hex = hex(&writing.sha256.finalize())
            .parse()
            .map_err(|_| Refusal::entry(index, "a digest that could not be taken"))?;
        drop(writing.file);
        permit(&target, executable).map_err(|error| written(index, &error))?;
        self.origin.insert(path.to_owned(), self.archive);
        self.files.push(UnpackedFile {
            path: path.to_owned(),
            bytes: length,
            sha256,
            executable,
        });
        self.done += 1;
        (self.progress)(self.done);
        Ok(())
    }
}

/// A ZIP made on Unix can give every Windows binary mode 0644. Only a regular file
/// already admitted by the ZIP reader reaches this check (D-F04-50).
fn zip_program(path: &str, mode: Option<u32>, windows: bool) -> bool {
    mode.is_some_and(|bits| bits & RUNS != 0)
        || ((windows || mode.is_none()) && path.to_ascii_lowercase().ends_with(PROGRAM))
}

/// What a file's mode is reduced to: it runs or it does not, and only its owner may write it.
#[cfg(unix)]
fn permit(path: &Path, executable: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mode = if executable { 0o755 } else { 0o644 };
    fs::set_permissions(path, fs::Permissions::from_mode(mode))
}

/// On a system whose files have no such bit, nothing is kept of a mode.
#[cfg(not(unix))]
#[allow(clippy::unnecessary_wraps)]
fn permit(_: &Path, _: bool) -> std::io::Result<()> {
    Ok(())
}

/// A failure of the disk, or of the archive's own bytes, while an entry was written.
fn written(index: u64, error: &std::io::Error) -> Refusal {
    match error.kind() {
        std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded => Refusal::new(
            ActionCode::DiskFull,
            "the volume ran out of space while unpacking",
        ),
        std::io::ErrorKind::InvalidData
        | std::io::ErrorKind::InvalidInput
        | std::io::ErrorKind::UnexpectedEof => {
            Refusal::entry(index, "bytes the archive's format does not allow")
        }
        kind if kind == TOO_LARGE => Refusal::entry(index, LARGER),
        other => Refusal::new(
            ActionCode::WriteFailed,
            format!("entry {index} could not be written: {other}"),
        ),
    }
}

fn unpack_zip(archive: &Path, unpacker: &mut Unpacker<'_>) -> Result<(), Refusal> {
    let refused = |why: String| Refusal::new(ActionCode::UnpackRefused, why);
    let mut file = fs::File::open(archive)
        .map_err(|error| Refusal::new(ActionCode::WriteFailed, error.kind().to_string()))?;
    let entries = zip::directory(&mut file, unpacker.entries).map_err(refused)?;
    for (entry, index) in entries.iter().zip(1_u64..) {
        let kind = entry.mode.map_or(0, |mode| mode & KIND);
        let folder = entry.name.ends_with('/') || kind == FOLDER;
        if entry.encrypted {
            return Err(Refusal::entry(index, "an encrypted entry"));
        }
        if kind == LINK {
            return Err(Refusal::entry(index, "a link"));
        }
        if kind != 0 && kind != REGULAR && kind != FOLDER {
            return Err(Refusal::entry(index, "a device or another special file"));
        }
        if !folder && !entry.is_readable() {
            return Err(Refusal::entry(
                index,
                "a compression this build does not read",
            ));
        }
        let Some(path) = unpacker.admit(index, &entry.name, folder)? else {
            continue;
        };
        if folder {
            unpacker.folder(index, &path)?;
        } else {
            let stated = Stated {
                size: entry.size,
                crc32: Some(entry.crc32),
            };
            let mut bytes =
                zip::open(&mut file, entry).map_err(|why| Refusal::entry(index, &why))?;
            let executable = zip_program(&path, entry.mode, cfg!(windows));
            unpacker.file(index, &path, executable, &mut bytes, Some(&stated))?;
        }
    }
    Ok(())
}

/// What a refusal says of a compressed stream that asks for more memory than Fire decodes with.
const LARGER: &str = "a compressed stream that asks for more memory than Fire decodes with";

/// The tar layer's refusal of bytes it could not read: the decoder's reason where it has one.
fn damaged(error: &std::io::Error) -> Refusal {
    if error.kind() == TOO_LARGE {
        Refusal::new(ActionCode::UnpackRefused, LARGER)
    } else {
        Refusal::new(ActionCode::UnpackRefused, "the archive could not be read")
    }
}

/// A tarball in one of the three compressions a pin may state. Every refusal of an entry is
/// the tar layer's and the same for all three; only the decoder under it differs.
fn unpack_tar(
    archive: &Path,
    format: &str,
    limits: &Limits,
    unpacker: &mut Unpacker<'_>,
) -> Result<(), Refusal> {
    let file = fs::File::open(archive)
        .map_err(|error| Refusal::new(ActionCode::WriteFailed, error.kind().to_string()))?;
    let decoded: Box<dyn Read> = match format {
        TAR_GZ => Box::new(flate2::read::GzDecoder::new(file)),
        TAR_ZST => Box::new(streams::ZstdFrames::new(file, limits.unpack_window_bytes)),
        _ => Box::new(streams::xz_streams(file, limits.unpack_window_bytes)),
    };
    let mut archive = tar::Archive::new(decoded);
    let mut entries = archive.entries().map_err(|error| damaged(&error))?;
    for (entry, index) in entries.by_ref().zip(1_u64..) {
        let mut entry = entry.map_err(|error| damaged(&error))?;
        let kind = entry.header().entry_type();
        let folder = kind.is_dir();
        // A symbolic link to a file beside it is made once every file is written; any other
        // link, and every hard link, is refused (D-F04-98).
        if kind.is_symlink() {
            let target = entry
                .link_name_bytes()
                .and_then(|bytes| std::str::from_utf8(&bytes).ok().map(str::to_owned))
                .filter(|target| beside(target))
                .ok_or_else(|| {
                    Refusal::entry(index, "a link whose target is not a file beside it")
                })?;
            let name = std::str::from_utf8(&entry.path_bytes())
                .map_err(|_| Refusal::entry(index, "a name that is not text"))?
                .to_owned();
            let path = unpacker
                .admit(index, &name, false)?
                .ok_or_else(|| Refusal::entry(index, "a link with no name"))?;
            // A link never takes a file's place, whatever archive holds it (D-F04-170).
            if unpacker.origin.contains_key(&path) {
                return Err(Refusal::entry(index, "a link in the place of a file"));
            }
            unpacker.links.push(Link {
                archive: unpacker.archive,
                index,
                path,
                target,
            });
            continue;
        }
        if kind.is_hard_link() {
            return Err(Refusal::entry(index, "a link"));
        }
        if kind.is_character_special() || kind.is_block_special() || kind.is_fifo() {
            return Err(Refusal::entry(index, "a device or another special file"));
        }
        if !folder && !kind.is_file() {
            return Err(Refusal::entry(
                index,
                "an entry of a kind that is not unpacked",
            ));
        }
        let name = std::str::from_utf8(&entry.path_bytes())
            .map_err(|_| Refusal::entry(index, "a name that is not text"))?
            .to_owned();
        let mode = entry.header().mode().map_err(|error| damaged(&error))?;
        let Some(path) = unpacker.admit(index, &name, folder)? else {
            continue;
        };
        if folder {
            unpacker.folder(index, &path)?;
        } else {
            unpacker.file(index, &path, mode & RUNS != 0, &mut entry, None)?;
        }
    }
    // The tar layer stops at its end-of-archive blocks. What the file holds after them is
    // read to its end too, so that a frame cut short or bytes that are no frame are found
    // there and not taken for the end of the archive. A tarball's last record is padded with
    // zeros, and that is all it may hold there, up to a bound.
    let mut rest = archive
        .into_inner()
        .take(limits.unpack_trailing_bytes.saturating_add(1));
    let mut padding = Zeros(0, true);
    std::io::copy(&mut rest, &mut padding).map_err(|error| damaged(&error))?;
    if !padding.1 || padding.0 > limits.unpack_trailing_bytes {
        return Err(Refusal::new(
            ActionCode::UnpackRefused,
            "the archive holds bytes after its end",
        ));
    }
    Ok(())
}

/// Counts bytes, and whether every one was nought.
struct Zeros(u64, bool);

impl Write for Zeros {
    fn write(&mut self, block: &[u8]) -> std::io::Result<usize> {
        self.0 += block.len() as u64;
        self.1 &= block.iter().all(|byte| *byte == 0);
        Ok(block.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Unpacks the stored `archive` of `pin` into `temp`, writes the manifest there, and renames
/// `temp` to `dest`. On any refusal `temp` is removed and `dest` was never made.
///
/// The format is the pin's own statement and is never guessed from an address or from the
/// file's first bytes. What the archive may give is bounded by signed data where the pin
/// states it (`entries`, `unpacked_bytes`), and by [`Limits`] where it does not.
#[cfg(test)]
pub(crate) fn unpack(
    archive: &Path,
    pin: &ArtifactPin,
    dest: &Path,
    temp: &Path,
    limits: &Limits,
    cancel: &Cancel,
    progress: &mut dyn FnMut(u64),
) -> Result<UnpackManifest, Refusal> {
    unpack_all(
        &[(archive.to_path_buf(), pin)],
        dest,
        temp,
        limits,
        cancel,
        progress,
    )
}

/// Unpacks the stored `archives`, each with its pin, in order, into `temp` as one unpack, writes
/// one manifest there, and renames `temp` to `dest` (D-F04-106). Every rule of one archive holds
/// across them: a name an earlier archive's entry has, or has but for letter case, is refused,
/// so no archive writes over another. On any refusal `temp` is removed and `dest` was never made.
///
/// What the archives may give together is bounded by what their pins state (`entries`,
/// `unpacked_bytes`), summed, and by [`Limits`] where a pin states nothing.
#[cfg(test)]
pub(crate) fn unpack_all(
    archives: &[(PathBuf, &ArtifactPin)],
    dest: &Path,
    temp: &Path,
    limits: &Limits,
    cancel: &Cancel,
    progress: &mut dyn FnMut(u64),
) -> Result<UnpackManifest, Refusal> {
    unpack_placed(archives, None, dest, temp, limits, cancel, progress)
}

/// [`unpack_all`], with each further archive's one folder unpacked into `also_into`, a folder
/// of the destination relative to it (`""` is the destination itself), its own name dropped
/// (D-F04-120). An entry of a further archive outside its one folder is refused.
#[cfg(test)]
pub(crate) fn unpack_placed(
    archives: &[(PathBuf, &ArtifactPin)],
    also_into: Option<&str>,
    dest: &Path,
    temp: &Path,
    limits: &Limits,
    cancel: &Cancel,
    progress: &mut dyn FnMut(u64),
) -> Result<UnpackManifest, Refusal> {
    unpack_laid(
        archives,
        &Layout {
            also_into,
            ..Layout::default()
        },
        dest,
        temp,
        limits,
        cancel,
        progress,
    )
}

/// Unpacks the stored `archives`, each with its pin, in order, into `temp` as one unpack laid
/// out as `layout` says, writes one manifest there, and renames `temp` to `dest`.
///
/// The last `layout.over` archives are laid over what the others unpacked (D-F04-170): an entry
/// of one whose name is exactly the name of a file already written takes that file's place, and
/// an entry whose name is new is written as any entry is. A folder in the place of a file, a
/// file in the place of a folder, a link on either side, a name that differs only in letter
/// case and a name the archive itself holds twice are refused. With `layout.drop_top_folder`
/// the first archive must hold exactly one folder at its top and nothing beside it, and that
/// folder's name is dropped (D-F04-171); an archive of no entry holds no such folder.
// One unpack in its order — the pins, the bounds, every archive, the links, the manifest, the
// rename — in one place, so that "whole or not at all" is read in one function.
#[allow(clippy::too_many_lines)]
pub(crate) fn unpack_laid(
    archives: &[(PathBuf, &ArtifactPin)],
    layout: &Layout<'_>,
    dest: &Path,
    temp: &Path,
    limits: &Limits,
    cancel: &Cancel,
    progress: &mut dyn FnMut(u64),
) -> Result<UnpackManifest, Refusal> {
    let also_into = layout.also_into;
    // The archives laid over the others are the last ones, and never the first.
    let Some(over_from) = archives
        .len()
        .checked_sub(layout.over)
        // An unpack of no archive at all is refused below, for that.
        .filter(|from| *from >= 1 || archives.is_empty())
    else {
        return Err(Refusal::new(
            ActionCode::RecipeInvalid,
            "more archives are laid over the others than the unpack has beside its first",
        ));
    };
    let refused =
        |error: &std::io::Error| Refusal::new(ActionCode::WriteFailed, error.kind().to_string());
    let Some((_, first)) = archives.first() else {
        return Err(Refusal::new(
            ActionCode::RecipeInvalid,
            "no archive to unpack",
        ));
    };
    let mut formats = Vec::with_capacity(archives.len());
    let mut digests = Vec::with_capacity(archives.len());
    for (_, pin) in archives {
        let Some(format) = pin.format.as_deref() else {
            return Err(Refusal::new(
                ActionCode::FormatNotStated,
                format!("the pin `{}` states no format", pin.id),
            ));
        };
        formats.push(format);
        digests.push(
            pin.sha256.parse::<Sha256Hex>().map_err(|_| {
                Refusal::new(ActionCode::RecipeInvalid, "the pin states no SHA-256")
            })?,
        );
    }
    // A folder an earlier attempt left half-made is not something to add to.
    if fs::symlink_metadata(temp).is_ok() {
        fire_state::atomic::remove_folder(temp).map_err(|error| refused(&error))?;
    }
    fs::create_dir_all(temp).map_err(|error| refused(&error))?;
    let entries = archives
        .iter()
        .map(|(_, pin)| pin.entries.unwrap_or(limits.unpack_entries))
        .fold(0_u64, u64::saturating_add)
        .min(limits.unpack_entries);
    let room = archives
        .iter()
        .map(|(_, pin)| {
            pin.unpacked_bytes
                .unwrap_or_else(|| pin.bytes.saturating_mul(limits.unpack_ratio))
        })
        .fold(0_u64, u64::saturating_add);
    let mut unpacker = Unpacker {
        temp,
        cancel,
        entries,
        room,
        spelled: BTreeMap::new(),
        files: Vec::new(),
        made_links: Vec::new(),
        links: Vec::new(),
        archive: 0,
        origin: BTreeMap::new(),
        also_into: also_into.map(str::to_owned),
        top: None,
        over_from,
        drop_top: layout.drop_top_folder,
        done: 0,
        progress,
    };
    let mut written = Ok(());
    for (position, ((archive, _), format)) in archives.iter().zip(&formats).enumerate() {
        unpacker.archive = position;
        unpacker.top = None;
        let one = match *format {
            ZIP => unpack_zip(archive, &mut unpacker),
            SEVEN_ZIP => seven::unpack(archive, limits, &mut unpacker),
            TAR_GZ | TAR_ZST | TAR_XZ => unpack_tar(archive, format, limits, &mut unpacker),
            other => Err(Refusal::new(
                ActionCode::StepKindNotBuilt,
                format!("an archive of format `{other}` is not unpacked by this build"),
            )),
        }
        .and_then(|()| unpacker.topped());
        // An entry of a further archive is named by its archive and its position in it.
        if let Err(mut refusal) = one {
            if position > 0 {
                refusal.detail = format!("archive {}, {}", position + 1, refusal.detail);
            }
            written = Err(refusal);
            break;
        }
    }
    let written = written.and_then(|()| unpacker.link());
    let mut files = std::mem::take(&mut unpacker.files);
    files.sort_by(|a, b| a.path.cmp(&b.path));
    let mut links = std::mem::take(&mut unpacker.made_links);
    links.sort_by(|a, b| a.path.cmp(&b.path));
    let (beside, over_sha256) = digests.split_at(over_from);
    let Some((artifact_sha256, also_sha256)) = beside.split_first() else {
        return Err(Refusal::new(
            ActionCode::RecipeInvalid,
            "no archive to unpack",
        ));
    };
    let manifest = UnpackManifest {
        artifact: fire_types::KbRef::from(first.id.as_str()),
        artifact_sha256: artifact_sha256.clone(),
        also_sha256: also_sha256.to_vec(),
        also_into: also_into.map(str::to_owned),
        over_sha256: over_sha256.to_vec(),
        drop_top_folder: layout.drop_top_folder,
        files,
        links,
    };
    let placed = written.and_then(|()| {
        let bytes = serde_json::to_vec_pretty(&manifest)
            .map_err(|error| Refusal::new(ActionCode::WriteFailed, error.to_string()))?;
        fs::write(temp.join(MANIFEST), bytes).map_err(|error| refused(&error))?;
        fs::rename(temp, dest).map_err(|error| refused(&error))
    });
    match placed {
        Ok(()) => Ok(manifest),
        Err(refusal) => {
            // Whole or not at all: nothing half-made is left beside the destination.
            let _ = fire_state::atomic::remove_folder(temp);
            Err(refusal)
        }
    }
}

/// Writes the manifest of a folder Fire built that holds programs — a Python environment (spec
/// F04, D-F04-151; F10, D-F10-79) — in the unpack's format: every file under `folder` with its
/// size and SHA-256, sorted by path, each of `programs` (paths relative to `folder`, with
/// forward slashes) marked as a program, and `made_from` — the input that says which folder this
/// is, an environment's lock — as its `artifact`. F10's check then finds a program of it as it
/// finds an unpacked engine's.
///
/// # Errors
///
/// A file that cannot be read, a name that is not text, or a program the folder does not hold.
pub fn write_folder_manifest(
    folder: &Path,
    made_from: (&fire_types::KbRef, &Sha256Hex),
    programs: &[&str],
) -> std::io::Result<UnpackManifest> {
    fn walk(at: &Path, under: &str, files: &mut Vec<(String, PathBuf)>) -> std::io::Result<()> {
        for entry in fs::read_dir(at)? {
            let entry = entry?;
            let name = entry.file_name().into_string().map_err(|_| {
                std::io::Error::new(std::io::ErrorKind::InvalidData, "a name that is not text")
            })?;
            let path = if under.is_empty() {
                name
            } else {
                format!("{under}/{name}")
            };
            let kind = entry.file_type()?;
            if kind.is_dir() {
                walk(&entry.path(), &path, files)?;
            } else if path != MANIFEST {
                files.push((path, entry.path()));
            }
        }
        Ok(())
    }
    let mut found = Vec::new();
    walk(folder, "", &mut found)?;
    found.sort_by(|left, right| left.0.cmp(&right.0));
    for program in programs {
        if !found.iter().any(|(path, _)| path == program) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::NotFound,
                "a program the folder does not hold",
            ));
        }
    }
    let mut files = Vec::with_capacity(found.len());
    for (path, on_disk) in found {
        let sha256 = hash_file(&on_disk)?
            .parse()
            .map_err(|_| std::io::Error::other("a digest that is not one"))?;
        files.push(UnpackedFile {
            bytes: fs::metadata(&on_disk)?.len(),
            sha256,
            executable: programs.contains(&path.as_str()),
            path,
        });
    }
    let manifest = UnpackManifest {
        artifact: made_from.0.clone(),
        artifact_sha256: made_from.1.clone(),
        also_sha256: Vec::new(),
        also_into: None,
        over_sha256: Vec::new(),
        drop_top_folder: false,
        files,
        // A folder Fire built holds no link: an environment's is refused if it does
        // (D-F04-165).
        links: Vec::new(),
    };
    let bytes = serde_json::to_vec_pretty(&manifest).map_err(std::io::Error::other)?;
    fs::write(folder.join(MANIFEST), bytes)?;
    Ok(manifest)
}

#[cfg(test)]
mod folder_manifest {
    use fire_state::{RelPath, StateDir};

    use super::*;

    /// Spec F04 A-F04-70 (D-F04-151): a folder written as an environment's is given a manifest
    /// that marks its interpreter as a program, which F10's check accepts; one byte of the
    /// interpreter changed is a mismatch.
    #[test]
    fn an_environments_interpreter_is_a_program_of_its_manifest() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("envs").join("py");
        fs::create_dir_all(folder.join("bin")).unwrap();
        fs::create_dir_all(folder.join("lib").join("site")).unwrap();
        let interpreter = if cfg!(windows) {
            "bin/python.exe"
        } else {
            "bin/python"
        };
        let program = fire_standin_engine::binary();
        fs::copy(&program, folder.join(interpreter)).unwrap();
        fs::write(folder.join("lib/site/module.py"), b"print('hello')\n").unwrap();
        let lock: Sha256Hex = "a".repeat(64).parse().unwrap();
        let manifest = write_folder_manifest(
            &folder,
            (&fire_types::KbRef::from("lock.example"), &lock),
            &[interpreter],
        )
        .unwrap();
        assert_eq!(
            manifest
                .files
                .iter()
                .map(|file| (file.path.as_str(), file.executable))
                .collect::<Vec<_>>(),
            [(interpreter, true), ("lib/site/module.py", false)]
        );
        assert!(folder.join(MANIFEST).is_file());
        let dir = StateDir::new(root.path());
        let place = RelPath::new("envs/py").unwrap();
        fire_engines::VerifiedProgram::verify(&dir, &place, &manifest, interpreter).unwrap();
        // A module is no program; one byte of the interpreter changed is a mismatch.
        assert!(
            fire_engines::VerifiedProgram::verify(&dir, &place, &manifest, "lib/site/module.py")
                .is_err()
        );
        let mut bytes = fs::read(folder.join(interpreter)).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 1;
        fs::write(folder.join(interpreter), bytes).unwrap();
        assert!(
            fire_engines::VerifiedProgram::verify(&dir, &place, &manifest, interpreter).is_err()
        );
        // A program the folder does not hold is refused, and nothing is written for it.
        assert!(
            write_folder_manifest(
                &folder,
                (&fire_types::KbRef::from("lock.example"), &lock),
                &["bin/absent"],
            )
            .is_err()
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cross_built_zip_keeps_windows_programs_without_changing_unix_modes() {
        let data = Some(0o100_644);
        assert!(zip_program("bin/server.ExE", data, true));
        assert!(!zip_program("bin/server.ExE", data, false));
        for windows in [false, true] {
            for name in [
                "server.exe.cmd",
                "server.bat",
                "server.dll",
                "server.exe/data",
            ] {
                assert!(!zip_program(name, data, windows));
                assert!(!zip_program(name, None, windows));
            }
            assert!(zip_program("server.exe", None, windows));
            assert!(zip_program("bin/server", Some(0o100_755), windows));
        }
    }

    #[test]
    fn a_name_is_a_path_inside_the_folder_or_it_is_refused() {
        for (name, path) in [
            ("bin/tool", Some("bin/tool")),
            ("./bin/tool", Some("bin/tool")),
            ("bin/", Some("bin")),
            ("./", None),
            (".", None),
            ("a..b/c", Some("a..b/c")),
        ] {
            assert_eq!(clean(name), Ok(path.map(str::to_owned)), "{name}");
        }
        for refused in [
            "/etc/x",
            "../x",
            "a/../x",
            "a//x",
            "a/./x",
            "a\\x",
            "C:/x",
            "a/x:stream",
            "a/con",
            "a/NUL.txt",
            "a/x.",
            "a/x ",
            "a/x?",
            "a/x\ny",
        ] {
            assert!(clean(refused).is_err(), "{refused:?} was accepted");
        }
    }

    #[test]
    fn the_folder_an_unpack_works_in_is_beside_its_destination() {
        assert_eq!(
            temp_of("engines/example/b1"),
            "engines/example/b1.fire-unpacking"
        );
    }
}

/// Archives made up inside the test, and what an unpack makes of them.
#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::too_many_lines,
    clippy::needless_pass_by_value,
    clippy::type_complexity
)]
mod archives {
    use super::*;
    use serde_json::json;

    /// One entry of a made-up zip archive.
    #[derive(Clone)]
    struct Zipped {
        name: &'static str,
        bytes: Vec<u8>,
        /// A mode, as a system that has one states it. `None`: the archive states none.
        mode: Option<u32>,
        deflate: bool,
        encrypted: bool,
        /// A checksum that is not the bytes' own.
        wrong_checksum: bool,
    }

    fn zipped(name: &'static str, bytes: &[u8]) -> Zipped {
        Zipped {
            name,
            bytes: bytes.to_vec(),
            mode: None,
            deflate: true,
            encrypted: false,
            wrong_checksum: false,
        }
    }

    fn zip_of(entries: &[Zipped]) -> Vec<u8> {
        let mut out: Vec<u8> = Vec::new();
        let mut directory: Vec<u8> = Vec::new();
        for entry in entries {
            let offset = u32::try_from(out.len()).unwrap();
            let (method, body) = if entry.deflate {
                let mut encoder =
                    flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(&entry.bytes).unwrap();
                (8_u16, encoder.finish().unwrap())
            } else {
                (0_u16, entry.bytes.clone())
            };
            let checksum = crc32fast::hash(&entry.bytes) ^ u32::from(entry.wrong_checksum);
            let flags = u16::from(entry.encrypted);
            let name = entry.name.as_bytes();
            let sizes = [
                u32::try_from(body.len()).unwrap(),
                u32::try_from(entry.bytes.len()).unwrap(),
            ];
            // The record before the entry's bytes.
            out.extend(0x0403_4b50_u32.to_le_bytes());
            out.extend(20_u16.to_le_bytes());
            out.extend(flags.to_le_bytes());
            out.extend(method.to_le_bytes());
            out.extend([0_u8; 4]);
            out.extend(checksum.to_le_bytes());
            out.extend(sizes[0].to_le_bytes());
            out.extend(sizes[1].to_le_bytes());
            out.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
            out.extend(0_u16.to_le_bytes());
            out.extend(name);
            out.extend(&body);
            // Its entry in the directory.
            let made_on: u16 = if entry.mode.is_some() { 3 << 8 } else { 0 };
            directory.extend(0x0201_4b50_u32.to_le_bytes());
            directory.extend((made_on | 0x14).to_le_bytes());
            directory.extend(20_u16.to_le_bytes());
            directory.extend(flags.to_le_bytes());
            directory.extend(method.to_le_bytes());
            directory.extend([0_u8; 4]);
            directory.extend(checksum.to_le_bytes());
            directory.extend(sizes[0].to_le_bytes());
            directory.extend(sizes[1].to_le_bytes());
            directory.extend(u16::try_from(name.len()).unwrap().to_le_bytes());
            directory.extend([0_u8; 8]);
            directory.extend((entry.mode.unwrap_or(0) << 16).to_le_bytes());
            directory.extend(offset.to_le_bytes());
            directory.extend(name);
        }
        let count = u16::try_from(entries.len()).unwrap();
        let at = u32::try_from(out.len()).unwrap();
        let length = u32::try_from(directory.len()).unwrap();
        out.extend(directory);
        out.extend(0x0605_4b50_u32.to_le_bytes());
        out.extend([0_u8; 4]);
        out.extend(count.to_le_bytes());
        out.extend(count.to_le_bytes());
        out.extend(length.to_le_bytes());
        out.extend(at.to_le_bytes());
        out.extend(0_u16.to_le_bytes());
        out
    }

    /// One entry of a made-up tar archive: its name as raw bytes, so that a name the
    /// library would refuse to write can still be written.
    struct Tarred {
        name: &'static str,
        bytes: &'static [u8],
        kind: tar::EntryType,
        mode: u32,
        /// What a link names, written as raw bytes too. Empty: nothing is written.
        link: &'static str,
    }

    fn tarred(name: &'static str, bytes: &'static [u8], mode: u32) -> Tarred {
        Tarred {
            name,
            bytes,
            kind: tar::EntryType::Regular,
            mode,
            link: "",
        }
    }

    /// The three compressions a tarball may come in.
    const TARS: [&str; 3] = [TAR_GZ, TAR_ZST, TAR_XZ];

    /// A tarball's bytes before compression.
    fn tar_of(entries: &[Tarred]) -> Vec<u8> {
        let mut builder = tar::Builder::new(Vec::new());
        for entry in entries {
            let mut header = tar::Header::new_gnu();
            header.as_old_mut().name[..entry.name.len()].copy_from_slice(entry.name.as_bytes());
            header.set_entry_type(entry.kind);
            header.as_old_mut().linkname[..entry.link.len()].copy_from_slice(entry.link.as_bytes());
            header.set_mode(entry.mode);
            header.set_size(entry.bytes.len() as u64);
            header.set_cksum();
            builder.append(&header, entry.bytes).unwrap();
        }
        builder.into_inner().unwrap()
    }

    /// `bytes` compressed as `format` says: one gzip stream, one zstd frame, one xz stream.
    fn compressed(format: &str, bytes: &[u8]) -> Vec<u8> {
        match format {
            TAR_GZ => {
                let mut encoder =
                    flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
                encoder.write_all(bytes).unwrap();
                encoder.finish().unwrap()
            }
            TAR_ZST => ruzstd::encoding::compress_to_vec(
                bytes,
                ruzstd::encoding::CompressionLevel::Fastest,
            ),
            TAR_XZ => {
                let mut writer =
                    lzma_rust2::XzWriter::new(Vec::new(), lzma_rust2::XzOptions::with_preset(1))
                        .unwrap();
                writer.write_all(bytes).unwrap();
                writer.finish().unwrap()
            }
            other => panic!("not a tarball: {other}"),
        }
    }

    fn tarball_of(format: &str, entries: &[Tarred]) -> Vec<u8> {
        compressed(format, &tar_of(entries))
    }

    fn tar_gz_of(entries: &[Tarred]) -> Vec<u8> {
        tarball_of(TAR_GZ, entries)
    }

    fn pin(format: Option<&str>, archive: &[u8], more: serde_json::Value) -> ArtifactPin {
        let mut pin = json!({
            "id": "example.archive", "kind": "engine-archive",
            "urls": ["https://example.org/files/archive.bin"],
            "bytes": archive.len(), "sha256": hex(&Sha256::digest(archive)),
            "licence": "MIT", "supply_chain": "hashed-archive"
        });
        if let Some(format) = format {
            pin["format"] = json!(format);
        }
        for (key, value) in more.as_object().unwrap() {
            pin[key] = value.clone();
        }
        serde_json::from_value(pin).unwrap()
    }

    /// Unpacks `archive` in a folder of its own, and says what was left in that folder
    /// besides the archive.
    fn attempt(
        pin: &ArtifactPin,
        archive: &[u8],
        limits: &Limits,
        cancel_after: Option<u64>,
    ) -> (
        Result<UnpackManifest, Refusal>,
        tempfile::TempDir,
        Vec<String>,
    ) {
        let folder = tempfile::tempdir().unwrap();
        let stored = folder.path().join("archive");
        fs::write(&stored, archive).unwrap();
        let (dest, temp) = (
            folder.path().join("made"),
            folder.path().join("made.fire-unpacking"),
        );
        let cancel = Cancel::new();
        let result = unpack(&stored, pin, &dest, &temp, limits, &cancel, &mut |done| {
            if cancel_after == Some(done) {
                cancel.set();
            }
        });
        let mut left: Vec<String> = fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| name != "archive")
            .collect();
        left.sort();
        (result, folder, left)
    }

    fn seven_archive(methods: &[sevenz_rust2::EncoderMethod], names: &[&str]) -> Vec<u8> {
        use sevenz_rust2::{ArchiveEntry, ArchiveWriter, EncoderConfiguration};
        let mut writer = ArchiveWriter::new(std::io::Cursor::new(Vec::new())).unwrap();
        writer.set_content_methods(
            methods
                .iter()
                .copied()
                .map(EncoderConfiguration::new)
                .collect(),
        );
        for name in names {
            if name.ends_with('/') {
                writer
                    .push_archive_entry(ArchiveEntry::new_directory(name), None::<&[u8]>)
                    .unwrap();
            } else {
                writer
                    .push_archive_entry(
                        ArchiveEntry::new_file(name),
                        Some(b"test bytes".as_slice()),
                    )
                    .unwrap();
            }
        }
        writer.finish().unwrap().into_inner()
    }

    #[test]
    fn seven_zip_reads_an_independent_archive_with_an_empty_file() {
        // A 14-byte "small archive\n" file, an empty file and their parent directory,
        // written with bsdtar --format=7zip -cf tiny.7z bin. No external program at test time.
        let archive = include_bytes!("../../tests/golden/tiny.7z");
        let pin = pin(
            Some("7z"),
            archive,
            json!({"entries":3,"unpacked_bytes":14}),
        );
        let (result, folder, _) = attempt(&pin, archive, &Limits::default(), None);
        assert_eq!(result.unwrap().files.len(), 2);
        let bin = folder.path().join("made/bin");
        assert_eq!(
            fs::read(bin.join("sample.txt")).unwrap(),
            b"small archive\n"
        );
        assert_eq!(fs::metadata(bin.join("empty.txt")).unwrap().len(), 0);
    }

    #[test]
    fn seven_zip_is_selectable_and_uses_the_shared_manifest() {
        use sevenz_rust2::EncoderMethod as M;
        assert!(
            crate::select::Capabilities::m3()
                .archive_formats
                .iter()
                .any(|f| f == "7z")
        );
        for method in [M::COPY, M::LZMA, M::LZMA2] {
            let archive = seven_archive(&[method], &["bin/", "bin/tool.exe", "README"]);
            let pin = pin(
                Some("7z"),
                &archive,
                json!({"entries":3,"unpacked_bytes":20}),
            );
            let (result, folder, left) = attempt(&pin, &archive, &Limits::default(), None);
            let manifest = result.unwrap();
            assert_eq!(left, ["made"]);
            assert_eq!(manifest.files.len(), 2);
            assert!(
                manifest
                    .files
                    .iter()
                    .any(|f| f.path == "bin/tool.exe" && f.executable)
            );
            let dest = folder.path().join("made");
            assert_eq!(fs::read(dest.join("bin/tool.exe")).unwrap(), b"test bytes");
            assert!(dest.join(MANIFEST).is_file());
        }
    }

    #[test]
    fn seven_zip_reads_solid_blocks_and_allows_only_the_two_branch_filters() {
        use sevenz_rust2::{
            ArchiveEntry, ArchiveWriter, EncoderConfiguration, EncoderMethod as M, SourceReader,
        };
        for branch in [M::BCJ_X86_FILTER, M::BCJ_ARM64_FILTER, M::BCJ_ARM_FILTER] {
            let mut writer = ArchiveWriter::new(std::io::Cursor::new(Vec::new())).unwrap();
            writer.set_content_methods(vec![
                EncoderConfiguration::new(M::LZMA2),
                EncoderConfiguration::new(branch),
            ]);
            writer
                .push_archive_entries(
                    vec![ArchiveEntry::new_file("a"), ArchiveEntry::new_file("b")],
                    vec![
                        SourceReader::new(b"first bytes".as_slice()),
                        SourceReader::new(b"last bytes".as_slice()),
                    ],
                )
                .unwrap();
            let archive = writer.finish().unwrap().into_inner();
            let pin = pin(Some("7z"), &archive, json!({}));
            let (result, folder, left) = attempt(&pin, &archive, &Limits::default(), None);
            if branch == M::BCJ_ARM_FILTER {
                let refusal = result.unwrap_err();
                assert_eq!(refusal.code, ActionCode::UnpackRefused);
                assert!(refusal.detail.contains("method"));
                assert_eq!(left, Vec::<String>::new());
            } else {
                assert_eq!(result.unwrap().files.len(), 2);
                assert_eq!(
                    fs::read(folder.path().join("made/a")).unwrap(),
                    b"first bytes"
                );
                assert_eq!(
                    fs::read(folder.path().join("made/b")).unwrap(),
                    b"last bytes"
                );
            }
        }
    }

    #[test]
    fn seven_zip_checks_the_directory_and_leaves_no_partial_destination() {
        use sevenz_rust2::EncoderMethod as M;
        let archive = seven_archive(&[M::COPY], &["one", "two"]);
        let small = Limits {
            unpack_window_bytes: 0,
            ..Limits::default()
        };
        for (limits, more) in [
            (small, json!({})),
            (Limits::default(), json!({"entries": 1})),
            (Limits::default(), json!({"unpacked_bytes": 19})),
        ] {
            let pin = pin(Some("7z"), &archive, more);
            // The limit should stop the job before the first progress callback can cancel.
            let (result, _folder, left) = attempt(&pin, &archive, &limits, Some(1));
            assert_eq!(result.unwrap_err().code, ActionCode::UnpackRefused);
            assert_eq!(left, Vec::<String>::new());
        }
        let pin = pin(Some("7z"), &archive, json!({}));
        let (result, _folder, left) = attempt(&pin, &archive, &Limits::default(), Some(1));
        assert_eq!(result.unwrap_err().code, ActionCode::Cancelled);
        assert_eq!(left, Vec::<String>::new());
    }

    #[test]
    fn seven_zip_applies_the_same_path_checks_and_verifies_data() {
        use sevenz_rust2::EncoderMethod as M;
        let mut damaged = seven_archive(&[M::COPY], &["private"]);
        let position = damaged
            .windows(10)
            .position(|w| w == b"test bytes")
            .unwrap();
        damaged[position] ^= 1;
        for archive in [
            damaged,
            b"not an archive".to_vec(),
            seven_archive(&[M::COPY], &["private", "PRIVATE"]),
            seven_archive(&[M::COPY], &["private/../entry"]),
            seven_archive(&[M::COPY], &[MANIFEST]),
        ] {
            let pin = pin(Some("7z"), &archive, json!({}));
            let (result, _folder, left) = attempt(&pin, &archive, &Limits::default(), None);
            let refusal = result.unwrap_err();
            assert_eq!(refusal.code, ActionCode::UnpackRefused);
            assert!(!refusal.detail.to_lowercase().contains("private"));
            assert_eq!(left, Vec::<String>::new());
        }
    }

    #[test]
    fn every_format_unpacks_whole_with_its_manifest() {
        let program = b"a program's bytes";
        let notes = b"read me";
        let data = vec![5_u8; 3000];
        // A zip made on a system whose files have no mode: only a program's name says it may
        // be run. One entry is stored as it is, the others are compressed.
        let mut readme = zipped("README.txt", notes);
        readme.deflate = false;
        let plain = zip_of(&[
            zipped("bin/", b""),
            zipped("bin/tool.exe", program),
            readme,
            zipped("lib/data.bin", &data),
        ]);
        // A cross-built Windows ZIP can carry Unix modes, including 0644 on its program.
        let mut runs = zipped("bin/tool", program);
        runs.mode = Some(0o100_755);
        let mut reads = zipped("bin/tool.exe", program);
        reads.mode = Some(0o100_644);
        let with_modes = zip_of(&[runs, reads]);
        let tarball = tar_gz_of(&[
            Tarred {
                name: "./",
                bytes: b"",
                kind: tar::EntryType::Directory,
                mode: 0o755,
                link: "",
            },
            Tarred {
                name: "./bin/",
                bytes: b"",
                kind: tar::EntryType::Directory,
                mode: 0o755,
                link: "",
            },
            tarred("./bin/tool", program, 0o755),
            tarred("./README.txt", notes, 0o644),
        ]);

        let tree = || {
            [
                Tarred {
                    name: "./bin/",
                    bytes: b"",
                    kind: tar::EntryType::Directory,
                    mode: 0o755,
                    link: "",
                },
                tarred("./bin/tool", program, 0o755),
                tarred("./README.txt", notes, 0o644),
            ]
        };
        let zstd = tarball_of(TAR_ZST, &tree());
        let xz = tarball_of(TAR_XZ, &tree());

        let cases: [(&str, &[u8], Vec<(&str, usize, bool)>); 5] = [
            (
                ZIP,
                &plain,
                vec![
                    ("README.txt", 7, false),
                    ("bin/tool.exe", 17, true),
                    ("lib/data.bin", 3000, false),
                ],
            ),
            (
                ZIP,
                &with_modes,
                vec![("bin/tool", 17, true), ("bin/tool.exe", 17, cfg!(windows))],
            ),
            (
                TAR_GZ,
                &tarball,
                vec![("README.txt", 7, false), ("bin/tool", 17, true)],
            ),
            (
                TAR_ZST,
                &zstd,
                vec![("README.txt", 7, false), ("bin/tool", 17, true)],
            ),
            (
                TAR_XZ,
                &xz,
                vec![("README.txt", 7, false), ("bin/tool", 17, true)],
            ),
        ];
        for (format, archive, expected) in cases {
            let pin = pin(Some(format), archive, json!({}));
            let (result, folder, left) = attempt(&pin, archive, &Limits::default(), None);
            let manifest = result.unwrap_or_else(|refusal| panic!("{format}: {refusal:?}"));
            assert_eq!(left, ["made"], "{format}: the folder it worked in is gone");
            assert_eq!(manifest.artifact_sha256.as_str(), pin.sha256);
            let listed: Vec<(&str, usize, bool)> = manifest
                .files
                .iter()
                .map(|file| {
                    (
                        file.path.as_str(),
                        usize::try_from(file.bytes).unwrap(),
                        file.executable,
                    )
                })
                .collect();
            assert_eq!(listed, expected, "{format}");
            let dest = folder.path().join("made");
            for file in &manifest.files {
                let on_disk = fs::read(join(&dest, &file.path)).unwrap();
                assert_eq!(hex(&Sha256::digest(&on_disk)), file.sha256.as_str());
            }
            // The manifest is inside the folder, and the folder is what the manifest says.
            let written: UnpackManifest =
                serde_json::from_slice(&fs::read(dest.join(MANIFEST)).unwrap()).unwrap();
            assert_eq!(written, manifest);
            assert_eq!(
                standing(&dest, &pin),
                Standing::InPlace {
                    files: expected.len()
                }
            );
            // One byte of one file changes: it is no longer the folder this unpack makes.
            let first = join(&dest, &manifest.files[0].path);
            let mut bytes = fs::read(&first).unwrap();
            bytes[0] ^= 1;
            fs::write(&first, bytes).unwrap();
            assert!(
                matches!(standing(&dest, &pin), Standing::Changed { ref detail } if detail.contains(&manifest.files[0].path)),
                "a file changed under its manifest is named"
            );
            assert_eq!(
                standing(&folder.path().join("absent"), &pin),
                Standing::Absent
            );
        }
    }

    #[test]
    fn a_hostile_archive_is_refused_by_its_entry_and_leaves_nothing() {
        let fine = || zipped("fine.txt", b"fine");
        let link = |name| {
            let mut entry = zipped(name, b"fine.txt");
            entry.mode = Some(0o120_777);
            entry
        };
        let special = {
            let mut entry = zipped("pipe", b"");
            entry.mode = Some(0o010_644);
            entry
        };
        let secret = {
            let mut entry = zipped("secret.txt", b"x");
            entry.encrypted = true;
            entry
        };
        let damaged = {
            let mut entry = zipped("damaged.txt", b"some bytes");
            entry.wrong_checksum = true;
            entry
        };
        let zips: Vec<(&str, Vec<Zipped>, u64)> = vec![
            (
                "an absolute path",
                vec![fine(), zipped("/outside.txt", b"x")],
                2,
            ),
            ("a `..`", vec![fine(), zipped("../outside.txt", b"x")], 2),
            (
                "a `..` inside",
                vec![zipped("a/../../outside.txt", b"x")],
                1,
            ),
            ("a back slash", vec![zipped("a\\outside.txt", b"x")], 1),
            ("a drive", vec![zipped("C:/outside.txt", b"x")], 1),
            ("a link", vec![fine(), link("shortcut")], 2),
            ("a special file", vec![special], 1),
            (
                "names that differ by case",
                vec![fine(), zipped("FINE.txt", b"x")],
                2,
            ),
            (
                "folders that differ by case",
                vec![zipped("Bin/a", b"x"), zipped("bin/b", b"x")],
                2,
            ),
            (
                "a file where a folder is",
                vec![zipped("a/b", b"x"), zipped("a", b"x")],
                2,
            ),
            ("the same name twice", vec![fine(), fine()], 2),
            ("a reserved name", vec![zipped("lib/NUL.txt", b"x")], 1),
            ("a name that ends in a dot", vec![zipped("lib/x.", b"x")], 1),
            (
                "the manifest's own name",
                vec![fine(), zipped(".fire-manifest.json", b"{}")],
                2,
            ),
            ("an encrypted entry", vec![secret], 1),
            (
                "bytes that are not the directory's",
                vec![fine(), damaged],
                2,
            ),
        ];
        for (what, entries, index) in zips {
            let archive = zip_of(&entries);
            let (result, _folder, left) = attempt(
                &pin(Some(ZIP), &archive, json!({})),
                &archive,
                &Limits::default(),
                None,
            );
            let refusal = result.expect_err(what);
            assert_eq!(refusal.code, ActionCode::UnpackRefused, "{what}");
            assert!(
                refusal.detail.starts_with(&format!("entry {index}: ")),
                "{what}: {}",
                refusal.detail
            );
            // The entry is named by its position, never by its name.
            for entry in &entries {
                let name = entry.name.trim_matches(['/', '.']);
                assert!(
                    name.len() < 4 || !refusal.detail.contains(name),
                    "{what}: the refusal repeats a name out of the archive: {}",
                    refusal.detail
                );
            }
            assert_eq!(left, Vec::<String>::new(), "{what}: something was left");
        }

        let tars: Vec<(&str, Vec<Tarred>, u64)> = vec![
            (
                "an absolute path",
                vec![tarred("/outside.txt", b"x", 0o644)],
                1,
            ),
            (
                "a `..`",
                vec![
                    tarred("fine.txt", b"x", 0o644),
                    tarred("../outside.txt", b"x", 0o644),
                ],
                2,
            ),
            (
                "a link",
                vec![
                    tarred("fine.txt", b"x", 0o644),
                    Tarred {
                        name: "shortcut",
                        bytes: b"",
                        kind: tar::EntryType::Symlink,
                        mode: 0o777,
                        link: "",
                    },
                ],
                2,
            ),
            (
                "a second name for a file",
                vec![Tarred {
                    name: "twin",
                    bytes: b"",
                    kind: tar::EntryType::Link,
                    mode: 0o644,
                    link: "",
                }],
                1,
            ),
            (
                "a special file",
                vec![Tarred {
                    name: "pipe",
                    bytes: b"",
                    kind: tar::EntryType::Fifo,
                    mode: 0o644,
                    link: "",
                }],
                1,
            ),
            (
                "a device",
                vec![Tarred {
                    name: "device",
                    bytes: b"",
                    kind: tar::EntryType::Char,
                    mode: 0o644,
                    link: "",
                }],
                1,
            ),
            (
                "names that differ by case",
                vec![tarred("a.txt", b"x", 0o644), tarred("A.TXT", b"x", 0o644)],
                2,
            ),
            (
                "the manifest's own name",
                vec![tarred("./.fire-manifest.json", b"{}", 0o644)],
                1,
            ),
        ];
        for (what, entries, index) in tars {
            for format in TARS {
                let archive = tarball_of(format, &entries);
                let (result, _folder, left) = attempt(
                    &pin(Some(format), &archive, json!({})),
                    &archive,
                    &Limits::default(),
                    None,
                );
                let refusal = result.expect_err(what);
                assert_eq!(refusal.code, ActionCode::UnpackRefused, "{format}, {what}");
                assert!(
                    refusal.detail.starts_with(&format!("entry {index}: ")),
                    "{format}, {what}: {}",
                    refusal.detail
                );
                assert_eq!(
                    left,
                    Vec::<String>::new(),
                    "{format}, {what}: something was left"
                );
            }
        }
    }

    #[test]
    fn an_archive_past_its_bounds_is_refused() {
        static ZEROES: [u8; 100_000] = [0; 100_000];
        let three = zip_of(&[zipped("a", b"1"), zipped("b", b"2"), zipped("c", b"3")]);
        let big = zip_of(&[zipped("big.bin", &vec![0_u8; 100_000])]);
        let tar_three = tar_gz_of(&[
            tarred("a", b"1", 0o644),
            tarred("b", b"2", 0o644),
            tarred("c", b"3", 0o644),
        ]);
        let tar_big = tar_gz_of(&[tarred("big.bin", &ZEROES, 0o644)]);
        let two_entries = Limits {
            unpack_entries: 2,
            ..Limits::default()
        };
        let cases: Vec<(&str, &str, &[u8], serde_json::Value, Limits)> = vec![
            // More entries than the limit of the mechanism; more than the pin itself states.
            ("the limit, zip", ZIP, &three, json!({}), two_entries),
            ("the limit, tar", TAR_GZ, &tar_three, json!({}), two_entries),
            (
                "the pin's count, zip",
                ZIP,
                &three,
                json!({ "entries": 2 }),
                Limits::default(),
            ),
            (
                "the pin's count, tar",
                TAR_GZ,
                &tar_three,
                json!({ "entries": 2 }),
                Limits::default(),
            ),
            // More bytes than the pin states it unpacks to; and, where it states none, more
            // than the ratio allows: a small archive that unpacks to a hundred thousand bytes.
            (
                "the pin's bytes, zip",
                ZIP,
                &big,
                json!({ "unpacked_bytes": 99_999 }),
                Limits::default(),
            ),
            (
                "the pin's bytes, tar",
                TAR_GZ,
                &tar_big,
                json!({ "unpacked_bytes": 99_999 }),
                Limits::default(),
            ),
            ("the ratio, zip", ZIP, &big, json!({}), Limits::default()),
            (
                "the ratio, tar",
                TAR_GZ,
                &tar_big,
                json!({}),
                Limits::default(),
            ),
        ];
        for (what, format, archive, more, limits) in cases {
            assert!(
                archive.len() * 50 < 100_000 || !what.starts_with("the ratio"),
                "{what}: the archive is small enough for the ratio to be what refuses it"
            );
            let (result, _folder, left) =
                attempt(&pin(Some(format), archive, more), archive, &limits, None);
            let refusal = result.expect_err(what);
            assert_eq!(
                refusal.code,
                ActionCode::UnpackRefused,
                "{what}: {}",
                refusal.detail
            );
            assert_eq!(left, Vec::<String>::new(), "{what}: something was left");
        }
        // The other two compressions are held to the same bounds by the same tar layer.
        for format in [TAR_ZST, TAR_XZ] {
            let three = tarball_of(
                format,
                &[
                    tarred("a", b"1", 0o644),
                    tarred("b", b"2", 0o644),
                    tarred("c", b"3", 0o644),
                ],
            );
            let big = tarball_of(format, &[tarred("big.bin", &ZEROES, 0o644)]);
            let cases: [(&str, &[u8], serde_json::Value, Limits); 4] = [
                ("the limit", &three, json!({}), two_entries),
                (
                    "the pin's count",
                    &three,
                    json!({ "entries": 2 }),
                    Limits::default(),
                ),
                (
                    "the pin's bytes",
                    &big,
                    json!({ "unpacked_bytes": 99_999 }),
                    Limits::default(),
                ),
                // A ratio the archive's own compression is sure to pass, whatever the encoder.
                (
                    "the ratio",
                    &big,
                    json!({}),
                    Limits {
                        unpack_ratio: 2,
                        ..Limits::default()
                    },
                ),
            ];
            for (what, archive, more, limits) in cases {
                assert!(
                    archive.len() as u64 * limits.unpack_ratio < 100_000 || what != "the ratio",
                    "{format}, {what}: the archive is small enough for the ratio to refuse it"
                );
                let (result, _folder, left) =
                    attempt(&pin(Some(format), archive, more), archive, &limits, None);
                let refusal = result.expect_err(what);
                assert_eq!(
                    refusal.code,
                    ActionCode::UnpackRefused,
                    "{format}, {what}: {}",
                    refusal.detail
                );
                assert_eq!(
                    left,
                    Vec::<String>::new(),
                    "{format}, {what}: something was left"
                );
            }
        }
        // Exactly what the pin states is not past it.
        let exact = pin(
            Some(ZIP),
            &big,
            json!({ "unpacked_bytes": 100_000, "entries": 1 }),
        );
        assert!(attempt(&exact, &big, &Limits::default(), None).0.is_ok());
    }

    /// A zstd frame whose header asks for a window of 2^(10 + `exponent`) bytes: the magic
    /// number, a descriptor with no content size, no checksum and no dictionary, the window,
    /// and one raw last block that a decoder bound to a smaller window never reaches.
    fn zstd_frame_asking_for(exponent: u8) -> Vec<u8> {
        let mut frame = 0xFD2F_B528_u32.to_le_bytes().to_vec();
        frame.push(0);
        frame.push(exponent << 3);
        frame.extend([0x19, 0, 0]);
        frame.extend(b"abc");
        frame
    }

    #[test]
    fn a_compressed_stream_is_read_whole_frame_by_frame_and_bounded() {
        let entries = [
            tarred("a.txt", b"the first file", 0o644),
            tarred("b.txt", b"the second file", 0o644),
        ];
        let raw = tar_of(&entries);
        let (front, back) = raw.split_at(raw.len() / 2);
        let listed = |manifest: &UnpackManifest| -> Vec<String> {
            manifest
                .files
                .iter()
                .map(|file| file.path.clone())
                .collect()
        };

        // Several frames, and a skippable frame among them; several streams, with the
        // padding the format allows between two.
        let mut skippable = 0x184D_2A50_u32.to_le_bytes().to_vec();
        skippable.extend(5_u32.to_le_bytes());
        skippable.extend(b"notes");
        let frames = [
            compressed(TAR_ZST, front),
            skippable,
            compressed(TAR_ZST, back),
        ]
        .concat();
        let streams = [
            compressed(TAR_XZ, front),
            vec![0; 4],
            compressed(TAR_XZ, back),
        ]
        .concat();
        for (format, archive) in [(TAR_ZST, &frames), (TAR_XZ, &streams)] {
            let (result, _folder, left) = attempt(
                &pin(Some(format), archive, json!({})),
                archive,
                &Limits::default(),
                None,
            );
            let manifest = result.unwrap_or_else(|refusal| panic!("{format}: {refusal:?}"));
            assert_eq!(listed(&manifest), ["a.txt", "b.txt"], "{format}");
            assert_eq!(left, ["made"], "{format}");
        }

        // What is refused, each leaving nothing behind.
        let whole = |format| compressed(format, &raw);
        let cut = |format| {
            let bytes = whole(format);
            bytes[..bytes.len() - 7].to_vec()
        };
        let trailed = |format| [whole(format), b"junk".to_vec()].concat();
        let past_its_end = |format| {
            let mut bytes = raw.clone();
            bytes.extend(b"x");
            compressed(format, &bytes)
        };
        let much_padding = |format| {
            let mut bytes = raw.clone();
            bytes.extend(vec![0_u8; 4096]);
            compressed(format, &bytes)
        };
        let small_window = Limits {
            unpack_window_bytes: 1 << 12,
            ..Limits::default()
        };
        let little_padding = Limits {
            unpack_trailing_bytes: 1 << 10,
            ..Limits::default()
        };
        let after_its_end = "the archive holds bytes after its end";
        let cases: Vec<(&str, &str, Vec<u8>, Limits, &str)> = vec![
            ("cut short", TAR_ZST, cut(TAR_ZST), Limits::default(), ""),
            ("cut short", TAR_XZ, cut(TAR_XZ), Limits::default(), ""),
            (
                "bytes that are no frame",
                TAR_ZST,
                trailed(TAR_ZST),
                Limits::default(),
                "",
            ),
            (
                "bytes that are no stream",
                TAR_XZ,
                trailed(TAR_XZ),
                Limits::default(),
                "",
            ),
            (
                "a window too large",
                TAR_ZST,
                zstd_frame_asking_for(19),
                Limits::default(),
                LARGER,
            ),
            (
                "a dictionary too large",
                TAR_XZ,
                whole(TAR_XZ),
                small_window,
                LARGER,
            ),
            (
                "a byte after the archive's end",
                TAR_ZST,
                past_its_end(TAR_ZST),
                Limits::default(),
                after_its_end,
            ),
            (
                "a byte after the archive's end",
                TAR_XZ,
                past_its_end(TAR_XZ),
                Limits::default(),
                after_its_end,
            ),
            (
                "more padding than a record holds",
                TAR_GZ,
                much_padding(TAR_GZ),
                little_padding,
                after_its_end,
            ),
            (
                "no frame at all",
                TAR_ZST,
                Vec::new(),
                Limits::default(),
                "",
            ),
        ];
        for (what, format, archive, limits, detail) in cases {
            let (result, _folder, left) = attempt(
                &pin(Some(format), &archive, json!({})),
                &archive,
                &limits,
                None,
            );
            let refusal = result.expect_err(what);
            assert_eq!(
                refusal.code,
                ActionCode::UnpackRefused,
                "{format}, {what}: {}",
                refusal.detail
            );
            assert!(
                refusal.detail.ends_with(detail),
                "{format}, {what}: {}",
                refusal.detail
            );
            assert_eq!(
                left,
                Vec::<String>::new(),
                "{format}, {what}: something was left"
            );
        }
    }

    #[test]
    fn a_link_to_a_file_beside_it_is_unpacked_and_every_other_link_is_refused() {
        let file = |name, bytes| tarred(name, bytes, 0o755);
        let link = |name, target| Tarred {
            name,
            bytes: b"",
            kind: tar::EntryType::Symlink,
            mode: 0o777,
            link: target,
        };
        let library: &[u8] = b"the library's bytes";
        let chain = || {
            vec![
                file("lib/libx.so.1.2.3", library),
                link("lib/libx.so.1", "libx.so.1.2.3"),
                link("lib/libx.so", "libx.so.1"),
            ]
        };
        for format in TARS {
            let archive = tarball_of(format, &chain());
            let (result, folder, left) = attempt(
                &pin(Some(format), &archive, json!({})),
                &archive,
                &Limits::default(),
                None,
            );
            let manifest = result.unwrap_or_else(|refusal| panic!("{format}: {refusal:?}"));
            assert_eq!(left, ["made"], "{format}");
            let dest = folder.path().join("made");
            // Each name reads as the file it ends at.
            for name in ["lib/libx.so", "lib/libx.so.1", "lib/libx.so.1.2.3"] {
                assert_eq!(fs::read(join(&dest, name)).unwrap(), library, "{format}");
            }
            let files: Vec<&str> = manifest.files.iter().map(|f| f.path.as_str()).collect();
            let links: Vec<(&str, &str)> = manifest
                .links
                .iter()
                .map(|link| (link.path.as_str(), link.target.as_str()))
                .collect();
            if cfg!(unix) {
                // A symbolic link is listed as one, with the text it holds — never as the file
                // it names, which a check would find to be no file (D-F04-185).
                assert_eq!(files, ["lib/libx.so.1.2.3"], "{format}");
                assert_eq!(
                    links,
                    [
                        ("lib/libx.so", "libx.so.1"),
                        ("lib/libx.so.1", "libx.so.1.2.3")
                    ],
                    "{format}"
                );
                assert!(
                    fs::symlink_metadata(dest.join("lib/libx.so"))
                        .unwrap()
                        .file_type()
                        .is_symlink()
                );
            } else {
                // A hard link is a file, and is listed as one with the bytes it holds.
                assert_eq!(
                    files,
                    ["lib/libx.so", "lib/libx.so.1", "lib/libx.so.1.2.3"],
                    "{format}"
                );
                assert_eq!(links, [], "{format}");
                for listed in &manifest.files {
                    assert_eq!(listed.sha256, manifest.files[2].sha256, "{format}");
                    assert_eq!(listed.bytes, library.len() as u64);
                    assert!(listed.executable);
                }
            }
            assert_eq!(
                standing(&dest, &pin(Some(format), &archive, json!({}))),
                Standing::InPlace {
                    files: manifest.files.len()
                }
            );
            // In place no longer when a link holds other text (D-F04-185).
            #[cfg(unix)]
            {
                fs::remove_file(dest.join("lib/libx.so")).unwrap();
                std::os::unix::fs::symlink("libx.so.1.2.3", dest.join("lib/libx.so")).unwrap();
                assert_eq!(
                    standing(&dest, &pin(Some(format), &archive, json!({}))),
                    Standing::Changed {
                        detail: "`lib/libx.so` is not the link that was unpacked".to_owned()
                    }
                );
            }
        }

        let folder_entry = Tarred {
            name: "lib/sub/",
            bytes: b"",
            kind: tar::EntryType::Directory,
            mode: 0o755,
            link: "",
        };
        let hard = Tarred {
            name: "lib/b",
            bytes: b"",
            kind: tar::EntryType::Link,
            mode: 0o644,
            link: "lib/a",
        };
        let refused: Vec<(&str, Vec<Tarred>, u64)> = vec![
            (
                "a target with a separator",
                vec![file("lib/a", library), link("lib/b", "../lib/a")],
                2,
            ),
            (
                "a target in another folder",
                vec![file("x/a", library), link("lib/b", "x/a")],
                2,
            ),
            (
                "an absolute target",
                vec![link("lib/b", "/etc/hostname")],
                1,
            ),
            ("a dot", vec![link("lib/b", ".")], 1),
            (
                "a target the archive does not hold",
                vec![link("lib/b", "missing")],
                1,
            ),
            (
                "a target that is a folder",
                vec![folder_entry, link("lib/b", "sub")],
                2,
            ),
            ("a cycle", vec![link("lib/a", "b"), link("lib/b", "a")], 1),
            ("a hard link", vec![file("lib/a", library), hard], 2),
            ("a reserved name", vec![link("lib/b", "nul")], 1),
        ];
        for (what, entries, index) in refused {
            for format in TARS {
                let archive = tarball_of(format, &entries);
                let (result, _folder, left) = attempt(
                    &pin(Some(format), &archive, json!({})),
                    &archive,
                    &Limits::default(),
                    None,
                );
                let refusal = result.expect_err(what);
                assert_eq!(refusal.code, ActionCode::UnpackRefused, "{format}, {what}");
                assert!(
                    refusal.detail.starts_with(&format!("entry {index}: ")),
                    "{format}, {what}: {}",
                    refusal.detail
                );
                assert_eq!(
                    left,
                    Vec::<String>::new(),
                    "{format}, {what}: something was left"
                );
            }
        }
    }

    #[test]
    fn a_format_is_stated_and_never_guessed() {
        let archive = zip_of(&[zipped("fine.txt", b"fine")]);
        let (result, _folder, left) = attempt(
            &pin(None, &archive, json!({})),
            &archive,
            &Limits::default(),
            None,
        );
        assert_eq!(result.unwrap_err().code, ActionCode::FormatNotStated);
        assert_eq!(left, Vec::<String>::new());
        let (result, _folder, _) = attempt(
            &pin(Some("binary"), &archive, json!({})),
            &archive,
            &Limits::default(),
            None,
        );
        assert_eq!(result.unwrap_err().code, ActionCode::StepKindNotBuilt);
        // A zip that the pin calls a tarball is read as what the pin says, and refused: its
        // first bytes are not asked what it is.
        let (result, _folder, left) = attempt(
            &pin(Some(TAR_GZ), &archive, json!({})),
            &archive,
            &Limits::default(),
            None,
        );
        assert_eq!(result.unwrap_err().code, ActionCode::UnpackRefused);
        assert_eq!(left, Vec::<String>::new());
        let tarball = tar_gz_of(&[tarred("fine.txt", b"fine", 0o644)]);
        let (result, _folder, left) = attempt(
            &pin(Some(ZIP), &tarball, json!({})),
            &tarball,
            &Limits::default(),
            None,
        );
        assert_eq!(result.unwrap_err().code, ActionCode::UnpackRefused);
        assert_eq!(left, Vec::<String>::new());
    }

    #[test]
    fn a_stop_mid_unpack_leaves_no_destination() {
        let zip = zip_of(&[zipped("a", b"1"), zipped("b", b"2"), zipped("c", b"3")]);
        let three = [
            tarred("a", b"1", 0o644),
            tarred("b", b"2", 0o644),
            tarred("c", b"3", 0o644),
        ];
        let tarballs = TARS.map(|format| (format, tarball_of(format, &three)));
        for (format, archive) in std::iter::once((ZIP, &zip))
            .chain(tarballs.iter().map(|(format, archive)| (*format, archive)))
        {
            // The flag is set after the first entry was written.
            let (result, _folder, left) = attempt(
                &pin(Some(format), archive, json!({})),
                archive,
                &Limits::default(),
                Some(1),
            );
            assert_eq!(result.unwrap_err().code, ActionCode::Cancelled, "{format}");
            assert_eq!(left, Vec::<String>::new(), "{format}: something was left");
        }
    }

    // ── several archives into one folder (D-F04-106, A-F04-46) ───────────────

    /// Unpacks `archives` (each with its pin) into one folder, as one unpack, and says what was
    /// left beside the stored archives.
    fn attempt_all(
        archives: &[(&ArtifactPin, &[u8])],
        cancel_after: Option<u64>,
    ) -> (
        Result<UnpackManifest, Refusal>,
        tempfile::TempDir,
        Vec<String>,
    ) {
        let folder = tempfile::tempdir().unwrap();
        let mut stored = Vec::new();
        for (position, (pin, bytes)) in archives.iter().enumerate() {
            let path = folder.path().join(format!("archive-{position}"));
            fs::write(&path, bytes).unwrap();
            stored.push((path, *pin));
        }
        let (dest, temp) = (
            folder.path().join("made"),
            folder.path().join("made.fire-unpacking"),
        );
        let cancel = Cancel::new();
        let result = unpack_all(
            &stored,
            &dest,
            &temp,
            &Limits::default(),
            &cancel,
            &mut |done| {
                if cancel_after == Some(done) {
                    cancel.set();
                }
            },
        );
        let mut left: Vec<String> = fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with("archive-"))
            .collect();
        left.sort();
        (result, folder, left)
    }

    /// A pin for `archive` with an id of its own.
    fn pin_named(id: &str, format: &str, archive: &[u8]) -> ArtifactPin {
        let mut pin = pin(Some(format), archive, json!({}));
        pin.id = id.to_owned();
        pin
    }

    /// Unpacks `archives` with each further archive's one folder placed at `into`.
    fn attempt_placed(
        archives: &[(&ArtifactPin, &[u8])],
        into: &str,
    ) -> (
        Result<UnpackManifest, Refusal>,
        tempfile::TempDir,
        Vec<String>,
    ) {
        let folder = tempfile::tempdir().unwrap();
        let mut stored = Vec::new();
        for (position, (pin, bytes)) in archives.iter().enumerate() {
            let path = folder.path().join(format!("archive-{position}"));
            fs::write(&path, bytes).unwrap();
            stored.push((path, *pin));
        }
        let (dest, temp) = (
            folder.path().join("made"),
            folder.path().join("made.fire-unpacking"),
        );
        let result = unpack_placed(
            &stored,
            Some(into),
            &dest,
            &temp,
            &Limits::default(),
            &Cancel::new(),
            &mut |_| {},
        );
        let mut left: Vec<String> = fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with("archive-"))
            .collect();
        left.sort();
        (result, folder, left)
    }

    /// A runtime archive whose libraries are in a folder of their own lands beside the program
    /// of the engine archive's folder (D-F04-120, A-F04-58).
    #[test]
    fn a_further_archives_one_folder_is_unpacked_into_the_engines_folder() {
        let engine = tar_gz_of(&[
            Tarred {
                kind: tar::EntryType::Directory,
                ..tarred("build-1/", b"", 0o755)
            },
            tarred("build-1/server", b"the program", 0o755),
            tarred("build-1/libbackend.so", b"the backend", 0o644),
        ]);
        let runtime = tar_gz_of(&[
            Tarred {
                kind: tar::EntryType::Directory,
                ..tarred("runtime-13-x64/", b"", 0o755)
            },
            tarred("runtime-13-x64/libruntime.so.13", b"the runtime", 0o644),
            tarred("runtime-13-x64/libmath.so.13", b"the math", 0o644),
        ]);
        let first = pin_named("example.engine", TAR_GZ, &engine);
        let second = pin_named("example.runtime", TAR_GZ, &runtime);
        let (result, folder, left) =
            attempt_placed(&[(&first, &engine), (&second, &runtime)], "build-1");
        let manifest = result.unwrap();
        assert_eq!(left, ["made"]);
        let paths: Vec<&str> = manifest
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(
            paths,
            [
                "build-1/libbackend.so",
                "build-1/libmath.so.13",
                "build-1/libruntime.so.13",
                "build-1/server"
            ]
        );
        assert_eq!(manifest.also_into.as_deref(), Some("build-1"));
        let made = folder.path().join("made");
        assert!(made.join("build-1").join("libruntime.so.13").is_file());
        assert!(!made.join("runtime-13-x64").exists());
        // In place for the same placement, and not for another or for none.
        assert!(matches!(
            standing_placed(&made, &[&first, &second], Some("build-1")),
            Standing::InPlace { files: 4 }
        ));
        assert_eq!(
            standing_placed(&made, &[&first, &second], None),
            Standing::Foreign
        );
        assert_eq!(
            standing_placed(&made, &[&first, &second], Some("other")),
            Standing::Foreign
        );
        // Written without the placement, a manifest of today has no such member.
        let written = serde_json::to_value(UnpackManifest {
            also_into: None,
            ..manifest
        })
        .unwrap();
        assert!(written.get("also_into").is_none());

        // An entry outside the further archive's one folder leaves nothing.
        let stray = tar_gz_of(&[
            tarred("runtime-13-x64/libruntime.so.13", b"the runtime", 0o644),
            tarred("README", b"a file beside the folder", 0o644),
        ]);
        let third = pin_named("example.stray", TAR_GZ, &stray);
        let (result, _folder, left) =
            attempt_placed(&[(&first, &engine), (&third, &stray)], "build-1");
        let refusal = result.unwrap_err();
        assert_eq!(refusal.code, ActionCode::UnpackRefused);
        assert!(
            refusal.detail.contains("outside the archive's one folder"),
            "{}",
            refusal.detail
        );
        assert!(
            refusal.detail.starts_with("archive 2"),
            "{}",
            refusal.detail
        );
        assert_eq!(left, Vec::<String>::new());

        // A name the engine's folder already holds is refused as any shared name is.
        let clash = tar_gz_of(&[tarred("runtime-13-x64/SERVER", b"another program", 0o755)]);
        let fourth = pin_named("example.clash", TAR_GZ, &clash);
        let (result, _folder, left) =
            attempt_placed(&[(&first, &engine), (&fourth, &clash)], "build-1");
        assert_eq!(result.unwrap_err().code, ActionCode::UnpackRefused);
        assert_eq!(left, Vec::<String>::new());
    }

    #[test]
    fn two_archives_become_one_folder_with_one_manifest_naming_both() {
        // An engine whose library is beside the program, and a second archive of the runtime
        // libraries it loads, packed with no folder of their own, in two formats.
        let mut program = zipped("server.exe", b"the program");
        program.mode = None;
        let engine = zip_of(&[program, zipped("backend.dll", b"the backend")]);
        let runtime = tar_gz_of(&[
            tarred("runtime64_13.dll", b"the runtime", 0o644),
            tarred("math64_13.dll", b"the math", 0o644),
        ]);
        let first = pin_named("example.engine", ZIP, &engine);
        let second = pin_named("example.runtime", TAR_GZ, &runtime);

        let (result, folder, left) = attempt_all(&[(&first, &engine), (&second, &runtime)], None);
        let manifest = result.unwrap();
        assert_eq!(left, ["made"]);
        let paths: Vec<&str> = manifest
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect();
        assert_eq!(
            paths,
            [
                "backend.dll",
                "math64_13.dll",
                "runtime64_13.dll",
                "server.exe"
            ]
        );
        assert_eq!(manifest.artifact.as_str(), "example.engine");
        assert_eq!(manifest.artifact_sha256.as_str(), first.sha256);
        assert_eq!(
            manifest
                .also_sha256
                .iter()
                .map(Sha256Hex::as_str)
                .collect::<Vec<_>>(),
            [second.sha256.as_str()]
        );
        let dest = folder.path().join("made");
        assert_eq!(
            fs::read(dest.join("runtime64_13.dll")).unwrap(),
            b"the runtime"
        );

        // A second run finds it in place, for the same archives in the same order only.
        assert!(matches!(
            standing_of_all(&dest, &[&first, &second]),
            Standing::InPlace { files: 4 }
        ));
        assert_eq!(
            standing_of_all(&dest, &[&second, &first]),
            Standing::Foreign
        );
        assert_eq!(standing_of_all(&dest, &[&first]), Standing::Foreign);
        assert_eq!(standing(&dest, &first), Standing::Foreign);
    }

    #[test]
    fn a_name_two_archives_hold_is_refused_and_leaves_nothing() {
        let engine = zip_of(&[zipped("server.exe", b"one")]);
        for clash in ["server.exe", "SERVER.EXE"] {
            let runtime = zip_of(&[zipped("runtime.dll", b"r"), zipped(clash, b"two")]);
            let first = pin_named("example.engine", ZIP, &engine);
            let second = pin_named("example.runtime", ZIP, &runtime);
            let (result, _folder, left) =
                attempt_all(&[(&first, &engine), (&second, &runtime)], None);
            let refusal = result.unwrap_err();
            assert_eq!(refusal.code, ActionCode::UnpackRefused, "{clash}");
            // The entry is named by its archive and its position, never its name.
            assert!(
                refusal.detail.starts_with("archive 2, entry "),
                "{refusal:?}"
            );
            assert!(!refusal.detail.contains("server"), "{refusal:?}");
            assert_eq!(left, Vec::<String>::new(), "{clash}");
        }
    }

    #[test]
    fn a_stop_in_the_second_archive_leaves_nothing() {
        let engine = zip_of(&[zipped("server.exe", b"one"), zipped("backend.dll", b"b")]);
        let runtime = zip_of(&[zipped("runtime.dll", b"r"), zipped("math.dll", b"m")]);
        let first = pin_named("example.engine", ZIP, &engine);
        let second = pin_named("example.runtime", ZIP, &runtime);
        // Two entries of the first archive, then one of the second: stopped there.
        let (result, _folder, left) =
            attempt_all(&[(&first, &engine), (&second, &runtime)], Some(3));
        assert_eq!(result.unwrap_err().code, ActionCode::Cancelled);
        assert_eq!(left, Vec::<String>::new());
    }

    #[test]
    fn a_manifest_of_one_archive_is_written_as_it_was() {
        let engine = zip_of(&[zipped("server.exe", b"one")]);
        let first = pin_named("example.engine", ZIP, &engine);
        let (result, _folder, _) = attempt_all(&[(&first, &engine)], None);
        let written = serde_json::to_value(result.unwrap()).unwrap();
        assert!(written.get("also_sha256").is_none(), "{written}");
        // Nor has it the members of an unpack laid over another, or of a dropped top folder.
        assert!(written.get("over_sha256").is_none(), "{written}");
        assert!(written.get("drop_top_folder").is_none(), "{written}");
    }

    #[test]
    fn a_link_ends_at_a_file_of_its_own_archive() {
        let link = |name: &'static str, target: &'static str| Tarred {
            name,
            bytes: b"",
            kind: tar::EntryType::Symlink,
            mode: 0o777,
            link: target,
        };
        let engine = tar_gz_of(&[tarred("libengine.so.1", b"the engine", 0o755)]);
        let first = pin_named("example.engine", TAR_GZ, &engine);

        // A link of the second archive to a file of its own: unpacked, as in one archive.
        let runtime = tar_gz_of(&[
            tarred("libruntime.so.13", b"the runtime", 0o644),
            link("libruntime.so", "libruntime.so.13"),
        ]);
        let second = pin_named("example.runtime", TAR_GZ, &runtime);
        let (result, _folder, _) = attempt_all(&[(&first, &engine), (&second, &runtime)], None);
        let manifest = result.unwrap();
        // A symbolic link is listed apart from the files, with its text (D-F04-185); a hard
        // link, Windows' way, is a file.
        assert!(
            manifest
                .files
                .iter()
                .map(|file| file.path.as_str())
                .chain(manifest.links.iter().map(|link| link.path.as_str()))
                .any(|path| path == "libruntime.so")
        );

        // A link of the second archive to a file the first one holds: refused, and nothing is
        // left. Each archive is whole by itself; none reaches into another's files.
        let reaching = tar_gz_of(&[
            tarred("libruntime.so.13", b"the runtime", 0o644),
            link("libengine.so", "libengine.so.1"),
        ]);
        let second = pin_named("example.runtime", TAR_GZ, &reaching);
        let (result, _folder, left) = attempt_all(&[(&first, &engine), (&second, &reaching)], None);
        let refusal = result.unwrap_err();
        assert_eq!(refusal.code, ActionCode::UnpackRefused);
        assert_eq!(
            refusal.detail,
            "archive 2, entry 2: a link to a file of another archive"
        );
        assert_eq!(left, Vec::<String>::new());
    }

    /// Unpacks `archives` laid out as `layout` says.
    fn attempt_laid(
        archives: &[(&ArtifactPin, &[u8])],
        layout: &Layout<'_>,
    ) -> (
        Result<UnpackManifest, Refusal>,
        tempfile::TempDir,
        Vec<String>,
    ) {
        let folder = tempfile::tempdir().unwrap();
        let mut stored = Vec::new();
        for (position, (pin, bytes)) in archives.iter().enumerate() {
            let path = folder.path().join(format!("archive-{position}"));
            fs::write(&path, bytes).unwrap();
            stored.push((path, *pin));
        }
        let (dest, temp) = (
            folder.path().join("made"),
            folder.path().join("made.fire-unpacking"),
        );
        let result = unpack_laid(
            &stored,
            layout,
            &dest,
            &temp,
            &Limits::default(),
            &Cancel::new(),
            &mut |_| {},
        );
        let mut left: Vec<String> = fs::read_dir(folder.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|name| !name.starts_with("archive-"))
            .collect();
        left.sort();
        (result, folder, left)
    }

    fn paths_of(manifest: &UnpackManifest) -> Vec<&str> {
        manifest
            .files
            .iter()
            .map(|file| file.path.as_str())
            .collect()
    }

    /// An archive made to be unpacked over the main one replaces the files both hold and adds
    /// its own (D-F04-170, A-F04-79).
    #[test]
    fn an_archive_laid_over_the_others_replaces_a_file_and_adds_one() {
        let mut program = zipped("server.exe", b"the program");
        program.mode = None;
        let engine = zip_of(&[
            program,
            zipped("backend.dll", b"the backend, for the processor"),
            zipped("notes.txt", b"notes"),
        ]);
        let cards = zip_of(&[
            zipped("backend.dll", b"the backend, for a card, and longer"),
            zipped("runtime64.dll", b"the runtime"),
        ]);
        let first = pin_named("example.engine", ZIP, &engine);
        let over = pin_named("example.cards", ZIP, &cards);
        let layout = Layout {
            over: 1,
            ..Layout::default()
        };

        let (result, folder, left) = attempt_laid(&[(&first, &engine), (&over, &cards)], &layout);
        let manifest = result.unwrap();
        assert_eq!(left, ["made"]);
        // Each file once, with the bytes that are there.
        assert_eq!(
            paths_of(&manifest),
            ["backend.dll", "notes.txt", "runtime64.dll", "server.exe"]
        );
        let made = folder.path().join("made");
        let replaced: &[u8] = b"the backend, for a card, and longer";
        assert_eq!(fs::read(made.join("backend.dll")).unwrap(), replaced);
        let listed = manifest
            .files
            .iter()
            .find(|file| file.path == "backend.dll")
            .unwrap();
        assert_eq!(listed.bytes, replaced.len() as u64);
        assert_eq!(listed.sha256.as_str(), hex(&Sha256::digest(replaced)));
        // The archives, in their two lists: none beside the first, one laid over.
        assert_eq!(manifest.artifact_sha256.as_str(), first.sha256);
        assert_eq!(manifest.also_sha256, Vec::<Sha256Hex>::new());
        assert_eq!(
            manifest
                .over_sha256
                .iter()
                .map(Sha256Hex::as_str)
                .collect::<Vec<_>>(),
            [over.sha256.as_str()]
        );

        // In place for the same archives laid out the same way, and for nothing else: not as an
        // archive beside the first, not without it, not in another order.
        assert!(matches!(
            standing_laid(&made, &[&first, &over], &layout),
            Standing::InPlace { files: 4 }
        ));
        assert_eq!(
            standing_laid(&made, &[&first, &over], &Layout::default()),
            Standing::Foreign
        );
        assert_eq!(standing_of_all(&made, &[&first]), Standing::Foreign);
        assert_eq!(
            standing_laid(&made, &[&over, &first], &layout),
            Standing::Foreign
        );

        // The same two archives, the second beside the first and not over it: refused, as ever.
        let (result, _folder, left) = attempt_all(&[(&first, &engine), (&over, &cards)], None);
        assert_eq!(result.unwrap_err().code, ActionCode::UnpackRefused);
        assert_eq!(left, Vec::<String>::new());
    }

    /// Only a file takes a file's place (D-F04-170, A-F04-79): everything else an archive laid
    /// over the others could put where something is leaves nothing.
    #[test]
    fn what_an_archive_laid_over_may_not_replace_is_refused_and_leaves_nothing() {
        let link = |name: &'static str, target: &'static str| Tarred {
            name,
            bytes: b"",
            kind: tar::EntryType::Symlink,
            mode: 0o777,
            link: target,
        };
        let folder = |name: &'static str| Tarred {
            kind: tar::EntryType::Directory,
            ..tarred(name, b"", 0o755)
        };
        let engine = tar_gz_of(&[
            folder("bin/"),
            tarred("bin/server", b"the program", 0o755),
            tarred("libengine.so.1", b"the engine", 0o755),
            link("libengine.so", "libengine.so.1"),
        ]);
        let first = pin_named("example.engine", TAR_GZ, &engine);
        let layout = Layout {
            over: 1,
            ..Layout::default()
        };
        let cases: Vec<(&str, Vec<Tarred>, &str)> = vec![
            (
                "a name that differs only in letter case",
                vec![tarred("bin/SERVER", b"another", 0o755)],
                "archive 2, entry 1: a name another entry has, or has but for letter case",
            ),
            (
                "a file where a folder is",
                vec![tarred("bin", b"a file", 0o644)],
                "archive 2, entry 1: a folder in the place of a file, or a file in the place of a folder",
            ),
            (
                "a folder where a file is",
                vec![folder("libengine.so.1/")],
                "archive 2, entry 1: a folder in the place of a file, or a file in the place of a folder",
            ),
            (
                "a file under a file",
                vec![tarred("libengine.so.1/inner", b"x", 0o644)],
                "archive 2, entry 1: a name another entry has, or has but for letter case",
            ),
            (
                "a file where a link is",
                vec![tarred("libengine.so", b"a file", 0o644)],
                "archive 2, entry 1: a file in the place of a link",
            ),
            (
                "a link where a file is",
                vec![
                    tarred("libother.so.2", b"another", 0o644),
                    link("libengine.so.1", "libother.so.2"),
                ],
                "archive 2, entry 2: a link in the place of a file",
            ),
        ];
        for (what, entries, detail) in cases {
            let laid = tar_gz_of(&entries);
            let over = pin_named("example.cards", TAR_GZ, &laid);
            let (result, _folder, left) =
                attempt_laid(&[(&first, &engine), (&over, &laid)], &layout);
            let refusal = result.unwrap_err();
            assert_eq!(refusal.code, ActionCode::UnpackRefused, "{what}");
            assert_eq!(refusal.detail, detail, "{what}");
            assert_eq!(left, Vec::<String>::new(), "{what}");
        }

        // A file that an earlier archive's link ends at is not replaced under the link either:
        // the link would then end at a file of another archive.
        let laid = tar_gz_of(&[tarred("libengine.so.1", b"another engine", 0o755)]);
        let over = pin_named("example.cards", TAR_GZ, &laid);
        let (result, _folder, left) = attempt_laid(&[(&first, &engine), (&over, &laid)], &layout);
        let refusal = result.unwrap_err();
        assert_eq!(refusal.code, ActionCode::UnpackRefused);
        assert!(
            refusal
                .detail
                .ends_with("a link to a file of another archive"),
            "{refusal:?}"
        );
        assert_eq!(left, Vec::<String>::new());

        // More archives laid over than the unpack has beside its first is no unpack at all.
        let (result, _folder, left) = attempt_laid(&[(&first, &engine)], &layout);
        assert_eq!(result.unwrap_err().code, ActionCode::RecipeInvalid);
        assert_eq!(left, Vec::<String>::new());
    }

    /// A name an archive holds twice is refused in an archive laid over the others as in any
    /// archive (D-F04-170, D-F04-32): what it may replace is a file of an earlier archive.
    #[test]
    fn a_name_an_archive_laid_over_holds_twice_is_refused_and_a_later_one_replaces_it() {
        let engine = tar_gz_of(&[
            tarred("bin/server", b"the program", 0o755),
            tarred("notes.txt", b"notes", 0o644),
        ]);
        let first = pin_named("example.engine", TAR_GZ, &engine);
        let layout = Layout {
            over: 1,
            ..Layout::default()
        };
        for (what, entries) in [
            (
                "a new name twice",
                vec![
                    tarred("extra.txt", b"one", 0o644),
                    tarred("extra.txt", b"two", 0o644),
                ],
            ),
            (
                "a replaced name twice",
                vec![
                    tarred("bin/server", b"one", 0o755),
                    tarred("bin/server", b"two", 0o755),
                ],
            ),
        ] {
            let laid = tar_gz_of(&entries);
            let over = pin_named("example.cards", TAR_GZ, &laid);
            let (result, _folder, left) =
                attempt_laid(&[(&first, &engine), (&over, &laid)], &layout);
            let refusal = result.unwrap_err();
            assert_eq!(refusal.code, ActionCode::UnpackRefused, "{what}");
            assert_eq!(
                refusal.detail,
                "archive 2, entry 2: a name another entry has, or has but for letter case",
                "{what}"
            );
            assert_eq!(left, Vec::<String>::new(), "{what}");
        }

        // Two archives laid over, in their order: the later one replaces what the earlier one
        // wrote, a file it added as much as a file it replaced.
        let earlier = tar_gz_of(&[
            tarred("bin/server", b"the program, for a card", 0o755),
            tarred("extra.txt", b"one", 0o644),
        ]);
        let later = tar_gz_of(&[
            tarred("bin/server", b"the program, for a newer card", 0o755),
            tarred("extra.txt", b"two", 0o644),
        ]);
        let second = pin_named("example.cards", TAR_GZ, &earlier);
        let third = pin_named("example.newer-cards", TAR_GZ, &later);
        let two = Layout {
            over: 2,
            ..Layout::default()
        };
        let (result, made_in, left) = attempt_laid(
            &[(&first, &engine), (&second, &earlier), (&third, &later)],
            &two,
        );
        let manifest = result.unwrap();
        assert_eq!(left, ["made"]);
        assert_eq!(
            paths_of(&manifest),
            ["bin/server", "extra.txt", "notes.txt"]
        );
        let made = made_in.path().join("made");
        assert_eq!(
            fs::read(made.join("bin").join("server")).unwrap(),
            b"the program, for a newer card"
        );
        assert_eq!(fs::read(made.join("extra.txt")).unwrap(), b"two");
        assert_eq!(manifest.over_sha256.len(), 2);
    }

    /// An archive of no entry holds no folder at its top: there is none to drop (D-F04-171) and
    /// none to place (D-F04-120), and nothing is left.
    #[test]
    fn an_archive_of_no_entry_has_no_top_folder_to_drop_or_to_place() {
        let engine = tar_gz_of(&[tarred(
            "engine-1.2-linux-x64/bin/server",
            b"the program",
            0o755,
        )]);
        let first = pin_named("example.engine", TAR_GZ, &engine);
        for format in [TAR_GZ, ZIP] {
            let empty = if format == ZIP {
                zip_of(&[])
            } else {
                tar_gz_of(&[])
            };
            let nothing = pin_named("example.nothing", format, &empty);

            // The first archive, its top folder to be dropped.
            let dropped = Layout {
                drop_top_folder: true,
                ..Layout::default()
            };
            let (result, _folder, left) = attempt_laid(&[(&nothing, &empty)], &dropped);
            let refusal = result.unwrap_err();
            assert_eq!(refusal.code, ActionCode::UnpackRefused, "{format}");
            assert_eq!(
                refusal.detail, "the archive holds no folder at its top",
                "{format}"
            );
            assert_eq!(left, Vec::<String>::new(), "{format}");

            // A further archive, its one folder to be placed.
            let placed = Layout {
                also_into: Some("lib"),
                drop_top_folder: true,
                ..Layout::default()
            };
            let (result, _folder, left) =
                attempt_laid(&[(&first, &engine), (&nothing, &empty)], &placed);
            let refusal = result.unwrap_err();
            assert_eq!(refusal.code, ActionCode::UnpackRefused, "{format}");
            assert_eq!(
                refusal.detail, "archive 2, the archive holds no folder at its top",
                "{format}"
            );
            assert_eq!(left, Vec::<String>::new(), "{format}");

            // Unpacked as it is, an archive of no entry is what it was: an empty folder. And
            // laid over the others, it changes nothing.
            let (result, _folder, left) = attempt_laid(&[(&nothing, &empty)], &Layout::default());
            assert_eq!(result.unwrap().files, Vec::new(), "{format}");
            assert_eq!(left, ["made"], "{format}");
            let over = Layout {
                over: 1,
                drop_top_folder: true,
                ..Layout::default()
            };
            let (result, _folder, _) =
                attempt_laid(&[(&first, &engine), (&nothing, &empty)], &over);
            assert_eq!(paths_of(&result.unwrap()), ["bin/server"], "{format}");
        }
    }

    /// An archive that keeps everything in one folder named after itself is unpacked without
    /// that folder (D-F04-171, A-F04-80).
    #[test]
    fn an_archives_one_top_folder_is_dropped() {
        let folder = |name: &'static str| Tarred {
            kind: tar::EntryType::Directory,
            ..tarred(name, b"", 0o755)
        };
        let engine = tar_gz_of(&[
            folder("engine-1.2-linux-x64/"),
            folder("engine-1.2-linux-x64/bin/"),
            tarred("engine-1.2-linux-x64/bin/server", b"the program", 0o755),
            tarred(
                "engine-1.2-linux-x64/lib/libengine.so",
                b"the engine",
                0o644,
            ),
        ]);
        let first = pin_named("example.engine", TAR_GZ, &engine);
        let dropped = Layout {
            drop_top_folder: true,
            ..Layout::default()
        };
        let (result, made_in, left) = attempt_laid(&[(&first, &engine)], &dropped);
        let manifest = result.unwrap();
        assert_eq!(left, ["made"]);
        assert_eq!(paths_of(&manifest), ["bin/server", "lib/libengine.so"]);
        assert!(manifest.drop_top_folder);
        assert!(manifest.files[0].executable);
        let made = made_in.path().join("made");
        assert_eq!(
            fs::read(made.join("bin").join("server")).unwrap(),
            b"the program"
        );
        assert!(!made.join("engine-1.2-linux-x64").exists());
        // In place when asked the same way, and not when the folder was to be kept.
        assert!(matches!(
            standing_laid(&made, &[&first], &dropped),
            Standing::InPlace { files: 2 }
        ));
        assert_eq!(standing(&made, &first), Standing::Foreign);

        // A file beside the one folder, and a second folder: refused, and nothing is left.
        for stray in [
            tarred("notes.txt", b"beside", 0o644),
            tarred("other/notes.txt", b"elsewhere", 0o644),
        ] {
            let two = tar_gz_of(&[
                tarred("engine-1.2-linux-x64/bin/server", b"the program", 0o755),
                stray,
            ]);
            let pin = pin_named("example.engine", TAR_GZ, &two);
            let (result, _folder, left) = attempt_laid(&[(&pin, &two)], &dropped);
            let refusal = result.unwrap_err();
            assert_eq!(refusal.code, ActionCode::UnpackRefused);
            assert_eq!(
                refusal.detail,
                "entry 2: an entry outside the archive's one folder"
            );
            assert_eq!(left, Vec::<String>::new());
        }

        // A further archive still lands where `also_into` puts it, and an archive laid over the
        // result is read on the names as they are written, relative to the folder.
        let runtime = tar_gz_of(&[
            folder("runtime-13/"),
            tarred("runtime-13/libruntime.so.13", b"the runtime", 0o644),
        ]);
        let cards = tar_gz_of(&[tarred("bin/server", b"the program, for a card", 0o755)]);
        let second = pin_named("example.runtime", TAR_GZ, &runtime);
        let third = pin_named("example.cards", TAR_GZ, &cards);
        let all = Layout {
            also_into: Some("lib"),
            over: 1,
            drop_top_folder: true,
        };
        let (result, made_in, _) = attempt_laid(
            &[(&first, &engine), (&second, &runtime), (&third, &cards)],
            &all,
        );
        let manifest = result.unwrap();
        assert_eq!(
            paths_of(&manifest),
            ["bin/server", "lib/libengine.so", "lib/libruntime.so.13"]
        );
        assert_eq!(
            fs::read(made_in.path().join("made").join("bin").join("server")).unwrap(),
            b"the program, for a card"
        );
        assert_eq!(manifest.also_sha256.len(), 1);
        assert_eq!(manifest.over_sha256.len(), 1);
    }
}
