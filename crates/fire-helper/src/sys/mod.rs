// SPDX-License-Identifier: Apache-2.0
//! The real system layer, one module per system (spec F04, D-F04-77).
//!
//! Each drives the system's own tools with argument arrays — never a shell, never a command
//! line built from strings — or reads the system's own files. **No test runs any of it on the
//! build machine**: it is compiled and linted for its targets by every pull request's
//! cross-builds, and its runtime proof waits for the test machines of D-F04-96.

use std::path::Path;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use crate::system::SysError;

#[cfg(windows)]
pub(crate) mod engine_account;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "linux")]
pub use linux::Linux as Native;
#[cfg(target_os = "macos")]
pub use macos::Macos as Native;
#[cfg(windows)]
pub use windows::SystemRootAccess;
#[cfg(windows)]
pub use windows::Windows as Native;
#[cfg(all(windows, test))]
pub(crate) use windows::make_junction;
#[cfg(windows)]
pub(crate) use windows::{
    final_path, groups, invoking_account, only_administrators_could_replace, reg, run_elevated,
    secure_folder,
};

/// A program to start, with no input. **The one place of this crate that names the
/// standard library's process type**: every tool and every installer the helper starts, and
/// the helper itself when Fire starts it, is made here (spec F10, D-F10-5, and the exception
/// for `fire-helper` in `fire-engines`' discipline test).
pub(crate) fn command(program: impl AsRef<std::ffi::OsStr>) -> Command {
    command_for(program, SYSTEM_TOOLS_ONLY.load(Ordering::Relaxed))
}

/// Whether a tool this process starts by its name alone is looked for in the system's own
/// folders only: what the helper asks for at its start (spec F04, D-F04-187).
static SYSTEM_TOOLS_ONLY: AtomicBool = AtomicBool::new(false);

/// The folders a tool named alone is looked for in once [`system_tools_only`] was asked: the
/// system's own, which only root may change.
#[cfg(unix)]
pub(crate) const SYSTEM_PATH: &str = "/usr/sbin:/usr/bin:/sbin:/bin";

/// From now on, a tool this process starts by its name alone is looked for in the system's own
/// folders, whatever search path the process was started with, and that search path is what
/// the tool is given (spec F04, D-F04-187). The helper asks for it before anything else: it runs
/// as an administrator, and a search path is the person's to set. On Windows every tool is named
/// by its full path already.
pub fn system_tools_only() {
    SYSTEM_TOOLS_ONLY.store(true, Ordering::Relaxed);
}

/// Resolve the executable before launch so the parent process's search path never
/// participates. An empty program fails to spawn. Absolute installer paths have
/// already passed the helper's verification.
#[cfg(unix)]
fn trusted_program(name: &std::ffi::OsStr) -> std::path::PathBuf {
    let path = std::path::Path::new(name);
    if path.is_absolute() {
        return path.to_path_buf();
    }
    if path.file_name() != Some(name) {
        return std::path::PathBuf::new();
    }
    SYSTEM_PATH
        .split(':')
        .map(|dir| std::path::Path::new(dir).join(name))
        .find(|candidate| candidate.is_file())
        .unwrap_or_default()
}

fn command_for(program: impl AsRef<std::ffi::OsStr>, system_tools_only: bool) -> Command {
    #[cfg(unix)]
    let program = if system_tools_only {
        trusted_program(program.as_ref())
    } else {
        std::path::PathBuf::from(program.as_ref())
    };
    let mut command = Command::new(program);
    command.stdin(Stdio::null());
    #[cfg(unix)]
    if system_tools_only {
        command.env("PATH", SYSTEM_PATH);
    }
    #[cfg(not(unix))]
    let _ = system_tools_only;
    command
}

