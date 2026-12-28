// SPDX-License-Identifier: Apache-2.0
//! The attachment to a controller on disk (spec F19, D-F19-2, D-F19-9; `AR-F01-F19-2`).
//!
//! Two files: `attachment.json`, the attachment as it stands — owner-only, replaced atomically,
//! at most one, absent when the machine is not attached — and `attachments.jsonl`, one line per
//! act, kept after a detach as the audit trail. Neither ever holds the controller token: the
//! document holds its SHA-256, the log not even that. Reading needs no lock.

use fire_types::attachment::{Attachment, AttachmentLogLine};

use crate::atomic::{self, AtomicOptions};
use crate::layout::files;
use crate::{RecordFile, RelPath, Result, Scrub, StateDir, StateError, StateLock};

fn document() -> Result<RelPath> {
    RelPath::new(files::ATTACHMENT)
}

/// The attachment, or `None` when the machine is not attached.
pub fn read(dir: &StateDir) -> Result<Option<Attachment>> {
    dir.read_json(&document()?)
}

/// Replaces `attachment.json`, owner-only from its creation, after the redactor has been over it
/// (the document holds a digest, never a credential).
pub fn write(dir: &StateDir, lock: &StateLock, attachment: &Attachment) -> Result<()> {
    dir.check_lock(lock)?;
    let rel = document()?;
    let path = dir.path(&rel);
    let json = dir.redacted(attachment, Scrub::Secrets, &path)?;
    let mut bytes = serde_json::to_vec_pretty(&json).map_err(|error| StateError::Corrupt {
        path: path.clone(),
        line: None,
        reason: format!("the attachment cannot be written as JSON: {error}"),
    })?;
    bytes.push(b'\n');
    atomic::write_atomic(&path, &bytes, AtomicOptions { owner_only: true })
}

/// Removes `attachment.json`: the machine is detached. Not being attached is not an error.
pub fn remove(dir: &StateDir, lock: &StateLock) -> Result<()> {
    dir.remove_file(lock, &document()?)
}

/// The log, `attachments.jsonl`.
pub fn log(dir: &StateDir) -> Result<RecordFile<'_>> {
    Ok(RecordFile::new(dir, RelPath::new(files::ATTACHMENTS_LOG)?))
}

/// Appends one line to the log.
pub fn append(dir: &StateDir, lock: &StateLock, line: &AttachmentLogLine) -> Result<()> {
    log(dir)?.append(lock, line)
}

/// Every whole line of the log, oldest first.
pub fn lines(dir: &StateDir) -> Result<Vec<AttachmentLogLine>> {
    Ok(log(dir)?.read()?.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::attachment::{ActedBy, AttachmentOp, Controller, ControllerPolicy, Labels};
    use fire_types::{AttachmentId, MachineId, Timestamp};

    fn sample() -> Attachment {
        let now = Timestamp::now();
        Attachment {
            schema_version: 1,
            attachment_id: AttachmentId::generate(),
            machine_id: MachineId::generate(),
            controller: Controller {
                name: "a controller".to_owned(),
            },
            labels: Labels::from([("site".to_owned(), "north".to_owned())]),
            policy: ControllerPolicy::default(),
            telemetry_to_controller: true,
            listen_extra: None,
            controller_token_sha256: "cd".repeat(32).parse().unwrap(),
            attached_at: now,
            changed_at: now,
            changed_by: ActedBy::Admin,
            revision: 1,
            extra: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn the_document_is_written_read_and_removed() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        assert_eq!(read(&dir).unwrap(), None);
        let attachment = sample();
        write(&dir, &lock, &attachment).unwrap();
        assert_eq!(read(&dir).unwrap(), Some(attachment));
        remove(&dir, &lock).unwrap();
        assert_eq!(read(&dir).unwrap(), None);
        // Detaching twice reaches the same state.
        remove(&dir, &lock).unwrap();
    }

    /// The file is its owner's alone from its creation (D-F19-2).
    #[cfg(unix)]
    #[test]
    fn the_document_is_mode_0600() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        write(&dir, &lock, &sample()).unwrap();
        let mode = std::fs::metadata(root.path().join(files::ATTACHMENT))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    /// An append that was cut off between two lines leaves the whole lines readable, and the
    /// next append cuts the unfinished one off first (D-F01-16).
    #[test]
    fn the_log_survives_a_line_cut_off_by_a_kill() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        let attachment = sample();
        let line = |op| AttachmentLogLine::of(&attachment, op, ActedBy::Admin, Timestamp::now());
        append(&dir, &lock, &line(AttachmentOp::Attach)).unwrap();
        // A kill in the middle of the second line.
        let path = root.path().join(files::ATTACHMENTS_LOG);
        let mut bytes = std::fs::read(&path).unwrap();
        bytes.extend_from_slice(b"{\"at\":\"2026-11-18T");
        std::fs::write(&path, &bytes).unwrap();
        assert_eq!(lines(&dir).unwrap().len(), 1);
        append(&dir, &lock, &line(AttachmentOp::Detach)).unwrap();
        let read = lines(&dir).unwrap();
        assert_eq!(
            read.iter().map(|l| l.op).collect::<Vec<_>>(),
            [AttachmentOp::Attach, AttachmentOp::Detach]
        );
        // No digest in the log.
        let text = std::fs::read_to_string(&path).unwrap();
        assert!(!text.contains(attachment.controller_token_sha256.as_str()));
    }
}
