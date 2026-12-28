// SPDX-License-Identifier: Apache-2.0
//! A build that is a folder, laid out from its stored files (spec F05, D-F05-34).
//!
//! ```text
//! <state root>/
//!   store/folders/<id>/<path>        the build's files, each under the path the release states
//!   store/refs/folders/<id>.json     which build it is: the model, the main pin, each path
//! ```
//!
//! The store keeps what it kept: one verified file per pin, under its digest. A folder is those
//! files under the names an engine expects, each a hard link to its stored file — the bytes are
//! on the disk once — or a copy, hashed as it is written, where the volume refuses a link. Never
//! a symbolic link. `<id>` is the SHA-256 of the build's list of digests and paths, so the only
//! names taken from a release are the paths under it, and each was held to a form first
//! ([`fire_types::recipe::build_folder_refusal`]).
//!
//! Laid out whole or not at all: built beside its place, renamed into it, the reference written
//! last. A folder without its reference is no folder of the store's.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use fire_state::StateDir;
use fire_types::kb::Sha256Hex;
use fire_types::{
    ActionCode, CatalogArtifact, CatalogFolderFile, FolderRef, FolderRefFile, KbRef,
    SCHEMA_VERSION, UndoAction, UndoRecord,
};
use sha2::{Digest, Sha256};

use crate::store::{
    BLOBS, DOCUMENT, Store, StoreError, at, read_document, reference, rel, remove_file,
};

/// The folder of laid-out builds.
pub(crate) const FOLDERS: &str = "store/folders";
/// The folder of their references.
pub(crate) const FOLDER_REFS: &str = "store/refs/folders";
/// What follows a folder's name while it is being laid out beside its place.
const LAYING: &str = ".laying";

/// How one file of a folder is made from its stored file. See [`Store::linking_through`].
pub type Link = fn(&Path, &Path) -> std::io::Result<()>;

/// A build's folder, as the store laid it out or found it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LaidOut {
    /// The folder's id: the SHA-256 of the build's list of digests and paths.
    pub id: Sha256Hex,
    /// Where it is, relative to the state root, with forward slashes.
    pub path: String,
    /// How many files it holds.
    pub files: usize,
    /// How many of them this call wrote as copies, because the volume refused a link.
    pub copied: usize,
    /// Whether this call laid it out. `false` is stated: it was in place, and nothing was
    /// written.
    pub laid: bool,
}

fn hex(digest: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut out = String::with_capacity(digest.len() * 2);
    for byte in digest {
        let _ = write!(out, "{byte:02x}");
    }
    out
}

/// The id of the folder these files make: the SHA-256 of one `<sha256> <path>` line each, in
/// the paths' byte order. Two builds with the same files under the same paths are one folder.
/// `None`: there is no file.
pub fn folder_id(files: &[CatalogFolderFile]) -> Option<Sha256Hex> {
    if files.is_empty() {
        return None;
    }
    let mut lines: Vec<(&str, &str)> = files
        .iter()
        .map(|file| (file.path.as_str(), file.sha256.as_str()))
        .collect();
    lines.sort_unstable();
    let mut hasher = Sha256::new();
    for (path, sha256) in lines {
        hasher.update(sha256.as_bytes());
        hasher.update(b" ");
        hasher.update(path.as_bytes());
        hasher.update(b"\n");
    }
    hex(&hasher.finalize()).parse().ok()
}

/// Where the folder of this id lies, relative to the state root, with forward slashes: what
/// an undo record of it is accounted under. It says nothing of whether one is there.
pub fn folder_place(id: &Sha256Hex) -> String {
    format!("{FOLDERS}/{id}")
}

fn place_of(id: &Sha256Hex) -> String {
    folder_place(id)
}

fn reference_of(id: &Sha256Hex) -> String {
    format!("{FOLDER_REFS}/{id}{DOCUMENT}")
}

/// The reference of a laid-out folder, when it reads and is that folder's.
fn folder_ref(dir: &StateDir, id: &Sha256Hex) -> Option<FolderRef> {
    read_document::<FolderRef>(dir, &reference_of(id)).filter(|found| &found.id == id)
}

fn under(folder: &Path, path: &str) -> PathBuf {
    let mut place = folder.to_path_buf();
    place.extend(path.split('/'));
    place
}

