// SPDX-License-Identifier: Apache-2.0
//! The one place `fire-update` starts a program of Fire's own (spec F17, D-F17-39 and
//! D-F17-41): the staged `fire` for its preflight, by absolute path, with fixed arguments,
//! ended at its deadline. Never a program found through `PATH`, never an artifact's.

use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::preflight::Outcome;

/// Runs `program` with `args`, reads what it prints, and ends it when it outlives `deadline`.
pub fn run_with_deadline(program: &Path, args: &[String], deadline: Duration) -> Outcome {
    let mut child = match Command::new(program)
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => child,
        Err(error) => return Outcome::NotStarted(error.to_string()),
    };
    let mut stdout = child.stdout.take();
    let reader = std::thread::spawn(move || {
        let mut text = String::new();
        if let Some(out) = stdout.as_mut() {
            let _ = out.read_to_string(&mut text);
        }
        text
    });
    let end = Instant::now() + deadline;
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let stdout = reader.join().unwrap_or_default();
                return Outcome::Exited {
                    code: status.code(),
                    stdout,
                };
            }
            Ok(None) if Instant::now() < end => std::thread::sleep(Duration::from_millis(50)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = reader.join();
                return Outcome::TimedOut;
            }
        }
    }
}
