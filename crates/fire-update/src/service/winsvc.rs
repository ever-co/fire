// SPDX-License-Identifier: Apache-2.0
//! Windows at system scope: the service `EverFire`, run as `LocalSystem` from boot (spec F17,
//! D-F17-68), registered and driven through `%SystemRoot%\System32\sc.exe`. The program the
//! service control manager starts is `fire-launch.exe --service-control`, which speaks its
//! protocol and starts `fire.exe` (D-F17-69).

use std::path::{Path, PathBuf};

use fire_types::{ServiceKind, ServiceRegistration};

use super::schtasks::windows_quote;
use super::{CommandRunner, Ran, ServiceManager, ServiceProgram, tool, unavailable};
use crate::error::{Reason, Result, UpdateError};

/// The service's name.
pub const SERVICE: &str = "EverFire";
/// The name the service list shows.
pub const DISPLAY_NAME: &str = "Ever Fire";
/// What the service list says of it.
pub const DESCRIPTION: &str = "Sets up, tunes and runs local AI inference on this machine.";

/// `sc.exe`'s answer when the service does not exist (`ERROR_SERVICE_DOES_NOT_EXIST`).
const DOES_NOT_EXIST: i32 = 1060;
/// `sc.exe`'s answer to a stop of a service that does not run (`ERROR_SERVICE_NOT_ACTIVE`).
const NOT_ACTIVE: i32 = 1062;
/// `sc.exe`'s answer to a start of a service that runs (`ERROR_SERVICE_ALREADY_RUNNING`).
const ALREADY_RUNNING: i32 = 1056;
/// The exit code that says the service's own code is in `SERVICE_EXIT_CODE`
/// (`ERROR_SERVICE_SPECIFIC_ERROR`).
const SERVICE_SPECIFIC: i32 = 1066;

/// The service's command line: the program by absolute path, then its arguments, each quoted as
/// a Windows program reads its command line.
pub fn command_line(program: &ServiceProgram) -> String {
    let mut line = windows_quote(&program.program.to_string_lossy());
    // A path with no space is still quoted: the service control manager reads an unquoted
    // path with a space as several candidates, and a quoted one as exactly one.
    if !line.starts_with('"') {
        line = format!("\"{line}\"");
    }
    for arg in &program.args {
        line.push(' ');
        line.push_str(&windows_quote(arg));
    }
    line
}

/// The `sc.exe` calls that register the service, in order, each a list of arguments (D-F17-68):
/// created — or, when it exists, configured — to start at boot as `LocalSystem`; restarted
/// after a minute, three times, the count reset after a day; an exit with a non-zero code
/// counted as a failure; described.
pub fn register_calls(program: &ServiceProgram, exists: bool) -> Vec<Vec<String>> {
    let verb = if exists { "config" } else { "create" };
    let mut calls = vec![
        [
            verb,
            SERVICE,
            "binPath=",
            &command_line(program),
            "start=",
            "auto",
            "obj=",
            "LocalSystem",
            "DisplayName=",
            DISPLAY_NAME,
        ]
        .map(str::to_owned)
        .to_vec(),
    ];
    calls.push(
        [
            "failure",
            SERVICE,
            "reset=",
            "86400",
            "actions=",
            "restart/60000/restart/60000/restart/60000",
        ]
        .map(str::to_owned)
        .to_vec(),
    );
    calls.push(["failureflag", SERVICE, "1"].map(str::to_owned).to_vec());
    calls.push(
        ["description", SERVICE, DESCRIPTION]
            .map(str::to_owned)
            .to_vec(),
    );
    calls
}

/// The registration as text, one `sc.exe` call a line, each argument quoted as the tool reads
/// it: what the fixture holds, and what the machine's stand-in writes (D-F17-73).
pub fn render(program: &ServiceProgram) -> String {
    let mut text = String::new();
    for call in register_calls(program, false) {
        text.push_str("sc.exe");
        for arg in &call {
            text.push(' ');
            text.push_str(&windows_quote(arg));
        }
        text.push('\n');
    }
    text
}

/// The system's service control manager, through `sc.exe`.
pub struct WindowsService<R: CommandRunner> {
    runner: R,
    sc: PathBuf,
}

impl<R: CommandRunner> WindowsService<R> {
    /// The manager reached through `<system_root>\System32\sc.exe`.
    pub fn new(runner: R, system_root: &Path) -> Self {
        Self {
            runner,
            sc: system_root.join("System32").join("sc.exe"),
        }
    }

