// SPDX-License-Identifier: Apache-2.0
//! The knowledge base on disk, under `kb/` in the state root (spec F03, D-F03-16 … D-F03-19).
//!
//! Everything here goes through `fire-state`: the paths are root-relative [`RelPath`]s, the two
//! records are replaced atomically, and every write takes the single-writer lock. Reading takes no
//! lock, so the server, the command line and a run can all read while nothing writes.
//!
//! A release's own files are written byte for byte as they were verified, with the ordinary file
//! interface rather than `StateDir::write_json`: the redactor rewrites anything that looks like a
//! credential, and a knowledge-base slug that happened to look like one would then fail its own
//! hash check (spec F01, Q-F01-10). Only Fire's own two records pass through the redactor.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use fire_state::{RelPath, Scrub, StateDir, StateLock};
use fire_types::kb::{CurrentRelease, TrustRecord};
use fire_types::{Channel, Timestamp};

use crate::error::{KbError, Result};
use crate::verify::Verified;

/// The folder under the state root this crate owns.
pub const KB_DIR: &str = "kb";

/// How many releases per channel stay on disk (spec F03, D-F03-18 and Q-F03-6).
pub const RELEASES_KEPT: usize = 2;

/// The knowledge base's folder in one state root.
#[derive(Debug, Clone)]
pub struct KbStore {
    dir: StateDir,
}