/// Whether the folder `id` is in place for `files`: its reference reads and lists exactly
/// them, and under it every path is an ordinary file of its pin's size. A file that is there
/// with another size, or that is no ordinary file, is a refusal and never "not in place": a
/// folder somebody wrote into is not laid out over, and not served.
fn in_place(
    dir: &StateDir,
    id: &Sha256Hex,
    files: &[CatalogFolderFile],
) -> Result<bool, StoreError> {
    let Some(found) = folder_ref(dir, id) else {
        return Ok(false);
    };
    let listed = |file: &CatalogFolderFile| {
        found.files.iter().any(|kept| {
            kept.path == file.path
                && kept.sha256.as_str() == file.sha256
                && kept.bytes == file.bytes
        })
    };
    if found.files.len() != files.len() || !files.iter().all(listed) {
        return Ok(false);
    }
    let folder = at(dir, &place_of(id));
    for file in files {
        match fs::symlink_metadata(under(&folder, &file.path)) {
            Err(_) => return Ok(false),
            Ok(kept) if kept.is_file() && kept.len() == file.bytes => {}
            Ok(kept) if kept.is_file() => {
                return Err(StoreError::new(
                    ActionCode::SizeMismatch,
                    format!(
                        "the file `{}` of the folder is {} bytes and its pin states {}",
                        file.path,
                        kept.len(),
                        file.bytes
                    ),
                ));
            }
            Ok(_) => {
                return Err(StoreError::new(
                    ActionCode::DigestMismatch,
                    format!("`{}` of the folder is no ordinary file", file.path),
                ));
            }
        }
    }
    Ok(true)
}

/// The folder of a build, relative to the state root, with forward slashes: answered only for
/// a folder that is in place — its reference names these files, and each is there with its
/// pin's size. It reads no file's bytes. `None`: the build states no folder, it is not laid
/// out, or a file of it is no longer what its pin states.
pub fn folder_of(dir: &StateDir, artifact: &CatalogArtifact) -> Option<String> {
    folder_standing(dir, &artifact.folder).ok().flatten()
}

/// What stands where the folder of `files` would be: `Ok(Some(path))` when it is in place,
/// `Ok(None)` when nothing of the store's is there — there is no file, or no reference names
/// these files — and a refusal when a file of a folder in place is no longer what its pin
/// states (`SIZE_MISMATCH`, `DIGEST_MISMATCH`). The refusal is what [`folder_of`] leaves out:
/// whoever is about to lay the folder out asks here first, so that a folder somebody wrote
/// into is reported and never taken for one that is simply not there.
pub fn folder_standing(
    dir: &StateDir,
    files: &[CatalogFolderFile],
) -> Result<Option<String>, StoreError> {
    let Some(id) = folder_id(files) else {
        return Ok(None);
    };
    Ok(in_place(dir, &id, files)?.then(|| place_of(&id)))
}

/// The folders of the builds whose main pin is `artifact`, as `catalog` joins them and as the
/// store holds them: [`folder_of`] of every build of that pin that states a folder, each folder
/// once, sorted. Two builds may share a main pin and differ in the files beside it — two models
/// of the same weights, say — so the first build of the pin is not enough: the one laid out may
/// be the second (D-F04-175). Empty: no build of that pin states a folder, or none is in place.
/// More than one: several such builds are laid out, and the pin alone does not say which.
pub fn folders_of_build(
    dir: &StateDir,
    catalog: &fire_types::Catalog,
    artifact: &KbRef,
) -> Vec<String> {
    folders_of_pin(
        dir,
        catalog.entries.iter().flat_map(|entry| &entry.artifacts),
        artifact,
    )
}

fn folders_of_pin<'c>(
    dir: &StateDir,
    builds: impl IntoIterator<Item = &'c CatalogArtifact>,
    artifact: &KbRef,
) -> Vec<String> {
    let mut found: Vec<String> = builds
        .into_iter()
        .filter(|build| &build.artifact == artifact && !build.folder.is_empty())
        .filter_map(|build| folder_of(dir, build))
        .collect();
    found.sort();
    found.dedup();
    found
}

/// Marks a file read-only: a file of a folder is its stored file behind a link, and an engine
/// that wrote into one would write into the store (D-F05-34).
fn read_only(path: &Path) -> std::io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    if !permissions.readonly() {
        permissions.set_readonly(true);
        fs::set_permissions(path, permissions)?;
    }
    Ok(())
}

/// Copies a stored file to `target`, which must not be there, and compares what was written
/// with the digest: a copy is the pin's bytes or it is not kept.
fn copy_hashed(
    stored: &Path,
    target: &Path,
    sha256: &Sha256Hex,
    cancel: &AtomicBool,
) -> Result<(), StoreError> {
    copy_hashed_as(stored, target, sha256, cancel, "a file of the folder")
}

/// [`copy_hashed`], naming what is copied as `what` in its refusals. The copy is left where it
/// is when its bytes are not the pin's: the caller removes it, as its own file.
pub(crate) fn copy_hashed_as(
    stored: &Path,
    target: &Path,
    sha256: &Sha256Hex,
    cancel: &AtomicBool,
    what: &str,
) -> Result<(), StoreError> {
    let failed = |error: &std::io::Error| {
        StoreError::new(
            ActionCode::WriteFailed,
            format!("{what} could not be copied: {}", error.kind()),
        )
    };
    let mut from = fs::File::open(stored).map_err(|error| failed(&error))?;
    let mut to = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(target)
        .map_err(|error| failed(&error))?;
    let mut hasher = Sha256::new();
    let mut block = vec![0_u8; crate::Limits::default().block_bytes];
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err(StoreError::new(
                ActionCode::Cancelled,
                format!("stopped while {what} was being copied"),
            ));
        }
        match from.read(&mut block) {
            Ok(0) => break,
            Ok(read) => {
                hasher.update(&block[..read]);
                to.write_all(&block[..read])
                    .map_err(|error| failed(&error))?;
            }
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
            Err(error) => return Err(failed(&error)),
        }
    }
    to.flush().map_err(|error| failed(&error))?;
    if hex(&hasher.finalize()) == sha256.as_str() {
        Ok(())
    } else {
        Err(StoreError::new(
            ActionCode::DigestMismatch,
            format!("the bytes of {what} that were copied are not the content the release pins"),
        ))
    }
}

