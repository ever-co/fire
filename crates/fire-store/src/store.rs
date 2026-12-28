// SPDX-License-Identifier: Apache-2.0
//! The store under the state root: what it holds, and the four things asked of it besides a
//! fetch (spec F05, §10.3, D-F05-15 … D-F05-17, D-F05-28).
//!
//! ```text
//! <state root>/
//!   store/blobs/<sha256>        a verified artifact: exactly the pin's bytes
//!   store/refs/<sha256>.json    which artifacts that file is
//!   store/folders/<id>/…        a build that is a folder, laid out from its files (`folder.rs`)
//!   store/refs/folders/<id>.json  which build that folder is
//!   downloads/<sha256>.part     a download that is not finished, or not yet verified
//!   downloads/<sha256>.json     what the partial is of, and what to resume it against
//! ```
//!
//! Every name is the pin's SHA-256, or a folder's id, which is a SHA-256 too. The one name
//! taken from a release is a path under a folder's id, held to a form first (D-F05-34); none
//! is taken from a server, and no folder here is one a recipe's path can begin with. A file is under
//! `store/blobs/` only after the bytes on the disk were compared with the pin: it gets there
//! by one rename, and by nothing else.

use std::fmt;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use fire_state::atomic::{AtomicOptions, write_atomic};
use fire_state::{RelPath, StateDir, StateLock};
use fire_types::kb::{ArtifactPin, Sha256Hex};
use fire_types::{
    ActionCode, ArtifactSource, KbRef, PartialRecord, SCHEMA_VERSION, StoreRef, UndoAction,
    UndoRecord,
};
use sha2::{Digest, Sha256};

/// The folder of verified files.
pub(crate) const BLOBS: &str = "store/blobs";
/// The folder of their references.
pub(crate) const REFS: &str = "store/refs";
/// The folder of unfinished downloads relative to the state root.
#[cfg(not(feature = "live-usb"))]
pub const DOWNLOADS: &str = "downloads";
/// The Live boot service prepares this directory on the same volume as the verified store.
#[cfg(feature = "live-usb")]
pub const DOWNLOADS: &str = "store/downloads";
/// What a partial file's name ends in.
pub(crate) const PART: &str = ".part";
/// What a document's name ends in.
pub(crate) const DOCUMENT: &str = ".json";

/// Why the store refused, or a fetch failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreError {
    /// The code, one of spec F04 §3.3.
    pub code: ActionCode,
    /// What happened, in a sentence. It names an artifact or a host of the signed release at
    /// most: never an address a redirect named, and never a path of this machine.
    pub detail: String,
    /// How much of an unfinished download is on the disk, in bytes. Absent: no partial
    /// download is on the disk. Nought is stated when a partial exists and is empty.
    pub partial_bytes: Option<u64>,
}

impl StoreError {
    pub(crate) fn new(code: ActionCode, detail: impl Into<String>) -> Self {
        Self {
            code,
            detail: detail.into(),
            partial_bytes: None,
        }
    }

    /// The same refusal, saying what partial download is on the disk.
    #[must_use]
    pub(crate) fn keeping(mut self, partial_bytes: Option<u64>) -> Self {
        self.partial_bytes = partial_bytes;
        self
    }
}

impl fmt::Display for StoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let code = serde_json::to_value(self.code)
            .ok()
            .and_then(|value| value.as_str().map(str::to_owned))
            .unwrap_or_default();
        write!(f, "{code}: {}", self.detail)
    }
}

impl std::error::Error for StoreError {}

/// What the store holds for one artifact. It is returned only for a file whose bytes on the
/// disk were compared with the pin.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stored {
    /// The artifact, by the id of its pin.
    pub artifact: KbRef,
    /// The file's SHA-256: the pin's.
    pub sha256: Sha256Hex,
    /// Its size, in bytes: the pin's.
    pub bytes: u64,
    /// Where it is, relative to the state root, with forward slashes.
    pub path: String,
    /// Whether this call downloaded it. `false` is stated: it was already there, and was
    /// verified again.
    pub fetched: bool,
    /// Where its bytes came from when it was stored.
    pub source: ArtifactSource,
}

/// A wrapper put around the file a partial is written to. See [`Store::writing_through`].
pub type Wrap = fn(Box<dyn Write>) -> Box<dyn Write>;

