// SPDX-License-Identifier: Apache-2.0
//! The only code that touches Ever Fire's state root (spec F01).
//!
//! Ever Fire has no database: everything it knows about one machine is a file under one folder.
//! This crate owns that folder — where it is, how it is laid out, how a file is replaced
//! atomically, who may write, how journals are appended and repaired, how undo is replayed, and
//! what is scrubbed before anything is written.
//!
//! Writing is tied to the single-writer lock: every function that writes takes a reference to a
//! held [`StateLock`]. Reading needs no lock.

#![forbid(unsafe_code)]

pub mod access;
pub mod atomic;
pub mod attachment;
pub mod error;
pub mod jsonl;
pub mod layout;
pub mod lock;
pub mod ownership;
pub mod path;
pub mod records;
pub mod redact;
pub mod root;
pub mod runs;
pub mod secrets;
pub mod store;
pub mod token;
pub mod undo;

#[cfg(unix)]
pub use access::OwnerOnlyModes;
#[cfg(unix)]
pub use access::check_owner;
#[cfg(unix)]
pub use access::check_system_modes;
pub use access::{AccessGuard, FakeGuard};
pub use error::StateError;
pub use jsonl::Recovery;
pub use layout::{
    InitOptions, InitOutcome, Inspection, LAYOUT_VERSION, init, init_guarded, inspect,
};
pub use lock::{LockStatus, StateLock};
pub use ownership::OwnershipManifest;
pub use path::RelPath;
pub use records::RecordFile;
pub use redact::{Redactor, RedactorConfig, Scrub};
pub use root::{Env, FixedEnv, Os, ProcessEnv, Resolved, RootSource, default_root, resolve};
pub use runs::{Approved, Journal, RunHandle, RunStore, UndoLog};
pub use secrets::{
    FileSecretStore, MemorySecretStore, SecretBackend, SecretName, SecretStore, SecretValue,
};
pub use store::StateDir;
pub use undo::{
    Applied, RecordStanding, UndoEffects, UndoFailure, UndoReport, UndoStanding, replay, standing,
};

/// The result type of this crate.
pub type Result<T> = std::result::Result<T, StateError>;
