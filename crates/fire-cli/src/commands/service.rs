// SPDX-License-Identifier: Apache-2.0
//! `fire service` (spec F17, D-F17-34 and D-F17-35; F16's `AR-F15-F16-2`): the per-user service
//! that runs `fire serve --service` at sign-in.

use std::fmt::Write as _;
use std::net::{Ipv4Addr, SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use fire_state::{LockStatus, Os, ProcessEnv, Resolved, StateDir, StateLock};
use fire_types::{Config, InstallScope, InstalledService, ServiceRegistration};
use fire_update::service::log::{self, Serving, Started};
use fire_update::service::{ServiceManager, ServiceProgram};
use fire_update::{Reason, UpdateError};

use crate::cli::GlobalArgs;
use crate::commands::update::refused;
use crate::exit::{CliError, ExitCode};
use crate::output::Report;

/// How long `install` and `start` wait for the server (D-F17-35).
const START_TIMEOUT: Duration = Duration::from_secs(60);
/// How long `stop` waits for the server to end.
const STOP_TIMEOUT: Duration = Duration::from_secs(30);

/// A sub-command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Act {
    /// Register at sign-in and start, unless `no_start`.
    Install {
        /// Register only.
        no_start: bool,
    },
    /// Stop and remove the registration.
    Uninstall,
    /// Start.
    Start,
    /// Stop.
    Stop,
    /// Stop, then start.
    Restart,
    /// Say what the manager says.
    Status,
}

/// `fire service …`.
pub(crate) fn run(global: &GlobalArgs, act: Act) -> Result<Report, CliError> {
    let resolved = resolve(global)?;
    // At system scope the system service (spec F17, D-F17-71): every act but `status` is an
    // administrator's, refused before anything changes.
    let machine = crate::machine::Machine::current();
    if resolved.scope == InstallScope::System && act != Act::Status {
        machine.require_administrator("the system service")?;
    }
    let manager = machine.service_manager(&resolved.root, resolved.scope);
    let program = std::env::current_exe().map_err(|error| {
        refused(UpdateError::refused(
            Reason::ServiceRegisterFailed,
            format!("the program's own path cannot be read: {error}"),
        ))
    })?;
    let registers = matches!(act, Act::Install { .. });
    if registers {
        crate::commands::install::same_scope(&resolved.root, resolved.scope)?;
    }
    // Validate the program's location before preparing the system account (D-F17-88).
    let program = if registers && resolved.scope == InstallScope::System {
        machine.program_for_the_machine(&program)?
    } else {
        program
    };
    let status = act_on_with_account(
        manager.as_ref(),
        global,
        &resolved,
        &program,
        act,
        Some(&machine),
    )?;
    let text = text(&status, act, resolved.scope);
    Ok(Report::new(&status, text))
}

/// Makes the engines' account for the system root at `root`, or checks and keeps the one there
/// (spec F19, D-F19-61, D-F19-73). One this made is kept in the install record, as an install's
/// is, so that `fire uninstall` removes it.
fn engine_account(machine: &crate::machine::Machine, root: &Path) -> Result<(), CliError> {
    // Account creation changes the machine. Refuse a busy or replaced root before doing it,
    // and keep the lock until we have recorded whether an install made the account.
    let lock = crate::writer::acquire(root, "service", crate::build_info::VERSION)?;
    if !fire_state::inspect(root)?.initialised {
        return Err(fire_state::StateError::NotInitialised {
            root: root.to_path_buf(),
        }
        .into());
    }
    crate::commands::install::same_scope(root, InstallScope::System)?;
    let account = machine.make_engine_account()?;
    crate::commands::install::record_engine_account(&StateDir::new(root), &lock, &account)
}

/// Carries out `act` with `manager`: every sub-command, `status` included, asks first whether
/// the manager is there, and refuses before it changes anything (`AR-F15-F16-2`).
/// `program` is the `fire` running, whose service is registered.
pub(crate) fn act_on(
    manager: &dyn ServiceManager,
    global: &GlobalArgs,
    resolved: &Resolved,
    program: &Path,
    act: Act,
) -> Result<ServiceRegistration, CliError> {
    // The full installer already prepared and recorded the account under its own lock.
    act_on_with_account(manager, global, resolved, program, act, None)
}

