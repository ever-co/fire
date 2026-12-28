// SPDX-License-Identifier: Apache-2.0
//! The machine's stand-in for system scope (spec F17, D-F17-73).
//!
//! Registering a system service, making an account, giving a folder an access list: none of it
//! may happen on the machine that builds Fire, nor in its tests. A debug build pointed at a
//! folder of the test's (`FIRE_TEST_MACHINE`, read by the command line) sends every such act
//! here instead: each is a line of `acts.jsonl`, and the service is kept as files — the unit,
//! property list or `sc.exe` calls this system's real manager would have written, rendered by
//! the same function, and the program it would have started. Starting the service starts that
//! program as a detached process of the test, in the test's folders; stopping it asks the
//! program's own `fire stop`. Nothing here touches anything outside the folder and the state
//! root the test named.

use std::ffi::OsString;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use fire_types::{InstallScope, ServiceKind, ServiceRegistration};
use serde::{Deserialize, Serialize};

use super::{
    CommandRunner, ServiceManager, ServiceProgram, SystemRunner, kind_here, launchd, name_of,
    systemd, winsvc,
};
use crate::error::{Reason, Result, UpdateError};

/// The file every act is appended to.
pub const ACTS: &str = "acts.jsonl";
/// The folder the registered service is kept in.
const SERVICE_DIR: &str = "service";
/// The program and arguments the registered service starts.
const PROGRAM: &str = "program.json";

/// The machine's stand-in, kept in a folder.
#[derive(Debug, Clone)]
pub struct MachineStandin {
    folder: PathBuf,
}

impl MachineStandin {
    /// The stand-in kept in `folder`.
    pub fn new(folder: impl Into<PathBuf>) -> Self {
        Self {
            folder: folder.into(),
        }
    }

    /// Its folder.
    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// Appends one act. A stand-in that cannot record is a broken test, said on standard
    /// error; the act itself is not refused for it.
    pub fn record(&self, act: &serde_json::Value) {
        let written = std::fs::create_dir_all(&self.folder).and_then(|()| {
            let mut file = std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.folder.join(ACTS))?;
            writeln!(file, "{act}")
        });
        if let Err(error) = written {
            let _ = writeln!(
                std::io::stderr().lock(),
                "fire: the machine's stand-in could not record an act: {error}"
            );
        }
    }

    /// Every act recorded so far, in order.
    pub fn acts(&self) -> Vec<serde_json::Value> {
        std::fs::read_to_string(self.folder.join(ACTS))
            .unwrap_or_default()
            .lines()
            .filter_map(|line| serde_json::from_str(line).ok())
            .collect()
    }

    /// The system service of this system, kept here.
    pub fn service_manager(&self) -> StandinService {
        StandinService {
            standin: self.clone(),
            runner: SystemRunner,
        }
    }
}

/// The access list a system root is given on Windows (spec F01, D-F01-40), recorded and never
/// set: the stand-in's folder roots keep the access the test's folders have.
impl fire_state::AccessGuard for MachineStandin {
    fn make(&self, root: &Path) -> fire_state::Result<()> {
        self.record(&serde_json::json!({ "act": "make_root_access", "root": root }));
        Ok(())
    }

    fn check(&self, root: &Path) -> fire_state::Result<()> {
        self.record(&serde_json::json!({ "act": "check_root_access", "root": root }));
        Ok(())
    }
}

/// What a registration keeps: the program and its arguments.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Registered {
    program: PathBuf,
    args: Vec<String>,
}

/// The system service of this system, kept in the stand-in's folder.
#[derive(Debug, Clone)]
pub struct StandinService {
    standin: MachineStandin,
    runner: SystemRunner,
}

impl StandinService {
    fn dir(&self) -> PathBuf {
        self.standin.folder.join(SERVICE_DIR)
    }

