// SPDX-License-Identifier: Apache-2.0
//! Running the `fire` beside the shell (spec F16, D-F16-3, W7): an absolute path, an argument
//! array, no shell, no console window on Windows, the shell's own environment unchanged.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child as Process, ChildStdout, Command, Stdio};

use shell_core::child::{Child, Spawn};
use shell_core::fire::{Fire, Ran};

/// The `fire` the shell runs: the one beside it, or — in development mode only — the one named.
#[derive(Debug, Clone)]
pub(crate) struct Runner {
    pub(crate) program: PathBuf,
}

/// Windows' process-creation flag that gives a console program no console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

impl Runner {
    fn command(&self, arguments: &[&str]) -> Command {
        let mut command = Command::new(&self.program);
        command
            .args(arguments)
            .stdin(Stdio::null())
            .stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt as _;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        command
    }
}

impl Fire for Runner {
    fn run(&self, arguments: &[&str]) -> Ran {
        match self.command(arguments).stdout(Stdio::piped()).output() {
            Ok(output) => Ran {
                code: output.status.code(),
                stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            },
            Err(_) => Ran {
                code: None,
                stdout: String::new(),
            },
        }
    }

    fn present(&self) -> bool {
        self.program.is_file()
    }
}

/// A `fire serve` the shell started (D-F16-19).
pub(crate) struct Started {
    process: Process,
    out: Option<BufReader<ChildStdout>>,
}

impl Child for Started {
    fn first_line(&mut self) -> Option<String> {
        let mut line = String::new();
        let read = self.out.as_mut()?.read_line(&mut line).ok()?;
        (read > 0).then_some(line)
    }

    fn ended(&mut self) -> Option<Option<i32>> {
        self.process
            .try_wait()
            .ok()
            .flatten()
            .map(|status| status.code())
    }

    fn wait(&mut self) -> Option<i32> {
        // Its output is not read after the first line; dropping the pipe lets it write freely.
        self.out = None;
        self.process.wait().ok().and_then(|status| status.code())
    }

    fn kill(&mut self) {
        let _ = self.process.kill();
    }
}

impl Spawn for Runner {
    fn spawn(&self, arguments: &[&str]) -> Option<Box<dyn Child>> {
        let mut process = self
            .command(arguments)
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let out = process.stdout.take().map(BufReader::new);
        Some(Box::new(Started { process, out }))
    }
}
