// SPDX-License-Identifier: Apache-2.0
//! The shell's log (spec F16, D-F16-18): what it did, in fixed words.
//!
//! A line holds a moment, the shell's state word, the `fire` sub-command it ran by its fixed
//! words (`service start`, `open`) with its exit code, or a navigation refused by its scheme.
//! Never an address, a token, a path but the shell's own, or a word of a document: every line is
//! made here, from values that cannot hold one. The program writes the lines to a file of at most
//! one mebibyte, kept with one older file (the shell's per-user folder; standard error in
//! development mode).

use std::sync::Mutex;

use crate::state::ShellState;

/// The `fire` sub-commands the shell runs, by their fixed words.
const COMMANDS: [&str; 10] = [
    "--version",
    "service status",
    "service install",
    "service start",
    "service stop",
    "state init",
    "open",
    "serve",
    "stop",
    "open-in-browser",
];

/// The log's lines, in memory, until the program writes them.
#[derive(Debug, Default)]
pub struct Log {
    lines: Mutex<Vec<String>>,
}

/// The most a log file holds before it is moved aside (D-F16-18).
pub const FILE_BYTES: u64 = 1024 * 1024;

impl Log {
    fn push(&self, line: String) {
        if let Ok(mut lines) = self.lines.lock() {
            lines.push(line);
        }
    }

    /// The shell entered a state.
    pub fn state(&self, state: &ShellState) {
        self.push(format!("state {}", state.word()));
    }

    /// The shell ran a `fire` sub-command, named by its fixed words, and it ended with `code`.
    /// A sub-command that is not one of the shell's is logged as `other`.
    pub fn ran(&self, command: &str, code: Option<i32>) {
        let command = COMMANDS
            .iter()
            .find(|known| **known == command)
            .copied()
            .unwrap_or("other");
        let code = code.map_or_else(|| "none".to_owned(), |code| code.to_string());
        self.push(format!("ran {command} exit {code}"));
    }

    /// A navigation was refused; only its scheme is kept.
    pub fn refused(&self, scheme: &str) {
        let scheme: String = scheme
            .split(':')
            .next()
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || "+-.".contains(*c))
            .take(32)
            .collect();
        self.push(format!("refused navigation {scheme}"));
    }

    /// Takes the lines written since the last call.
    pub fn take(&self) -> Vec<String> {
        self.lines
            .lock()
            .map(|mut lines| std::mem::take(&mut *lines))
            .unwrap_or_default()
    }

    /// Every line not yet taken.
    pub fn lines(&self) -> Vec<String> {
        self.lines
            .lock()
            .map(|lines| lines.clone())
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn no_log_line_holds_a_path_but_the_shell_s_own() {
        let log = Log::default();
        log.ran("open --state-dir C:/Users/someone/fire", Some(0));
        log.ran("service start", Some(3));
        log.refused("file:///C:/Users/someone");
        log.state(&ShellState::ServiceStopped);
        let lines = log.take();
        assert_eq!(
            lines,
            [
                "ran other exit 0",
                "ran service start exit 3",
                "refused navigation file",
                "state SERVICE_STOPPED"
            ]
        );
        for line in &lines {
            assert!(
                !line.contains('/') && !line.contains('\\') && !line.contains("someone"),
                "{line}"
            );
        }
        assert_eq!(log.take().len(), 0);
    }
}
