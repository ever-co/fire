// SPDX-License-Identifier: Apache-2.0
//! Data-plane keys (spec F11, D-F11-5, D-F11-8, D-F11-9).
//!
//! A key is `fire_key_` and 64 hexadecimal characters from the system's random source: 256
//! bits. `keys.json` holds its id, the name a person gave it, the SHA-256 of its text and the
//! time; **the text is in the [`NewKey`] that [`create`] returns and nowhere afterwards**. A
//! revoked key stays in the file as revoked, so that its id is never given to another.
//!
//! A key opens `/v1/*` and nothing else. Whether a presented key is a live one is the
//! server's comparison (spec F12, D-F12-10): this module gives it the live digests, read from
//! the file each time they are asked for, so that a revoked key stops working at once.
//!
//! `fire keys create|list|revoke` are the command line's (`AR-F15-3`), built on the three
//! functions here.

use fire_state::atomic::{AtomicOptions, write_atomic};
use fire_state::{RelPath, SecretValue, StateDir, StateError, StateLock};
use fire_types::endpoint::{KeyRecord, KeyStore, NewKey};
use fire_types::{KeyId, Timestamp};
use sha2::{Digest, Sha256};

/// What every key begins with.
pub const PREFIX: &str = "fire_key_";
/// The file of the state root the keys are kept in.
const FILE: &str = "keys.json";
/// The longest name a key may be given.
const NAME_MAX: usize = 64;

/// Why a key was not made, listed or revoked.
#[derive(Debug, thiserror::Error)]
pub enum KeysError {
    /// The state root refused.
    #[error(transparent)]
    State(#[from] StateError),
    /// The system gave no random bits.
    #[error("the system gave no random bits for a key")]
    Random,
    /// The name is empty, longer than 64 characters, or holds a control character.
    #[error("a key's name is one to sixty-four characters, with no control character")]
    Name,
    /// No key has the id.
    #[error("no key `{0}` exists")]
    Unknown(KeyId),
    /// `keys.json` could not be written.
    #[error("the keys could not be written")]
    Unwritable(#[source] serde_json::Error),
}

/// A key that is live, as the server compares a presented one with it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LiveKey {
    /// The key's id, for the timing of a request it opened.
    pub key_id: KeyId,
    /// The SHA-256 of the key's text.
    pub sha256: [u8; 32],
}

/// The SHA-256 of a presented key's text: what is compared, so that every comparison is the
/// same length whatever was sent.
pub fn digest(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        let _ = write!(text, "{byte:02x}");
    }
    text
}

fn unhex(text: &str) -> Option<[u8; 32]> {
    let mut bytes = [0_u8; 32];
    if text.len() != 64 {
        return None;
    }
    for (at, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(at * 2..at * 2 + 2)?, 16).ok()?;
    }
    Some(bytes)
}

/// A new key's text: the prefix and 256 random bits.
fn new_text() -> Result<String, KeysError> {
    let mut bits = [0_u8; 32];
    getrandom::fill(&mut bits).map_err(|_| KeysError::Random)?;
    Ok(format!("{PREFIX}{}", hex(&bits)))
}

fn file() -> RelPath {
    RelPath::new(FILE).unwrap_or_else(|_| unreachable!("a plain file name is a relative path"))
}

fn read(dir: &StateDir) -> Result<KeyStore, KeysError> {
    Ok(dir.read_json(&file())?.unwrap_or_default())
}

/// Writes the file whole, atomically, readable by its owner only. The lock is asked for
/// because this changes the state root.
fn write(dir: &StateDir, _lock: &StateLock, store: &KeyStore) -> Result<(), KeysError> {
    let mut bytes = serde_json::to_vec_pretty(store).map_err(KeysError::Unwritable)?;
    bytes.push(b'\n');
    write_atomic(
        &dir.path(&file()),
        &bytes,
        AtomicOptions { owner_only: true },
    )?;
    Ok(())
}

/// Makes a key named `name`. The document returned is the only place its text ever is.
pub fn create(dir: &StateDir, lock: &StateLock, name: &str) -> Result<NewKey, KeysError> {
    create_made_by(dir, lock, name, None)
}

/// [`create`], recording who made the key (spec F19, `AR-F11-F19-1`): the controller token, and
/// the attachment it belongs to, so that detaching revokes the keys the controller made.
/// `None`: the admin token's holder.
pub fn create_made_by(
    dir: &StateDir,
    lock: &StateLock,
    name: &str,
    made_by: Option<(fire_types::ActedBy, Option<fire_types::AttachmentId>)>,
) -> Result<NewKey, KeysError> {
    if name.is_empty() || name.chars().count() > NAME_MAX || name.chars().any(char::is_control) {
        return Err(KeysError::Name);
    }
    let key = new_text()?;
    let sha256 = hex(&digest(&key))
        .parse()
        .unwrap_or_else(|_| unreachable!("a digest is 64 hexadecimal characters"));
    let record = KeyRecord {
        key_id: KeyId::generate(),
        name: name.to_owned(),
        sha256,
        created: Timestamp::now(),
        revoked: None,
        made_by: made_by.map(|(by, _)| by),
        attachment_id: made_by.and_then(|(_, attachment)| attachment),
    };
    let mut store = read(dir)?;
    let made = NewKey {
        key_id: record.key_id,
        name: record.name.clone(),
        key,
    };
    store.keys.push(record);
    write(dir, lock, &store)?;
    Ok(made)
}

/// Every key ever made, revoked ones included, as stored: no text, only digests.
pub fn list(dir: &StateDir) -> Result<Vec<KeyRecord>, KeysError> {
    Ok(read(dir)?.keys)
}

/// Revokes a key. It stays in the file as revoked, so that its id is never given to another;
/// revoking a revoked key keeps the time it was first revoked.
pub fn revoke(dir: &StateDir, lock: &StateLock, key_id: KeyId) -> Result<(), KeysError> {
    let mut store = read(dir)?;
    let record = store
        .keys
        .iter_mut()
        .find(|record| record.key_id == key_id)
        .ok_or(KeysError::Unknown(key_id))?;
    if record.revoked.is_none() {
        record.revoked = Some(Timestamp::now());
        write(dir, lock, &store)?;
    }
    Ok(())
}

/// The live keys, read now. A record whose digest cannot be read is no key.
pub fn digests(dir: &StateDir) -> Result<Vec<LiveKey>, KeysError> {
    Ok(read(dir)?
        .keys
        .iter()
        .filter(|record| record.is_live())
        .filter_map(|record| {
            Some(LiveKey {
                key_id: record.key_id,
                sha256: unhex(record.sha256.as_str())?,
            })
        })
        .collect())
}

/// The key a run makes for its own benchmark (D-F11-9): in memory, never written, never
/// shown, and gone with the run. It opens what a stored key opens, for as long as it lives.
#[derive(Debug, Clone)]
pub struct RunKey {
    text: SecretValue,
    sha256: [u8; 32],
}

impl RunKey {
    /// Makes a key. Nothing is written anywhere.
    pub fn new() -> Result<Self, KeysError> {
        let text = new_text()?;
        Ok(Self {
            sha256: digest(&text),
            text: SecretValue::new(&text),
        })
    }

    /// The key's text, for the run's own client to present.
    pub fn text(&self) -> &SecretValue {
        &self.text
    }

    /// The digest the server compares a presented key with.
    pub fn sha256(&self) -> [u8; 32] {
        self.sha256
    }
}
