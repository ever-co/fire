// SPDX-License-Identifier: Apache-2.0
//! The per-user service: one per system, registered without an administrator (spec F17,
//! D-F17-34 and D-F17-35).
//!
//! Every call to the system goes through [`ServiceManager`]. The three managers call the
//! system's own tool by absolute path with fixed arguments, through a [`CommandRunner`]; the
//! files those tools read — the unit, the property list, the task document — are rendered by pure
//! functions and compared with fixture files. Tests use [`RecordingServiceManager`] or a
//! scripted runner; nothing here registers anything on the machine that builds it.

pub mod launchd;
pub mod log;
pub mod schtasks;
pub mod standin;
pub mod systemd;
pub mod winsvc;

use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use fire_types::{InstallScope, ServiceKind, ServiceRegistration};

use crate::error::{Reason, Result, UpdateError};

/// The service's name per manager (D-F17-34).
pub const SYSTEMD_UNIT: &str = "ever-fire.service";
/// The launchd agent's label.
pub const LAUNCHD_LABEL: &str = "co.ever.fire";
/// The scheduled task's path.
pub const TASK_NAME: &str = "\\Ever\\Fire";

/// What the service runs: a program by absolute path and its arguments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ServiceProgram {
    /// The program: `fire`, `fire-launch.exe` on Windows, the `AppImage` file for an
    /// `AppImage`.
    pub program: PathBuf,
    /// Its arguments: `serve --service`, after `fire` for an `AppImage`, then `--state-dir`
    /// when the root is not the default one.
    pub args: Vec<String>,
}

impl ServiceProgram {
    /// `<program> [fire] serve --service [--state-dir <root>]`.
    pub fn serve(program: PathBuf, through_appimage: bool, state_dir: Option<&Path>) -> Self {
        let mut args = Vec::new();
        if through_appimage {
            args.push("fire".to_owned());
        }
        args.push("serve".to_owned());
        args.push("--service".to_owned());
        if let Some(dir) = state_dir {
            args.push("--state-dir".to_owned());
            args.push(dir.to_string_lossy().into_owned());
        }
        Self { program, args }
    }

    /// The system service's program (D-F17-68): `<program> [--service-control] serve --service
    /// --scope system [--state-dir <root>]`. `service_control` on Windows, where the program is
    /// `fire-launch.exe` speaking to the service control manager (D-F17-69).
    pub fn serve_system(program: PathBuf, service_control: bool, state_dir: Option<&Path>) -> Self {
        let mut args = Vec::new();
        if service_control {
            args.push("--service-control".to_owned());
        }
        args.extend(["serve", "--service", "--scope", "system"].map(str::to_owned));
        if let Some(dir) = state_dir {
            args.push("--state-dir".to_owned());
            args.push(dir.to_string_lossy().into_owned());
        }
        Self { program, args }
    }
}

/// A per-user service manager.
pub trait ServiceManager: Send + Sync {
    /// Which manager.
    fn kind(&self) -> ServiceKind;

    /// The service's name there.
    fn name(&self) -> &'static str;

    /// Whether the account has this manager to register with. Every sub-command asks first and
    /// refuses with `SERVICE_MANAGER_UNAVAILABLE` before it changes anything (`AR-F15-F16-2`).
    fn available(&self) -> Result<()>;

    /// Registers the service to start at sign-in. Safe to repeat: a registration is replaced.
    fn register(&self, program: &ServiceProgram) -> Result<()>;

    /// Removes the registration. Not registered is not an error.
    fn unregister(&self) -> Result<()>;

    /// Starts the service.
    fn start(&self) -> Result<()>;

    /// Stops the service.
    fn stop(&self) -> Result<()>;

    /// What the manager says of the service.
    fn status(&self) -> Result<ServiceRegistration>;

    /// The service manager's own count of the times it started the service's program again after it ended,
    /// where it keeps one (D-F17-80): systemd's `NRestarts`, launchd's `runs`. `None` where it keeps none —
    /// the Windows service control manager and the task scheduler expose none — and the watchdog then counts the
    /// exits it sees itself, with the probation's deadline behind them.
    fn restarts(&self) -> Option<u64> {
        None
    }

    /// Starts the watchdog of a probation outside the service, so the manager does not end it
    /// with the service (D-F17-41).
    fn start_watchdog(&self, program: &ServiceProgram, sequence: u64) -> Result<()>;

    /// Removes what starting the watchdog left: on Windows its one-time task.
    fn end_watchdog(&self, _sequence: u64) -> Result<()> {
        Ok(())
    }
}