impl KbStore {
    /// The store in the state root at `root`.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self {
            dir: StateDir::new(root),
        }
    }

    /// The store over an existing state directory.
    pub const fn with_dir(dir: StateDir) -> Self {
        Self { dir }
    }

    /// The state directory, for a caller that needs a path.
    pub const fn dir(&self) -> &StateDir {
        &self.dir
    }

    /// `kb/trust.json`, or the empty record when there is none.
    pub fn trust(&self) -> Result<TrustRecord> {
        Ok(self.dir.read_json(&rel("trust.json")?)?.unwrap_or_default())
    }

    /// `kb/current.json`, or `None` when nothing has been accepted.
    pub fn current(&self) -> Result<Option<CurrentRelease>> {
        Ok(self.dir.read_json(&rel("current.json")?)?)
    }

    /// The anti-rollback floor for a channel.
    pub fn floor(&self, channel: Channel) -> Result<Option<u64>> {
        Ok(self.trust()?.floor(channel))
    }

    /// Where a release's files live.
    pub fn release_dir(&self, release: u64) -> Result<PathBuf> {
        Ok(self.dir.path(&rel(&format!("releases/{release}"))?))
    }

    /// Where the lexical index of a release is cached (spec F03, D-F03-33).
    pub fn lexical_cache(&self, manifest_sha256: &str) -> Result<PathBuf> {
        Ok(self
            .dir
            .path(&rel(&format!("index/{manifest_sha256}/lexical.json"))?))
    }

    /// The release numbers that have a folder on disk, lowest first.
    pub fn releases_on_disk(&self) -> Result<Vec<u64>> {
        let releases = self.dir.path(&rel("releases")?);
        let Ok(entries) = std::fs::read_dir(&releases) else {
            return Ok(Vec::new());
        };
        let mut out: Vec<u64> = entries
            .filter_map(std::result::Result::ok)
            .filter(|entry| entry.path().is_dir())
            .filter_map(|entry| entry.file_name().to_string_lossy().parse().ok())
            .collect();
        out.sort_unstable();
        Ok(out)
    }

    /// Writes a verified release and makes it the current one.
    ///
    /// The order matters (spec F03, D-F03-17 and Q-F03-5): the files are already verified in
    /// memory, they are written into a temporary folder, the folder is renamed into place, the
    /// anti-rollback floor is raised, and `current.json` is replaced **last**. A crash leaves at
    /// most a temporary folder, and `current.json` always names a complete release.
    ///
    /// Gives back the release now in use and the releases whose folders were pruned.
    pub fn install(
        &self,
        lock: &StateLock,
        verified: &Verified,
    ) -> Result<(CurrentRelease, Vec<u64>)> {
        let release = verified.manifest.release;
        self.dir.ensure_dir(lock, &rel("releases")?)?;

        let temporary = self.dir.path(&rel(&format!(
            "releases/.{release}.{}.tmp",
            std::process::id()
        ))?);
        let final_dir = self.dir.path(&rel(&format!("releases/{release}"))?);
        remove_dir(&temporary)?;
        write_files(&temporary, &verified.files)?;
        write_bytes(&temporary.join("manifest.json"), &verified.manifest_bytes)?;
        if let Some(signature) = verified.signature_text.as_ref() {
            write_bytes(
                &temporary.join("manifest.json.minisig"),
                signature.as_bytes(),
            )?;
        }
        remove_dir(&final_dir)?;
        std::fs::rename(&temporary, &final_dir)
            .map_err(|error| KbError::io("rename", &final_dir, error))?;

        let accepted = Timestamp::now();
        if verified.trust.raises_the_floor() {
            let mut trust = self.trust()?;
            trust.raise(verified.manifest.channel, release, accepted);
            self.dir
                .write_json(lock, &rel("trust.json")?, &trust, Scrub::Secrets)?;
        }

        let current = CurrentRelease {
            schema_version: fire_types::SCHEMA_VERSION,
            channel: verified.manifest.channel,
            major: 1,
            release,
            manifest_sha256: verified.manifest_sha256.clone(),
            created: verified.manifest.created.clone(),
            expires: verified.manifest.expires.clone(),
            trust: verified.trust,
            roles: verified.roles.clone(),
            keys_next: verified.manifest.keys.next.clone(),
            source_repo: verified.manifest.source.repo.clone(),
            source_commit: verified.manifest.source.commit.clone(),
            accepted,
        };
        self.dir
            .write_json(lock, &rel("current.json")?, &current, Scrub::Secrets)?;
        let pruned = self.prune(lock, release)?;
        Ok((current, pruned))
    }

    /// Removes every release folder but the newest [`RELEASES_KEPT`], always keeping `in_use`.
    ///
    /// Returns the releases it removed. A folder that cannot be removed is not an error: the
    /// knowledge base works, and a leftover folder costs disk and nothing else.
    pub fn prune(&self, _lock: &StateLock, in_use: u64) -> Result<Vec<u64>> {
        let mut on_disk = self.releases_on_disk()?;
        on_disk.retain(|release| *release != in_use);
        on_disk.sort_unstable();
        let keep_others = RELEASES_KEPT.saturating_sub(1);
        let drop_count = on_disk.len().saturating_sub(keep_others);
        let mut removed = Vec::new();
        for release in on_disk.into_iter().take(drop_count) {
            let path = self.dir.path(&rel(&format!("releases/{release}"))?);
            if fire_state::atomic::remove_folder(&path).is_ok() {
                removed.push(release);
            }
        }
        self.prune_caches()?;
        crate::candidates::prune(self)?;
        Ok(removed)
    }

    /// Removes a lexical cache that no release on disk is keyed by.
    fn prune_caches(&self) -> Result<()> {
        let Some(current) = self.current()? else {
            return Ok(());
        };
        let caches = self.dir.path(&rel("index")?);
        let Ok(entries) = std::fs::read_dir(&caches) else {
            return Ok(());
        };
        for entry in entries.filter_map(std::result::Result::ok) {
            let name = entry.file_name().to_string_lossy().into_owned();
            if name != current.manifest_sha256 {
                let _ = fire_state::atomic::remove_folder(&entry.path());
            }
        }
        Ok(())
    }

    /// Reads a release's files back from disk, path → bytes, as the bundle held them.
    pub fn read_release(&self, release: u64) -> Result<BTreeMap<String, Vec<u8>>> {
        let root = self.release_dir(release)?;
        let mut out = BTreeMap::new();
        read_dir_into(&root, &root, &mut out)?;
        // The manifest and its signature sit beside the bundle's files, not inside it.
        out.remove("manifest.json");
        out.remove("manifest.json.minisig");
        Ok(out)
    }

    /// A release's `manifest.json` bytes, exactly as they were verified.
    pub fn read_manifest(&self, release: u64) -> Result<Vec<u8>> {
        let path = self.release_dir(release)?.join("manifest.json");
        std::fs::read(&path).map_err(|error| KbError::io("read", &path, error))
    }

    /// A release's `manifest.json.minisig`, when it was kept.
    pub fn read_signature(&self, release: u64) -> Result<Option<String>> {
        let path = self.release_dir(release)?.join("manifest.json.minisig");
        match std::fs::read_to_string(&path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(KbError::io("read", &path, error)),
        }
    }
}