    fn sc(&self) -> Result<PathBuf> {
        tool(&self.runner, &[&self.sc.to_string_lossy()])
            .ok_or_else(|| unavailable("this system has no sc.exe"))
    }

    /// Runs `sc.exe` and returns what it answered, whatever its code.
    fn call(&self, args: &[String]) -> Result<Ran> {
        let program = self.sc()?;
        let args: Vec<std::ffi::OsString> = args.iter().map(Into::into).collect();
        self.runner
            .run(&program, &args)
            .map_err(|error| unavailable(format!("{} cannot be run: {error}", program.display())))
    }

    /// Runs `sc.exe`; any code but 0 and those in `fine` is `reason`.
    fn call_ok(&self, args: &[&str], fine: &[i32], reason: Reason) -> Result<Ran> {
        let owned: Vec<String> = args.iter().map(|arg| (*arg).to_owned()).collect();
        let ran = self.call(&owned)?;
        match ran.code {
            Some(0) => Ok(ran),
            Some(code) if fine.contains(&code) => Ok(ran),
            code => Err(refused_by(args, code, &ran, reason)),
        }
    }

    /// `sc.exe queryex EverFire`, when the service exists.
    fn query(&self) -> Result<Option<Ran>> {
        let ran = self.call(&["queryex".to_owned(), SERVICE.to_owned()])?;
        match ran.code {
            Some(0) => Ok(Some(ran)),
            Some(DOES_NOT_EXIST) => Ok(None),
            code => Err(refused_by(
                &["queryex"],
                code,
                &ran,
                Reason::ServiceManagerUnavailable,
            )),
        }
    }
}

fn refused_by(args: &[&str], code: Option<i32>, ran: &Ran, reason: Reason) -> UpdateError {
    let said = ran
        .stdout
        .lines()
        .chain(ran.stderr.lines())
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    UpdateError::refused(
        reason,
        format!(
            "sc.exe {} exited {}{}",
            args.first().copied().unwrap_or(""),
            code.map_or_else(|| "on a signal".to_owned(), |c| c.to_string()),
            if said.is_empty() {
                String::new()
            } else {
                format!(": {said}")
            }
        ),
    )
}

impl<R: CommandRunner> ServiceManager for WindowsService<R> {
    fn kind(&self) -> ServiceKind {
        ServiceKind::WindowsService
    }

    fn name(&self) -> &'static str {
        SERVICE
    }

    fn available(&self) -> Result<()> {
        self.sc().map(|_| ())
    }

    fn register(&self, program: &ServiceProgram) -> Result<()> {
        let exists = self.query()?.is_some();
        for call in register_calls(program, exists) {
            let ran = self.call(&call)?;
            if !ran.ok() {
                let words: Vec<&str> = call.iter().map(String::as_str).collect();
                return Err(refused_by(
                    &words,
                    ran.code,
                    &ran,
                    Reason::ServiceRegisterFailed,
                ));
            }
        }
        Ok(())
    }

    fn unregister(&self) -> Result<()> {
        if self.query()?.is_none() {
            return Ok(());
        }
        let _ = self.call_ok(
            &["stop", SERVICE],
            &[NOT_ACTIVE],
            Reason::ServiceStopTimeout,
        );
        self.call_ok(&["delete", SERVICE], &[], Reason::ServiceRegisterFailed)
            .map(|_| ())
    }

    fn start(&self) -> Result<()> {
        if self.query()?.is_none() {
            return Err(UpdateError::refused(
                Reason::ServiceNotRegistered,
                "the service is not registered; `fire service install --scope system` registers it",
            ));
        }
        self.call_ok(
            &["start", SERVICE],
            &[ALREADY_RUNNING],
            Reason::ServiceStartFailed,
        )
        .map(|_| ())
    }

    fn stop(&self) -> Result<()> {
        self.call_ok(
            &["stop", SERVICE],
            &[NOT_ACTIVE],
            Reason::ServiceStopTimeout,
        )
        .map(|_| ())
    }

    fn start_watchdog(&self, program: &ServiceProgram, sequence: u64) -> Result<()> {
        // The service control manager does not end a stopped service's other processes, so a
        // process started detached outlives the service it watches (D-F17-68).
        let _ = sequence;
        let args: Vec<std::ffi::OsString> = program.args.iter().map(Into::into).collect();
        self.runner
            .spawn_detached(&program.program, &args)
            .map_err(|error| {
                UpdateError::refused(
                    Reason::ServiceStartFailed,
                    format!("the watchdog could not be started: {error}"),
                )
            })
    }

    fn status(&self) -> Result<ServiceRegistration> {
        let mut status = match self.query()? {
            Some(ran) => {
                let mut status = parse_queryex(&ran.stdout);
                status.registered = true;
                status
            }
            None => ServiceRegistration::default(),
        };
        status.kind = Some(ServiceKind::WindowsService);
        status.name = Some(SERVICE.to_owned());
        Ok(status)
    }
}