/// One call a [`RecordingServiceManager`] received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ServiceCall {
    /// `register`, with what it was asked to run.
    Register(ServiceProgram),
    /// `unregister`.
    Unregister,
    /// `start`.
    Start,
    /// `stop`.
    Stop,
    /// `start_watchdog`, with what it was asked to run.
    Watchdog(ServiceProgram, u64),
}

#[derive(Debug, Default)]
struct Recorded {
    calls: Vec<ServiceCall>,
    registered: Option<ServiceProgram>,
    running: bool,
    pid: Option<u32>,
    starts: u32,
    /// The counts of restarts the manager answers in turn, the last one for ever; none kept when empty.
    restarts: Vec<u64>,
}

/// A service manager that changes nothing on the system: it records each call and keeps the
/// state a real one would. Its failures are scripted.
#[derive(Clone, Default)]
pub struct RecordingServiceManager {
    state: Arc<Mutex<Recorded>>,
    unavailable: bool,
    fail_start: bool,
    system: bool,
    on_start: Option<Arc<dyn Fn() + Send + Sync>>,
}

impl std::fmt::Debug for RecordingServiceManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RecordingServiceManager")
            .field("state", &self.state)
            .field("unavailable", &self.unavailable)
            .field("fail_start", &self.fail_start)
            .finish_non_exhaustive()
    }
}

impl RecordingServiceManager {
    /// A manager that is there and works.
    pub fn new() -> Self {
        Self::default()
    }

    /// A manager this account does not have.
    #[must_use]
    pub fn unavailable() -> Self {
        Self {
            unavailable: true,
            ..Self::default()
        }
    }

    /// The system service of this system's kind (D-F17-67), not the per-user one.
    #[must_use]
    pub fn system(mut self) -> Self {
        self.system = true;
        self
    }

    /// Every `start` fails.
    #[must_use]
    pub fn failing_start(mut self) -> Self {
        self.fail_start = true;
        self
    }

    /// Runs `hook` at every `start`, as the service manager starting the program would: a test
    /// starts its stand-in server there.
    #[must_use]
    pub fn on_start(mut self, hook: impl Fn() + Send + Sync + 'static) -> Self {
        self.on_start = Some(Arc::new(hook));
        self
    }

    /// Keeps a count of restarts, as systemd and launchd do (D-F17-80): each question is answered with the next
    /// of `counts`, and the last for ever after.
    #[must_use]
    pub fn counting_restarts(self, counts: &[u64]) -> Self {
        self.lock().restarts = counts.to_vec();
        self
    }

    /// Every call so far.
    pub fn calls(&self) -> Vec<ServiceCall> {
        self.lock().calls.clone()
    }

    /// What is registered.
    pub fn registered(&self) -> Option<ServiceProgram> {
        self.lock().registered.clone()
    }

    /// How many times it was started.
    pub fn starts(&self) -> u32 {
        self.lock().starts
    }

    /// Says the service runs as `pid`, as a test's stand-in server does.
    pub fn set_running(&self, pid: Option<u32>) {
        let mut state = self.lock();
        state.running = pid.is_some();
        state.pid = pid;
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Recorded> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn check(&self) -> Result<()> {
        if self.unavailable {
            return Err(unavailable("the recording manager was made unavailable"));
        }
        Ok(())
    }
}

impl ServiceManager for RecordingServiceManager {
    fn kind(&self) -> ServiceKind {
        kind_here(if self.system {
            InstallScope::System
        } else {
            InstallScope::User
        })
    }

    fn name(&self) -> &'static str {
        name_of(self.kind())
    }

    fn available(&self) -> Result<()> {
        self.check()
    }

    fn register(&self, program: &ServiceProgram) -> Result<()> {
        self.check()?;
        let mut state = self.lock();
        state.calls.push(ServiceCall::Register(program.clone()));
        state.registered = Some(program.clone());
        Ok(())
    }

    fn unregister(&self) -> Result<()> {
        self.check()?;
        let mut state = self.lock();
        state.calls.push(ServiceCall::Unregister);
        state.registered = None;
        state.running = false;
        state.pid = None;
        Ok(())
    }

    fn start(&self) -> Result<()> {
        self.check()?;
        {
            let mut state = self.lock();
            state.calls.push(ServiceCall::Start);
            if state.registered.is_none() {
                return Err(UpdateError::refused(
                    Reason::ServiceNotRegistered,
                    "the service is not registered",
                ));
            }
            if self.fail_start {
                return Err(UpdateError::refused(
                    Reason::ServiceStartFailed,
                    "the recording manager was told to fail the start",
                ));
            }
            state.starts += 1;
            state.running = true;
        }
        if let Some(hook) = &self.on_start {
            hook();
        }
        Ok(())
    }

