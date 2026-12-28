// SPDX-License-Identifier: Apache-2.0
//! The single-writer lock as a command takes it: its own, or — inside `fire serve`, once the
//! page has written — the one the server holds (spec F12, D-F12-60).
//!
//! A command that writes takes the state root's lock and gives it back when it ends. `fire serve`
//! takes it at the first write the page asks for and keeps it until it ends, and then carries each
//! command the page asks for over that command's own function (D-F12-58). Those functions call
//! [`acquire`] where they called `StateLock::acquire`: in a server that holds the lock of the same
//! root they are handed that lock, and anywhere else they take their own, exactly as before.

use std::ops::Deref;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use fire_state::{StateError, StateLock};

/// The lock this process's server holds, once it has taken it.
static HELD: Mutex<Option<Arc<StateLock>>> = Mutex::new(None);

/// A held single-writer lock.
#[derive(Debug)]
pub(crate) enum Writer {
    /// The command's own, given back when it is dropped.
    Own(StateLock),
    /// The server's, which it keeps.
    Held(Arc<StateLock>),
}

impl Deref for Writer {
    type Target = StateLock;

    fn deref(&self) -> &StateLock {
        match self {
            Self::Own(lock) => lock,
            Self::Held(lock) => lock,
        }
    }
}

/// Says that this process's server holds `lock` from now on.
pub(crate) fn hold(lock: Arc<StateLock>) {
    *HELD.lock().unwrap_or_else(PoisonError::into_inner) = Some(lock);
}

/// The lock this process's server holds, if it holds one.
pub(crate) fn held() -> Option<Arc<StateLock>> {
    HELD.lock().unwrap_or_else(PoisonError::into_inner).clone()
}

/// The lock of `root`: the server's, when this process's server holds that root's, or a new one
/// taken with `purpose`.
pub(crate) fn acquire(root: &Path, purpose: &str, version: &str) -> Result<Writer, StateError> {
    if let Some(lock) = held()
        && same(lock.root(), root)
    {
        return Ok(Writer::Held(lock));
    }
    StateLock::acquire(root, purpose, version).map(Writer::Own)
}

/// Whether two paths name one folder.
pub(crate) fn same(a: &Path, b: &Path) -> bool {
    a == b
        || match (a.canonicalize(), b.canonicalize()) {
            (Ok(a), Ok(b)) => a == b,
            _ => false,
        }
}