/// A path under `kb/`.
fn rel(name: &str) -> Result<RelPath> {
    Ok(RelPath::new(KB_DIR)?.join(name)?)
}

fn remove_dir(path: &Path) -> Result<()> {
    fire_state::atomic::remove_folder(path).map_err(|error| KbError::io("remove", path, error))
}

/// Writes verified files under `dir`, creating every folder itself.
///
/// No path component may already exist as something that is not a plain folder, and no file may
/// already be there, so nothing lands outside `dir` through a link someone left behind.
fn write_files(dir: &Path, files: &BTreeMap<String, Vec<u8>>) -> Result<()> {
    std::fs::create_dir_all(dir).map_err(|error| KbError::io("create", dir, error))?;
    for (path, data) in files {
        if !crate::archive::safe_path(path) {
            return Err(crate::RejectReason::UnsafePath(path.clone()).into());
        }
        let mut current = dir.to_path_buf();
        let segments: Vec<&str> = path.split('/').collect();
        for segment in &segments[..segments.len() - 1] {
            current.push(segment);
            match std::fs::symlink_metadata(&current) {
                Ok(meta) if meta.file_type().is_symlink() || !meta.is_dir() => {
                    return Err(
                        crate::RejectReason::UnsafeEntry(current.display().to_string()).into(),
                    );
                }
                Ok(_) => {}
                Err(_) => std::fs::create_dir(&current)
                    .map_err(|error| KbError::io("create", &current, error))?,
            }
        }
        current.push(segments[segments.len() - 1]);
        write_bytes(&current, data)?;
    }
    Ok(())
}

fn write_bytes(path: &Path, data: &[u8]) -> Result<()> {
    std::fs::write(path, data).map_err(|error| KbError::io("write", path, error))
}