    fn stop(&self) -> Result<()> {
        self.check()?;
        let mut state = self.lock();
        state.calls.push(ServiceCall::Stop);
        state.running = false;
        state.pid = None;
        Ok(())
    }

    fn start_watchdog(&self, program: &ServiceProgram, sequence: u64) -> Result<()> {
        self.check()?;
        self.lock()
            .calls
            .push(ServiceCall::Watchdog(program.clone(), sequence));
        Ok(())
    }

    fn restarts(&self) -> Option<u64> {
        let mut state = self.lock();
        match state.restarts.len() {
            0 => None,
            1 => state.restarts.first().copied(),
            _ => Some(state.restarts.remove(0)),
        }
    }

    fn status(&self) -> Result<ServiceRegistration> {
        self.check()?;
        let state = self.lock();
        Ok(ServiceRegistration {
            registered: state.registered.is_some(),
            kind: Some(self.kind()),
            name: Some(self.name().to_owned()),
            running: state.running,
            pid: state.pid,
            ..ServiceRegistration::default()
        })
    }
}

/// The kind of service this system registers at `scope` (D-F17-34, D-F17-68).
pub const fn kind_here(scope: InstallScope) -> ServiceKind {
    match (scope, cfg!(windows), cfg!(target_os = "macos")) {
        (InstallScope::User, true, _) => ServiceKind::ScheduledTask,
        (InstallScope::User, false, true) => ServiceKind::LaunchdAgent,
        (InstallScope::User, false, false) => ServiceKind::SystemdUser,
        (InstallScope::System, true, _) => ServiceKind::WindowsService,
        (InstallScope::System, false, true) => ServiceKind::LaunchdDaemon,
        (InstallScope::System, false, false) => ServiceKind::SystemdSystem,
    }
}

/// A service's name with its manager.
pub const fn name_of(kind: ServiceKind) -> &'static str {
    match kind {
        ServiceKind::ScheduledTask => TASK_NAME,
        ServiceKind::LaunchdAgent | ServiceKind::LaunchdDaemon => LAUNCHD_LABEL,
        ServiceKind::SystemdUser | ServiceKind::SystemdSystem => SYSTEMD_UNIT,
        ServiceKind::WindowsService => winsvc::SERVICE,
    }
}

/// The service manager of this system at `scope`, over its real tools: the per-user one, or
/// the system's (D-F17-68).
pub fn for_scope(root: &Path, scope: InstallScope) -> Box<dyn ServiceManager> {
    match scope {
        InstallScope::User => for_this_system(root),
        InstallScope::System => system_for_this_system(),
    }
}

/// The system's service manager of this system, over its real tools (D-F17-68).
pub fn system_for_this_system() -> Box<dyn ServiceManager> {
    if cfg!(windows) {
        let system_root = std::env::var_os("SystemRoot")
            .filter(|value| !value.is_empty())
            .map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        Box::new(winsvc::WindowsService::new(SystemRunner, &system_root))
    } else if cfg!(target_os = "macos") {
        Box::new(launchd::Launchd::daemon(SystemRunner))
    } else {
        Box::new(systemd::Systemd::system(SystemRunner))
    }
}

/// The per-user service manager of this system, over its real tools. `root` is the state
/// root: the scheduled task's document is written in its `tmp/` for a moment.
pub fn for_this_system(root: &Path) -> Box<dyn ServiceManager> {
    let env = |name: &str| std::env::var_os(name).filter(|value| !value.is_empty());
    if cfg!(windows) {
        let system_root =
            env("SystemRoot").map_or_else(|| PathBuf::from(r"C:\Windows"), PathBuf::from);
        let user = match (env("USERDOMAIN"), env("USERNAME")) {
            (Some(domain), Some(name)) => {
                format!("{}\\{}", domain.to_string_lossy(), name.to_string_lossy())
            }
            (None, Some(name)) => name.to_string_lossy().into_owned(),
            _ => String::new(),
        };
        let task = schtasks::ScheduledTask::new(SystemRunner, &system_root, user, root.join("tmp"));
        // A stop asks the root's server through this program's own `fire stop` (D-F17-83).
        Box::new(match std::env::current_exe() {
            Ok(fire) => task.asking(fire, root),
            Err(_) => task,
        })
    } else {
        let home = env("HOME").map(PathBuf::from).unwrap_or_default();
        if cfg!(target_os = "macos") {
            Box::new(launchd::LaunchdAgent::new(
                SystemRunner,
                launchd::agents_dir(&home),
                owner_of(&home),
            ))
        } else {
            let xdg = env("XDG_CONFIG_HOME").map(PathBuf::from);
            Box::new(systemd::SystemdUser::new(
                SystemRunner,
                systemd::unit_dir(&home, xdg.as_deref()),
            ))
        }
    }
}

