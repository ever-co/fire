// SPDX-License-Identifier: Apache-2.0
//! The preflight (spec F17, D-F17-39): the staged `fire` run once, with a deadline, before
//! anything is swapped. It must print its version document with the expected version, commit
//! and target, read the state root at its layout, start a listener and answer itself, and exit
//! 0. Anything else is `PREFLIGHT_FAILED`, and nothing in the install's folder changed.

use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::error::{Reason, Result, UpdateError};

/// The preflight's deadline.
pub const DEADLINE: Duration = Duration::from_secs(60);

/// What a program run with a deadline did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// It exited with `code` and printed `stdout`.
    Exited {
        /// Its exit code; `None` when a signal ended it.
        code: Option<i32>,
        /// What it printed.
        stdout: String,
    },
    /// It was still running at the deadline and was ended.
    TimedOut,
    /// It could not be started.
    NotStarted(String),
}

/// How the staged program is run: the system, or a script in a test.
pub trait ProgramRunner {
    /// Runs `program` with `args`, ends it at `deadline`.
    fn run(&self, program: &Path, args: &[String], deadline: Duration) -> Outcome;
}

/// What the preflight expects of the staged program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expect {
    /// The release's version.
    pub version: String,
    /// The release's commit (the first twelve characters are what a program knows).
    pub commit: String,
    /// The target.
    pub target: String,
}

/// The arguments of `fire update preflight`.
pub fn arguments(root: &Path, expect: &Expect) -> Vec<String> {
    vec![
        "update".to_owned(),
        "preflight".to_owned(),
        "--state-dir".to_owned(),
        root.to_string_lossy().into_owned(),
        "--expect".to_owned(),
        expect.version.clone(),
        expect.commit.chars().take(12).collect(),
        expect.target.clone(),
    ]
}

/// Runs the preflight of the program at `program` (D-F17-39).
pub fn preflight(
    runner: &dyn ProgramRunner,
    program: &Path,
    root: &Path,
    expect: &Expect,
) -> Result<()> {
    let refused = |why: String| UpdateError::refused(Reason::PreflightFailed, why);
    match runner.run(program, &arguments(root, expect), DEADLINE) {
        Outcome::NotStarted(why) => {
            Err(refused(format!("the new release cannot start here: {why}")))
        }
        Outcome::TimedOut => Err(refused(format!(
            "the new release did not finish its preflight within {} seconds",
            DEADLINE.as_secs()
        ))),
        Outcome::Exited { code, stdout } => {
            if code != Some(0) {
                return Err(refused(format!(
                    "the new release's preflight exited {}",
                    code.map_or_else(|| "on a signal".to_owned(), |c| c.to_string())
                )));
            }
            let line = stdout
                .lines()
                .rev()
                .find(|line| !line.trim().is_empty())
                .unwrap_or("");
            let document: serde_json::Value = serde_json::from_str(line).map_err(|_| {
                refused("the new release's preflight printed no document".to_owned())
            })?;
            let field = |name: &str| document[name].as_str().unwrap_or("").to_owned();
            let commit: String = expect.commit.chars().take(12).collect();
            if field("version") != expect.version
                || !commit.starts_with(&field("commit"))
                || field("commit").is_empty()
                || field("target") != expect.target
            {
                return Err(refused(format!(
                    "the new release says it is {} ({}, {}), not {} ({commit}, {})",
                    field("version"),
                    field("commit"),
                    field("target"),
                    expect.version,
                    expect.target
                )));
            }
            if document["ready"] != serde_json::Value::Bool(true) {
                return Err(refused(
                    "the new release could not read the state root or answer itself".to_owned(),
                ));
            }
            Ok(())
        }
    }
}

/// The system's runner: the program as a child, its output read, ended at the deadline.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemRunner;

impl ProgramRunner for SystemRunner {
    fn run(&self, program: &Path, args: &[String], deadline: Duration) -> Outcome {
        crate::spawn::run_with_deadline(program, args, deadline)
    }
}

/// The staged program's path for a target: `fire-<target>[.exe]` in the staged folder.
pub fn staged_program(staged: &Path, file: &str) -> PathBuf {
    staged.join(file)
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Answers(Outcome);

    impl ProgramRunner for Answers {
        fn run(&self, _program: &Path, args: &[String], _deadline: Duration) -> Outcome {
            assert_eq!(&args[..2], ["update", "preflight"]);
            self.0.clone()
        }
    }

    fn expect() -> Expect {
        Expect {
            version: "0.7.0-edge.12".to_owned(),
            commit: "0123456789abcdef0123456789abcdef01234567".to_owned(),
            target: "x86_64-unknown-linux-gnu".to_owned(),
        }
    }

    fn ok_line(version: &str) -> String {
        format!(
            r#"{{"version":"{version}","commit":"0123456789ab","target":"x86_64-unknown-linux-gnu","ready":true}}"#
        )
    }

    fn reason(outcome: Outcome) -> Option<Reason> {
        preflight(
            &Answers(outcome),
            Path::new("/s/fire"),
            Path::new("/r"),
            &expect(),
        )
        .err()
        .and_then(|e| e.reason())
    }

    #[test]
    fn the_preflight_passes_only_for_the_expected_program_that_exits_0() {
        assert_eq!(
            reason(Outcome::Exited {
                code: Some(0),
                stdout: ok_line("0.7.0-edge.12")
            }),
            None
        );
        // Exits non-zero, prints another version, does not answer in time, cannot start.
        for outcome in [
            Outcome::Exited {
                code: Some(1),
                stdout: ok_line("0.7.0-edge.12"),
            },
            Outcome::Exited {
                code: Some(0),
                stdout: ok_line("0.7.0-edge.11"),
            },
            Outcome::Exited {
                code: Some(0),
                stdout: "not json".to_owned(),
            },
            Outcome::TimedOut,
            Outcome::NotStarted("Exec format error".to_owned()),
        ] {
            assert_eq!(
                reason(outcome.clone()),
                Some(Reason::PreflightFailed),
                "{outcome:?}"
            );
        }
        let not_ready = ok_line("0.7.0-edge.12").replace("true", "false");
        assert_eq!(
            reason(Outcome::Exited {
                code: Some(0),
                stdout: not_ready
            }),
            Some(Reason::PreflightFailed)
        );
    }
}