    fn registered(&self) -> Option<Registered> {
        let bytes = std::fs::read(self.dir().join(PROGRAM)).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// The file the real manager of this system writes, and its text.
    fn rendered(program: &ServiceProgram) -> (&'static str, String) {
        match kind_here(InstallScope::System) {
            ServiceKind::WindowsService => ("sc.txt", winsvc::render(program)),
            ServiceKind::LaunchdDaemon => ("co.ever.fire.plist", launchd::render_daemon(program)),
            _ => ("ever-fire.service", systemd::render_system(program)),
        }
    }
}

/// The process the stand-in started, by its id.
const PID: &str = "pid";

/// How long a stop waits for the process to be gone.
const STOP_WAIT: std::time::Duration = std::time::Duration::from_secs(30);

/// Ends the process `pid` the stand-in started, through the system's own tool by its fixed
/// place, and waits until it is gone: `taskkill /F` on Windows, `kill -TERM` elsewhere.
fn end(runner: SystemRunner, pid: u32) -> Result<()> {
    let id = pid.to_string();
    let deadline = std::time::Instant::now() + STOP_WAIT;
    let mut asked = false;
    while alive(runner, &id) {
        if std::time::Instant::now() >= deadline {
            return Err(UpdateError::refused(
                Reason::ServiceStopTimeout,
                format!("process {pid}, which the machine's stand-in started, still runs"),
            ));
        }
        if !asked {
            asked = true;
            let (tool, args) = if cfg!(windows) {
                (system_tool("taskkill.exe"), vec!["/PID", id.as_str(), "/F"])
            } else {
                (PathBuf::from("/bin/kill"), vec!["-TERM", id.as_str()])
            };
            let args: Vec<OsString> = args.iter().map(OsString::from).collect();
            let _ = runner.run(&tool, &args);
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    Ok(())
}

/// Whether the process `id` still runs: `tasklist` names it on Windows, `kill -0` finds it
/// elsewhere.
fn alive(runner: SystemRunner, id: &str) -> bool {
    if cfg!(windows) {
        let filter = format!("PID eq {id}");
        let args: Vec<OsString> = ["/FI", filter.as_str(), "/NH", "/FO", "CSV"]
            .iter()
            .map(OsString::from)
            .collect();
        runner
            .run(&system_tool("tasklist.exe"), &args)
            .is_ok_and(|ran| ran.stdout.contains(&format!("\"{id}\"")))
    } else {
        let args: Vec<OsString> = ["-0", id].iter().map(OsString::from).collect();
        runner
            .run(Path::new("/bin/kill"), &args)
            .is_ok_and(|ran| ran.ok())
    }
}

/// A tool of Windows' own, `%SystemRoot%\System32\<name>`.
fn system_tool(name: &str) -> PathBuf {
    std::env::var_os("SystemRoot")
        .filter(|value| !value.is_empty())
        .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from)
        .join("System32")
        .join(name)
}

/// What the service would start, as this process can start it: on Windows the registered
/// program is `fire-launch.exe --service-control`, which only the service control manager may
/// start; the stand-in starts the `fire.exe` beside it with the rest of the arguments.
pub fn started_as(program: &Path, args: &[String]) -> (PathBuf, Vec<String>) {
    let is_launcher = program
        .file_stem()
        .is_some_and(|stem| stem.to_string_lossy().eq_ignore_ascii_case("fire-launch"));
    if is_launcher {
        let fire = program.with_file_name(if cfg!(windows) { "fire.exe" } else { "fire" });
        let rest = args
            .iter()
            .skip_while(|arg| arg.as_str() == "--service-control")
            .cloned()
            .collect();
        return (fire, rest);
    }
    (program.to_path_buf(), args.to_vec())
}

/// `fire stop` for the root the registered arguments name, at system scope.
pub fn stop_arguments(args: &[String]) -> Vec<String> {
    let mut stop = vec!["stop".to_owned(), "--scope".to_owned(), "system".to_owned()];
    if let Some(at) = args.iter().position(|arg| arg == "--state-dir")
        && let Some(dir) = args.get(at + 1)
    {
        stop.push("--state-dir".to_owned());
        stop.push(dir.clone());
    }
    stop
}

impl ServiceManager for StandinService {
    fn kind(&self) -> ServiceKind {
        kind_here(InstallScope::System)
    }

    fn name(&self) -> &'static str {
        name_of(self.kind())
    }

    fn available(&self) -> Result<()> {
        Ok(())
    }

    fn register(&self, program: &ServiceProgram) -> Result<()> {
        let dir = self.dir();
        let (file, text) = Self::rendered(program);
        let registered = Registered {
            program: program.program.clone(),
            args: program.args.clone(),
        };
        let written = serde_json::to_vec(&registered)
            .map_err(std::io::Error::other)
            .and_then(|bytes| {
                self.runner.write(&dir.join(file), text.as_bytes())?;
                self.runner.write(&dir.join(PROGRAM), &bytes)
            });
        written.map_err(|error| {
            UpdateError::refused(
                Reason::ServiceRegisterFailed,
                format!("the machine's stand-in could not keep the service: {error}"),
            )
        })?;
        self.standin.record(&serde_json::json!({
            "act": "register",
            "kind": self.kind().as_str(),
            "name": self.name(),
            "file": file,
            "program": program.program,
            "args": program.args,
        }));
        Ok(())
    }

    fn unregister(&self) -> Result<()> {
        if self.registered().is_none() {
            return Ok(());
        }
        let dir = self.dir();
        let (file, _) = Self::rendered(&ServiceProgram {
            program: PathBuf::new(),
            args: Vec::new(),
        });
        for name in [file, PROGRAM] {
            self.runner.remove(&dir.join(name)).map_err(|error| {
                UpdateError::refused(
                    Reason::ServiceRegisterFailed,
                    format!("the machine's stand-in could not remove the service: {error}"),
                )
            })?;
        }
        self.standin
            .record(&serde_json::json!({ "act": "unregister", "name": self.name() }));
        Ok(())
    }

    fn start(&self) -> Result<()> {
        let Some(registered) = self.registered() else {
            return Err(UpdateError::refused(
                Reason::ServiceNotRegistered,
                "the service is not registered; `fire service install --scope system` registers it",
            ));
        };
        let (program, args) = started_as(&registered.program, &registered.args);
        let os_args: Vec<OsString> = args.iter().map(Into::into).collect();
        let pid = self
            .runner
            .spawn_detached_id(&program, &os_args)
            .map_err(|error| {
                UpdateError::refused(
                    Reason::ServiceStartFailed,
                    format!(
                        "the machine's stand-in could not start {}: {error}",
                        program.display()
                    ),
                )
            })?;
        // Kept, as a service manager keeps the process it started, so a stop can end it.
        let _ = self
            .runner
            .write(&self.dir().join(PID), pid.to_string().as_bytes());
        self.standin
            .record(&serde_json::json!({ "act": "start", "name": self.name() }));
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        let Some(registered) = self.registered() else {
            return Ok(());
        };
        let (program, args) = started_as(&registered.program, &registered.args);
        let stop: Vec<OsString> = stop_arguments(&args).iter().map(Into::into).collect();
        // First as a person would: `fire stop` asks the server that holds the root to end, and
        // one that holds none or does not run is no failure (40).
        let ran = self.runner.run(&program, &stop).map_err(|error| {
            UpdateError::refused(
                Reason::ServiceStopTimeout,
                format!("the machine's stand-in could not run fire stop: {error}"),
            )
        })?;
        if !matches!(ran.code, Some(0 | 40)) {
            return Err(UpdateError::refused(
                Reason::ServiceStopTimeout,
                format!(
                    "fire stop exited {:?}: {}",
                    ran.code,
                    ran.stderr.lines().next().unwrap_or("")
                ),
            ));
        }
        // Then as a service manager does: the process it started is ended, by its id, and
        // waited for.
        if let Some(pid) = std::fs::read_to_string(self.dir().join(PID))
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok())
        {
            end(self.runner, pid)?;
            let _ = self.runner.remove(&self.dir().join(PID));
        }
        self.standin
            .record(&serde_json::json!({ "act": "stop", "name": self.name() }));
        Ok(())
    }