/// The folder of the newest `winget` for `arch` (`x64`, `arm64`) among `names`, the folders of
/// the programs' `WindowsApps`: `Microsoft.DesktopAppInstaller_<version>_<arch>__8wekyb3d8bbwe`,
/// the suffix being its publisher's (spec F04, D-F04-187).
#[cfg(any(windows, test))]
pub(crate) fn newest_winget(names: impl IntoIterator<Item = String>, arch: &str) -> Option<String> {
    let suffix = format!("_{arch}__8wekyb3d8bbwe");
    names
        .into_iter()
        .filter_map(|name| {
            let version = name
                .strip_prefix("Microsoft.DesktopAppInstaller_")?
                .strip_suffix(suffix.as_str())?;
            let mut numbers = [0_u16; 4];
            let mut parts = version.split('.');
            for number in &mut numbers {
                let part = parts.next()?;
                if !part.bytes().all(|b| b.is_ascii_digit()) {
                    return None;
                }
                *number = part.parse().ok()?;
            }
            if parts.next().is_some() {
                return None;
            }
            Some((numbers, name))
        })
        .max_by(|one, other| one.0.cmp(&other.0))
        .map(|(_, name)| name)
}

/// Runs a tool to its end and answers its output. A tool that cannot be started is
/// [`SysError::NotHere`].
pub(crate) fn output(program: &str, args: &[&str]) -> Result<Output, SysError> {
    command(program)
        .args(args)
        .output()
        .map_err(|error| SysError::NotHere(format!("{program}: {error}")))
}

/// Runs a tool to its end and refuses an exit that is not success.
pub(crate) fn succeed(program: &str, args: &[&str]) -> Result<String, SysError> {
    let done = output(program, args)?;
    if !done.status.success() {
        return Err(SysError::Refused {
            what: program.to_owned(),
            exit: done.status.code(),
        });
    }
    Ok(String::from_utf8_lossy(&done.stdout).into_owned())
}

/// Runs a program and waits for it for at most `timeout`; past it, `end` is called with the
/// process's id to end it and everything it started, and the answer is [`SysError::TimedOut`].
pub(crate) fn within(
    mut command: Command,
    timeout: Duration,
    end: impl Fn(u32),
) -> Result<i32, SysError> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|error| SysError::NotHere(error.to_string()))?;
    let began = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                return status.code().ok_or(SysError::Refused {
                    what: "the program was ended by a signal".to_owned(),
                    exit: None,
                });
            }
            Ok(None) if began.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(200));
            }
            Ok(None) => {
                end(child.id());
                let _ = child.kill();
                let _ = child.wait();
                return Err(SysError::TimedOut);
            }
            Err(error) => return Err(SysError::Io(error.to_string())),
        }
    }
}

/// Reads a file of the system's own as text. A file that is not there is `None`.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn read_text(path: &Path) -> Result<Option<String>, SysError> {
    match std::fs::read_to_string(path) {
        Ok(text) => Ok(Some(text)),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(SysError::Io(format!("{}: {error}", path.display()))),
    }
}

/// Replaces a file whole: written beside itself, flushed, renamed over. An empty text
/// removes the file instead, so Fire leaves no empty file of its own behind.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn write_text(path: &Path, text: &str) -> Result<(), SysError> {
    use std::io::Write;
    let io = |error: std::io::Error| SysError::Io(format!("{}: {error}", path.display()));
    if text.trim().is_empty() {
        return match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(io(error)),
            _ => Ok(()),
        };
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(io)?;
    }
    let temporary = path.with_extension("ever-fire.tmp");
    let mut file = std::fs::File::create(&temporary).map_err(io)?;
    file.write_all(text.as_bytes()).map_err(io)?;
    file.sync_all().map_err(io)?;
    std::fs::rename(&temporary, path).map_err(io)
}

