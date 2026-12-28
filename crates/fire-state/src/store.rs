// SPDX-License-Identifier: Apache-2.0
//! `StateDir`: the one generic door to the files of a state root.
//!
//! Other crates name a file by a [`RelPath`] and read or write JSON through here. Every write
//! takes the held lock and passes the redactor.

use std::fs;
use std::path::{Path, PathBuf};

use fire_types::SCHEMA_VERSION;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;

use crate::atomic::{self, AtomicOptions};
use crate::{Redactor, RelPath, Result, Scrub, StateError, StateLock};

/// A state root, with the redactor its writes pass through.
#[derive(Debug, Clone)]
pub struct StateDir {
    root: PathBuf,
    redactor: Redactor,
}

impl StateDir {
    /// The state root at `root`, with a redactor that knows this machine.
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self::with_redactor(root, Redactor::for_this_machine())
    }

    /// The state root at `root`, with an explicit redactor.
    pub fn with_redactor(root: impl Into<PathBuf>, redactor: Redactor) -> Self {
        Self {
            root: root.into(),
            redactor,
        }
    }

    /// The root folder.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// The redactor.
    pub fn redactor(&self) -> &Redactor {
        &self.redactor
    }

    /// The redactor, to register a secret that was just read.
    pub fn redactor_mut(&mut self) -> &mut Redactor {
        &mut self.redactor
    }

    /// The full path of a file under the root.
    pub fn path(&self, rel: &RelPath) -> PathBuf {
        rel.under(&self.root)
    }

    /// The names of the files directly in the folder `rel`, in no order. A folder that is not
    /// there holds none. What day files a kind of telemetry has (spec F18, D-F18-4).
    pub fn file_names(&self, rel: &RelPath) -> Result<Vec<String>> {
        let path = self.path(rel);
        let entries = match fs::read_dir(&path) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(StateError::io("read", &path, e)),
        };
        let mut names = Vec::new();
        for entry in entries {
            let entry = entry.map_err(|e| StateError::io("read", &path, e))?;
            if entry.file_type().is_ok_and(|kind| kind.is_file()) {
                names.push(entry.file_name().to_string_lossy().into_owned());
            }
        }
        Ok(names)
    }

    /// The size of the file at `rel`, in bytes. `None`: it is not there.
    pub fn file_size(&self, rel: &RelPath) -> Result<Option<u64>> {
        let path = self.path(rel);
        match fs::metadata(&path) {
            Ok(meta) => Ok(Some(meta.len())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(StateError::io("read", &path, e)),
        }
    }

    /// Deletes the file at `rel`, under the held lock: a day file past its window, or the
    /// receipts a person cleared (spec F18, D-F18-4, D-F18-14). A file that is not there is not
    /// an error.
    pub fn remove_file(&self, lock: &StateLock, rel: &RelPath) -> Result<()> {
        self.check_lock(lock)?;
        let path = self.path(rel);
        match fs::remove_file(&path) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(StateError::io("remove", &path, e)),
        }
    }

    /// Whether something exists at `rel`.
    pub fn exists(&self, rel: &RelPath) -> bool {
        self.path(rel).exists()
    }

    /// Reads a JSON document; `None` when the file does not exist.
    ///
    /// A document with a `schema_version` newer than this binary's is refused.
    pub fn read_json<T: DeserializeOwned>(&self, rel: &RelPath) -> Result<Option<T>> {
        let path = self.path(rel);
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(StateError::io("read", &path, e)),
        };
        let corrupt = |reason: String| StateError::Corrupt {
            path: path.clone(),
            line: None,
            reason,
        };
        let value: Value = serde_json::from_slice(&bytes).map_err(|e| corrupt(e.to_string()))?;
        if let Some(found) = value.get("schema_version").and_then(Value::as_u64)
            && found > u64::from(SCHEMA_VERSION)
        {
            return Err(StateError::NewerSchema {
                path,
                found,
                supported: SCHEMA_VERSION,
            });
        }
        serde_json::from_value(value)
            .map(Some)
            .map_err(|e| corrupt(e.to_string()))
    }

    /// Replaces a JSON document atomically, after the redactor has been over it.
    pub fn write_json<T: Serialize>(
        &self,
        lock: &StateLock,
        rel: &RelPath,
        value: &T,
        scrub: Scrub,
    ) -> Result<()> {
        let json = self.redacted(value, scrub, &self.path(rel))?;
        self.write_value(lock, rel, &json)
    }

    /// Replaces a JSON document atomically. Credentials are removed everywhere; the home folder
    /// and the host name are removed only inside the named top-level fields, which hold free
    /// text. Ids and enumerations are never touched by the identity pass.
    pub fn write_json_fields<T: Serialize>(
        &self,
        lock: &StateLock,
        rel: &RelPath,
        value: &T,
        free_text: &[&str],
    ) -> Result<()> {
        let json = self.redacted_fields(value, free_text, &self.path(rel))?;
        self.write_value(lock, rel, &json)
    }

    /// Replaces a JSON document atomically with a value the redactor has already been over.
    pub(crate) fn write_value(&self, lock: &StateLock, rel: &RelPath, json: &Value) -> Result<()> {
        self.check_lock(lock)?;
        let path = self.path(rel);
        let mut bytes = serde_json::to_vec_pretty(json).map_err(|e| unserialisable(&path, &e))?;
        bytes.push(b'\n');
        atomic::write_atomic(&path, &bytes, AtomicOptions::default())
    }

    /// Creates a folder under the root, with its parents, and returns its full path.
    pub fn ensure_dir(&self, lock: &StateLock, rel: &RelPath) -> Result<PathBuf> {
        self.check_lock(lock)?;
        let path = self.path(rel);
        fs::create_dir_all(&path).map_err(|e| StateError::io("create", &path, e))?;
        Ok(path)
    }

    /// `value` as JSON with everything of the given level removed.
    pub(crate) fn redacted<T: Serialize>(
        &self,
        value: &T,
        scrub: Scrub,
        path: &Path,
    ) -> Result<Value> {
        let mut json = serde_json::to_value(value).map_err(|e| unserialisable(path, &e))?;
        self.redactor.redact_json(&mut json, scrub);
        Ok(json)
    }

    /// `value` as JSON with credentials removed everywhere and identity removed inside the named
    /// top-level fields.
    pub(crate) fn redacted_fields<T: Serialize>(
        &self,
        value: &T,
        free_text: &[&str],
        path: &Path,
    ) -> Result<Value> {
        let mut json = self.redacted(value, Scrub::Secrets, path)?;
        if let Value::Object(fields) = &mut json {
            for name in free_text {
                if let Some(field) = fields.get_mut(*name) {
                    self.redactor.redact_json(field, Scrub::SecretsAndIdentity);
                }
            }
        }
        Ok(json)
    }

    /// Refuses a lock that belongs to another state root.
    pub(crate) fn check_lock(&self, lock: &StateLock) -> Result<()> {
        if lock.root() == self.root {
            Ok(())
        } else {
            Err(StateError::WrongLock)
        }
    }
}