/// The store of one state root, for a caller that holds the single-writer lock.
pub struct Store<'a> {
    pub(crate) dir: &'a StateDir,
    pub(crate) lock: &'a StateLock,
    pub(crate) wrap: Wrap,
    pub(crate) link: crate::folder::Link,
}

impl fmt::Debug for Store<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Store").finish_non_exhaustive()
    }
}

/// The digest a pin states, as a file's name.
pub(crate) fn digest_of(pin: &ArtifactPin) -> Result<Sha256Hex, StoreError> {
    pin.sha256.parse().map_err(|_| {
        StoreError::new(
            ActionCode::RecipeInvalid,
            format!("the pin `{}` does not state a SHA-256", pin.id),
        )
    })
}

/// A path of the store, relative to the state root.
pub(crate) fn rel(folder: &str, sha256: &Sha256Hex, suffix: &str) -> String {
    format!("{folder}/{sha256}{suffix}")
}

/// Where a path of the store is on this machine.
pub(crate) fn at(dir: &StateDir, rel: &str) -> PathBuf {
    let mut path = dir.root().to_path_buf();
    path.extend(rel.split('/'));
    path
}

pub(crate) fn read_document<T: serde::de::DeserializeOwned>(
    dir: &StateDir,
    rel: &str,
) -> Option<T> {
    // A document that does not read is treated as one that is not there: what it stood for
    // is then proven again from the bytes, never taken on its word.
    let rel = RelPath::new(rel).ok()?;
    dir.read_json(&rel).ok().flatten()
}

/// The reference of a stored file, when it reads and is that file's.
pub(crate) fn reference(dir: &StateDir, sha256: &Sha256Hex) -> Option<StoreRef> {
    read_document::<StoreRef>(dir, &rel(REFS, sha256, DOCUMENT))
        .filter(|found| &found.sha256 == sha256)
}

/// The record of a partial download, when it reads and is that download's.
pub(crate) fn partial_record(dir: &StateDir, sha256: &Sha256Hex) -> Option<PartialRecord> {
    read_document::<PartialRecord>(dir, &rel(DOWNLOADS, sha256, DOCUMENT))
        .filter(|found| &found.sha256 == sha256)
}

/// The digests a folder holds documents for.
pub(crate) fn documents(dir: &StateDir, folder: &str) -> Vec<Sha256Hex> {
    let Ok(entries) = fs::read_dir(at(dir, folder)) else {
        return Vec::new();
    };
    let mut found: Vec<Sha256Hex> = entries
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter_map(|name| name.strip_suffix(DOCUMENT)?.parse().ok())
        .collect();
    found.sort();
    found
}

/// The SHA-256 of a file as it is on the disk, or `None` when the cancel flag was set.
pub(crate) fn hash_file(path: &Path, cancel: &AtomicBool) -> std::io::Result<Option<String>> {
    let mut file = fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut block = vec![0_u8; crate::Limits::default().block_bytes];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Ok(None);
        }
        match file.read(&mut block) {
            Ok(0) => break,
            Ok(read) => hasher.update(&block[..read]),
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(error),
        }
    }
    let mut hex = String::new();
    for byte in hasher.finalize() {
        use fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    Ok(Some(hex))
}

/// Compares a file on the disk with a pin: its length, then the SHA-256 of its bytes.
pub(crate) fn check_file(
    path: &Path,
    bytes: u64,
    sha256: &Sha256Hex,
    cancel: &AtomicBool,
) -> Result<(), StoreError> {
    let unreadable = |error: &std::io::Error| {
        StoreError::new(
            ActionCode::DigestMismatch,
            format!(
                "the file could not be read to be verified: {}",
                error.kind()
            ),
        )
    };
    let length = fs::metadata(path)
        .map_err(|error| unreadable(&error))?
        .len();
    if length != bytes {
        return Err(StoreError::new(
            ActionCode::SizeMismatch,
            format!("the file is {length} bytes and the pin states {bytes}"),
        ));
    }
    match hash_file(path, cancel).map_err(|error| unreadable(&error))? {
        None => Err(StoreError::new(
            ActionCode::Cancelled,
            "stopped while the file was being verified",
        )),
        Some(found) if found == sha256.as_str() => Ok(()),
        Some(_) => Err(StoreError::new(
            ActionCode::DigestMismatch,
            "the bytes on the disk are not the content the release pins",
        )),
    }
}

