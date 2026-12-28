// SPDX-License-Identifier: Apache-2.0
//! A file found on this machine, brought into the store without a download (spec F05,
//! D-F05-45).
//!
//! The probe lists the files of the stores the scan found (F02): another program's store, a
//! model hub's cache. A found file whose bytes are a pin's **is** that build, and the store takes
//! it in: as another name of the same file, made under the state root, where that cannot change
//! the file ([`Bring::LinkOrCopy`]), or as a copy.
//!
//! Whatever happens here, the found file is never moved, renamed, written, truncated or removed,
//! and none of its mode, owner, access list or attributes is changed: the store reads it, and
//! may give it one more name of its own. Nothing is written in the other store.
//!
//! The bytes reach `downloads/<sha256>.found` — never a download's partial — and are compared
//! with the pin from the disk before the one rename to `store/blobs/<sha256>` (D-F05-16). A
//! linked file is verified wherever a downloaded one is: its bytes are another program's to
//! change, and one changed behind the store's back no longer verifies there.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;

use fire_types::kb::{ArtifactPin, Sha256Hex};
use fire_types::{ActionCode, ArtifactSource, KbRef};

use crate::folder::copy_hashed_as;
use crate::store::{
    BLOBS, DOWNLOADS, Store, StoreError, Stored, at, check_file, digest_of, reference, rel,
    remove_file,
};

/// What a staging file of an adoption's name ends in: never a download's partial.
const FOUND: &str = ".found";

/// How a found file may be brought into the store (spec F05, D-F05-45).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Bring {
    /// As another name of the same file where the system makes one on the store's volume, and
    /// as a copy where it does not.
    LinkOrCopy,
    /// As a copy, always.
    Copy,
}

impl Bring {
    /// How a found file may be brought in: linked only in `user` scope, and only from a store
    /// that names its files by their digest, which never rewrites a file in place. In `system`
    /// scope the store is the administrator's alone, and a share of a stored file to the
    /// engines' account would reach every name of a linked one (spec F19, D-F19-81, D-F19-82):
    /// a copy, always. A file of a plain folder may be rewritten by its owner: a copy.
    #[must_use]
    pub const fn for_found(system_scope: bool, digest_named: bool) -> Self {
        if !system_scope && digest_named {
            Self::LinkOrCopy
        } else {
            Self::Copy
        }
    }
}

/// The found file to read: the path itself, or the file a link there names. Which store a link
/// may lead into is the caller's to judge (F02 D-F02-73); here it must lead to a file.
fn the_file(found: &Path) -> Result<PathBuf, StoreError> {
    // As a stored file that cannot be read is (`check_file`): it is not shown to be the pin's.
    let refused = |why: String| StoreError::new(ActionCode::DigestMismatch, why);
    let itself = fs::symlink_metadata(found)
        .map_err(|error| refused(format!("the found file cannot be read: {}", error.kind())))?;
    let file = if itself.file_type().is_symlink() {
        fs::canonicalize(found).map_err(|error| {
            refused(format!(
                "the link where the file was found leads nowhere: {}",
                error.kind()
            ))
        })?
    } else {
        found.to_path_buf()
    };
    if fs::metadata(&file).is_ok_and(|found| found.is_file()) {
        Ok(file)
    } else {
        Err(refused("what was found is no ordinary file".to_owned()))
    }
}

/// Whether the system would refuse to remove a name of the file without changing it: on
/// Windows a read-only file loses no name until the mark is taken off, and the mark is the
/// file's, under every name. Such a file is copied, so that the store never has to.
fn marked_read_only(metadata: &fs::Metadata) -> bool {
    cfg!(windows) && metadata.permissions().readonly()
}

