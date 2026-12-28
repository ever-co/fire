// SPDX-License-Identifier: Apache-2.0
//! The one error type of the state layer. The CLI maps its cases to exit codes (spec F15).

use std::io;
use std::path::{Path, PathBuf};

use fire_types::LockHolder;

/// Why a state operation failed.
#[derive(Debug, thiserror::Error)]
pub enum StateError {
    /// The operating system refused a file operation.
    #[error("cannot {action} {}: {source}", .path.display())]
    Io {
        /// What was being done, for example `write`.
        action: &'static str,
        /// The file or folder.
        path: PathBuf,
        /// The system's error.
        #[source]
        source: io::Error,
    },
    /// A path that must stay inside the state root does not.
    #[error("invalid path `{path}`: {reason}")]
    InvalidPath {
        /// The path as given.
        path: String,
        /// What is wrong with it.
        reason: &'static str,
    },
    /// Another process holds the single-writer lock.
    #[error("the state root is locked by {}", describe_holder(*.pid))]
    Locked {
        /// The holder's process id, when its record could be read.
        pid: Option<u32>,
        /// The holder's record, when it could be read.
        holder: Option<Box<LockHolder>>,
    },
    /// A lock for one state root was used to write to another.
    #[error("the lock belongs to another state root")]
    WrongLock,
    /// The state root has no install record.
    #[error("the state root at {} is not initialised", .root.display())]
    NotInitialised {
        /// The resolved state root.
        root: PathBuf,
    },
    /// The layout was written by a newer Fire.
    #[error(
        "the state root uses layout version {found}; this version of Fire supports up to {supported}"
    )]
    NewerLayout {
        /// The version found in `fire.json`.
        found: u32,
        /// The version this binary writes.
        supported: u32,
    },
    /// A document was written by a newer schema major.
    #[error(
        "{} uses schema version {found}; this version of Fire supports up to {supported}",
        .path.display()
    )]
    NewerSchema {
        /// The document.
        path: PathBuf,
        /// The version found in it.
        found: u64,
        /// The version this binary reads.
        supported: u32,
    },
    /// A file does not hold what it must.
    #[error("{} is corrupt{}: {reason}", .path.display(), describe_line(*.line))]
    Corrupt {
        /// The file.
        path: PathBuf,
        /// The line, for a JSONL file.
        line: Option<u64>,
        /// What is wrong.
        reason: String,
    },
    /// Something that exists nowhere under the state root was asked for.
    #[error("{what} not found")]
    NotFound {
        /// What was asked for.
        what: String,
    },
    /// The operation is not built for this operating system or scope yet.
    #[error("{what} is not available here yet: {reason}")]
    Unsupported {
        /// The operation.
        what: &'static str,
        /// Why, and what it waits for.
        reason: &'static str,
    },
    /// The state root cannot be worked out from the environment.
    #[error("cannot work out the state root: {reason}")]
    NoRoot {
        /// What is missing.
        reason: String,
    },
    /// A file that holds a secret is readable by more than its owner.
    #[error("{} must be readable only by its owner (mode is {mode:o})", .path.display())]
    InsecurePermissions {
        /// The file.
        path: PathBuf,
        /// Its permission bits.
        mode: u32,
    },
    /// A system root grants someone other than its owner a right on it (spec F01,
    /// D-F01-32): `ACCESS_TOO_WIDE`.
    #[error("{} may be read or written by someone other than its owner (ACCESS_TOO_WIDE)", .path.display())]
    AccessTooWide {
        /// The root.
        path: PathBuf,
    },
    /// A secret's name is not acceptable.
    #[error("invalid secret name `{name}`: use lower-case letters, digits, `.`, `_` and `-`")]
    InvalidSecretName {
        /// The name as given.
        name: String,
    },
    /// A write was attempted through a handle that was opened for reading.
    #[error("{what} was opened for reading only")]
    ReadOnly {
        /// What was opened.
        what: &'static str,
    },
    /// The operating system's random source failed.
    #[error("the system's random source failed: {reason}")]
    Random {
        /// The system's message.
        reason: String,
    },
}

impl StateError {
    /// Wraps a system error with what was being done and to which path.
    pub fn io(action: &'static str, path: &Path, source: io::Error) -> Self {
        Self::Io {
            action,
            path: path.to_path_buf(),
            source,
        }
    }

    /// Whether the cause is missing rights on a file or folder.
    pub fn is_permission_denied(&self) -> bool {
        matches!(self, Self::Io { source, .. } if source.kind() == io::ErrorKind::PermissionDenied)
    }
}

fn describe_holder(pid: Option<u32>) -> String {
    pid.map_or_else(
        || "another process".to_owned(),
        |pid| format!("process {pid}"),
    )
}

fn describe_line(line: Option<u64>) -> String {
    line.map_or_else(String::new, |line| format!(" at line {line}"))
}