/// A line-oriented file Fire owns: its lines with `key` replaced, added or taken out.
/// `line` is the whole line for the key, or `None` to take it out.
#[cfg_attr(not(target_os = "linux"), allow(dead_code))]
pub(crate) fn with_line(text: &str, matches: impl Fn(&str) -> bool, line: Option<&str>) -> String {
    let mut out: Vec<String> = text
        .lines()
        .filter(|existing| !matches(existing))
        .map(str::to_owned)
        .collect();
    if let Some(line) = line {
        out.push(line.to_owned());
    }
    let mut joined = out.join("\n");
    if !joined.is_empty() {
        joined.push('\n');
    }
    joined
}

#[cfg(test)]
mod tests {
    use super::{command_for, newest_winget};

    fn search_path(command: &std::process::Command) -> Option<std::ffi::OsString> {
        command
            .get_envs()
            .find(|(name, _)| *name == "PATH")
            .and_then(|(_, value)| value.map(std::ffi::OsStr::to_os_string))
    }

    /// Spec F04, D-F04-187 (A-F04-90): once asked, a tool named alone is looked for in the
    /// system's own folders and is given that search path; before, the process's own.
    #[test]
    fn a_tool_named_alone_is_looked_for_in_the_systems_own_folders_once_asked() {
        assert_eq!(search_path(&command_for("id", false)), None);
        #[cfg(unix)]
        {
            let id = command_for("id", true);
            assert!(std::path::Path::new(id.get_program()).is_absolute());
            assert_eq!(command_for("id", false).get_program(), "id");
            for name in ["./id", "../bin/id", "no-fire-tool-has-this-name"] {
                assert!(command_for(name, true).output().is_err(), "{name}");
            }
            assert_eq!(
                search_path(&command_for("id", true)),
                Some(super::SYSTEM_PATH.into())
            );
            let printed = command_for("sh", true)
                .args(["-c", "printf %s \"$PATH\""])
                .output()
                .unwrap();
            assert_eq!(String::from_utf8_lossy(&printed.stdout), super::SYSTEM_PATH);
        }
    }

    /// Spec F04, D-F04-187 (A-F04-90): `winget` is its package's, the newest for this machine.
    #[test]
    fn winget_is_the_newest_of_its_own_package_for_this_machine() {
        let names = [
            "Microsoft.DesktopAppInstaller_1.30.320.0_neutral_split.scale-100_8wekyb3d8bbwe",
            "Microsoft.DesktopAppInstaller_1.30.320.0_x64__8wekyb3d8bbwe",
            "Microsoft.DesktopAppInstaller_1.9.2.0_x64__8wekyb3d8bbwe",
            "Microsoft.DesktopAppInstaller_2026.1205.334.0_neutral_~_8wekyb3d8bbwe",
            "Microsoft.DesktopAppInstaller_1.31.0.0_arm64__8wekyb3d8bbwe",
            "Microsoft.DesktopAppInstaller_9.9.9.9_x64__0000000000000",
            "Microsoft.DesktopAppInstaller_9.x.9.9_x64__8wekyb3d8bbwe",
            "Microsoft.DesktopAppInstaller_9.0.0_x64__8wekyb3d8bbwe",
            "Microsoft.DesktopAppInstaller_9.0.0.0.1_x64__8wekyb3d8bbwe",
            "Microsoft.DesktopAppInstaller_+9.0.0.0_x64__8wekyb3d8bbwe",
            "Microsoft.DesktopAppInstaller_65536.0.0.0_x64__8wekyb3d8bbwe",
            "Other.DesktopAppInstaller_9.9.9.9_x64__8wekyb3d8bbwe",
        ]
        .map(str::to_owned);
        assert_eq!(
            newest_winget(names.clone(), "x64").as_deref(),
            Some("Microsoft.DesktopAppInstaller_1.30.320.0_x64__8wekyb3d8bbwe")
        );
        assert_eq!(
            newest_winget(names.clone(), "arm64").as_deref(),
            Some("Microsoft.DesktopAppInstaller_1.31.0.0_arm64__8wekyb3d8bbwe")
        );
        assert_eq!(newest_winget(names, "x86"), None);
    }
}