/// Reads a folder into path → bytes, refusing a link.
fn read_dir_into(root: &Path, dir: &Path, out: &mut BTreeMap<String, Vec<u8>>) -> Result<()> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(KbError::io("read", dir, error)),
    };
    for entry in entries {
        let entry = entry.map_err(|error| KbError::io("read", dir, error))?;
        let path = entry.path();
        let meta =
            std::fs::symlink_metadata(&path).map_err(|error| KbError::io("read", &path, error))?;
        let relative = path
            .strip_prefix(root)
            .map(|rest| rest.to_string_lossy().replace('\\', "/"))
            .unwrap_or_default();
        if meta.file_type().is_symlink() {
            return Err(crate::RejectReason::UnsafeEntry(relative).into());
        }
        if meta.is_dir() {
            read_dir_into(root, &path, out)?;
        } else if meta.is_file() {
            let data = std::fs::read(&path).map_err(|error| KbError::io("read", &path, error))?;
            out.insert(relative, data);
        } else {
            return Err(crate::RejectReason::UnsafeEntry(relative).into());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::BundleBuilder;

    fn store() -> (tempfile::TempDir, KbStore) {
        let root = tempfile::tempdir().unwrap_or_else(|error| panic!("a temp folder: {error}"));
        let store = KbStore::new(root.path());
        (root, store)
    }

    fn lock(root: &Path) -> StateLock {
        StateLock::acquire(root, "test", "0").unwrap_or_else(|error| panic!("the lock: {error}"))
    }

    fn verified(release: u64) -> Verified {
        let bundle = BundleBuilder::new().release(release).build();
        let keys = bundle.keys.clone();
        crate::verify(crate::Request {
            manifest_bytes: &bundle.manifest_bytes,
            signature_text: Some(&bundle.signature_text),
            keys: &keys,
            channel: Channel::Edge,
            now: crate::test_support::NOW,
            floor: None,
            fire_version: "0.1.0",
            content: crate::Content::Archive(&bundle.archive),
            limits: crate::Limits::default(),
        })
        .unwrap_or_else(|reason| panic!("the bundle verifies: {reason}"))
    }

    #[test]
    fn an_empty_store_answers_without_failing() {
        let (_root, store) = store();
        assert_eq!(store.trust().unwrap().channels.len(), 0);
        assert!(store.current().unwrap().is_none());
        assert_eq!(store.floor(Channel::Edge).unwrap(), None);
        assert_eq!(store.releases_on_disk().unwrap(), Vec::<u64>::new());
    }

    #[test]
    fn installing_a_release_writes_it_raises_the_floor_and_points_at_it() {
        let (root, store) = store();
        let lock = lock(root.path());
        let (current, pruned) = store.install(&lock, &verified(7)).unwrap();

        assert_eq!(current.release, 7);
        assert_eq!(pruned, Vec::<u64>::new());
        assert_eq!(current.channel, Channel::Edge);
        assert_eq!(store.floor(Channel::Edge).unwrap(), Some(7));
        assert_eq!(store.current().unwrap().unwrap().release, 7);
        assert_eq!(store.releases_on_disk().unwrap(), vec![7]);

        let files = store.read_release(7).unwrap();
        assert_eq!(files.len(), 15);
        assert!(files.contains_key("index/articles.json"));
        assert!(files.contains_key("files/engines/example/proof/one-token.json"));
        assert_ne!(store.read_manifest(7).unwrap().len(), 0);
        assert!(store.read_signature(7).unwrap().is_some());
    }

    #[test]
    fn a_development_release_does_not_raise_the_floor() {
        let (root, store) = store();
        let lock = lock(root.path());
        let mut release = verified(7);
        release.trust = fire_types::kb::TrustLevel::Development;
        let (current, _) = store.install(&lock, &release).unwrap();

        assert_eq!(current.trust, fire_types::kb::TrustLevel::Development);
        assert_eq!(store.floor(Channel::Edge).unwrap(), None);
        assert_eq!(store.current().unwrap().unwrap().release, 7);
    }

    #[test]
    fn only_the_two_newest_releases_stay_on_disk() {
        let (root, store) = store();
        let lock = lock(root.path());
        for release in [5, 6, 7] {
            store.install(&lock, &verified(release)).unwrap();
        }
        assert_eq!(store.releases_on_disk().unwrap(), vec![6, 7]);
        assert_eq!(store.floor(Channel::Edge).unwrap(), Some(7));
    }

    #[test]
    fn installing_the_same_release_twice_is_the_same_release() {
        let (root, store) = store();
        let lock = lock(root.path());
        store.install(&lock, &verified(7)).unwrap();
        let first = store.read_release(7).unwrap();
        store.install(&lock, &verified(7)).unwrap();
        assert_eq!(store.read_release(7).unwrap(), first);
        assert_eq!(store.releases_on_disk().unwrap(), vec![7]);
    }

    #[test]
    fn a_leftover_temporary_folder_does_not_stop_the_next_sync() {
        let (root, store) = store();
        let lock = lock(root.path());
        let leftover = root
            .path()
            .join("kb")
            .join("releases")
            .join(format!(".7.{}.tmp", std::process::id()));
        std::fs::create_dir_all(&leftover).unwrap();
        std::fs::write(leftover.join("rubbish.json"), b"{}").unwrap();

        store.install(&lock, &verified(7)).unwrap();
        assert!(!leftover.exists());
        assert!(!store.read_release(7).unwrap().contains_key("rubbish.json"));
    }

    #[test]
    fn the_lexical_cache_is_keyed_by_the_manifest_hash() {
        let (_root, store) = store();
        let path = store.lexical_cache("abc").unwrap();
        assert!(path.ends_with("lexical.json"));
        assert!(path.to_string_lossy().contains("abc"));
    }
}
