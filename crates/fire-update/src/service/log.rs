// SPDX-License-Identifier: Apache-2.0
//! The service's log, `logs/serve.log` under the state root (spec F17, D-F17-34): 10 MiB, three
//! files kept. Its last line says why a server the service started cannot run, and `fire
//! service install` and `start` read it while they wait (D-F17-35).

use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use crate::error::{Reason, Result, UpdateError};

/// The log, under the state root.
pub const SERVE_LOG: &str = "logs/serve.log";
/// The most one file holds before it is rotated.
pub const MAX_BYTES: u64 = 10 * 1024 * 1024;
/// How many files are kept: `serve.log`, `serve.log.1`, `serve.log.2`.
pub const KEEP: usize = 3;
/// The exit codes a restart cannot mend (D-F17-34): no state root, a newer or corrupt one, no
/// access. The server logs them and exits 0, so no manager restarts it in a loop.
pub const UNMENDABLE: [u8; 3] = [3, 5, 6];

/// The log's path.
pub fn path(root: &Path) -> PathBuf {
    root.join(SERVE_LOG)
}

/// Appends one line, rotating first when the file has grown past [`MAX_BYTES`].
pub fn append(root: &Path, line: &str) -> std::io::Result<()> {
    let path = path(root);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    if std::fs::metadata(&path).is_ok_and(|meta| meta.len() >= MAX_BYTES) {
        rotate(&path)?;
    }
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    writeln!(file, "{}", line.trim_end())
}

/// `serve.log` → `serve.log.1` → `serve.log.2`; the oldest is dropped.
pub fn rotate(path: &Path) -> std::io::Result<()> {
    let numbered = |n: usize| PathBuf::from(format!("{}.{n}", path.display()));
    let oldest = numbered(KEEP - 1);
    if oldest.exists() {
        std::fs::remove_file(&oldest)?;
    }
    for n in (1..KEEP - 1).rev() {
        let from = numbered(n);
        if from.exists() {
            std::fs::rename(&from, numbered(n + 1))?;
        }
    }
    std::fs::rename(path, numbered(1))
}

/// The exit code and the message of the log's last line, when it is an error document that
/// names one a restart cannot mend (3, 5 or 6).
pub fn last_exit(root: &Path) -> Option<(u8, String)> {
    last_exit_since(root, 0)
}

/// The log's size now: what [`last_exit_since`] reads after.
pub fn size(root: &Path) -> u64 {
    std::fs::metadata(path(root)).map_or(0, |meta| meta.len())
}

/// As [`last_exit`], reading only what was written after `offset` bytes, so a line an earlier
/// start left is not taken for this start's. A log that was rotated since is read whole.
pub fn last_exit_since(root: &Path, offset: u64) -> Option<(u8, String)> {
    let bytes = std::fs::read(path(root)).ok()?;
    let start = usize::try_from(offset).unwrap_or(usize::MAX);
    let fresh = if start <= bytes.len() {
        &bytes[start..]
    } else {
        &bytes[..]
    };
    let text = String::from_utf8_lossy(fresh);
    let line = text.lines().rev().find(|line| !line.trim().is_empty())?;
    let value: serde_json::Value = serde_json::from_str(line).ok()?;
    let error = value.get("error")?;
    let code = u8::try_from(error.get("exit_code")?.as_u64()?).ok()?;
    UNMENDABLE.contains(&code).then(|| {
        (
            code,
            error
                .get("message")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("")
                .to_owned(),
        )
    })
}

/// What a started service's server is doing.
pub trait Serving {
    /// Whether the server answers.
    fn answers(&self) -> bool;
    /// The code and message its log's last line names, once it has exited for good.
    fn exited(&self) -> Option<(u8, String)>;
}

/// How a start ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Started {
    /// The server answers.
    Serving,
    /// The server cannot run: the code its last line names (3, 5 or 6), and why.
    Exited(u8, String),
}

