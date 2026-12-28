// SPDX-License-Identifier: Apache-2.0
//! The single-writer lock (spec F01, D-F01-15).
//!
//! An exclusive operating-system lock on the file `lock`, which the system releases by itself
//! when the process dies. The holder writes `lock.json` with its pid; on Windows a locked file
//! cannot be read by another process, so the holder's record needs a file of its own.

use std::fs::{self, File, OpenOptions, TryLockError};
use std::path::{Path, PathBuf};
use std::time::Duration;

use fire_types::{LockHolder, Timestamp};

use crate::atomic::{self, AtomicOptions};
use crate::layout::files;
use crate::{Result, StateError};

/// How often an acquire is retried when the lock is refused but nobody claims to hold it. A
/// status check takes a shared lock for an instant; this keeps it from refusing a real holder.
const UNCLAIMED_RETRIES: u32 = 3;
const UNCLAIMED_RETRY_DELAY: Duration = Duration::from_millis(50);

/// The held single-writer lock of one state root. Dropping it releases the lock.
///
/// It is the write capability: every function that writes under the state root takes a
/// reference to it.
#[derive(Debug)]
pub struct StateLock {
    /// Keeps the operating-system lock; closing the handle releases it.
    file: File,
    root: PathBuf,
    holder: LockHolder,
}

/// What the lock of a state root looks like from outside.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LockStatus {
    /// Nobody holds it.
    Free,
    /// A process holds it; its record, when it could be read.
    Held(Option<LockHolder>),
    /// Nobody holds it, but a crashed holder left its record behind.
    Stale(LockHolder),
}

impl StateLock {
    /// Takes the lock of the state root at `root`, which must exist.
    ///
    /// Fails at once with [`StateError::Locked`] when another holder has it.
    pub fn acquire(root: &Path, purpose: &str, version: &str) -> Result<Self> {
        Self::acquire_as(root, purpose, version, None)
    }

    /// [`StateLock::acquire`] for a holder that serves the local API on the loopback port
    /// `port`: the record says so, and a command that reads asks that holder.
    pub fn acquire_listening(root: &Path, purpose: &str, version: &str, port: u16) -> Result<Self> {
        Self::acquire_as(root, purpose, version, Some(port))
    }

    fn acquire_as(
        root: &Path,
        purpose: &str,
        version: &str,
        listening: Option<u16>,
    ) -> Result<Self> {
        let lock_path = root.join(files::LOCK);
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(&lock_path)
            .map_err(|e| StateError::io("open", &lock_path, e))?;

        let mut attempt = 0;
        loop {
            match file.try_lock() {
                Ok(()) => break,
                Err(TryLockError::WouldBlock) => {
                    let holder = read_holder(root);
                    if holder.is_none() && attempt < UNCLAIMED_RETRIES {
                        attempt += 1;
                        std::thread::sleep(UNCLAIMED_RETRY_DELAY);
                        continue;
                    }
                    return Err(StateError::Locked {
                        pid: holder.as_ref().map(|holder| holder.pid),
                        holder: holder.map(Box::new),
                    });
                }
                Err(TryLockError::Error(e)) => return Err(StateError::io("lock", &lock_path, e)),
            }
        }

        let holder = LockHolder {
            pid: std::process::id(),
            purpose: purpose.to_owned(),
            version: version.to_owned(),
            since: Timestamp::now(),
            listening,
        };
        // From here on this process is the only writer: leftovers of a crashed one can go.
        atomic::sweep_temps(root);
        let record = serde_json::to_vec_pretty(&holder).unwrap_or_default();
        atomic::write_atomic(
            &root.join(files::LOCK_HOLDER),
            &record,
            AtomicOptions::default(),
        )?;
        Ok(Self {
            file,
            root: root.to_path_buf(),
            holder,
        })
    }

    /// Looks at the lock of the state root at `root` without taking it.
    pub fn status(root: &Path) -> Result<LockStatus> {
        let lock_path = root.join(files::LOCK);
        let file = match File::open(&lock_path) {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Ok(read_holder(root).map_or(LockStatus::Free, LockStatus::Stale));
            }
            Err(e) => return Err(StateError::io("open", &lock_path, e)),
        };
        match file.try_lock_shared() {
            Ok(()) => {
                let _ = file.unlock();
                Ok(read_holder(root).map_or(LockStatus::Free, LockStatus::Stale))
            }
            Err(TryLockError::WouldBlock) => Ok(LockStatus::Held(read_holder(root))),
            Err(TryLockError::Error(e)) => Err(StateError::io("lock", &lock_path, e)),
        }
    }

    /// The state root this lock belongs to.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// This holder's record.
    pub fn holder(&self) -> &LockHolder {
        &self.holder
    }
}