    fn start_watchdog(&self, program: &ServiceProgram, sequence: u64) -> Result<()> {
        let args: Vec<OsString> = program.args.iter().map(Into::into).collect();
        self.runner
            .spawn_detached(&program.program, &args)
            .map_err(|error| {
                UpdateError::refused(
                    Reason::ServiceStartFailed,
                    format!("the watchdog could not be started: {error}"),
                )
            })?;
        self.standin.record(
            &serde_json::json!({ "act": "watchdog", "name": self.name(), "sequence": sequence }),
        );
        Ok(())
    }

    fn status(&self) -> Result<ServiceRegistration> {
        let pid = std::fs::read_to_string(self.dir().join(PID))
            .ok()
            .and_then(|text| text.trim().parse::<u32>().ok())
            .filter(|pid| alive(self.runner, &pid.to_string()));
        Ok(ServiceRegistration {
            registered: self.registered().is_some(),
            kind: Some(self.kind()),
            name: Some(self.name().to_owned()),
            running: pid.is_some(),
            pid,
            ..ServiceRegistration::default()
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_registration_keeps_what_the_real_manager_would_write_and_records_the_act() {
        let folder = tempfile::tempdir().unwrap();
        let standin = MachineStandin::new(folder.path());
        let manager = standin.service_manager();
        assert_eq!(manager.kind(), kind_here(InstallScope::System));
        assert!(manager.kind().system());
        assert!(!manager.status().unwrap().registered);
        let program = ServiceProgram::serve_system(
            PathBuf::from("/usr/local/bin/fire"),
            false,
            Some(Path::new("/srv/fire")),
        );
        manager.register(&program).unwrap();
        assert!(manager.status().unwrap().registered);
        let (file, text) = StandinService::rendered(&program);
        assert_eq!(
            std::fs::read_to_string(folder.path().join("service").join(file)).unwrap(),
            text
        );
        manager.unregister().unwrap();
        manager.unregister().unwrap();
        let acts: Vec<String> = standin
            .acts()
            .iter()
            .map(|act| act["act"].as_str().unwrap_or("").to_owned())
            .collect();
        assert_eq!(acts, ["register", "unregister"]);
        assert_eq!(
            manager.start().unwrap_err().reason(),
            Some(Reason::ServiceNotRegistered)
        );
    }

    #[test]
    fn the_launcher_is_started_as_the_fire_beside_it_and_stopped_by_fire_stop() {
        let (program, args) = started_as(
            Path::new("/opt/fire/fire-launch.exe"),
            &[
                "--service-control",
                "serve",
                "--service",
                "--scope",
                "system",
                "--state-dir",
                "/srv/fire",
            ]
            .map(str::to_owned),
        );
        assert_eq!(
            program.file_stem().unwrap().to_string_lossy(),
            "fire",
            "{program:?}"
        );
        assert_eq!(
            args,
            [
                "serve",
                "--service",
                "--scope",
                "system",
                "--state-dir",
                "/srv/fire"
            ]
        );
        assert_eq!(
            stop_arguments(&args),
            ["stop", "--scope", "system", "--state-dir", "/srv/fire"]
        );
        let (same, kept) = started_as(Path::new("/usr/bin/fire"), &["serve".to_owned()]);
        assert_eq!(same, Path::new("/usr/bin/fire"));
        assert_eq!(kept, ["serve"]);
    }
}