/// Waits until the server answers or says it cannot run, at most `timeout`; otherwise
/// `SERVICE_START_FAILED` (D-F17-35).
pub fn wait_until_serving(
    serving: &dyn Serving,
    timeout: Duration,
    poll: Duration,
) -> Result<Started> {
    let deadline = Instant::now() + timeout;
    loop {
        if serving.answers() {
            return Ok(Started::Serving);
        }
        if let Some((code, message)) = serving.exited() {
            return Ok(Started::Exited(code, message));
        }
        if Instant::now() >= deadline {
            return Err(UpdateError::refused(
                Reason::ServiceStartFailed,
                format!(
                    "the service was started and its server did not answer within {} seconds; \
                     its log is {SERVE_LOG} under the state root",
                    timeout.as_secs()
                ),
            ));
        }
        std::thread::sleep(poll);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn the_log_rotates_and_keeps_three_files() {
        let tmp = tempfile::tempdir().unwrap();
        let log = path(tmp.path());
        append(tmp.path(), "first").unwrap();
        for n in 0..4 {
            std::fs::write(&log, vec![b'x'; usize::try_from(MAX_BYTES).unwrap()]).unwrap();
            append(tmp.path(), &format!("line {n}")).unwrap();
        }
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "line 3\n");
        assert!(PathBuf::from(format!("{}.1", log.display())).exists());
        assert!(PathBuf::from(format!("{}.2", log.display())).exists());
        assert!(!PathBuf::from(format!("{}.3", log.display())).exists());
    }

    #[test]
    fn the_last_line_names_a_code_a_restart_cannot_mend() {
        let tmp = tempfile::tempdir().unwrap();
        assert_eq!(last_exit(tmp.path()), None);
        append(tmp.path(), r#"{"listening":true}"#).unwrap();
        assert_eq!(last_exit(tmp.path()), None);
        append(
            tmp.path(),
            r#"{"error":{"code":"state_not_initialised","exit_code":3,"message":"no state root"}}"#,
        )
        .unwrap();
        assert_eq!(last_exit(tmp.path()), Some((3, "no state root".to_owned())));
        let before = size(tmp.path());
        assert_eq!(last_exit_since(tmp.path(), before), None);
        append(
            tmp.path(),
            r#"{"error":{"code":"failed","exit_code":1,"message":"x"}}"#,
        )
        .unwrap();
        assert_eq!(last_exit(tmp.path()), None);
    }

    struct Script {
        answers_after: u32,
        polls: Cell<u32>,
        exited: Option<(u8, String)>,
    }

    impl Serving for Script {
        fn answers(&self) -> bool {
            self.polls.set(self.polls.get() + 1);
            self.polls.get() > self.answers_after
        }
        fn exited(&self) -> Option<(u8, String)> {
            self.exited.clone()
        }
    }

    #[test]
    fn a_start_waits_for_an_answer_or_a_last_line_and_otherwise_fails_in_time() {
        let soon = Script {
            answers_after: 2,
            polls: Cell::new(0),
            exited: None,
        };
        assert_eq!(
            wait_until_serving(&soon, Duration::from_secs(5), Duration::from_millis(1)).unwrap(),
            Started::Serving
        );
        let cannot = Script {
            answers_after: u32::MAX,
            polls: Cell::new(0),
            exited: Some((5, "newer root".to_owned())),
        };
        assert_eq!(
            wait_until_serving(&cannot, Duration::from_secs(5), Duration::from_millis(1)).unwrap(),
            Started::Exited(5, "newer root".to_owned())
        );
        let never = Script {
            answers_after: u32::MAX,
            polls: Cell::new(0),
            exited: None,
        };
        assert_eq!(
            wait_until_serving(&never, Duration::from_millis(20), Duration::from_millis(1))
                .unwrap_err()
                .reason(),
            Some(Reason::ServiceStartFailed)
        );
    }
}
