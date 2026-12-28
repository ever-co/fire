// SPDX-License-Identifier: Apache-2.0
//! The ownership manifest, `ownership.jsonl` (spec F01, D-F01-18).
//!
//! One line whenever Fire creates or changes a file, a folder, a service, a setting or a
//! package, and one line when it removes one. The current set is what remains after replaying
//! the file. Uninstall removes that set and nothing else.

use std::path::PathBuf;

use fire_types::{OwnedKind, OwnershipChange, OwnershipRecord};

use crate::jsonl::{self, JsonlFile};
use crate::layout::files;
use crate::{Recovery, RelPath, Result, Scrub, StateDir, StateError, StateLock};

/// The ownership manifest of a state root.
#[derive(Debug, Clone)]
pub struct OwnershipManifest<'dir> {
    dir: &'dir StateDir,
}

impl<'dir> OwnershipManifest<'dir> {
    /// The manifest of `dir`.
    pub fn new(dir: &'dir StateDir) -> Self {
        Self { dir }
    }

    /// Appends one line and flushes it to the disk.
    ///
    /// Only credentials are scrubbed: the manifest keeps real paths, because uninstall needs
    /// them.
    pub fn append(&self, lock: &StateLock, record: &OwnershipRecord) -> Result<()> {
        self.dir.check_lock(lock)?;
        let path = self.path()?;
        let (mut file, _, _) = JsonlFile::open(&path)?;
        file.append(&self.dir.redacted(record, Scrub::Secrets, &path)?)
    }

    /// Every line, in the order written.
    pub fn read(&self) -> Result<(Vec<OwnershipRecord>, Recovery)> {
        let path = self.path()?;
        let (values, recovery) = jsonl::read(&path)?;
        let records = values
            .into_iter()
            .zip(1_u64..)
            .map(|(value, line)| {
                serde_json::from_value(value).map_err(|e| StateError::Corrupt {
                    path: path.clone(),
                    line: Some(line),
                    reason: e.to_string(),
                })
            })
            .collect::<Result<Vec<OwnershipRecord>>>()?;
        Ok((records, recovery))
    }

    /// What Fire owns now: the latest line of everything that was not removed, in the order it
    /// first appeared.
    pub fn current(&self) -> Result<Vec<OwnershipRecord>> {
        let (records, _) = self.read()?;
        let mut owned: Vec<OwnershipRecord> = Vec::new();
        for record in records {
            let existing = owned
                .iter()
                .position(|known| same_thing(known, record.kind, &record.target));
            match (existing, record.change) {
                (Some(index), OwnershipChange::Removed) => {
                    owned.remove(index);
                }
                (Some(index), _) => owned[index] = record,
                (None, OwnershipChange::Removed) => {}
                (None, _) => owned.push(record),
            }
        }
        Ok(owned)
    }

    fn path(&self) -> Result<PathBuf> {
        Ok(self.dir.path(&RelPath::new(files::OWNERSHIP)?))
    }
}

fn same_thing(record: &OwnershipRecord, kind: OwnedKind, target: &str) -> bool {
    record.kind == kind && record.target == target
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::RunId;

    #[test]
    fn the_current_set_follows_creations_changes_and_removals() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let manifest = OwnershipManifest::new(&dir);
        let run = Some(RunId::generate());
        let line = |kind, target: &str, change| OwnershipRecord::new(run, kind, target, change);

        assert_eq!(manifest.current().unwrap().len(), 0);
        for record in [
            line(OwnedKind::Dir, "engines/example", OwnershipChange::Created),
            line(
                OwnedKind::File,
                "engines/example/run.cfg",
                OwnershipChange::Created,
            ),
            line(
                OwnedKind::Setting,
                "user_env:EXAMPLE_HOME",
                OwnershipChange::Changed,
            ),
            line(
                OwnedKind::File,
                "engines/example/run.cfg",
                OwnershipChange::Changed,
            ),
            line(
                OwnedKind::Setting,
                "user_env:EXAMPLE_HOME",
                OwnershipChange::Removed,
            ),
            // Removing what was never owned changes nothing.
            line(
                OwnedKind::Package,
                "never-installed",
                OwnershipChange::Removed,
            ),
            // The same name as a file and as a service are two things.
            line(
                OwnedKind::Service,
                "engines/example",
                OwnershipChange::Created,
            ),
        ] {
            manifest.append(&lock, &record).unwrap();
        }

        let (all, recovery) = manifest.read().unwrap();
        assert_eq!(all.len(), 7);
        assert_eq!(recovery.records, 7);

        let current = manifest.current().unwrap();
        let summary: Vec<_> = current
            .iter()
            .map(|record| (record.kind, record.target.as_str(), record.change))
            .collect();
        assert_eq!(
            summary,
            [
                (OwnedKind::Dir, "engines/example", OwnershipChange::Created),
                (
                    OwnedKind::File,
                    "engines/example/run.cfg",
                    OwnershipChange::Changed
                ),
                (
                    OwnedKind::Service,
                    "engines/example",
                    OwnershipChange::Created
                ),
            ]
        );
    }

    #[test]
    fn real_paths_stay_and_credentials_go() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let manifest = OwnershipManifest::new(&dir);
        let home = std::env::home_dir().unwrap_or_else(|| PathBuf::from("/home/sam"));
        let outside = home.join("example.cfg").to_string_lossy().into_owned();

        let mut record = OwnershipRecord::new(
            None,
            OwnedKind::File,
            outside.as_str(),
            OwnershipChange::Changed,
        );
        record
            .detail
            .insert("access_token".to_owned(), serde_json::json!("anything"));
        manifest.append(&lock, &record).unwrap();

        let current = manifest.current().unwrap();
        assert_eq!(current[0].target, outside);
        assert_eq!(current[0].detail["access_token"], "[redacted]");
    }
}