impl Store<'_> {
    /// Brings the found file at `found` into the store as the verified file of `pin`, without a
    /// download (spec F05, D-F05-45), and returns it as a fetch would, with `fetched: false` and
    /// `source: found`.
    ///
    /// When the store already holds the pin's file it is verified again and the artifact listed
    /// in its reference: the found file is not read. Otherwise the found file must be the pin's
    /// size before anything is read (`SIZE_MISMATCH`), and its bytes the pin's as they are
    /// brought in (`DIGEST_MISMATCH`): either way nothing is stored, the staging name is
    /// removed, and the found file is as it was. `cancel` is read between blocks.
    pub fn adopt(
        &self,
        pin: &ArtifactPin,
        found: &Path,
        bring: Bring,
        cancel: &AtomicBool,
    ) -> Result<Stored, StoreError> {
        self.locked()?;
        let sha256 = digest_of(pin)?;
        let artifact = KbRef::from(pin.id.as_str());
        if let Some(stored) = self.verified_again(&artifact, pin, &sha256, cancel)? {
            return Ok(stored);
        }
        let file = the_file(found)?;
        let metadata = fs::metadata(&file).map_err(|error| {
            StoreError::new(
                ActionCode::DigestMismatch,
                format!("the found file cannot be read: {}", error.kind()),
            )
        })?;
        if metadata.len() != pin.bytes {
            return Err(StoreError::new(
                ActionCode::SizeMismatch,
                format!(
                    "the found file is {} bytes and the pin states {}",
                    metadata.len(),
                    pin.bytes
                ),
            ));
        }
        let write_failed = |error: &std::io::Error| {
            StoreError::new(ActionCode::WriteFailed, error.kind().to_string())
        };
        let staging = at(self.dir, &rel(DOWNLOADS, &sha256, FOUND));
        if let Some(folder) = staging.parent() {
            fs::create_dir_all(folder).map_err(|error| write_failed(&error))?;
        }
        // A staging name left by an adoption that ended is the store's own, and goes.
        remove_file(&staging).map_err(|error| write_failed(&error))?;
        let linked = bring == Bring::LinkOrCopy
            && !marked_read_only(&metadata)
            && (self.link)(&file, &staging).is_ok();
        let checked = if linked {
            check_file(&staging, pin.bytes, &sha256, cancel)
        } else {
            copy_hashed_as(&file, &staging, &sha256, cancel, "the found file")
        };
        if let Err(refused) = checked {
            // Only the store's own name goes: a link's other name is the found file's.
            remove_file(&staging).map_err(|error| write_failed(&error))?;
            return Err(refused);
        }
        let path = rel(BLOBS, &sha256, "");
        let blob = at(self.dir, &path);
        if let Some(folder) = blob.parent() {
            fs::create_dir_all(folder).map_err(|error| write_failed(&error))?;
        }
        fs::rename(&staging, &blob).map_err(|error| write_failed(&error))?;
        if let Some(folder) = blob.parent().and_then(|folder| fs::File::open(folder).ok()) {
            let _ = folder.sync_all();
        }
        let source = self.placed(&artifact, &sha256, pin.bytes, ArtifactSource::Found, linked)?;
        Ok(Stored {
            artifact,
            sha256,
            bytes: pin.bytes,
            path,
            fetched: false,
            source,
        })
    }

    /// The pin's file, when the store already holds it and it still verifies: listed for the
    /// artifact as well. A file that no longer verifies loses its stored name — the store's own
    /// name, never a found file's — and `None` is answered. So does a file with no reference:
    /// whether it is another name of a found file is then not known, and it is brought in again.
    fn verified_again(
        &self,
        artifact: &KbRef,
        pin: &ArtifactPin,
        sha256: &Sha256Hex,
        cancel: &AtomicBool,
    ) -> Result<Option<Stored>, StoreError> {
        let path = rel(BLOBS, sha256, "");
        let blob = at(self.dir, &path);
        if !blob.is_file() {
            return Ok(None);
        }
        let unnamed = || {
            remove_file(&blob)
                .map(|_| None)
                .map_err(|error| StoreError::new(ActionCode::WriteFailed, error.kind().to_string()))
        };
        let Some(known) = reference(self.dir, sha256).filter(|found| found.bytes == pin.bytes)
        else {
            return unnamed();
        };
        match check_file(&blob, pin.bytes, sha256, cancel) {
            Ok(()) => {}
            Err(stopped) if stopped.code == ActionCode::Cancelled => return Err(stopped),
            Err(_) => return unnamed(),
        }
        let source = self.refer(artifact, sha256, pin.bytes, known.source)?;
        Ok(Some(Stored {
            artifact: artifact.clone(),
            sha256: sha256.clone(),
            bytes: pin.bytes,
            path,
            fetched: false,
            source,
        }))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    //! A-F05-25 (D-F05-45), over temporary folders: a found file stands in another program's
    //! store, outside the state root, and is never changed by what the store does.

    use std::sync::atomic::AtomicBool;
    use std::time::SystemTime;

    use fire_state::{StateDir, StateLock};
    use fire_types::{StoreRef, UndoRecord};
    use serde_json::json;
    use sha2::{Digest, Sha256};

    use super::*;
    use crate::folder::Link;
    use crate::store::{DOCUMENT, REFS};

    static NEVER: AtomicBool = AtomicBool::new(false);

    struct World {
        _temp: tempfile::TempDir,
        dir: StateDir,
        lock: StateLock,
        /// Another program's store, beside the state root on the same volume.
        elsewhere: PathBuf,
    }

    fn world() -> World {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let elsewhere = temp.path().join("elsewhere/blobs");
        fs::create_dir_all(&root).unwrap();
        fs::create_dir_all(&elsewhere).unwrap();
        let dir = StateDir::new(&root);
        let lock = StateLock::acquire(&root, "test", "0").unwrap();
        World {
            _temp: temp,
            dir,
            lock,
            elsewhere,
        }
    }

    fn digest(bytes: &[u8]) -> String {
        use std::fmt::Write as _;
        Sha256::digest(bytes)
            .iter()
            .fold(String::new(), |mut hex, byte| {
                let _ = write!(hex, "{byte:02x}");
                hex
            })
    }

    fn pin(id: &str, bytes: &[u8]) -> ArtifactPin {
        serde_json::from_value(json!({
            "id": id, "kind": "model-file", "urls": ["https://example.org/model.gguf"],
            "bytes": bytes.len(), "sha256": digest(bytes), "licence": "MIT",
            "supply_chain": "hashed-archive"
        }))
        .unwrap()
    }

    const WEIGHTS: &[u8] = b"the weights of a model another program keeps";

    /// What a found file is, as a person would see it: its bytes, its time and its mark.
    fn as_it_is(path: &Path) -> (Vec<u8>, SystemTime, bool) {
        let metadata = fs::metadata(path).unwrap();
        (
            fs::read(path).unwrap(),
            metadata.modified().unwrap(),
            metadata.permissions().readonly(),
        )
    }

    fn found(world: &World, bytes: &[u8]) -> PathBuf {
        let path = world.elsewhere.join(format!("sha256-{}", digest(bytes)));
        fs::write(&path, bytes).unwrap();
        path
    }

    fn sha_of(bytes: &[u8]) -> Sha256Hex {
        digest(bytes).parse().unwrap()
    }

    fn reference_of(world: &World, bytes: &[u8]) -> StoreRef {
        crate::store::read_document(&world.dir, &rel(REFS, &sha_of(bytes), DOCUMENT)).unwrap()
    }

    fn blob_of(world: &World, bytes: &[u8]) -> PathBuf {
        at(&world.dir, &rel(BLOBS, &sha_of(bytes), ""))
    }

    fn staging_of(world: &World, bytes: &[u8]) -> PathBuf {
        at(&world.dir, &rel(DOWNLOADS, &sha_of(bytes), FOUND))
    }

    #[cfg(unix)]
    fn same_file(one: &Path, other: &Path) -> bool {
        use std::os::unix::fs::MetadataExt;
        let (one, other) = (fs::metadata(one).unwrap(), fs::metadata(other).unwrap());
        (one.dev(), one.ino()) == (other.dev(), other.ino())
    }

    fn removes(artifact: &str) -> UndoRecord {
        serde_json::from_value(json!({
            "seq": 1, "at": "2026-11-21T10:00:00.000Z",
            "run_id": "run_01JD3W5N8Q0000000000000002", "journal_seq": 1, "safety": "S1",
            "action": { "op": "remove_artifact", "artifact": artifact }
        }))
        .unwrap()
    }

    #[test]
    fn a_found_file_is_linked_only_in_user_scope_and_from_a_store_named_by_digest() {
        assert_eq!(Bring::for_found(false, true), Bring::LinkOrCopy);
        assert_eq!(
            Bring::for_found(false, false),
            Bring::Copy,
            "a plain folder"
        );
        assert_eq!(Bring::for_found(true, true), Bring::Copy, "system scope");
        assert_eq!(Bring::for_found(true, false), Bring::Copy);
    }

    /// A file of a store named by digest, in `user` scope: another name of the same file, its
    /// reference saying so; the found file as it was.
    #[test]
    fn a_found_file_whose_bytes_are_the_pins_is_stored_by_a_link_and_left_as_it_was() {
        let world = world();
        let store = Store::new(&world.dir, &world.lock);
        let path = found(&world, WEIGHTS);
        let before = as_it_is(&path);
        let stored = store
            .adopt(
                &pin("model.weights", WEIGHTS),
                &path,
                Bring::LinkOrCopy,
                &NEVER,
            )
            .unwrap();
        assert_eq!(stored.source, ArtifactSource::Found);
        assert!(!stored.fetched, "nothing was downloaded");
        assert_eq!(fs::read(blob_of(&world, WEIGHTS)).unwrap(), WEIGHTS);
        let reference = reference_of(&world, WEIGHTS);
        assert_eq!(reference.source, ArtifactSource::Found);
        assert!(reference.linked, "{reference:?}");
        assert_eq!(reference.artifacts, vec![KbRef::from("model.weights")]);
        #[cfg(unix)]
        assert!(same_file(&path, &blob_of(&world, WEIGHTS)));
        assert_eq!(as_it_is(&path), before);
        assert!(!staging_of(&world, WEIGHTS).exists());
    }

    /// A copy where the scope or the store calls for one, and where the volume links nothing;
    /// the found file as it was each time.
    #[test]
    fn a_found_file_is_copied_where_it_may_not_be_linked_or_cannot_be() {
        let no_links: Link = |_, _| Err(std::io::Error::other("this volume links nothing"));
        for (bring, link) in [(Bring::Copy, None), (Bring::LinkOrCopy, Some(no_links))] {
            let world = world();
            let mut store = Store::new(&world.dir, &world.lock);
            if let Some(link) = link {
                store = store.linking_through(link);
            }
            let path = found(&world, WEIGHTS);
            let before = as_it_is(&path);
            let stored = store
                .adopt(&pin("model.weights", WEIGHTS), &path, bring, &NEVER)
                .unwrap();
            assert_eq!(stored.source, ArtifactSource::Found);
            assert_eq!(fs::read(blob_of(&world, WEIGHTS)).unwrap(), WEIGHTS);
            assert!(!reference_of(&world, WEIGHTS).linked, "{bring:?}");
            #[cfg(unix)]
            assert!(!same_file(&path, &blob_of(&world, WEIGHTS)), "{bring:?}");
            assert_eq!(as_it_is(&path), before, "{bring:?}");
        }
    }

    /// A found file of another size, and one of the pin's size with other bytes, by a link and
    /// by a copy: nothing is stored, no staging name is left, the found file is as it was.
    #[test]
    fn a_found_file_that_is_not_the_pins_is_not_stored_and_leaves_nothing() {
        let longer: &[u8] = b"the weights of a model another program keeps!";
        let same_length: &[u8] = b"THE weights of a model another program keeps";
        assert_eq!(same_length.len(), WEIGHTS.len());
        for bring in [Bring::LinkOrCopy, Bring::Copy] {
            for (bytes, code) in [
                (longer, ActionCode::SizeMismatch),
                (same_length, ActionCode::DigestMismatch),
            ] {
                let world = world();
                let store = Store::new(&world.dir, &world.lock);
                let path = world.elsewhere.join("model.gguf");
                fs::write(&path, bytes).unwrap();
                let before = as_it_is(&path);
                let refused = store
                    .adopt(&pin("model.weights", WEIGHTS), &path, bring, &NEVER)
                    .unwrap_err();
                assert_eq!(refused.code, code, "{bring:?}: {refused}");
                assert!(!blob_of(&world, WEIGHTS).exists());
                assert!(!staging_of(&world, WEIGHTS).exists());
                assert!(reference(&world.dir, &sha_of(WEIGHTS)).is_none());
                assert_eq!(as_it_is(&path), before, "{bring:?}");
            }
        }
    }

    /// Removing the artifact removes the store's names, never the found file.
    #[test]
    fn removing_an_adopted_artifact_leaves_the_found_file() {
        for bring in [Bring::LinkOrCopy, Bring::Copy] {
            let world = world();
            let store = Store::new(&world.dir, &world.lock);
            let path = found(&world, WEIGHTS);
            let before = as_it_is(&path);
            store
                .adopt(&pin("model.weights", WEIGHTS), &path, bring, &NEVER)
                .unwrap();
            let removed = store
                .remove(&KbRef::from("model.weights"), &removes("model.weights"))
                .unwrap();
            assert_eq!(removed.len(), 2, "{removed:?}");
            assert!(!blob_of(&world, WEIGHTS).exists());
            assert_eq!(as_it_is(&path), before, "{bring:?}");
        }
    }

    /// A linked file is verified wherever a downloaded one is: changed through the found name
    /// behind the store's back, it no longer verifies.
    #[test]
    fn a_linked_file_changed_behind_the_stores_back_is_refused_by_the_stores_check() {
        let world = world();
        let store = Store::new(&world.dir, &world.lock);
        let path = found(&world, WEIGHTS);
        let pin = pin("model.weights", WEIGHTS);
        store.adopt(&pin, &path, Bring::LinkOrCopy, &NEVER).unwrap();
        assert!(reference_of(&world, WEIGHTS).linked, "this volume links");
        assert!(store.verify(&pin, &NEVER).unwrap().is_some());
        // The other program rewrites its file in place, keeping its length.
        let mut changed = WEIGHTS.to_vec();
        changed[0] = b'T';
        fs::write(&path, &changed).unwrap();
        let refused = store.verify(&pin, &NEVER).unwrap_err();
        assert_eq!(refused.code, ActionCode::DigestMismatch, "{refused}");
    }

    /// The store already holds the pin's file: it is verified again and listed for the artifact,
    /// and the found file is not read — here it is not there at all.
    #[test]
    fn a_pin_the_store_holds_is_answered_without_reading_the_found_file() {
        let world = world();
        let store = Store::new(&world.dir, &world.lock);
        let path = found(&world, WEIGHTS);
        store
            .adopt(&pin("model.weights", WEIGHTS), &path, Bring::Copy, &NEVER)
            .unwrap();
        fs::remove_file(&path).unwrap();
        let stored = store
            .adopt(
                &pin("model.weights.again", WEIGHTS),
                &path,
                Bring::Copy,
                &NEVER,
            )
            .unwrap();
        assert_eq!(stored.source, ArtifactSource::Found);
        assert_eq!(
            reference_of(&world, WEIGHTS).artifacts,
            vec![
                KbRef::from("model.weights"),
                KbRef::from("model.weights.again")
            ]
        );
    }

    /// A link where the file was found is followed to the file it names, which is what is
    /// stored; the link itself is as it was.
    #[cfg(unix)]
    #[test]
    fn a_link_where_the_file_was_found_is_read_through() {
        let world = world();
        let store = Store::new(&world.dir, &world.lock);
        let target = found(&world, WEIGHTS);
        let snapshot = world.elsewhere.join("model.gguf");
        std::os::unix::fs::symlink(&target, &snapshot).unwrap();
        store
            .adopt(
                &pin("model.weights", WEIGHTS),
                &snapshot,
                Bring::LinkOrCopy,
                &NEVER,
            )
            .unwrap();
        assert!(same_file(&target, &blob_of(&world, WEIGHTS)));
        assert!(
            fs::symlink_metadata(&snapshot)
                .unwrap()
                .file_type()
                .is_symlink()
        );
    }

    /// A download that replaces an adopted file — linked or copied — which no longer verified says
    /// the bytes came from the network, and that the file is not another program's.
    #[test]
    fn a_download_that_replaces_an_adopted_file_says_where_its_bytes_came_from() {
        for bring in [Bring::LinkOrCopy, Bring::Copy] {
            let world = world();
            let store = Store::new(&world.dir, &world.lock);
            let path = found(&world, WEIGHTS);
            store
                .adopt(&pin("model.weights", WEIGHTS), &path, bring, &NEVER)
                .unwrap();
            // The stored file went, and a download put the pin's bytes back under its name.
            let blob = blob_of(&world, WEIGHTS);
            remove_file(&blob).unwrap();
            fs::write(&blob, WEIGHTS).unwrap();
            let source = store
                .downloaded(
                    &KbRef::from("model.weights"),
                    &sha_of(WEIGHTS),
                    WEIGHTS.len() as u64,
                    ArtifactSource::Network,
                )
                .unwrap();
            assert_eq!(source, ArtifactSource::Network, "{bring:?}");
            let reference = reference_of(&world, WEIGHTS);
            assert_eq!(reference.source, ArtifactSource::Network, "{bring:?}");
            assert!(!reference.linked, "{bring:?}");
        }
        // A reference that was the network's or a developer's keeps what it says.
        let world = world();
        let store = Store::new(&world.dir, &world.lock);
        let blob = blob_of(&world, WEIGHTS);
        fs::create_dir_all(blob.parent().unwrap()).unwrap();
        fs::write(&blob, WEIGHTS).unwrap();
        store
            .refer(
                &KbRef::from("model.weights"),
                &sha_of(WEIGHTS),
                WEIGHTS.len() as u64,
                ArtifactSource::Development,
            )
            .unwrap();
        let source = store
            .downloaded(
                &KbRef::from("model.weights"),
                &sha_of(WEIGHTS),
                WEIGHTS.len() as u64,
                ArtifactSource::Network,
            )
            .unwrap();
        assert_eq!(source, ArtifactSource::Development);
    }
}