/// Removes a file; one that is not there is removed already. `true`: something was removed.
pub(crate) fn remove_file(path: &Path) -> std::io::Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(false),
        // A stored file that a folder links is read-only (D-F05-34), and Windows removes no
        // read-only file: the mark is taken off the file that is going, and it is removed.
        #[cfg(windows)]
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {
            let mut permissions = fs::metadata(path)?.permissions();
            if !permissions.readonly() {
                return Err(error);
            }
            #[allow(clippy::permissions_set_readonly_false)]
            permissions.set_readonly(false);
            fs::set_permissions(path, permissions)?;
            fs::remove_file(path).map(|()| true)
        }
        Err(error) => Err(error),
    }
}

/// The path of the verified file of `pin`, relative to the state root, with forward slashes.
///
/// It answers only when a reference lists the artifact and the file is there with the pin's
/// size: that is, for a file the store verified when it was stored. It does not read the
/// file; [`Store::verify`] does. `None`: the store does not hold the artifact, and nothing is
/// answered in its place.
pub fn path_of(dir: &StateDir, pin: &ArtifactPin) -> Option<String> {
    let sha256 = digest_of(pin).ok()?;
    let listed = reference(dir, &sha256)?
        .artifacts
        .iter()
        .any(|artifact| artifact.as_str() == pin.id);
    let path = rel(BLOBS, &sha256, "");
    let there =
        fs::metadata(at(dir, &path)).is_ok_and(|found| found.is_file() && found.len() == pin.bytes);
    (listed && there).then_some(path)
}

/// Where the verified file of `pin` is, or would be once it is fetched: relative to the state
/// root, with forward slashes. It promises nothing about the file — [`path_of`] does — and is
/// what a caller writes down **before** a fetch, as the thing the fetch is about to make.
/// `None`: the pin does not state a SHA-256.
pub fn place_of(pin: &ArtifactPin) -> Option<String> {
    digest_of(pin).ok().map(|sha256| rel(BLOBS, &sha256, ""))
}

/// The path of the verified file the store holds for the artifact `artifact`, by its
/// references alone: relative to the state root, with forward slashes. It asks no release, so
/// it answers for an artifact of an older release as well. `None`: no reference lists the
/// artifact, or the file it names is not there — an unfinished download is not a stored file.
pub fn stored_path(dir: &StateDir, artifact: &KbRef) -> Option<String> {
    documents(dir, REFS)
        .into_iter()
        .filter(|sha256| {
            reference(dir, sha256).is_some_and(|found| found.artifacts.contains(artifact))
        })
        .map(|sha256| rel(BLOBS, &sha256, ""))
        .find(|path| at(dir, path).is_file())
}

/// Every file the store holds for `artifact`, relative to the state root, sorted: the stored
/// file and its reference, and an unfinished download with its record. Empty: it holds none.
///
/// It asks no release, so it answers for an artifact of an older release as well.
pub fn files_of(dir: &StateDir, artifact: &KbRef) -> Vec<String> {
    let mut files = Vec::new();
    let mut add = |path: String| {
        if at(dir, &path).is_file() {
            files.push(path);
        }
    };
    for sha256 in documents(dir, REFS) {
        if reference(dir, &sha256).is_some_and(|found| found.artifacts.contains(artifact)) {
            add(rel(BLOBS, &sha256, ""));
            add(rel(REFS, &sha256, DOCUMENT));
        }
    }
    for sha256 in documents(dir, DOWNLOADS) {
        if partial_record(dir, &sha256).is_some_and(|found| &found.artifact == artifact) {
            add(rel(DOWNLOADS, &sha256, PART));
            add(rel(DOWNLOADS, &sha256, DOCUMENT));
        }
    }
    files.sort();
    files
}

impl<'a> Store<'a> {
    /// The store of the state root `dir`, for a caller that holds its lock.
    pub fn new(dir: &'a StateDir, lock: &'a StateLock) -> Self {
        Self {
            dir,
            lock,
            wrap: |file| file,
            link: |stored, place| fs::hard_link(stored, place),
        }
    }