/// The user id that owns `path`: the person's own, for their home folder.
#[cfg(unix)]
fn owner_of(path: &Path) -> u32 {
    use std::os::unix::fs::MetadataExt as _;
    std::fs::metadata(path).map_or(0, |meta| meta.uid())
}

#[cfg(not(unix))]
const fn owner_of(_path: &Path) -> u32 {
    0
}

/// `SERVICE_MANAGER_UNAVAILABLE`.
pub(crate) fn unavailable(why: impl Into<String>) -> UpdateError {
    UpdateError::refused(Reason::ServiceManagerUnavailable, why)
}

/// What a system tool answered.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ran {
    /// Its exit code; `None` when it was ended by a signal.
    pub code: Option<i32>,
    /// What it printed.
    pub stdout: String,
    /// What it printed on standard error.
    pub stderr: String,
}

impl Ran {
    /// Whether it exited 0.
    pub fn ok(&self) -> bool {
        self.code == Some(0)
    }
}

/// How a manager runs the system's tool: always by absolute path, with fixed arguments.
pub trait CommandRunner: Send + Sync {
    /// Runs `program` with `args` and waits for it. `Err` when it could not be started.
    fn run(&self, program: &Path, args: &[OsString]) -> std::io::Result<Ran>;

    /// Writes a file the tool reads, replacing it.
    fn write(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()>;

    /// Removes a file; not there is not an error.
    fn remove(&self, path: &Path) -> std::io::Result<()>;

    /// Whether a path exists.
    fn exists(&self, path: &Path) -> bool;

    /// Starts `program` with `args` in a session of its own and does not wait for it.
    fn spawn_detached(&self, program: &Path, args: &[OsString]) -> std::io::Result<()>;
}

/// The runner that runs the system's tools.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemRunner;

impl CommandRunner for SystemRunner {
    fn run(&self, program: &Path, args: &[OsString]) -> std::io::Result<Ran> {
        let output = std::process::Command::new(program)
            .args(args)
            .stdin(std::process::Stdio::null())
            .output()?;
        Ok(Ran {
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        })
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let temporary = path.with_extension("new");
        std::fs::write(&temporary, bytes)?;
        std::fs::rename(&temporary, path)
    }

    fn remove(&self, path: &Path) -> std::io::Result<()> {
        match std::fs::remove_file(path) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn spawn_detached(&self, program: &Path, args: &[OsString]) -> std::io::Result<()> {
        self.spawn_detached_id(program, args).map(drop)
    }
}

impl SystemRunner {
    /// [`CommandRunner::spawn_detached`], answering the process's id: the machine's stand-in
    /// keeps it, as a service manager keeps the process it started (D-F17-73).
    pub fn spawn_detached_id(&self, program: &Path, args: &[OsString]) -> std::io::Result<u32> {
        let mut command = std::process::Command::new(program);
        command
            .args(args)
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null());
        // A process group of its own: the agent abandons it (D-F17-34), and so does whatever
        // stops the service.
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt as _;
            command.process_group(0);
        }
        command.spawn().map(|child| child.id())
    }
}

/// A runner that runs nothing: it answers from a script and records every call. For the
/// managers' own tests, on every system.
#[derive(Debug, Clone, Default)]
pub struct ScriptedRunner {
    answers: Arc<Mutex<Vec<(String, Ran)>>>,
    log: Arc<Mutex<Vec<String>>>,
    files: Arc<Mutex<std::collections::BTreeMap<PathBuf, Vec<u8>>>>,
    tools: Arc<Mutex<std::collections::BTreeSet<PathBuf>>>,
}

impl ScriptedRunner {
    /// A runner that answers every call with exit 0 and no output, unless scripted.
    pub fn new() -> Self {
        Self::default()
    }

    /// A call whose command line contains `contains` answers `ran`.
    #[must_use]
    pub fn answer(self, contains: &str, ran: Ran) -> Self {
        self.answers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((contains.to_owned(), ran));
        self
    }

