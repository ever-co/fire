// SPDX-License-Identifier: Apache-2.0
//! Running a vendor's command-line tool when its library route failed (spec F02, D-F02-46).
//!
//! A tool is run from its **fixed system location** and never looked up on the search path, so a
//! program of the same name earlier on the path is never what answers. Its standard output only
//! is read; it runs under a budget, and a tool that is late is killed through its own handle and
//! waited for, so the probe never leaves a process behind.

use std::io::Read as _;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What running a tool came to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ran {
    /// The tool is not at its fixed location.
    Absent,
    /// It ran and exited with success; its standard output.
    Output(String),
    /// It ran and failed, or could not be started.
    Failed,
    /// It was still running at the end of its budget and was stopped.
    Late,
}

/// Runs `program` — an absolute path — with `args`, for at most `budget`.
pub fn run(program: &Path, args: &[&str], budget: Duration) -> Ran {
    run_with(program, args, &[], budget)
}

/// [`run`], with `env` added to the tool's own environment: the way to hand it a value that may
/// not stand among its arguments, which every user of the machine can read.
pub fn run_with(program: &Path, args: &[&str], env: &[(&str, &str)], budget: Duration) -> Ran {
    if !program.is_absolute() || !program.is_file() {
        return Ran::Absent;
    }
    let Ok(mut child) = Command::new(program)
        .args(args)
        .envs(env.iter().copied())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
    else {
        return Ran::Failed;
    };
    // The output is read on a helper thread, so a tool that fills its pipe and blocks cannot hold
    // the wait below past its budget.
    let output = child.stdout.take().and_then(|mut stdout| {
        crate::collect::start(move || {
            let mut text = Vec::new();
            let _ = stdout.read_to_end(&mut text);
            text
        })
    });
    let deadline = Instant::now() + budget;
    let text = output.and_then(|pending| pending.by(deadline));
    let finished = text.is_some() && wait_until(&mut child, deadline);
    if !finished {
        let _ = child.kill();
        let _ = child.wait();
        return Ran::Late;
    }
    match (child.wait(), text) {
        (Ok(status), Some(text)) if status.success() => {
            Ran::Output(String::from_utf8_lossy(&text).into_owned())
        }
        _ => Ran::Failed,
    }
}

/// Whether the child exits by `deadline`. Its output has already ended, so this is the moment
/// between the pipe closing and the process being gone.
fn wait_until(child: &mut std::process::Child, deadline: Instant) -> bool {
    loop {
        match child.try_wait() {
            Ok(Some(_)) => return true,
            Ok(None) if Instant::now() < deadline => std::thread::yield_now(),
            _ => return false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_tool_that_is_not_at_its_place_is_absent() {
        assert_eq!(
            run(Path::new("no-such-tool"), &[], Duration::from_secs(1)),
            Ran::Absent
        );
        let missing = std::env::temp_dir().join("fire-probe-no-such-tool.exe");
        assert_eq!(run(&missing, &[], Duration::from_secs(1)), Ran::Absent);
    }

    #[test]
    fn a_tool_still_running_at_its_budget_is_stopped() {
        // A tool that would run for half a minute; the budget's end is the event this waits for.
        let (program, args): (std::path::PathBuf, Vec<&str>) = if cfg!(windows) {
            let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
            (
                Path::new(&root).join("System32").join("PING.EXE"),
                vec!["-n", "30", "127.0.0.1"],
            )
        } else {
            (Path::new("/bin/sleep").to_path_buf(), vec!["30"])
        };
        let started = Instant::now();
        assert_eq!(run(&program, &args, Duration::from_millis(300)), Ran::Late);
        assert!(started.elapsed() < Duration::from_secs(20));
    }

    /// Spec F10, A-F10-58: a value handed beside the arguments reaches the tool, and stands in
    /// none of them.
    #[test]
    fn a_value_handed_in_the_environment_reaches_the_tool() {
        let (program, args): (std::path::PathBuf, Vec<&str>) = if cfg!(windows) {
            let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
            (
                Path::new(&root).join("System32").join("cmd.exe"),
                vec!["/d", "/c", "echo", "%FIRE_PROBE_HANDED%"],
            )
        } else {
            (
                Path::new("/bin/sh").to_path_buf(),
                vec!["-c", "echo \"$FIRE_PROBE_HANDED\""],
            )
        };
        let env = [("FIRE_PROBE_HANDED", "a-value")];
        match run_with(&program, &args, &env, Duration::from_secs(20)) {
            Ran::Output(text) => assert_eq!(text.trim(), "a-value"),
            other => panic!("the system's own shell did not answer: {other:?}"),
        }
    }

    #[test]
    fn a_tool_that_answers_gives_its_output() {
        let (program, args): (std::path::PathBuf, Vec<&str>) = if cfg!(windows) {
            let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
            (
                Path::new(&root).join("System32").join("cmd.exe"),
                vec!["/d", "/c", "echo", "fire"],
            )
        } else {
            (Path::new("/bin/sh").to_path_buf(), vec!["-c", "echo fire"])
        };
        match run(&program, &args, Duration::from_secs(20)) {
            Ran::Output(text) => assert_eq!(text.trim(), "fire"),
            other => panic!("the system's own shell did not answer: {other:?}"),
        }
    }
}