fn act_on_with_account(
    manager: &dyn ServiceManager,
    global: &GlobalArgs,
    resolved: &Resolved,
    program: &Path,
    act: Act,
    machine: Option<&crate::machine::Machine>,
) -> Result<ServiceRegistration, CliError> {
    manager.available().map_err(refused)?;
    let root = &resolved.root;
    match act {
        Act::Install { no_start } => {
            if !fire_state::inspect(root)?.initialised {
                return Err(fire_state::StateError::NotInitialised { root: root.clone() }.into());
            }
            let program = service_program(global, program, resolved.scope)?;
            if resolved.scope == InstallScope::System
                && let Some(machine) = machine
            {
                engine_account(machine, root)?;
            }
            manager.register(&program).map_err(refused)?;
            record(root, manager);
            if !no_start {
                start_and_wait(manager, root)?;
            }
        }
        Act::Uninstall => {
            let _ = manager.stop();
            wait_stopped(root);
            manager.unregister().map_err(refused)?;
        }
        Act::Start => start_and_wait(manager, root)?,
        Act::Stop => {
            manager.stop().map_err(refused)?;
            if !wait_stopped(root) {
                return Err(refused(UpdateError::refused(
                    Reason::ServiceStopTimeout,
                    format!(
                        "the service was asked to stop and its server still runs after {} seconds",
                        STOP_TIMEOUT.as_secs()
                    ),
                )));
            }
        }
        Act::Restart => {
            manager.stop().map_err(refused)?;
            wait_stopped(root);
            start_and_wait(manager, root)?;
        }
        Act::Status => {}
    }
    status(manager, root)
}

/// What the manager says, completed by the state root: the server holding the lock is the
/// process, and a last line that says why it cannot run is the reason.
pub(crate) fn status(
    manager: &dyn ServiceManager,
    root: &Path,
) -> Result<ServiceRegistration, CliError> {
    let mut status = manager.status().map_err(refused)?;
    if let Ok(LockStatus::Held(Some(holder))) = StateLock::status(root)
        && holder.purpose == "serve"
    {
        status.running = true;
        status.pid = Some(holder.pid);
    }
    if !status.running
        && let Some((code, message)) = log::last_exit(root)
    {
        status.reason = Some(format!("{code}: {message}"));
    }
    // Lingering is a person's session's word; a system service runs from boot.
    if !status.kind.is_some_and(fire_types::ServiceKind::system) {
        status.linger = linger();
    }
    Ok(status)
}

fn start_and_wait(manager: &dyn ServiceManager, root: &Path) -> Result<(), CliError> {
    let offset = log::size(root);
    manager.start().map_err(refused)?;
    let watching = Watching {
        root: root.to_path_buf(),
        port: port(root),
        offset,
    };
    match log::wait_until_serving(&watching, START_TIMEOUT, Duration::from_millis(250))
        .map_err(refused)?
    {
        Started::Serving => Ok(()),
        Started::Exited(code, message) => Err(CliError {
            code: ExitCode::of_number(code),
            message: format!("the service started and its server cannot run: {message}"),
            holder_pid: None,
            reason: None,
        }),
    }
}

