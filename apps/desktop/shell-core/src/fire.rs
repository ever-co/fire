// SPDX-License-Identifier: Apache-2.0
//! The `fire` program beside the shell, and what it prints (spec F16, D-F16-3).
//!
//! The shell finds `fire` by an absolute path made from its own program's path — never `PATH`,
//! never a setting, never an environment variable (W7) — and starts it with an argument array,
//! never through a shell. Each run reads standard output as one JSON document (`--json`,
//! D-F15-3) and the exit code by number. The runner is a trait: the program's starts the
//! process with no console window on Windows; a test's answers from recorded outputs.

use std::path::{Path, PathBuf};

use serde::Deserialize;

/// The operating systems the shell is built for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    /// Windows.
    Windows,
    /// Linux.
    Linux,
    /// macOS.
    MacOs,
}

impl Os {
    /// The system this build is for.
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::MacOs
        } else {
            Self::Linux
        }
    }
}

/// The `fire` beside the shell's own program file (D-F16-3's table): the same folder, named
/// `fire.exe` on Windows and `fire` elsewhere — on macOS that folder is the bundle's
/// `Contents/MacOS/`, where the shell's own program is too.
pub fn fire_beside(shell: &Path, os: Os) -> Option<PathBuf> {
    let folder = shell.parent()?;
    Some(folder.join(match os {
        Os::Windows => "fire.exe",
        Os::Linux | Os::MacOs => "fire",
    }))
}

/// How one run of `fire` ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    /// The exit code. `None`: the program could not be started, or a signal ended it.
    pub code: Option<i32>,
    /// Its standard output, as text.
    pub stdout: String,
}

impl Ran {
    /// The first line of standard output, read as a document of type `T`.
    pub fn document<T: for<'de> Deserialize<'de>>(&self) -> Option<T> {
        serde_json::from_str(self.stdout.lines().next()?).ok()
    }

    /// The error document `fire --json` prints when it fails (D-F15-3).
    pub fn error(&self) -> Option<FireError> {
        self.document::<ErrorDocument>()
            .map(|document| document.error)
    }
}

/// Runs `fire`. The program's implementation starts the `fire` beside the shell with these
/// arguments as an array, no console window and the shell's own environment, and waits for it.
pub trait Fire: Send + Sync {
    /// Runs `fire <arguments>` to its end.
    fn run(&self, arguments: &[&str]) -> Ran;
    /// Whether the `fire` beside the shell is there at all.
    fn present(&self) -> bool;
}

/// The error `fire --json` prints (D-F15-3): `{"error": {code, exit_code, message, reason?}}`.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct FireError {
    /// The class of the failure.
    pub code: String,
    /// The exit code, by number.
    pub exit_code: i32,
    /// The command's own sentence.
    pub message: String,
    /// The exact cause, where one was given.
    #[serde(default)]
    pub reason: Option<String>,
}

#[derive(Debug, Deserialize)]
struct ErrorDocument {
    error: FireError,
}

/// What `fire service status --json` prints (`AR-F15-F16-2`, F17's per-user service).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub struct ServiceStatus {
    /// Whether the service is registered with the account's service manager.
    pub registered: bool,
    /// Whether it runs now.
    pub running: bool,
}

/// What `fire open --no-browser --json` prints (`AR-F15-F16-1`). The address holds a launch
/// token: it is handed to the window once and kept nowhere (D-F16-5, W4).
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct Opened {
    /// The page's address, with the launch token in its fragment.
    pub address: String,
    /// The control plane of the server.
    pub base_url: String,
    /// The server the address opens a session on.
    #[serde(default)]
    pub server_id: Option<String>,
    /// For how many seconds the address opens a session.
    pub expires_in_s: u64,
}

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        // The address is never written anywhere, a debug print included (W4).
        f.debug_struct("Opened")
            .field("base_url", &self.base_url)
            .field("server_id", &self.server_id)
            .finish_non_exhaustive()
    }
}