/// Removes a folder with everything in it; one that is not there is removed already.
fn remove_tree(folder: &Path) -> Result<(), StoreError> {
    fire_state::atomic::remove_folder(folder).map_err(|error| {
        StoreError::new(
            ActionCode::WriteFailed,
            format!(
                "a folder of the store could not be removed: {}",
                error.kind()
            ),
        )
    })
}

impl Store<'_> {
    /// The same store, making each file of a folder through `link`.
    ///
    /// A seam for a test that needs a volume that refuses a hard link. Nothing that ships
    /// calls it.
    #[must_use]
    pub fn linking_through(mut self, link: Link) -> Self {
        self.link = link;
        self
    }

    /// Lays out the folder of a build that states one, from its stored files, and answers
    /// where it is (D-F05-34).
    ///
    /// `Ok(None)`: a file of the build is not in the store, verified and listed for its pin;
    /// nothing is written, and nothing is answered in the folder's place. A folder already in
    /// place is answered as it is, with `laid: false`, and nothing is recorded. A file of a
    /// folder in place that is no longer its pin's size is `SIZE_MISMATCH`: the folder is not
    /// laid out over, and is not served. `model` is written into the reference, and is not a
    /// name on the disk.
    pub fn lay_out(
        &self,
        model: &KbRef,
        artifact: &CatalogArtifact,
        cancel: &AtomicBool,
    ) -> Result<Option<LaidOut>, StoreError> {
        self.lay_out_files(model, &artifact.artifact, &artifact.folder, cancel)
    }

    /// [`Store::lay_out`] of a build named by its main pin and its files: what an action of a
    /// plan holds of a build, which is no more than that (spec F04, D-F04-175).
    pub fn lay_out_files(
        &self,
        model: &KbRef,
        artifact: &KbRef,
        files: &[CatalogFolderFile],
        cancel: &AtomicBool,
    ) -> Result<Option<LaidOut>, StoreError> {
        let Some(id) = folder_id(files) else {
            return Err(StoreError::new(
                ActionCode::RecipeInvalid,
                format!("the build `{artifact}` states no folder"),
            ));
        };
        let paths: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
        if let Some(why) = fire_types::recipe::build_folder_refusal(&paths) {
            return Err(StoreError::new(ActionCode::PathRefused, why));
        }
        self.locked()?;
        let path = place_of(&id);
        if in_place(self.dir, &id, files)? {
            return Ok(Some(LaidOut {
                id,
                path,
                files: files.len(),
                copied: 0,
                laid: false,
            }));
        }

        // Every file of the build, stored and listed for its pin, or no folder at all.
        let mut stored = Vec::with_capacity(files.len());
        for file in files {
            let Ok(sha256) = file.sha256.parse::<Sha256Hex>() else {
                return Err(StoreError::new(
                    ActionCode::RecipeInvalid,
                    format!("the pin `{}` does not state a SHA-256", file.artifact),
                ));
            };
            let listed = reference(self.dir, &sha256)
                .is_some_and(|found| found.artifacts.contains(&file.artifact));
            let blob = at(self.dir, &rel(BLOBS, &sha256, ""));
            let there =
                fs::metadata(&blob).is_ok_and(|found| found.is_file() && found.len() == file.bytes);
            if !(listed && there) {
                return Ok(None);
            }
            stored.push((file, sha256, blob));
        }

        // What an earlier attempt left — beside the place, or in it with no reference that
        // reads — is not something to add to.
        let (place, temp) = (
            at(self.dir, &path),
            at(self.dir, &format!("{path}{LAYING}")),
        );
        remove_tree(&temp)?;
        remove_tree(&place)?;
        let copied = match self.fill(&temp, &stored, cancel) {
            Ok(copied) => copied,
            Err(error) => {
                let _ = remove_tree(&temp);
                return Err(error);
            }
        };
        if let Err(error) = fs::rename(&temp, &place) {
            let _ = remove_tree(&temp);
            return Err(StoreError::new(
                ActionCode::WriteFailed,
                format!("the folder could not be put in its place: {}", error.kind()),
            ));
        }
        // The reference last: until it is written the folder is nobody's.
        let mut listed: Vec<FolderRefFile> = stored
            .iter()
            .map(|(file, sha256, _)| FolderRefFile {
                path: file.path.clone(),
                sha256: sha256.clone(),
                bytes: file.bytes,
            })
            .collect();
        listed.sort_by(|a, b| a.path.cmp(&b.path));
        self.write_document(
            &reference_of(&id),
            &FolderRef {
                schema_version: SCHEMA_VERSION,
                id: id.clone(),
                model: model.clone(),
                artifact: artifact.clone(),
                files: listed,
            },
        )?;
        Ok(Some(LaidOut {
            id,
            path,
            files: files.len(),
            copied,
            laid: true,
        }))
    }

    /// Makes every file of a folder in `temp`: a link to its stored file, or a copy where the
    /// volume refuses one. Answers how many were copied.
    fn fill(
        &self,
        temp: &Path,
        stored: &[(&CatalogFolderFile, Sha256Hex, PathBuf)],
        cancel: &AtomicBool,
    ) -> Result<usize, StoreError> {
        let failed = |error: &std::io::Error| {
            StoreError::new(
                ActionCode::WriteFailed,
                format!("a file of the folder could not be made: {}", error.kind()),
            )
        };
        let mut copied = 0;
        for (file, sha256, blob) in stored {
            if cancel.load(Ordering::SeqCst) {
                return Err(StoreError::new(
                    ActionCode::Cancelled,
                    "stopped while a folder was being laid out",
                ));
            }
            let target = under(temp, &file.path);
            if let Some(parent) = target.parent() {
                fs::create_dir_all(parent).map_err(|error| failed(&error))?;
            }
            // A stored file that is another name of a found file is another program's too: it
            // is never marked, and the folder holds a copy of it (D-F05-45).
            if self.is_linked(sha256) {
                copy_hashed(blob, &target, sha256, cancel)?;
                read_only(&target).map_err(|error| failed(&error))?;
                copied += 1;
                continue;
            }
            // Read-only from the first folder that links it: what is written through a name
            // of the folder would be written into the stored file.
            read_only(blob).map_err(|error| failed(&error))?;
            if (self.link)(blob, &target).is_err() {
                copy_hashed(blob, &target, sha256, cancel)?;
                read_only(&target).map_err(|error| failed(&error))?;
                copied += 1;
            }
        }
        Ok(copied)
    }

    /// Removes the folder a build was laid out as, and its reference: the reference first, so
    /// that a folder half removed is never taken for one in place. It succeeds when there is
    /// none, and returns what it removed, relative to the state root, sorted. The stored files
    /// stay: each goes by [`Store::remove`], by its own record, when no other build names it.
    ///
    /// **`record` is the proof, and it is a proof of its own**: nothing is removed unless its
    /// action is `remove_model_folder` (`UNDO_FAILED` otherwise), and then only the folder of
    /// the id it names — so the record that removes a build's main file does not remove the
    /// build's folder, nor this one a stored file. A folder of that id whose reference names
    /// another build is that build's — two builds of the same files are one folder, laid out
    /// by the first — and is left where it is. What an attempt that was stopped left beside
    /// the folder's place, and a folder with no reference that reads, go with it.
    pub fn remove_folder(&self, record: &UndoRecord) -> Result<Vec<String>, StoreError> {
        let refused = |why: String| StoreError::new(ActionCode::UndoFailed, why);
        let UndoAction::RemoveModelFolder {
            artifact,
            folder: id,
        } = &record.action
        else {
            return Err(refused(
                "the undo record that was handed over removes no folder of a build".to_owned(),
            ));
        };
        self.locked()?;
        if folder_ref(self.dir, id).is_some_and(|found| &found.artifact != artifact) {
            return Ok(Vec::new());
        }
        let mut removed = Vec::new();
        let (document, folder) = (reference_of(id), place_of(id));
        if remove_file(&at(self.dir, &document))
            .map_err(|error| refused(error.kind().to_string()))?
        {
            removed.push(document);
        }
        for path in [format!("{folder}{LAYING}"), folder] {
            let place = at(self.dir, &path);
            if place.exists() {
                remove_tree(&place).map_err(|error| refused(error.detail))?;
                removed.push(path);
            }
        }
        removed.sort();
        Ok(removed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_state::StateLock;
    use fire_types::ArtifactSource;
    use fire_types::kb::{ArtifactTrust, KbModelFormat};
    use serde_json::json;

    struct Root {
        _folder: tempfile::TempDir,
        dir: StateDir,
        lock: StateLock,
    }

    fn root() -> Root {
        let folder = tempfile::tempdir().unwrap();
        let dir = StateDir::new(folder.path());
        let lock = StateLock::acquire(folder.path(), "test", "0").unwrap();
        Root {
            _folder: folder,
            dir,
            lock,
        }
    }

    static NEVER: AtomicBool = AtomicBool::new(false);

    /// The four files of a made-up build, two of them in a folder of the folder.
    fn four() -> Vec<(&'static str, &'static str, &'static [u8])> {
        vec![
            (
                "example.weights",
                "weights.bin",
                b"the weights, which are the main file",
            ),
            ("example.settings", "settings.json", b"{ \"window\": 8 }"),
            ("example.words", "words/list.txt", b"one two three"),
            ("example.merges", "words/merges.txt", b"on e, tw o"),
        ]
    }

    fn digest(bytes: &[u8]) -> String {
        hex(&Sha256::digest(bytes))
    }

    /// Puts `bytes` in the store as the verified file of `artifact`, as a fetch leaves it.
    fn keep(store: &Store<'_>, artifact: &str, bytes: &[u8]) {
        let sha256: Sha256Hex = digest(bytes).parse().unwrap();
        let blob = at(store.dir, &rel(BLOBS, &sha256, ""));
        fs::create_dir_all(blob.parent().unwrap()).unwrap();
        if !blob.exists() {
            fs::write(&blob, bytes).unwrap();
        }
        store
            .refer(
                &KbRef::from(artifact),
                &sha256,
                bytes.len() as u64,
                ArtifactSource::Development,
            )
            .unwrap();
    }

    /// The build of `files` as the catalog joins it: the first file is its main pin.
    fn build(files: &[(&str, &str, &[u8])]) -> CatalogArtifact {
        CatalogArtifact {
            artifact: KbRef::from(files[0].0),
            format: KbModelFormat::Safetensors,
            quant: None,
            bpw: None,
            trust: ArtifactTrust::Vendor,
            engines: vec![KbRef::from("engine.example")],
            bytes: Some(files.iter().map(|file| file.2.len() as u64).sum()),
            sha256: Some(digest(files[0].2)),
            gated: None,
            restricted: None,
            requires_acceptance: None,
            parts: Vec::new(),
            folder: files
                .iter()
                .map(|(artifact, path, bytes)| CatalogFolderFile {
                    path: (*path).to_owned(),
                    artifact: KbRef::from(*artifact),
                    bytes: bytes.len() as u64,
                    sha256: digest(bytes),
                })
                .collect(),
            untested: None,
        }
    }

    fn record(action: &serde_json::Value) -> UndoRecord {
        serde_json::from_value(json!({
            "seq": 1, "at": "2026-11-14T10:00:00.000Z", "run_id": "run_01JD3W5N8Q0000000000000002",
            "journal_seq": 1, "safety": "S1", "action": action
        }))
        .unwrap()
    }

    /// The record that removes the stored file of `artifact`.
    fn removes(artifact: &str) -> UndoRecord {
        record(&json!({ "op": "remove_artifact", "artifact": artifact }))
    }

    /// The record that removes the folder `id` of the build whose main pin is `artifact`.
    fn removes_folder(artifact: &str, id: &Sha256Hex) -> UndoRecord {
        record(&json!({ "op": "remove_model_folder", "artifact": artifact, "folder": id }))
    }

    /// A-F05-21: a build of four files, two of them in a folder of it, is laid out from its
    /// stored files once they are all there; a second lay-out records nothing; removal takes
    /// the folder and leaves the stored files.
    #[test]
    fn a_build_of_several_files_is_laid_out_whole_and_found_in_place() {
        let root = root();
        let store = Store::new(&root.dir, &root.lock);
        let files = four();
        let build = build(&files);
        let model = KbRef::from("model.example");

        // One file short: no folder, and nothing written in its place.
        for (artifact, _, bytes) in &files[..3] {
            keep(&store, artifact, bytes);
        }
        assert_eq!(store.lay_out(&model, &build, &NEVER).unwrap(), None);
        assert_eq!(folder_of(&root.dir, &build), None);
        assert!(!at(&root.dir, FOLDERS).exists());

        keep(&store, files[3].0, files[3].2);
        let laid = store.lay_out(&model, &build, &NEVER).unwrap().unwrap();
        assert!(laid.laid);
        assert_eq!((laid.files, laid.copied), (4, 0), "this volume links");
        assert_eq!(laid.path, format!("{FOLDERS}/{}", laid.id));
        assert_eq!(folder_of(&root.dir, &build), Some(laid.path.clone()));
        let folder = at(&root.dir, &laid.path);
        for (_, path, bytes) in &files {
            let place = under(&folder, path);
            assert_eq!(fs::read(&place).unwrap(), *bytes, "{path}");
            // An ordinary file, never a symbolic link, and not one to write into.
            let kept = fs::symlink_metadata(&place).unwrap();
            assert!(kept.is_file() && kept.permissions().readonly(), "{path}");
        }
        // Nothing beside it, and the reference says which build it is.
        assert!(!at(&root.dir, &format!("{}{LAYING}", laid.path)).exists());
        let reference: FolderRef = read_document(&root.dir, &reference_of(&laid.id)).unwrap();
        assert_eq!(
            (reference.model.as_str(), reference.artifact.as_str()),
            ("model.example", "example.weights")
        );
        assert_eq!(
            reference
                .files
                .iter()
                .map(|file| file.path.as_str())
                .collect::<Vec<_>>(),
            [
                "settings.json",
                "weights.bin",
                "words/list.txt",
                "words/merges.txt"
            ]
        );

        // The same files under the same paths are the same folder, in any order; a second
        // lay-out finds it and writes nothing.
        let mut reordered = build.clone();
        reordered.folder.reverse();
        assert_eq!(folder_id(&reordered.folder), Some(laid.id.clone()));
        let again = store.lay_out(&model, &reordered, &NEVER).unwrap().unwrap();
        assert_eq!(
            (again.laid, again.path.as_str()),
            (false, laid.path.as_str())
        );
        // Another file under one path is another folder.
        let mut other = build.clone();
        other.folder[1].sha256 = digest(b"other settings");
        assert_ne!(folder_id(&other.folder), Some(laid.id.clone()));

        // What stands is asked without reading a byte, and is the same answer.
        assert_eq!(
            folder_standing(&root.dir, &build.folder).unwrap(),
            Some(laid.path.clone())
        );
        assert_eq!(folder_standing(&root.dir, &other.folder).unwrap(), None);
    }

    /// D-F04-175: two builds that share a main pin and differ in the file beside it are two
    /// folders. The one laid out is found whichever the catalog lists first; with both laid out,
    /// both are answered, and the pin alone does not choose.
    #[test]
    fn builds_that_share_a_main_pin_are_found_by_the_folder_laid_out() {
        let root = root();
        let store = Store::new(&root.dir, &root.lock);
        let first: Vec<(&str, &str, &[u8])> = vec![
            (
                "example.weights",
                "weights.bin",
                b"the weights both builds share",
            ),
            ("example.settings", "settings.json", b"{ \"window\": 8 }"),
        ];
        let second: Vec<(&str, &str, &[u8])> = vec![
            (
                "example.weights",
                "weights.bin",
                b"the weights both builds share",
            ),
            ("example.other", "settings.json", b"{ \"window\": 16 }"),
        ];
        let (first, second) = (build(&first), build(&second));
        for (artifact, _, bytes) in [
            (
                "example.weights",
                "",
                b"the weights both builds share".as_slice(),
            ),
            ("example.settings", "", b"{ \"window\": 8 }".as_slice()),
            ("example.other", "", b"{ \"window\": 16 }".as_slice()),
        ] {
            keep(&store, artifact, bytes);
        }
        let pin = KbRef::from("example.weights");
        let builds = [first.clone(), second.clone()];
        assert_eq!(
            folders_of_pin(&root.dir, &builds, &pin),
            Vec::<String>::new()
        );

        // Only the second is laid out: it is the one answered, though the first comes first.
        let laid = store
            .lay_out(&KbRef::from("model.second"), &second, &NEVER)
            .unwrap()
            .unwrap();
        assert_eq!(
            folders_of_pin(&root.dir, &builds, &pin),
            std::slice::from_ref(&laid.path)
        );

        // Both laid out: both answered, each once, whatever the order of the catalog.
        let other = store
            .lay_out(&KbRef::from("model.first"), &first, &NEVER)
            .unwrap()
            .unwrap();
        let mut both = vec![laid.path.clone(), other.path];
        both.sort();
        assert_eq!(folders_of_pin(&root.dir, &builds, &pin), both);
        let reversed = [second, first];
        assert_eq!(folders_of_pin(&root.dir, &reversed, &pin), both);
        // Another pin has none.
        assert_eq!(
            folders_of_pin(&root.dir, &builds, &KbRef::from("example.settings")),
            Vec::<String>::new()
        );
    }

    /// A-F05-21, D-F04-175: a folder is removed by a record of its own, which names it by its
    /// id — not by the record of the build's main file, not by another build's, not by one for
    /// another folder — and which removes no stored file; each stored file a folder linked is
    /// still removed by its own record.
    #[test]
    fn a_folder_is_removed_by_its_own_record_and_its_files_by_theirs() {
        let root = root();
        let store = Store::new(&root.dir, &root.lock);
        let files = four();
        let build = build(&files);
        for (artifact, _, bytes) in &files {
            keep(&store, artifact, bytes);
        }
        let laid = store
            .lay_out(&KbRef::from("model.example"), &build, &NEVER)
            .unwrap()
            .unwrap();
        let folder = at(&root.dir, &laid.path);
        let mut other = build.clone();
        other.folder[1].sha256 = digest(b"other settings");

        // Removal needs a record of its own: the one that removes the build's main file does
        // not remove its folder, and the folder's record names the folder by its id.
        let refused = store
            .remove_folder(&removes("example.weights"))
            .unwrap_err();
        assert_eq!(refused.code, ActionCode::UndoFailed);
        assert!(folder.is_dir());
        // A record of another build for this id is not this folder's: nothing goes.
        assert_eq!(
            store
                .remove_folder(&removes_folder("example.settings", &laid.id))
                .unwrap(),
            Vec::<String>::new()
        );
        // Nor does a record for another folder of the same build.
        let other_id = folder_id(&other.folder).unwrap();
        assert_eq!(
            store
                .remove_folder(&removes_folder("example.weights", &other_id))
                .unwrap(),
            Vec::<String>::new()
        );
        assert!(folder.is_dir());
        // And the folder's record removes no stored file.
        assert_eq!(
            store
                .remove(
                    &KbRef::from("example.weights"),
                    &removes_folder("example.weights", &laid.id)
                )
                .unwrap_err()
                .code,
            ActionCode::UndoFailed
        );
        // Its own record takes the reference and the folder, and leaves every stored file
        // for its own removal.
        let removed = store
            .remove_folder(&removes_folder("example.weights", &laid.id))
            .unwrap();
        assert_eq!(removed, [laid.path.clone(), reference_of(&laid.id)]);
        assert!(!folder.exists());
        assert_eq!(folder_of(&root.dir, &build), None);
        for (artifact, _, bytes) in &files {
            let sha256: Sha256Hex = digest(bytes).parse().unwrap();
            assert!(
                at(&root.dir, &rel(BLOBS, &sha256, "")).is_file(),
                "{artifact}"
            );
        }
        // And a stored file a folder linked can still be removed by its own record.
        let gone = store
            .remove(&KbRef::from("example.words"), &removes("example.words"))
            .unwrap();
        assert_eq!(gone.len(), 2, "{gone:?}");
        // Removing what is not there removes nothing.
        assert_eq!(
            store
                .remove_folder(&removes_folder("example.weights", &laid.id))
                .unwrap(),
            Vec::<String>::new()
        );
    }

    /// A-F05-25 (D-F05-45): a stored file that is another name of a found file is laid out as a
    /// copy, and neither it nor the found file is marked; the build's other files are linked.
    #[test]
    fn a_folder_holding_a_linked_found_file_lays_out_a_copy_and_marks_nothing() {
        let root = root();
        let store = Store::new(&root.dir, &root.lock);
        let files = four();
        let build = build(&files);
        let (artifact, _, weights) = files[0];
        let elsewhere = tempfile::tempdir().unwrap();
        let found = elsewhere.path().join(format!("sha256-{}", digest(weights)));
        fs::write(&found, weights).unwrap();
        let pin: fire_types::kb::ArtifactPin = serde_json::from_value(json!({
            "id": artifact, "kind": "model-file", "urls": ["https://example.org/weights.bin"],
            "bytes": weights.len(), "sha256": digest(weights), "licence": "MIT",
            "supply_chain": "hashed-archive"
        }))
        .unwrap();
        // The found file on the store's volume: the test's temporary folders are on one.
        store
            .adopt(&pin, &found, crate::Bring::LinkOrCopy, &NEVER)
            .unwrap();
        for (artifact, _, bytes) in &files[1..] {
            keep(&store, artifact, bytes);
        }
        let laid = store
            .lay_out(&KbRef::from("model.example"), &build, &NEVER)
            .unwrap()
            .unwrap();
        let sha256: Sha256Hex = digest(weights).parse().unwrap();
        if store.is_linked(&sha256) {
            assert_eq!(
                (laid.files, laid.copied),
                (4, 1),
                "the linked file is copied"
            );
            assert!(!fs::metadata(&found).unwrap().permissions().readonly());
            let blob = at(&root.dir, &rel(BLOBS, &sha256, ""));
            assert!(!fs::metadata(&blob).unwrap().permissions().readonly());
        }
        let folder = at(&root.dir, &laid.path);
        assert_eq!(fs::read(under(&folder, files[0].1)).unwrap(), weights);
        assert_eq!(
            fs::read(&found).unwrap(),
            weights,
            "the found file is as it was"
        );
    }

    /// A-F05-21: where the volume refuses a link each file is a copy with the pin's bytes; a
    /// stored file that is not its pin's bytes is not copied into a folder.
    #[test]
    fn a_volume_that_refuses_a_link_gets_copies_that_are_the_pins_bytes() {
        let (root, other) = (root(), root());
        let no_links: Link = |_, _| Err(std::io::Error::other("this volume links nothing"));
        let store = Store::new(&root.dir, &root.lock).linking_through(no_links);
        let files = four();
        let build = build(&files);
        for (artifact, _, bytes) in &files {
            keep(&store, artifact, bytes);
        }
        let laid = store
            .lay_out(&KbRef::from("model.example"), &build, &NEVER)
            .unwrap()
            .unwrap();
        assert_eq!((laid.files, laid.copied), (4, 4));
        let folder = at(&root.dir, &laid.path);
        for (_, path, bytes) in &files {
            assert_eq!(fs::read(under(&folder, path)).unwrap(), *bytes, "{path}");
        }

        // A stored file whose bytes changed but not its length: the copy is hashed as it is
        // written, so the folder is not made and nothing is left beside its place.
        let store = Store::new(&other.dir, &other.lock).linking_through(no_links);
        for (artifact, _, bytes) in &files {
            keep(&store, artifact, bytes);
        }
        let sha256: Sha256Hex = digest(files[2].2).parse().unwrap();
        let blob = at(&other.dir, &rel(BLOBS, &sha256, ""));
        fs::write(&blob, b"ONE two three").unwrap();
        let refused = store
            .lay_out(&KbRef::from("model.example"), &build, &NEVER)
            .unwrap_err();
        assert_eq!(refused.code, ActionCode::DigestMismatch);
        assert!(!at(&other.dir, &laid.path).exists());
        assert!(!at(&other.dir, &format!("{}{LAYING}", laid.path)).exists());
        assert_eq!(folder_of(&other.dir, &build), None);
    }

    /// A-F05-21: a file of a folder in place that is no longer its pin's size is refused, and
    /// the folder is neither laid out over nor answered; a folder with no reference that reads
    /// is laid out afresh; a path of a refused form lays nothing out.
    #[test]
    fn a_folder_somebody_changed_is_refused_and_a_half_made_one_is_made_again() {
        let root = root();
        let no_links: Link = |_, _| Err(std::io::Error::other("this volume links nothing"));
        // Copies, so that a file of the folder can be changed without changing a stored one.
        let store = Store::new(&root.dir, &root.lock).linking_through(no_links);
        let files = four();
        let build = build(&files);
        let model = KbRef::from("model.example");
        for (artifact, _, bytes) in &files {
            keep(&store, artifact, bytes);
        }
        let laid = store.lay_out(&model, &build, &NEVER).unwrap().unwrap();
        let folder = at(&root.dir, &laid.path);

        // The reference gone: the folder is nobody's, and is made again.
        fs::remove_file(at(&root.dir, &reference_of(&laid.id))).unwrap();
        assert_eq!(folder_of(&root.dir, &build), None);
        let again = store.lay_out(&model, &build, &NEVER).unwrap().unwrap();
        assert!(again.laid);
        assert_eq!(folder_of(&root.dir, &build), Some(laid.path.clone()));

        // One file longer than its pin states.
        let changed = under(&folder, "settings.json");
        let mut permissions = fs::metadata(&changed).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        permissions.set_readonly(false);
        fs::set_permissions(&changed, permissions).unwrap();
        fs::write(&changed, b"{ \"window\": 8, \"more\": true }").unwrap();
        let refused = store.lay_out(&model, &build, &NEVER).unwrap_err();
        assert_eq!(refused.code, ActionCode::SizeMismatch);
        assert!(refused.detail.contains("settings.json"), "{refused}");
        assert_eq!(folder_of(&root.dir, &build), None);
        // Whoever is about to lay it out is told the same, before anything is recorded.
        assert_eq!(
            folder_standing(&root.dir, &build.folder).unwrap_err().code,
            ActionCode::SizeMismatch
        );

        // A path that leaves the folder is refused before anything is asked of the disk.
        let mut outside = build.clone();
        outside.folder[1].path = "../settings.json".to_owned();
        let refused = store.lay_out(&model, &outside, &NEVER).unwrap_err();
        assert_eq!(refused.code, ActionCode::PathRefused);
        // A build that states no folder has none to lay out.
        let mut plain = build;
        plain.folder.clear();
        assert_eq!(
            store.lay_out(&model, &plain, &NEVER).unwrap_err().code,
            ActionCode::RecipeInvalid
        );
        assert_eq!(folder_of(&root.dir, &plain), None);
        assert_eq!(folder_standing(&root.dir, &plain.folder).unwrap(), None);
    }

    /// D-F04-175: the folder's own record removes what a stopped lay-out left — the folder
    /// with no reference, and the folder beside its place — and never a stored file.
    #[test]
    fn a_folders_record_removes_what_a_stopped_lay_out_left() {
        let root = root();
        let store = Store::new(&root.dir, &root.lock);
        let files = four();
        let build = build(&files);
        for (artifact, _, bytes) in &files {
            keep(&store, artifact, bytes);
        }
        let laid = store
            .lay_out_files(
                &KbRef::from("model.example"),
                &build.artifact,
                &build.folder,
                &NEVER,
            )
            .unwrap()
            .unwrap();

        // Stopped between the folder and its reference, with a second attempt begun beside it.
        fs::remove_file(at(&root.dir, &reference_of(&laid.id))).unwrap();
        let beside = at(&root.dir, &format!("{}{LAYING}", laid.path));
        fs::create_dir_all(&beside).unwrap();
        fs::write(beside.join("weights.bin"), b"half").unwrap();
        let removed = store
            .remove_folder(&removes_folder("example.weights", &laid.id))
            .unwrap();
        assert_eq!(
            removed,
            [laid.path.clone(), format!("{}{LAYING}", laid.path)]
        );
        assert!(!at(&root.dir, &laid.path).exists() && !beside.exists());
        // Every stored file is where it was.
        for (artifact, _, bytes) in &files {
            let sha256: Sha256Hex = digest(bytes).parse().unwrap();
            assert!(
                at(&root.dir, &rel(BLOBS, &sha256, "")).is_file(),
                "{artifact}"
            );
        }
    }
}
