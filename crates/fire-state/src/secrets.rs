// SPDX-License-Identifier: Apache-2.0
//! Secret storage (spec F01, D-F01-22).
//!
//! One trait, [`SecretStore`]. In M0 two backends exist: a file in the state root for headless use,
//! and an in-memory store for tests. The operating systems' keychains are designed in the spec and
//! built later.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::marker::PhantomData;
use std::path::PathBuf;

use fire_types::SCHEMA_VERSION;
use serde::{Deserialize, Serialize};

use crate::atomic::{self, AtomicOptions};
use crate::layout::files;
use crate::{RelPath, Result, StateDir, StateError, StateLock, token};

/// The name of a secret: lower-case letters, digits, `.`, `_` and `-`, at most 64 characters,
/// starting with a letter or a digit. For example `brain.provider-key`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct SecretName(String);

impl SecretName {
    /// Validates a name.
    pub fn new(name: &str) -> Result<Self> {
        let first_ok = name
            .bytes()
            .next()
            .is_some_and(|b| b.is_ascii_lowercase() || b.is_ascii_digit());
        let rest_ok = name.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'.' | b'_' | b'-')
        });
        if first_ok && rest_ok && name.len() <= 64 {
            Ok(Self(name.to_owned()))
        } else {
            Err(StateError::InvalidSecretName {
                name: name.to_owned(),
            })
        }
    }

    /// The name as text.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// A secret's value. Its debug output never shows it.
#[derive(Clone, PartialEq, Eq)]
pub struct SecretValue(String);

impl SecretValue {
    /// Wraps a value.
    pub fn new(value: &str) -> Self {
        Self(value.to_owned())
    }

    /// The value itself. Use it for one request and do not store it.
    pub fn expose(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SecretValue([redacted])")
    }
}

/// Where secrets are kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretBackend {
    /// `secrets.json` in the state root, owner-only, not encrypted.
    File,
    /// The process's memory. Tests only.
    Memory,
}

impl SecretBackend {
    /// The name used in reports.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::File => "file",
            Self::Memory => "memory",
        }
    }
}

/// A place that keeps secrets by name.
pub trait SecretStore {
    /// Which backend this is.
    fn backend(&self) -> SecretBackend;
    /// The value stored under `name`, if any.
    fn get(&self, name: &SecretName) -> Result<Option<SecretValue>>;
    /// Stores `value` under `name`, replacing what was there.
    fn set(&mut self, name: &SecretName, value: &SecretValue) -> Result<()>;
    /// Removes `name`. Returns whether it existed.
    fn delete(&mut self, name: &SecretName) -> Result<bool>;
}

/// Secrets in the process's memory. For tests.
#[derive(Debug, Default)]
pub struct MemorySecretStore {
    secrets: BTreeMap<SecretName, SecretValue>,
}

impl MemorySecretStore {
    /// An empty store.
    pub fn new() -> Self {
        Self::default()
    }
}

impl SecretStore for MemorySecretStore {
    fn backend(&self) -> SecretBackend {
        SecretBackend::Memory
    }

    fn get(&self, name: &SecretName) -> Result<Option<SecretValue>> {
        Ok(self.secrets.get(name).cloned())
    }

    fn set(&mut self, name: &SecretName, value: &SecretValue) -> Result<()> {
        self.secrets.insert(name.clone(), value.clone());
        Ok(())
    }

    fn delete(&mut self, name: &SecretName) -> Result<bool> {
        Ok(self.secrets.remove(name).is_some())
    }
}

/// The headless fallback: `secrets.json` in the state root.
///
/// The file is not encrypted — a headless machine has no user secret to derive a key from. Its
/// protection is the owner-only permission, the same as for the admin token. It is written by
/// this module's owner-only writer and never by the redactor.
#[derive(Debug)]
pub struct FileSecretStore<'lock> {
    path: PathBuf,
    writable: bool,
    lock: PhantomData<&'lock StateLock>,
}

/// The content of `secrets.json`.
#[derive(Serialize, Deserialize)]
struct SecretsFile {
    schema_version: u32,
    secrets: BTreeMap<String, String>,
}

impl FileSecretStore<'static> {
    /// Opens the store for reading.
    pub fn open(dir: &StateDir) -> Result<Self> {
        Ok(Self {
            path: dir.path(&RelPath::new(files::SECRETS)?),
            writable: false,
            lock: PhantomData,
        })
    }
}

impl<'lock> FileSecretStore<'lock> {
    /// Opens the store for reading and writing, under the single-writer lock.
    pub fn open_for_write(dir: &StateDir, lock: &'lock StateLock) -> Result<Self> {
        dir.check_lock(lock)?;
        Ok(Self {
            path: dir.path(&RelPath::new(files::SECRETS)?),
            writable: true,
            lock: PhantomData,
        })
    }