/// `sc.exe queryex <service>` as a registration: `STATE` by its number (2 start pending and 4
/// running are running), `PID` while it runs, and the exit code — the service's own when
/// `WIN32_EXIT_CODE` says it is in `SERVICE_EXIT_CODE`. Read by the numbers, never by the words,
/// which a translated system may change.
pub fn parse_queryex(text: &str) -> ServiceRegistration {
    let mut status = ServiceRegistration::default();
    let mut win32 = None;
    let mut specific = None;
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        let number = value
            .split_whitespace()
            .next()
            .and_then(|word| word.parse::<i64>().ok());
        match key.trim() {
            "STATE" => status.running = matches!(number, Some(2 | 4)),
            "PID" => {
                status.pid = number
                    .and_then(|n| u32::try_from(n).ok())
                    .filter(|n| *n != 0);
            }
            "WIN32_EXIT_CODE" => win32 = number.and_then(|n| i32::try_from(n).ok()),
            "SERVICE_EXIT_CODE" => specific = number.and_then(|n| i32::try_from(n).ok()),
            _ => {}
        }
    }
    status.last_exit = match win32 {
        Some(SERVICE_SPECIFIC) => specific,
        other => other,
    };
    if !status.running {
        status.pid = None;
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::ScriptedRunner;

    fn program() -> ServiceProgram {
        ServiceProgram::serve_system(
            PathBuf::from(r"C:\Program Files\Ever Fire\fire-launch.exe"),
            true,
            None,
        )
    }

    fn exe() -> String {
        Path::new(r"C:\Windows")
            .join("System32")
            .join("sc.exe")
            .to_string_lossy()
            .into_owned()
    }

    fn runner() -> ScriptedRunner {
        ScriptedRunner::new().with_tool(&exe())
    }

    #[test]
    fn the_registration_is_the_fixture() {
        let fixture = include_str!("../../tests/fixtures/sc-everfire.txt");
        assert_eq!(render(&program()), fixture.replace("\r\n", "\n"));
    }

    #[test]
    fn the_command_line_quotes_the_program_always_and_an_argument_when_it_must() {
        assert_eq!(
            command_line(&program()),
            r#""C:\Program Files\Ever Fire\fire-launch.exe" --service-control serve --service --scope system"#
        );
        let plain = ServiceProgram::serve_system(
            PathBuf::from(r"C:\Fire\fire-launch.exe"),
            true,
            Some(Path::new(r"D:\Fire State")),
        );
        assert_eq!(
            command_line(&plain),
            r#""C:\Fire\fire-launch.exe" --service-control serve --service --scope system --state-dir "D:\Fire State""#
        );
    }

    /// D-F17-68: a service not there is created, one there is configured; then its recovery,
    /// its failure flag and its description; unregister stops and deletes it.
    #[test]
    fn register_creates_or_configures_then_sets_recovery_and_unregister_deletes() {
        let missing = Ran {
            code: Some(DOES_NOT_EXIST),
            stdout: "[SC] EnumQueryServicesStatus:OpenService FAILED 1060:".to_owned(),
            ..Ran::default()
        };
        let scripted = runner().answer("queryex", missing);
        let manager = WindowsService::new(scripted.clone(), Path::new(r"C:\Windows"));
        assert_eq!(manager.kind(), ServiceKind::WindowsService);
        manager.available().unwrap();
        manager.register(&program()).unwrap();
        assert!(!manager.status().unwrap().registered);
        // Not registered: nothing to take back.
        manager.unregister().unwrap();
        let verbs: Vec<String> = scripted
            .log()
            .iter()
            .map(|line| line.split(' ').nth(1).unwrap_or("").to_owned())
            .collect();
        assert_eq!(
            verbs,
            [
                "queryex",
                "create",
                "failure",
                "failureflag",
                "description",
                "queryex",
                "queryex"
            ]
        );

        let there = runner().answer(
            "queryex",
            Ran {
                code: Some(0),
                stdout: "SERVICE_NAME: EverFire\n        STATE              : 1  STOPPED\n"
                    .to_owned(),
                ..Ran::default()
            },
        );
        let manager = WindowsService::new(there.clone(), Path::new(r"C:\Windows"));
        manager.register(&program()).unwrap();
        manager.start().unwrap();
        manager.stop().unwrap();
        manager.unregister().unwrap();
        let verbs: Vec<String> = there
            .log()
            .iter()
            .map(|line| line.split(' ').nth(1).unwrap_or("").to_owned())
            .collect();
        assert_eq!(
            verbs,
            [
                "queryex",
                "config",
                "failure",
                "failureflag",
                "description",
                "queryex",
                "start",
                "stop",
                "queryex",
                "stop",
                "delete"
            ]
        );
    }

    #[test]
    fn a_stop_of_a_stopped_service_is_no_failure_and_a_refused_create_is() {
        let stopped = runner().answer(
            "stop",
            Ran {
                code: Some(NOT_ACTIVE),
                ..Ran::default()
            },
        );
        let manager = WindowsService::new(stopped, Path::new(r"C:\Windows"));
        manager.stop().unwrap();

        let denied = runner()
            .answer(
                "queryex",
                Ran {
                    code: Some(DOES_NOT_EXIST),
                    ..Ran::default()
                },
            )
            .answer(
                "create",
                Ran {
                    code: Some(5),
                    stdout: "[SC] OpenSCManager FAILED 5:\n\nAccess is denied.".to_owned(),
                    ..Ran::default()
                },
            );
        let manager = WindowsService::new(denied, Path::new(r"C:\Windows"));
        let refused = manager.register(&program()).unwrap_err();
        assert_eq!(refused.reason(), Some(Reason::ServiceRegisterFailed));
        assert!(refused.to_string().contains("create exited 5"), "{refused}");
    }

    #[test]
    fn no_sc_exe_is_unavailable() {
        let manager = WindowsService::new(ScriptedRunner::new(), Path::new(r"C:\Windows"));
        assert_eq!(
            manager.available().unwrap_err().reason(),
            Some(Reason::ServiceManagerUnavailable)
        );
    }

    #[test]
    fn queryex_is_read_by_its_numbers() {
        let running = parse_queryex(
            "\nSERVICE_NAME: EverFire \n        TYPE               : 10  WIN32_OWN_PROCESS  \n        \
             STATE              : 4  RUNNING \n                                (STOPPABLE, NOT_PAUSABLE, ACCEPTS_SHUTDOWN)\n        \
             WIN32_EXIT_CODE    : 0  (0x0)\n        SERVICE_EXIT_CODE  : 0  (0x0)\n        \
             CHECKPOINT         : 0x0\n        WAIT_HINT          : 0x0\n        PID                : 4242\n        FLAGS              :\n",
        );
        assert!(running.running);
        assert_eq!(running.pid, Some(4242));
        assert_eq!(running.last_exit, Some(0));
        // Stopped with the server's own code (D-F17-69): the service-specific code is the one.
        let stopped = parse_queryex(
            "        STATE              : 1  STOPPED\n        WIN32_EXIT_CODE    : 1066  (0x42a)\n        \
             SERVICE_EXIT_CODE  : 5  (0x5)\n        PID                : 0\n",
        );
        assert!(!stopped.running);
        assert_eq!(stopped.pid, None);
        assert_eq!(stopped.last_exit, Some(5));
        // A translated system changes the words, not the numbers.
        let translated = parse_queryex("        STATE              : 2  START_AUSSTEHEND\n");
        assert!(translated.running);
    }

    #[test]
    fn the_watchdog_is_started_detached() {
        let scripted = runner();
        let manager = WindowsService::new(scripted.clone(), Path::new(r"C:\Windows"));
        let program = ServiceProgram {
            program: PathBuf::from(r"C:\ProgramData\Ever\Fire\update\previous\0.7.0\fire.exe"),
            args: ["update", "watch"].map(str::to_owned).to_vec(),
        };
        manager.start_watchdog(&program, 12).unwrap();
        assert_eq!(
            scripted.log(),
            [r"spawn C:\ProgramData\Ever\Fire\update\previous\0.7.0\fire.exe update watch"]
        );
    }

    /// D-F17-80 (A-F17-36): the service control manager exposes no count of the restarts its recovery made, so the watchdog
    /// counts the exits it sees, with the probation's deadline behind them.
    #[test]
    fn the_service_control_manager_keeps_no_count_of_restarts() {
        assert_eq!(
            WindowsService::new(ScriptedRunner::new(), Path::new(r"C:\Windows")).restarts(),
            None
        );
    }
}