fn unserialisable(path: &Path, error: &serde_json::Error) -> StateError {
    StateError::Corrupt {
        path: path.to_path_buf(),
        line: None,
        reason: format!("the value cannot be written as JSON: {error}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::RedactorConfig;
    use serde_json::json;

    fn dir(root: &Path) -> StateDir {
        StateDir::with_redactor(
            root,
            Redactor::new(RedactorConfig {
                home: Some("/home/sam".to_owned()),
                ..RedactorConfig::default()
            }),
        )
    }

    #[test]
    fn writes_pretty_json_and_reads_it_back() {
        let root = tempfile::tempdir().unwrap();
        let state = dir(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let rel = RelPath::new("config.json").unwrap();

        assert_eq!(state.read_json::<Value>(&rel).unwrap(), None);
        state
            .write_json(
                &lock,
                &rel,
                &json!({"listen": "127.0.0.1:3473"}),
                Scrub::Secrets,
            )
            .unwrap();
        let text = fs::read_to_string(state.path(&rel)).unwrap();
        assert_eq!(text, "{\n  \"listen\": \"127.0.0.1:3473\"\n}\n");
        assert_eq!(
            state.read_json::<Value>(&rel).unwrap(),
            Some(json!({"listen": "127.0.0.1:3473"}))
        );
    }

    #[test]
    fn every_write_passes_the_redactor_at_its_level() {
        let root = tempfile::tempdir().unwrap();
        let state = dir(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let value = json!({ "models_dir": "/home/sam/models", "hub_token": "abc" });

        let settings = RelPath::new("config.json").unwrap();
        state
            .write_json(&lock, &settings, &value, Scrub::Secrets)
            .unwrap();
        assert_eq!(
            state.read_json::<Value>(&settings).unwrap().unwrap(),
            json!({ "models_dir": "/home/sam/models", "hub_token": "[redacted]" })
        );

        let run = RelPath::new("run.json").unwrap();
        state
            .write_json(&lock, &run, &value, Scrub::SecretsAndIdentity)
            .unwrap();
        assert_eq!(
            state.read_json::<Value>(&run).unwrap().unwrap(),
            json!({ "models_dir": "~/models", "hub_token": "[redacted]" })
        );
    }

    #[test]
    fn a_lock_of_another_root_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let other = tempfile::tempdir().unwrap();
        let state = dir(root.path());
        let lock = StateLock::acquire(other.path(), "test", "0").unwrap();
        let rel = RelPath::new("config.json").unwrap();
        assert!(matches!(
            state.write_json(&lock, &rel, &json!({}), Scrub::Secrets),
            Err(StateError::WrongLock)
        ));
        assert!(matches!(
            state.ensure_dir(&lock, &RelPath::new("runs").unwrap()),
            Err(StateError::WrongLock)
        ));
        assert!(!state.exists(&rel));
    }

    #[test]
    fn a_newer_schema_and_a_broken_file_are_typed_errors() {
        let root = tempfile::tempdir().unwrap();
        let state = dir(root.path());
        let rel = RelPath::new("fire.json").unwrap();

        fs::write(state.path(&rel), b"{\"schema_version\": 2}").unwrap();
        assert!(matches!(
            state.read_json::<Value>(&rel),
            Err(StateError::NewerSchema {
                found: 2,
                supported: 1,
                ..
            })
        ));

        fs::write(state.path(&rel), b"{\"schema_version\": 1").unwrap();
        assert!(matches!(
            state.read_json::<Value>(&rel),
            Err(StateError::Corrupt { line: None, .. })
        ));
    }
}