    fn load(&self) -> Result<SecretsFile> {
        if !self.path.exists() {
            return Ok(SecretsFile {
                schema_version: SCHEMA_VERSION,
                secrets: BTreeMap::new(),
            });
        }
        token::check_owner_only(&self.path)?;
        let bytes = fs::read(&self.path).map_err(|e| StateError::io("read", &self.path, e))?;
        serde_json::from_slice(&bytes).map_err(|e| StateError::Corrupt {
            path: self.path.clone(),
            line: None,
            // The parser's message could quote file content, and the content is secret.
            reason: format!("not a secrets file ({:?})", e.classify()),
        })
    }

    fn save(&self, file: &SecretsFile) -> Result<()> {
        if !self.writable {
            return Err(StateError::ReadOnly {
                what: "the secret store",
            });
        }
        let mut bytes = serde_json::to_vec_pretty(file).unwrap_or_default();
        bytes.push(b'\n');
        atomic::write_atomic(&self.path, &bytes, AtomicOptions { owner_only: true })
    }
}

impl SecretStore for FileSecretStore<'_> {
    fn backend(&self) -> SecretBackend {
        SecretBackend::File
    }

    fn get(&self, name: &SecretName) -> Result<Option<SecretValue>> {
        Ok(self
            .load()?
            .secrets
            .get(name.as_str())
            .map(|value| SecretValue::new(value)))
    }

    fn set(&mut self, name: &SecretName, value: &SecretValue) -> Result<()> {
        let mut file = self.load()?;
        file.secrets
            .insert(name.as_str().to_owned(), value.expose().to_owned());
        self.save(&file)
    }

    fn delete(&mut self, name: &SecretName) -> Result<bool> {
        let mut file = self.load()?;
        let existed = file.secrets.remove(name.as_str()).is_some();
        if existed {
            self.save(&file)?;
        }
        Ok(existed)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(text: &str) -> SecretName {
        SecretName::new(text).unwrap()
    }

    fn exercise(store: &mut dyn SecretStore) {
        let key = name("brain.provider-key");
        assert_eq!(store.get(&key).unwrap(), None);
        store.set(&key, &SecretValue::new("first value")).unwrap();
        store.set(&key, &SecretValue::new("second value")).unwrap();
        store
            .set(&name("hub_token"), &SecretValue::new("other"))
            .unwrap();
        assert_eq!(store.get(&key).unwrap().unwrap().expose(), "second value");
        assert!(store.delete(&key).unwrap());
        assert!(!store.delete(&key).unwrap());
        assert_eq!(store.get(&key).unwrap(), None);
        assert_eq!(
            store.get(&name("hub_token")).unwrap().unwrap().expose(),
            "other"
        );
    }

    #[test]
    fn the_memory_store_keeps_and_forgets() {
        let mut store = MemorySecretStore::new();
        exercise(&mut store);
        assert_eq!(store.backend().as_str(), "memory");
    }

    #[test]
    fn the_file_store_keeps_forgets_and_survives_a_reopen() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        {
            let mut store = FileSecretStore::open_for_write(&dir, &lock).unwrap();
            exercise(&mut store);
            assert_eq!(store.backend(), SecretBackend::File);
        }
        let reopened = FileSecretStore::open(&dir).unwrap();
        assert_eq!(
            reopened.get(&name("hub_token")).unwrap().unwrap().expose(),
            "other"
        );
    }

    #[test]
    fn a_store_opened_for_reading_refuses_to_write() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let mut store = FileSecretStore::open(&dir).unwrap();
        assert!(matches!(
            store.set(&name("a"), &SecretValue::new("b")),
            Err(StateError::ReadOnly { .. })
        ));
        assert!(!root.path().join(files::SECRETS).exists());
    }

    #[test]
    fn names_are_validated() {
        for good in ["a", "brain.provider-key", "hub_token", "0day"] {
            assert!(SecretName::new(good).is_ok(), "{good}");
        }
        let too_long = "a".repeat(65);
        for bad in [
            "",
            "Upper",
            ".hidden",
            "with space",
            "a/b",
            "a\\b",
            too_long.as_str(),
        ] {
            assert!(
                matches!(
                    SecretName::new(bad),
                    Err(StateError::InvalidSecretName { .. })
                ),
                "{bad}"
            );
        }
    }

    #[test]
    fn a_secret_never_shows_in_debug_output() {
        let value = SecretValue::new("do not print me");
        let shown = format!("{value:?} {:?}", Some(&value));
        assert!(!shown.contains("do not print me"));
        assert!(shown.contains("[redacted]"));
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_owner_only_and_wider_permissions_are_refused() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let mut store = FileSecretStore::open_for_write(&dir, &lock).unwrap();
        store.set(&name("a"), &SecretValue::new("b")).unwrap();

        let path = root.path().join(files::SECRETS);
        assert_eq!(
            fs::metadata(&path).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::set_permissions(&path, fs::Permissions::from_mode(0o640)).unwrap();
        assert!(matches!(
            store.get(&name("a")),
            Err(StateError::InsecurePermissions { .. })
        ));
    }
}
