// SPDX-License-Identifier: Apache-2.0
//! What was read of the files found on this machine (spec F05, D-F05-46).
//!
//! The probe lists the model files of the stores the scan found, each with its size (F02). A
//! file whose size is a pin's `bytes` may be that build, and only such a file is read — whole,
//! for its SHA-256 — by a run that holds the lock. What was read is remembered in
//! `store/found.json`, and believed for a file only while the file is still what was read: the
//! same size, the same modification time, the same identity. A plan made without the lock reads
//! no file's bytes, and offers only a file so remembered ([`adoptable`]).
//!
//! **What is remembered only saves work in planning.** The identity is the device and the
//! file's number on Unix and, on Windows, the file's creation time; a creation time, like a
//! modification time, is set by whoever may write the file. So a remembered digest decides only
//! what a plan offers: `Store::adopt` reads the file it adopts whole, at adoption time, and
//! refuses it when it is not the pin's, whatever was remembered here (D-F05-45, D-F05-46).
//!
//! The store reads no environment: a path the probe shows under the home folder is made whole
//! by the caller, who hands over each file as a [`Candidate`].

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::AtomicBool;
use std::time::SystemTime;

use fire_state::StateDir;
use fire_types::kb::{ArtifactPin, Sha256Hex};
use fire_types::{ActionCode, FoundFiles, FoundRecord, KbRef, SCHEMA_VERSION};

use crate::store::{Store, StoreError, digest_of, hash_file, read_document};

/// The document of what was read.
pub const FOUND_FILES: &str = "store/found.json";

/// A file the probe found, as the caller hands it over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Candidate {
    /// Where it is, made whole.
    pub path: PathBuf,
    /// Where it is as the probe shows it, `~`-relative under the home folder: what is
    /// remembered, and what a person is shown.
    pub shown: String,
    /// The store the scan found it in, by the knowledge base's slug.
    pub store: KbRef,
    /// Whether that store names its files by their digest.
    pub digest_named: bool,
}

/// What a file is now: its size, its modification time and its identity. `None`: it cannot be
/// read, or is no ordinary file.
fn as_it_is_now(path: &Path) -> Option<(u64, u64, String)> {
    let metadata = fs::metadata(path).ok().filter(fs::Metadata::is_file)?;
    let since = |time: SystemTime| {
        time.duration_since(SystemTime::UNIX_EPOCH)
            .ok()
            .map(|since| u64::try_from(since.as_nanos()).unwrap_or(u64::MAX))
    };
    let modified = since(metadata.modified().ok()?)?;
    #[cfg(unix)]
    let identity = {
        use std::os::unix::fs::MetadataExt;
        format!("unix:{}:{}", metadata.dev(), metadata.ino())
    };
    #[cfg(not(unix))]
    let identity = format!("windows:{}", since(metadata.created().ok()?)?);
    Some((metadata.len(), modified, identity))
}

/// Whether a remembered record is the file as it is now, in the store it was found in.
fn still(record: &FoundRecord, candidate: &Candidate, now: &(u64, u64, String)) -> bool {
    record.path == candidate.shown
        && record.store == candidate.store
        && record.digest_named == candidate.digest_named
        && (record.bytes, record.modified_ns, record.identity.as_str())
            == (now.0, now.1, now.2.as_str())
}

/// What is remembered: empty when nothing is, or when the document does not read — what it
/// stood for is then read again, never taken on its word.
#[must_use]
pub fn remembered(dir: &StateDir) -> FoundFiles {
    read_document::<FoundFiles>(dir, FOUND_FILES).unwrap_or_default()
}

/// The candidate that is `pin`'s build by what is remembered of it, while it is still what was
/// read: the first in the order of the candidates. It reads no file's bytes and takes no lock.
/// `None`: no candidate is remembered as the pin's, or the one that was has changed since.
#[must_use]
pub fn adoptable<'c>(
    dir: &StateDir,
    pin: &ArtifactPin,
    candidates: &'c [Candidate],
) -> Option<&'c Candidate> {
    let sha256 = digest_of(pin).ok()?;
    let known = remembered(dir);
    candidates.iter().find(|candidate| {
        known.files.iter().any(|record| {
            record.sha256 == sha256
                && record.bytes == pin.bytes
                && as_it_is_now(&candidate.path).is_some_and(|now| still(record, candidate, &now))
        })
    })
}