impl Drop for StateLock {
    fn drop(&mut self) {
        // The record goes first, so nobody reads a holder for a lock that is already free.
        let _ = fs::remove_file(self.root.join(files::LOCK_HOLDER));
        let _ = self.file.unlock();
    }
}

fn read_holder(root: &Path) -> Option<LockHolder> {
    let bytes = fs::read(root.join(files::LOCK_HOLDER)).ok()?;
    serde_json::from_slice(&bytes).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_holder_is_refused_with_the_first_holders_pid() {
        let root = tempfile::tempdir().unwrap();
        let first = StateLock::acquire(root.path(), "serve", "0.1.0").unwrap();
        assert_eq!(first.holder().pid, std::process::id());
        assert_eq!(first.root(), root.path());

        match StateLock::acquire(root.path(), "hold", "0.1.0") {
            Err(StateError::Locked { pid, holder }) => {
                assert_eq!(pid, Some(std::process::id()));
                assert_eq!(holder.unwrap().purpose, "serve");
            }
            other => panic!("expected the lock to be refused, got {other:?}"),
        }
        assert_eq!(
            StateLock::status(root.path()).unwrap(),
            LockStatus::Held(Some(first.holder().clone()))
        );
    }

    #[test]
    fn release_frees_the_lock_and_removes_the_holder_record() {
        let root = tempfile::tempdir().unwrap();
        let first = StateLock::acquire(root.path(), "init", "0.1.0").unwrap();
        drop(first);
        assert!(!root.path().join(files::LOCK_HOLDER).exists());
        assert_eq!(StateLock::status(root.path()).unwrap(), LockStatus::Free);

        let second = StateLock::acquire(root.path(), "hold", "0.1.0").unwrap();
        assert_eq!(second.holder().purpose, "hold");
    }

    #[test]
    fn a_leftover_holder_record_is_stale_and_does_not_block() {
        let root = tempfile::tempdir().unwrap();
        let leftover = LockHolder {
            pid: 4_000_000,
            purpose: "serve".to_owned(),
            version: "0.0.9".to_owned(),
            since: Timestamp::now(),
            listening: Some(3473),
        };
        fs::write(
            root.path().join(files::LOCK_HOLDER),
            serde_json::to_vec(&leftover).unwrap(),
        )
        .unwrap();
        // No lock file at all, then a lock file that nobody holds.
        assert_eq!(
            StateLock::status(root.path()).unwrap(),
            LockStatus::Stale(leftover.clone())
        );
        fs::write(root.path().join(files::LOCK), b"").unwrap();
        assert_eq!(
            StateLock::status(root.path()).unwrap(),
            LockStatus::Stale(leftover)
        );

        let lock = StateLock::acquire(root.path(), "serve", "0.1.0").unwrap();
        assert_eq!(lock.holder().pid, std::process::id());
        assert_eq!(
            StateLock::status(root.path()).unwrap(),
            LockStatus::Held(Some(lock.holder().clone()))
        );
    }

    #[test]
    fn status_of_a_root_without_a_lock_is_free() {
        let root = tempfile::tempdir().unwrap();
        assert_eq!(StateLock::status(root.path()).unwrap(), LockStatus::Free);
        assert_eq!(
            StateLock::status(&root.path().join("missing")).unwrap(),
            LockStatus::Free
        );
    }

    #[test]
    fn taking_the_lock_sweeps_a_crashed_writers_temporary_files() {
        let root = tempfile::tempdir().unwrap();
        let leftover = root.path().join(".fire.json.99.0.tmp");
        fs::write(&leftover, b"partial").unwrap();
        let _lock = StateLock::acquire(root.path(), "init", "0.1.0").unwrap();
        assert!(!leftover.exists());
    }

    #[test]
    fn a_missing_root_is_an_error() {
        let root = tempfile::tempdir().unwrap();
        assert!(matches!(
            StateLock::acquire(&root.path().join("missing"), "init", "0.1.0"),
            Err(StateError::Io { .. })
        ));
    }
}
