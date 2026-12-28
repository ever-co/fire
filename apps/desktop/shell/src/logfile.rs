// SPDX-License-Identifier: Apache-2.0
//! Where the shell's log lines go (spec F16, D-F16-18): a file of at most one mebibyte in the
//! shell's per-user folder, kept with one older file; standard error in development mode. The
//! lines themselves are made by `shell_core::log` and hold no address, token or document's word.

use std::io::Write as _;
use std::path::PathBuf;

use shell_core::log::FILE_BYTES;

/// Where the lines go.
pub(crate) enum Sink {
    /// `desktop.log` in this folder, and `desktop.log.1` beside it.
    Folder(PathBuf),
    /// Standard error (development mode).
    Stderr,
}

/// The shell's per-user folder (D-F16-18): `%LOCALAPPDATA%\Ever Fire` on Windows,
/// `$XDG_STATE_HOME/ever-fire` on Linux, `~/Library/Logs/Ever Fire` on macOS.
pub(crate) fn folder() -> Option<PathBuf> {
    if cfg!(windows) {
        return std::env::var_os("LOCALAPPDATA").map(|base| PathBuf::from(base).join("Ever Fire"));
    }
    let home = std::env::var_os("HOME").map(PathBuf::from)?;
    if cfg!(target_os = "macos") {
        return Some(home.join("Library/Logs/Ever Fire"));
    }
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join(".local/state"));
    Some(state.join("ever-fire"))
}

impl Sink {
    /// Writes lines, each with the moment, in seconds since 1970.
    pub(crate) fn write(&self, lines: &[String]) {
        if lines.is_empty() {
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let mut text = String::new();
        for line in lines {
            text.push_str(&now.to_string());
            text.push(' ');
            text.push_str(line);
            text.push('\n');
        }
        match self {
            Self::Stderr => {
                let _ = std::io::stderr().write_all(text.as_bytes());
            }
            Self::Folder(folder) => {
                let file = folder.join("logs").join("desktop.log");
                if std::fs::metadata(&file).is_ok_and(|meta| meta.len() >= FILE_BYTES) {
                    let _ = std::fs::rename(&file, folder.join("logs").join("desktop.log.1"));
                }
                if let Some(parent) = file.parent() {
                    let _ = std::fs::create_dir_all(parent);
                }
                if let Ok(mut out) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(file)
                {
                    let _ = out.write_all(text.as_bytes());
                }
            }
        }
    }
}