impl Store<'_> {
    /// Reads whole each candidate whose size is one of `sizes` and that is not remembered as it
    /// is now, and remembers what it read (spec F05, D-F05-46). `read` is told of each file read,
    /// with its bytes, as it is done. Answers how many files were read.
    ///
    /// What is remembered afterwards is the candidates of one of the sizes, each as it is now: a
    /// file that is gone, changed size or was not handed over is forgotten. `cancel` is read
    /// between blocks; what was read before it was set is remembered, and the answer is
    /// `CANCELLED`.
    pub fn read_found(
        &self,
        candidates: &[Candidate],
        sizes: &BTreeSet<u64>,
        cancel: &AtomicBool,
        read: &mut dyn FnMut(&Candidate, u64),
    ) -> Result<usize, StoreError> {
        self.locked()?;
        let before = remembered(self.dir);
        let mut files = Vec::new();
        let mut count = 0;
        let mut stopped = false;
        let mut ordered: Vec<&Candidate> = candidates.iter().collect();
        ordered.sort_by(|one, other| one.shown.cmp(&other.shown));
        ordered.dedup_by(|one, other| one.shown == other.shown);
        for candidate in ordered {
            let Some(now) = as_it_is_now(&candidate.path) else {
                continue;
            };
            if !sizes.contains(&now.0) {
                continue;
            }
            if let Some(known) = before
                .files
                .iter()
                .find(|record| still(record, candidate, &now))
            {
                files.push(known.clone());
                continue;
            }
            if stopped {
                continue;
            }
            let sha256 = match hash_file(&candidate.path, cancel) {
                Ok(Some(hex)) => hex.parse::<Sha256Hex>().ok(),
                Ok(None) => {
                    stopped = true;
                    continue;
                }
                // A file that cannot be read now is not remembered, and not offered.
                Err(_) => None,
            };
            let Some(sha256) = sha256 else {
                continue;
            };
            // Read as it was when its size was looked at: a file that changed while it was
            // read is remembered at its next reading, not this one.
            if as_it_is_now(&candidate.path).as_ref() != Some(&now) {
                continue;
            }
            count += 1;
            read(candidate, now.0);
            files.push(FoundRecord {
                path: candidate.shown.clone(),
                store: candidate.store.clone(),
                digest_named: candidate.digest_named,
                bytes: now.0,
                modified_ns: now.1,
                identity: now.2,
                sha256,
            });
        }
        let after = FoundFiles {
            schema_version: SCHEMA_VERSION,
            files,
        };
        if after.files != before.files {
            self.write_document(FOUND_FILES, &after)?;
        }
        if stopped {
            return Err(StoreError::new(
                ActionCode::Cancelled,
                "stopped while the files found on this machine were being read",
            ));
        }
        Ok(count)
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    //! A-F05-26 (D-F05-46), the store's half: what is read, what is remembered, and when a
    //! remembered digest is believed.

    use std::fs::File;
    use std::sync::atomic::Ordering;
    use std::time::Duration;

    use fire_state::StateLock;
    use serde_json::json;
    use sha2::{Digest, Sha256};

    use super::*;

    static NEVER: AtomicBool = AtomicBool::new(false);

    struct World {
        _temp: tempfile::TempDir,
        dir: StateDir,
        lock: StateLock,
        elsewhere: PathBuf,
    }

    fn world() -> World {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().join("root");
        let elsewhere = temp.path().join("elsewhere");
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

    fn candidate(world: &World, name: &str, bytes: &[u8]) -> Candidate {
        let path = world.elsewhere.join(name);
        fs::write(&path, bytes).unwrap();
        Candidate {
            path,
            shown: format!("~/elsewhere/{name}"),
            store: KbRef::from("scan.example-store"),
            digest_named: true,
        }
    }

    fn sizes(bytes: &[&[u8]]) -> BTreeSet<u64> {
        bytes.iter().map(|bytes| bytes.len() as u64).collect()
    }

    /// Moves a file's modification time a minute on, as an edit would.
    fn touch(path: &Path) {
        let file = File::options().write(true).open(path).unwrap();
        let later = file.metadata().unwrap().modified().unwrap() + Duration::from_secs(60);
        file.set_modified(later).unwrap();
    }

    #[test]
    fn only_a_file_of_a_pins_size_is_read_and_each_once() {
        let world = world();
        let store = Store::new(&world.dir, &world.lock);
        let weights = candidate(&world, "weights.gguf", WEIGHTS);
        let other = candidate(&world, "other.gguf", b"of no pin's size");
        let candidates = [weights.clone(), other];
        let mut read = Vec::new();
        let count = store
            .read_found(
                &candidates,
                &sizes(&[WEIGHTS]),
                &NEVER,
                &mut |found, bytes| {
                    read.push((found.shown.clone(), bytes));
                },
            )
            .unwrap();
        assert_eq!(count, 1);
        assert_eq!(read, vec![(weights.shown.clone(), WEIGHTS.len() as u64)]);
        let known = remembered(&world.dir);
        assert_eq!(known.files.len(), 1);
        assert_eq!(known.files[0].sha256.as_str(), digest(WEIGHTS));
        assert_eq!(known.files[0].path, "~/elsewhere/weights.gguf");

        // A second run reads nothing.
        let count = store
            .read_found(&candidates, &sizes(&[WEIGHTS]), &NEVER, &mut |_, _| {
                panic!("nothing is read twice")
            })
            .unwrap();
        assert_eq!(count, 0);

        // A file whose time moved is read again.
        touch(&weights.path);
        let count = store
            .read_found(&candidates, &sizes(&[WEIGHTS]), &NEVER, &mut |_, _| {})
            .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn a_remembered_file_is_offered_only_while_it_is_what_was_read() {
        let world = world();
        let store = Store::new(&world.dir, &world.lock);
        let weights = candidate(&world, "weights.gguf", WEIGHTS);
        let candidates = [weights.clone()];
        let pin = pin("model.weights", WEIGHTS);
        // Nothing read yet: nothing offered, and nothing is read to answer.
        assert_eq!(adoptable(&world.dir, &pin, &candidates), None);
        store
            .read_found(&candidates, &sizes(&[WEIGHTS]), &NEVER, &mut |_, _| {})
            .unwrap();
        assert_eq!(adoptable(&world.dir, &pin, &candidates), Some(&weights));
        // Another pin of the same size and other bytes is not this file.
        let mut other = WEIGHTS.to_vec();
        other[0] = b'T';
        assert_eq!(
            adoptable(&world.dir, &self::pin("model.other", &other), &candidates),
            None
        );
        // Its time moved since it was read: not offered until it is read again.
        touch(&weights.path);
        assert_eq!(adoptable(&world.dir, &pin, &candidates), None);
    }

    #[test]
    fn a_file_gone_or_of_another_size_is_forgotten() {
        let world = world();
        let store = Store::new(&world.dir, &world.lock);
        let weights = candidate(&world, "weights.gguf", WEIGHTS);
        let candidates = [weights.clone()];
        store
            .read_found(&candidates, &sizes(&[WEIGHTS]), &NEVER, &mut |_, _| {})
            .unwrap();
        fs::write(&weights.path, b"shorter").unwrap();
        store
            .read_found(&candidates, &sizes(&[WEIGHTS]), &NEVER, &mut |_, _| {})
            .unwrap();
        assert_eq!(remembered(&world.dir).files, Vec::new());
    }

    #[test]
    fn a_cancel_keeps_what_was_read_before_it_and_says_so() {
        let world = world();
        let store = Store::new(&world.dir, &world.lock);
        let candidates = [candidate(&world, "weights.gguf", WEIGHTS)];
        let cancel = AtomicBool::new(true);
        let refused = store
            .read_found(&candidates, &sizes(&[WEIGHTS]), &cancel, &mut |_, _| {})
            .unwrap_err();
        assert_eq!(refused.code, ActionCode::Cancelled);
        assert_eq!(remembered(&world.dir).files, Vec::new());
        cancel.store(false, Ordering::SeqCst);
        assert_eq!(
            store
                .read_found(&candidates, &sizes(&[WEIGHTS]), &cancel, &mut |_, _| {})
                .unwrap(),
            1
        );
    }

    #[test]
    fn a_document_that_does_not_read_is_read_again_from_the_files() {
        let world = world();
        let store = Store::new(&world.dir, &world.lock);
        let candidates = [candidate(&world, "weights.gguf", WEIGHTS)];
        let path = world.dir.root().join("store").join("found.json");
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, "not a document").unwrap();
        assert_eq!(remembered(&world.dir), FoundFiles::default());
        assert_eq!(
            store
                .read_found(&candidates, &sizes(&[WEIGHTS]), &NEVER, &mut |_, _| {})
                .unwrap(),
            1
        );
    }

    /// A-F05-26 (D-F05-46): what is remembered only saves work in planning. A remembered digest
    /// made stale — the file's bytes changed in place and its time set back to what was read,
    /// its size and identity unchanged — is still offered by the plan, and the adoption reads the
    /// file it adopts and refuses it with `DIGEST_MISMATCH`, by a link and by a copy, storing
    /// nothing.
    #[test]
    fn a_stale_remembered_digest_is_offered_and_its_adoption_refused() {
        let world = world();
        let store = Store::new(&world.dir, &world.lock);
        let weights = candidate(&world, "weights.gguf", WEIGHTS);
        let candidates = [weights.clone()];
        store
            .read_found(&candidates, &sizes(&[WEIGHTS]), &NEVER, &mut |_, _| {})
            .unwrap();
        let pin = pin("model.weights", WEIGHTS);
        let read_at = fs::metadata(&weights.path).unwrap().modified().unwrap();
        let mut changed = WEIGHTS.to_vec();
        changed[0] = b'T';
        fs::write(&weights.path, &changed).unwrap();
        File::options()
            .write(true)
            .open(&weights.path)
            .unwrap()
            .set_modified(read_at)
            .unwrap();
        assert_eq!(
            adoptable(&world.dir, &pin, &candidates),
            Some(&weights),
            "the plan still offers it: the remembered record cannot tell"
        );
        for bring in [crate::Bring::LinkOrCopy, crate::Bring::Copy] {
            let refused = store.adopt(&pin, &weights.path, bring, &NEVER).unwrap_err();
            assert_eq!(
                refused.code,
                ActionCode::DigestMismatch,
                "{bring:?}: {refused}"
            );
            let sha256: Sha256Hex = digest(WEIGHTS).parse().unwrap();
            assert!(crate::store::path_of(&world.dir, &pin).is_none());
            assert!(crate::store::reference(&world.dir, &sha256).is_none());
        }
        assert_eq!(
            fs::read(&weights.path).unwrap(),
            changed,
            "the found file is as it was"
        );
    }
}