    /// The same store, writing every partial through `wrap`.
    ///
    /// A seam for a test that needs a disk that fills: the wrapper stands between the store
    /// and the file. Nothing that ships calls it.
    #[must_use]
    pub fn writing_through(mut self, wrap: Wrap) -> Self {
        self.wrap = wrap;
        self
    }

    /// [`path_of`], for this store's root.
    pub fn path_of(&self, pin: &ArtifactPin) -> Option<String> {
        path_of(self.dir, pin)
    }

    /// [`files_of`], for this store's root.
    pub fn files_of(&self, artifact: &KbRef) -> Vec<String> {
        files_of(self.dir, artifact)
    }

    /// Refuses a lock that is another state root's.
    pub(crate) fn locked(&self) -> Result<(), StoreError> {
        if self.lock.root() == self.dir.root() {
            Ok(())
        } else {
            Err(StoreError::new(
                ActionCode::WriteFailed,
                "the lock that was lent is another state root's",
            ))
        }
    }

    pub(crate) fn write_document<T: serde::Serialize>(
        &self,
        rel: &str,
        value: &T,
    ) -> Result<(), StoreError> {
        let refused = |why: String| StoreError::new(ActionCode::WriteFailed, why);
        self.locked()?;
        let path = at(self.dir, rel);
        if let Some(folder) = path.parent() {
            fs::create_dir_all(folder).map_err(|error| refused(error.kind().to_string()))?;
        }
        let mut bytes =
            serde_json::to_vec_pretty(value).map_err(|error| refused(error.to_string()))?;
        bytes.push(b'\n');
        // The store's documents hold a digest, an id and a server's validator: nothing a
        // redactor may change without making them mean something else.
        write_atomic(&path, &bytes, AtomicOptions::default())
            .map_err(|_| refused("a document of the store could not be replaced".to_owned()))
    }

    /// Lists `artifact` in the reference of a stored file, making the reference when there is
    /// none.
    pub(crate) fn refer(
        &self,
        artifact: &KbRef,
        sha256: &Sha256Hex,
        bytes: u64,
        source: ArtifactSource,
    ) -> Result<ArtifactSource, StoreError> {
        let mut found = reference(self.dir, sha256)
            .filter(|found| found.bytes == bytes)
            .unwrap_or_else(|| StoreRef {
                schema_version: SCHEMA_VERSION,
                sha256: sha256.clone(),
                bytes,
                artifacts: Vec::new(),
                source,
                linked: false,
            });
        if !found.artifacts.contains(artifact) {
            found.artifacts.push(artifact.clone());
            self.write_document(&rel(REFS, sha256, DOCUMENT), &found)?;
        }
        Ok(found.source)
    }

    /// Lists `artifact` in the reference of a file this call has just given its stored name,
    /// saying where its bytes came from and whether it is another name of a found file: what a
    /// reference said of a file that was there before is not this file's any more.
    pub(crate) fn placed(
        &self,
        artifact: &KbRef,
        sha256: &Sha256Hex,
        bytes: u64,
        source: ArtifactSource,
        linked: bool,
    ) -> Result<ArtifactSource, StoreError> {
        let mut found = reference(self.dir, sha256)
            .filter(|found| found.bytes == bytes)
            .unwrap_or_else(|| StoreRef {
                schema_version: SCHEMA_VERSION,
                sha256: sha256.clone(),
                bytes,
                artifacts: Vec::new(),
                source,
                linked,
            });
        let changed = found.source != source || found.linked != linked;
        found.source = source;
        found.linked = linked;
        let listed = found.artifacts.contains(artifact);
        if !listed {
            found.artifacts.push(artifact.clone());
        }
        if changed || !listed || reference(self.dir, sha256).is_none() {
            self.write_document(&rel(REFS, sha256, DOCUMENT), &found)?;
        }
        Ok(source)
    }

    /// Lists `artifact` in the reference of a file a download has just given its stored name.
    /// A reference left by an adoption — a found file linked or copied here, which no longer
    /// verified and was replaced — is not this download's: it would say the bytes came from the
    /// machine, and a link would say they are another program's, so the reference is written
    /// for the download. Any other reference keeps what it says, as before.
    pub(crate) fn downloaded(
        &self,
        artifact: &KbRef,
        sha256: &Sha256Hex,
        bytes: u64,
        source: ArtifactSource,
    ) -> Result<ArtifactSource, StoreError> {
        let adopted = reference(self.dir, sha256)
            .is_some_and(|found| found.linked || found.source == ArtifactSource::Found);
        if adopted {
            self.placed(artifact, sha256, bytes, source, false)
        } else {
            self.refer(artifact, sha256, bytes, source)
        }
    }