    /// The system's tool at `path` is there.
    #[must_use]
    pub fn with_tool(self, path: &str) -> Self {
        self.tools
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(PathBuf::from(path));
        self
    }

    /// Every command line run, and every file written or removed, in order.
    pub fn log(&self) -> Vec<String> {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The bytes written at `path`.
    pub fn file(&self, path: &Path) -> Option<Vec<u8>> {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(path)
            .cloned()
    }
}

impl CommandRunner for ScriptedRunner {
    fn run(&self, program: &Path, args: &[OsString]) -> std::io::Result<Ran> {
        let mut line = program.to_string_lossy().into_owned();
        for arg in args {
            line.push(' ');
            line.push_str(&arg.to_string_lossy());
        }
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line.clone());
        let answers = self.answers.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(answers
            .iter()
            .rev()
            .find(|(contains, _)| line.contains(contains.as_str()))
            .map_or_else(
                || Ran {
                    code: Some(0),
                    ..Ran::default()
                },
                |(_, ran)| ran.clone(),
            ))
    }

    fn write(&self, path: &Path, bytes: &[u8]) -> std::io::Result<()> {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(format!("write {}", path.display()));
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(path.to_path_buf(), bytes.to_vec());
        Ok(())
    }

    fn remove(&self, path: &Path) -> std::io::Result<()> {
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(format!("remove {}", path.display()));
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(path);
        Ok(())
    }

    fn exists(&self, path: &Path) -> bool {
        self.files
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(path)
            || self
                .tools
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .contains(path)
    }

    fn spawn_detached(&self, program: &Path, args: &[OsString]) -> std::io::Result<()> {
        let mut line = format!("spawn {}", program.to_string_lossy());
        for arg in args {
            line.push(' ');
            line.push_str(&arg.to_string_lossy());
        }
        self.log
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(line);
        Ok(())
    }
}

/// Runs a tool and turns a failure into `reason`.
pub(crate) fn run_tool(
    runner: &dyn CommandRunner,
    program: &Path,
    args: &[&str],
    reason: Reason,
) -> Result<Ran> {
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    let ran = runner.run(program, &args).map_err(|error| {
        UpdateError::refused(
            Reason::ServiceManagerUnavailable,
            format!("{} cannot be run: {error}", program.display()),
        )
    })?;
    if !ran.ok() {
        let said = ran.stderr.lines().next().unwrap_or("").trim().to_owned();
        return Err(UpdateError::refused(
            reason,
            format!(
                "{} {} exited {}{}",
                program.display(),
                args.first()
                    .map(|a| a.to_string_lossy())
                    .unwrap_or_default(),
                ran.code
                    .map_or_else(|| "on a signal".to_owned(), |c| c.to_string()),
                if said.is_empty() {
                    String::new()
                } else {
                    format!(": {said}")
                }
            ),
        ));
    }
    Ok(ran)
}

/// The first of `candidates` that exists: the system's tool, never one found through `PATH`.
pub(crate) fn tool(runner: &dyn CommandRunner, candidates: &[&str]) -> Option<PathBuf> {
    candidates
        .iter()
        .map(PathBuf::from)
        .find(|path| runner.exists(path))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_recording_manager_keeps_the_state_a_real_one_would() {
        let manager = RecordingServiceManager::new();
        assert!(!manager.status().unwrap().registered);
        assert_eq!(
            manager.start().unwrap_err().reason(),
            Some(Reason::ServiceNotRegistered)
        );
        let program = ServiceProgram::serve(PathBuf::from("/opt/fire"), false, None);
        manager.register(&program).unwrap();
        manager.start().unwrap();
        let status = manager.status().unwrap();
        assert!(status.registered && status.running);
        manager.unregister().unwrap();
        assert!(!manager.status().unwrap().registered);
        assert_eq!(
            manager.calls(),
            [
                ServiceCall::Start,
                ServiceCall::Register(program),
                ServiceCall::Start,
                ServiceCall::Unregister
            ]
        );
        let none = RecordingServiceManager::unavailable();
        assert_eq!(
            none.status().unwrap_err().reason(),
            Some(Reason::ServiceManagerUnavailable)
        );
    }

    #[test]
    fn an_appimage_is_run_with_fire_first_and_a_root_is_named_when_given() {
        let program = ServiceProgram::serve(
            PathBuf::from("/home/you/Apps/Ever-Fire.AppImage"),
            true,
            Some(Path::new("/srv/fire")),
        );
        assert_eq!(
            program.args,
            ["fire", "serve", "--service", "--state-dir", "/srv/fire"]
        );
    }
}