/// Whether the server ended within [`STOP_TIMEOUT`]: the lock it held is free, and none of
/// this root answers on its port — a server that has not written holds no lock (spec F17,
/// D-F17-83).
fn wait_stopped(root: &Path) -> bool {
    let deadline = std::time::Instant::now() + STOP_TIMEOUT;
    let port = crate::served::asked_port(root);
    loop {
        if !crate::served::serves(root, port) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

/// The server of this root, as a start waits for it.
struct Watching {
    root: PathBuf,
    port: u16,
    offset: u64,
}

impl Serving for Watching {
    fn answers(&self) -> bool {
        let port = match StateLock::status(&self.root) {
            Ok(LockStatus::Held(Some(holder))) => holder.listening.unwrap_or(self.port),
            _ => self.port,
        };
        TcpStream::connect_timeout(
            &SocketAddr::from((Ipv4Addr::LOCALHOST, port)),
            Duration::from_millis(200),
        )
        .is_ok()
    }

    fn exited(&self) -> Option<(u8, String)> {
        log::last_exit_since(&self.root, self.offset)
    }
}

/// The port the settings name; the default when they cannot be read.
pub(crate) fn port(root: &Path) -> u16 {
    let config: Config = fire_state::RelPath::new(fire_state::layout::files::CONFIG)
        .ok()
        .and_then(|rel| StateDir::new(root).read_json(&rel).ok().flatten())
        .unwrap_or_default();
    fire_server::port_from_settings(&config.listen).unwrap_or(3473)
}

/// What the service runs (D-F17-34): `fire-launch.exe` beside `fire.exe` on Windows, the
/// `AppImage` file with `fire` first when Fire runs from one, else this program; and the root,
/// when it was given. At system scope (D-F17-68): this program, or on Windows `fire-launch.exe
/// --service-control`, serving the system root.
fn service_program(
    global: &GlobalArgs,
    program: &Path,
    scope: InstallScope,
) -> Result<ServiceProgram, CliError> {
    let state_dir = global.state_dir.as_deref();
    if scope == InstallScope::System {
        let program = if cfg!(windows) {
            launcher_beside(program)?
        } else {
            program.to_path_buf()
        };
        return Ok(ServiceProgram::serve_system(
            program,
            cfg!(windows),
            state_dir,
        ));
    }
    let appimage = std::env::var_os("APPIMAGE")
        .map(PathBuf::from)
        .filter(|path| path.is_absolute() && path.is_file());
    if let Some(image) = appimage {
        return Ok(ServiceProgram::serve(image, true, state_dir));
    }
    if cfg!(windows) {
        return Ok(ServiceProgram::serve(
            launcher_beside(program)?,
            false,
            state_dir,
        ));
    }
    Ok(ServiceProgram::serve(
        program.to_path_buf(),
        false,
        state_dir,
    ))
}

/// What starts `fire.exe` without a window on Windows, beside it.
pub(crate) const LAUNCHER: &str = "fire-launch.exe";

/// `fire-launch.exe` beside `fire.exe`, which the service starts so no window opens (D-F17-34)
/// and, at system scope, which speaks to the service control manager (D-F17-69).
fn launcher_beside(program: &Path) -> Result<PathBuf, CliError> {
    let launcher = program.with_file_name(LAUNCHER);
    if !launcher.is_file() {
        return Err(refused(UpdateError::refused(
            Reason::ServiceRegisterFailed,
            format!(
                "{} is not there: the service starts Fire through it; run the installer again",
                launcher.display()
            ),
        )));
    }
    Ok(launcher)
}

/// Records the registration in the install manifest, when there is one that may be written.
fn record(root: &Path, manager: &dyn ServiceManager) {
    let Ok(program) = std::env::current_exe() else {
        return;
    };
    let dir = StateDir::new(root);
    let Ok(found) =
        fire_update::install::find(&program, fire_update::install::Family::this(), Some(&dir))
    else {
        return;
    };
    if let (Some(mut manifest), Some(path)) = (found.manifest, found.path) {
        let service = InstalledService {
            kind: manager.kind(),
            name: manager.name().to_owned(),
        };
        if manifest.service.as_ref() != Some(&service) {
            manifest.service = Some(service);
            let _ = fire_update::register::write_json(&path, &manifest);
        }
    }
}

/// Whether the service keeps running after the person signs out (Linux, D-F17-20).
#[cfg(target_os = "linux")]
fn linger() -> Option<bool> {
    let account = std::env::var("USER").ok()?;
    match fire_helper::placed::linger_note(&fire_helper::Native, &account, "linux") {
        fire_helper::placed::LingerNote::Keeps => Some(true),
        fire_helper::placed::LingerNote::StopsAtSignOut => Some(false),
        _ => None,
    }
}

/// Lingering is a Linux word: elsewhere the service stops at sign-out by design.
#[cfg(not(target_os = "linux"))]
const fn linger() -> Option<bool> {
    None
}

fn text(status: &ServiceRegistration, act: Act, scope: InstallScope) -> String {
    let name = status.name.as_deref().unwrap_or("the service");
    let (when, install) = match scope {
        InstallScope::User => ("at sign-in", "`fire service install`"),
        InstallScope::System => ("at boot", "`fire service install --scope system`"),
    };
    let mut text = match act {
        Act::Install { no_start: true } => format!("registered {name} to start {when}"),
        Act::Install { no_start: false } => {
            format!("registered {name} to start {when}, and started it")
        }
        Act::Uninstall => format!("removed {name}; Fire no longer starts {when}"),
        Act::Start | Act::Restart => format!("{name} runs"),
        Act::Stop => format!("{name} is stopped"),
        Act::Status => match (status.registered, status.running) {
            (false, _) => format!("the service is not registered; {install} registers it"),
            (true, true) => format!("{name} is registered and runs"),
            (true, false) => format!("{name} is registered and does not run"),
        },
    };
    if let Some(pid) = status.pid {
        let _ = write!(text, " (process {pid})");
    }
    if let Some(reason) = &status.reason {
        let _ = write!(text, "\nits server cannot run: {reason}");
    }
    if status.linger == Some(false) {
        text.push_str("\nthe service stops when you sign out");
    }
    text
}

fn resolve(global: &GlobalArgs) -> Result<Resolved, CliError> {
    let scope = global.scope.map(InstallScope::from);
    Ok(crate::machine::resolve(
        global.state_dir.as_deref(),
        scope,
        Os::current(),
        &ProcessEnv,
    )?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_update::service::{RecordingServiceManager, ServiceCall};

    fn global(root: &Path) -> GlobalArgs {
        GlobalArgs {
            state_dir: Some(root.to_path_buf()),
            scope: None,
            json: true,
        }
    }

    fn init_options() -> fire_state::InitOptions {
        fire_state::InitOptions {
            scope: InstallScope::User,
            version: "0.1.0-dev".to_owned(),
            channel: fire_types::Channel::Edge,
        }
    }

    /// A `fire` placed in `dir/bin`, with the launcher beside it as the installer puts it.
    fn placed(dir: &Path) -> PathBuf {
        let bin = dir.join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        std::fs::write(bin.join("fire-launch.exe"), b"").unwrap();
        bin.join(if cfg!(windows) { "fire.exe" } else { "fire" })
    }

    fn resolved(root: &Path) -> Resolved {
        fire_state::resolve(Some(root), None, Os::current(), &ProcessEnv).unwrap()
    }

    #[test]
    fn no_manager_or_busy_state_refuses_before_creating_an_account() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("state");
        let options = fire_state::InitOptions {
            scope: InstallScope::System,
            ..init_options()
        };
        fire_state::layout::init_guarded(&root, &options, Some(&fire_state::FakeGuard::default()))
            .unwrap();
        let standin =
            fire_update::service::standin::MachineStandin::new(tmp.path().join("machine"));
        let machine = crate::machine::Machine::Standin(standin.clone());
        let mut target = resolved(&root);
        target.scope = InstallScope::System;
        let install = |manager: &RecordingServiceManager| {
            act_on_with_account(
                manager,
                &global(&root),
                &target,
                &placed(tmp.path()),
                Act::Install { no_start: true },
                Some(&machine),
            )
        };
        let unavailable = RecordingServiceManager::unavailable();
        let error = install(&unavailable).unwrap_err();
        assert_eq!(error.reason, Some("SERVICE_MANAGER_UNAVAILABLE"));
        assert_eq!(standin.acts(), Vec::<serde_json::Value>::new());
        let _lock = StateLock::acquire(&root, "test", "0").unwrap();
        let available = RecordingServiceManager::new();
        assert!(install(&available).is_err());
        assert_eq!(standin.acts(), Vec::<serde_json::Value>::new());
        assert_eq!(available.calls(), []);
    }

    #[test]
    fn no_service_manager_refuses_every_act_before_it_changes_anything() {
        let tmp = tempfile::tempdir().unwrap();
        let manager = RecordingServiceManager::unavailable();
        for act in [
            Act::Install { no_start: false },
            Act::Uninstall,
            Act::Start,
            Act::Stop,
            Act::Restart,
            Act::Status,
        ] {
            let error = act_on(
                &manager,
                &global(tmp.path()),
                &resolved(tmp.path()),
                &placed(tmp.path()),
                act,
            )
            .unwrap_err();
            assert_eq!(error.code, ExitCode::ServiceFailed, "{act:?}");
            assert_eq!(error.reason, Some("SERVICE_MANAGER_UNAVAILABLE"));
        }
        assert_eq!(manager.calls(), []);
    }

    #[test]
    fn install_without_a_root_is_refused_and_uninstall_takes_the_registration_back() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("state");
        let manager = RecordingServiceManager::new();
        let error = act_on(
            &manager,
            &global(&root),
            &resolved(&root),
            &placed(tmp.path()),
            Act::Install { no_start: true },
        )
        .unwrap_err();
        assert_eq!(error.code, ExitCode::StateNotInitialised);
        assert_eq!(manager.calls(), []);

        fire_state::init(&root, &init_options()).unwrap();
        let status = act_on(
            &manager,
            &global(&root),
            &resolved(&root),
            &placed(tmp.path()),
            Act::Install { no_start: true },
        )
        .unwrap();
        assert!(status.registered && !status.running);
        let Some(ServiceCall::Register(program)) = manager.calls().first().cloned() else {
            panic!("{:?}", manager.calls())
        };
        assert!(
            program
                .args
                .starts_with(&["serve".to_owned(), "--service".to_owned()])
        );
        assert!(program.args.contains(&"--state-dir".to_owned()));

        let status = act_on(
            &manager,
            &global(&root),
            &resolved(&root),
            &placed(tmp.path()),
            Act::Uninstall,
        )
        .unwrap();
        assert!(!status.registered);
    }

    #[test]
    fn a_start_whose_server_cannot_run_exits_with_the_code_its_last_line_names() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("state");
        fire_state::init(&root, &init_options()).unwrap();
        let log_root = root.clone();
        let manager = RecordingServiceManager::new().on_start(move || {
            log::append(
                &log_root,
                r#"{"error":{"code":"state_unsupported","exit_code":5,"message":"a newer root"}}"#,
            )
            .unwrap();
        });
        manager
            .register(&ServiceProgram::serve(
                PathBuf::from("/x/fire"),
                false,
                None,
            ))
            .unwrap();
        let error = act_on(
            &manager,
            &global(&root),
            &resolved(&root),
            &placed(tmp.path()),
            Act::Start,
        )
        .unwrap_err();
        assert_eq!(error.code, ExitCode::StateUnsupported);
        assert!(error.message.contains("a newer root"), "{}", error.message);
    }

    /// Spec F17, D-F17-68: at system scope the system service is registered with the program
    /// that serves the system root — `fire-launch.exe --service-control` on Windows — and the
    /// words say "at boot", not "at sign-in".
    #[test]
    fn at_system_scope_the_system_service_serves_the_system_root() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("state");
        let options = fire_state::InitOptions {
            scope: InstallScope::System,
            ..init_options()
        };
        fire_state::init_guarded(&root, &options, Some(&fire_state::FakeGuard::default())).unwrap();
        let resolved = fire_state::resolve(
            Some(&root),
            Some(InstallScope::System),
            Os::current(),
            &ProcessEnv,
        )
        .unwrap();
        let manager = RecordingServiceManager::new().system();
        let status = act_on(
            &manager,
            &global(&root),
            &resolved,
            &placed(tmp.path()),
            Act::Install { no_start: true },
        )
        .unwrap();
        assert!(status.registered);
        assert!(status.kind.is_some_and(fire_types::ServiceKind::system));
        assert_eq!(status.linger, None, "a system service does not linger");
        let Some(ServiceCall::Register(program)) = manager.calls().first().cloned() else {
            panic!("{:?}", manager.calls())
        };
        let expected: &[&str] = if cfg!(windows) {
            &[
                "--service-control",
                "serve",
                "--service",
                "--scope",
                "system",
            ]
        } else {
            &["serve", "--service", "--scope", "system"]
        };
        assert!(
            program.args.starts_with(
                &expected
                    .iter()
                    .map(|arg| (*arg).to_owned())
                    .collect::<Vec<_>>()
            ),
            "{program:?}"
        );
        assert!(program.args.contains(&"--state-dir".to_owned()));
        if cfg!(windows) {
            assert!(program.program.ends_with("fire-launch.exe"));
        }
        let said = text(
            &status,
            Act::Install { no_start: true },
            InstallScope::System,
        );
        assert!(said.ends_with("to start at boot"), "{said}");
    }
}