    /// Whether the reference of a stored file says it is another name of a found file
    /// (spec F05, D-F05-45).
    pub(crate) fn is_linked(&self, sha256: &Sha256Hex) -> bool {
        reference(self.dir, sha256).is_some_and(|found| found.linked)
    }

    /// Reads the stored file of `pin` back and compares it with the pin: its length, and the
    /// SHA-256 of its bytes as they are on the disk.
    ///
    /// `Ok(None)`: the store does not hold the artifact. `SIZE_MISMATCH` or `DIGEST_MISMATCH`:
    /// it holds a file that is no longer the pin's; nothing is removed here. `cancel` is read
    /// between blocks.
    pub fn verify(
        &self,
        pin: &ArtifactPin,
        cancel: &AtomicBool,
    ) -> Result<Option<Stored>, StoreError> {
        let sha256 = digest_of(pin)?;
        let artifact = KbRef::from(pin.id.as_str());
        let path = rel(BLOBS, &sha256, "");
        let blob = at(self.dir, &path);
        let Some(found) =
            reference(self.dir, &sha256).filter(|found| found.artifacts.contains(&artifact))
        else {
            return Ok(None);
        };
        if !blob.is_file() {
            return Ok(None);
        }
        check_file(&blob, pin.bytes, &sha256, cancel)?;
        Ok(Some(Stored {
            artifact,
            sha256,
            bytes: pin.bytes,
            path,
            fetched: false,
            source: found.source,
        }))
    }

    /// Removes what the store holds for `artifact`: the artifact from its reference, the
    /// stored file and the reference when no other artifact names them, and an unfinished
    /// download. It succeeds when there is nothing, and returns what it removed, relative to
    /// the state root, sorted.
    ///
    /// **`record` is the proof.** The caller hands the undo record it is applying, and
    /// nothing is removed unless that record's action is `remove_artifact` for this artifact
    /// (`UNDO_FAILED` otherwise). Whether a verified model is kept instead is the caller's
    /// answer before it calls (spec F04, D-F04-26); there is no other way to remove a stored
    /// file. It asks no release, so an artifact of an older release is removed as well.
    pub fn remove(&self, artifact: &KbRef, record: &UndoRecord) -> Result<Vec<String>, StoreError> {
        let refused = |why: String| StoreError::new(ActionCode::UndoFailed, why);
        if !matches!(&record.action, UndoAction::RemoveArtifact { artifact: named } if named == artifact)
        {
            return Err(refused(format!(
                "the undo record that was handed over does not remove `{artifact}`"
            )));
        }
        self.locked()?;
        let mut removed = Vec::new();
        let mut delete = |path: String| -> Result<(), StoreError> {
            if remove_file(&at(self.dir, &path))
                .map_err(|error| refused(error.kind().to_string()))?
            {
                removed.push(path);
            }
            Ok(())
        };
        for sha256 in documents(self.dir, REFS) {
            let Some(mut found) = reference(self.dir, &sha256) else {
                continue;
            };
            if !found.artifacts.contains(artifact) {
                continue;
            }
            found.artifacts.retain(|listed| listed != artifact);
            if found.artifacts.is_empty() {
                delete(rel(BLOBS, &sha256, ""))?;
                delete(rel(REFS, &sha256, DOCUMENT))?;
            } else {
                // Another artifact is this file too: the file stays, and says for whom.
                self.write_document(&rel(REFS, &sha256, DOCUMENT), &found)?;
            }
        }
        for sha256 in documents(self.dir, DOWNLOADS) {
            if partial_record(self.dir, &sha256).is_some_and(|found| &found.artifact == artifact) {
                delete(rel(DOWNLOADS, &sha256, PART))?;
                delete(rel(DOWNLOADS, &sha256, DOCUMENT))?;
            }
        }
        removed.sort();
        Ok(removed)
    }
}