impl Opened {
    /// The port of the server, from `base_url` (`http://127.0.0.1:<port>/fire/v1`).
    pub fn port(&self) -> Option<u16> {
        let rest = self.base_url.strip_prefix("http://127.0.0.1:")?;
        rest.split('/').next()?.parse().ok()
    }
}

/// What the first line of `fire serve --json` prints (D-F12-25), as far as the child of
/// D-F16-19 reads it.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Serving {
    /// Always `true` on a first line that says the server listens.
    pub listening: bool,
    /// The port.
    pub port: u16,
}

/// The exit codes the shell reads (F15's table).
pub mod exit {
    /// The state root does not exist yet.
    pub const STATE_NOT_INITIALISED: i32 = 3;
    /// The state root was written by a newer Fire.
    pub const STATE_UNSUPPORTED: i32 = 5;
    /// The state root cannot be read.
    pub const PERMISSION_DENIED: i32 = 6;
    /// No server of this root answers.
    pub const SERVER_UNREACHABLE: i32 = 40;
    /// Another program holds the port.
    pub const LISTEN_FAILED: i32 = 46;
}

/// The reason `fire service` gives where the account has no service manager (`AR-F15-F16-2`).
pub const SERVICE_MANAGER_UNAVAILABLE: &str = "SERVICE_MANAGER_UNAVAILABLE";

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn fire_is_the_program_beside_the_shell_by_absolute_path() {
        // A path with backslashes is a Windows path only to a Windows build: elsewhere a
        // backslash is a character of a name, and the whole of it is one file name.
        #[cfg(windows)]
        {
            let windows = fire_beside(
                Path::new(r"D:\Apps\Ever Fire\ever-fire-desktop.exe"),
                Os::Windows,
            )
            .unwrap();
            assert_eq!(windows, Path::new(r"D:\Apps\Ever Fire").join("fire.exe"));
        }
        // The name is the system's whatever machine builds the test: `fire.exe` for Windows.
        let named =
            fire_beside(Path::new("/opt/ever-fire/ever-fire-desktop"), Os::Windows).unwrap();
        assert_eq!(named, Path::new("/opt/ever-fire/fire.exe"));
        let linux = fire_beside(Path::new("/opt/ever-fire/ever-fire-desktop"), Os::Linux).unwrap();
        assert_eq!(linux, Path::new("/opt/ever-fire/fire"));
        let mac = fire_beside(
            Path::new("/Applications/Ever Fire.app/Contents/MacOS/ever-fire-desktop"),
            Os::MacOs,
        )
        .unwrap();
        assert_eq!(
            mac,
            Path::new("/Applications/Ever Fire.app/Contents/MacOS/fire")
        );
        assert_eq!(fire_beside(Path::new(""), Os::Linux), None);
    }

    #[test]
    fn what_fire_prints_is_read_as_its_documents() {
        let opened = Ran {
            code: Some(0),
            stdout: r#"{"address":"http://127.0.0.1:3473/#launch=lch_secret","base_url":"http://127.0.0.1:3473/fire/v1","server_id":"srv_01JD3W5N8Q0000000000000001","expires_in_s":60}"#.to_owned(),
        };
        let document: Opened = opened.document().unwrap();
        assert_eq!(document.port(), Some(3473));
        assert!(!format!("{document:?}").contains("lch_secret"));
        let refused = Ran {
            code: Some(40),
            stdout: r#"{"error":{"code":"server_unreachable","exit_code":40,"message":"no Fire server answers","reason":"SERVER_NOT_ANSWERING"}}"#.to_owned(),
        };
        let error = refused.error().unwrap();
        assert_eq!(error.exit_code, exit::SERVER_UNREACHABLE);
        assert_eq!(error.reason.as_deref(), Some("SERVER_NOT_ANSWERING"));
        assert_eq!(refused.document::<Opened>(), None);
    }
}
