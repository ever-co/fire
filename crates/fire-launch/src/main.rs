// SPDX-License-Identifier: Apache-2.0
//! `fire-launch.exe` — what the per-user service starts on Windows (spec F17, D-F17-34), and,
//! with `--service-control` first, the Windows service of system scope (D-F17-69).
//!
//! A scheduled task that starts a console program opens a console window at every sign-in. This
//! program is of the windowed kind and does one thing: it starts the `fire.exe` beside it, by
//! absolute path, with its own arguments and no window, waits for it, and exits with its code,
//! so the task's restart rule still sees the server's exit. It takes no other program and reads
//! nothing from its environment to choose one. What it started ends with it: ending the task
//! ends the launcher alone, so the launcher lives in a job object that ends `fire.exe` and all
//! `fire.exe` started when the launcher ends (D-F17-83). As a service it starts `fire.exe` the
//! same way, and speaks to the service control manager for it — `fire.exe` is a console program
//! and does not — ending it in order on a stop.
//!
//! On other systems there is no use for it; it exits 2 so the workspace builds everywhere.

#![cfg_attr(windows, windows_subsystem = "windows")]

#[cfg(windows)]
mod contain;
#[cfg(windows)]
mod control;
// The order of the service's states is tested on every system; only Windows runs it.
#[cfg_attr(not(windows), allow(dead_code))]
mod states;

/// `CREATE_NO_WINDOW`: the child gets no console window.
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn main() {
    std::process::exit(run());
}

#[cfg(windows)]
fn run() -> i32 {
    let arguments: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    if let Some(rest) = states::service_arguments(&arguments) {
        return control::run(rest);
    }
    // What this program starts ends with it, however it is ended (D-F17-83). Refused by the
    // system, the server is started all the same.
    let _ = contain::end_with_this_process();
    match fire_command(&arguments).and_then(|mut command| command.status()) {
        // A code the process did not set (it was ended) is a failure the task restarts.
        Ok(status) => status.code().unwrap_or(1),
        Err(_) => 2,
    }
}

/// The `fire.exe` beside this program, by absolute path, with `arguments`, no window and
/// nothing on its input. The one place this crate names a program to start.
#[cfg(windows)]
fn fire_command(arguments: &[std::ffi::OsString]) -> std::io::Result<std::process::Command> {
    use std::os::windows::process::CommandExt as _;

    let fire = std::env::current_exe()?
        .parent()
        .map(|dir| dir.join("fire.exe"))
        .ok_or_else(|| std::io::Error::other("the launcher's own folder cannot be read"))?;
    let mut command = std::process::Command::new(fire);
    command
        .args(arguments)
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(std::process::Stdio::null());
    Ok(command)
}

#[cfg(not(windows))]
const fn run() -> i32 {
    2
}
