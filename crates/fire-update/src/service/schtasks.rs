// SPDX-License-Identifier: Apache-2.0
//! Windows: a scheduled task in the person's name, at their sign-in, `\Ever\Fire` (spec F17,
//! D-F17-34). It starts `fire-launch.exe`, which starts `fire.exe` without a console window.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use fire_types::{ServiceKind, ServiceRegistration};

use super::launchd::escape;
use super::{
    CommandRunner, ServiceManager, ServiceProgram, TASK_NAME, run_tool, tool, unavailable,
};
use crate::error::{Reason, Result, UpdateError};

/// The task document (D-F17-34): at the person's sign-in, as them, with no time limit, at
/// priority 5 (a task's default is below normal, and every engine would inherit it), started on
/// battery, restarted three times a minute apart.
pub fn render(program: &ServiceProgram, user: &str) -> String {
    let arguments = program
        .args
        .iter()
        .map(|arg| windows_quote(arg))
        .collect::<Vec<_>>()
        .join(" ");
    // The folder of a Windows path, read as text so the renderer gives one answer on every
    // system it is tested on.
    let command = program.program.to_string_lossy();
    let working = command
        .rfind(['\\', '/'])
        .map_or("", |end| &command[..end])
        .to_owned();
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-16\"?>\r\n\
         <!-- Written by Ever Fire (`fire service install`); `fire service uninstall` removes it. -->\r\n\
         <Task version=\"1.2\" xmlns=\"http://schemas.microsoft.com/windows/2004/02/mit/task\">\r\n\
         \x20 <RegistrationInfo>\r\n\
         \x20   <Description>Ever Fire</Description>\r\n\
         \x20   <URI>{TASK_NAME}</URI>\r\n\
         \x20 </RegistrationInfo>\r\n\
         \x20 <Triggers>\r\n\
         \x20   <LogonTrigger>\r\n\
         \x20     <Enabled>true</Enabled>\r\n\
         \x20     <UserId>{user}</UserId>\r\n\
         \x20   </LogonTrigger>\r\n\
         \x20 </Triggers>\r\n\
         \x20 <Principals>\r\n\
         \x20   <Principal id=\"Author\">\r\n\
         \x20     <UserId>{user}</UserId>\r\n\
         \x20     <LogonType>InteractiveToken</LogonType>\r\n\
         \x20     <RunLevel>LeastPrivilege</RunLevel>\r\n\
         \x20   </Principal>\r\n\
         \x20 </Principals>\r\n\
         \x20 <Settings>\r\n\
         \x20   <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>\r\n\
         \x20   <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>\r\n\
         \x20   <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>\r\n\
         \x20   <AllowHardTerminate>true</AllowHardTerminate>\r\n\
         \x20   <StartWhenAvailable>true</StartWhenAvailable>\r\n\
         \x20   <RunOnlyIfNetworkAvailable>false</RunOnlyIfNetworkAvailable>\r\n\
         \x20   <IdleSettings>\r\n\
         \x20     <StopOnIdleEnd>false</StopOnIdleEnd>\r\n\
         \x20     <RestartOnIdle>false</RestartOnIdle>\r\n\
         \x20   </IdleSettings>\r\n\
         \x20   <AllowStartOnDemand>true</AllowStartOnDemand>\r\n\
         \x20   <Enabled>true</Enabled>\r\n\
         \x20   <Hidden>false</Hidden>\r\n\
         \x20   <RunOnlyIfIdle>false</RunOnlyIfIdle>\r\n\
         \x20   <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>\r\n\
         \x20   <Priority>5</Priority>\r\n\
         \x20   <RestartOnFailure>\r\n\
         \x20     <Interval>PT1M</Interval>\r\n\
         \x20     <Count>3</Count>\r\n\
         \x20   </RestartOnFailure>\r\n\
         \x20 </Settings>\r\n\
         \x20 <Actions Context=\"Author\">\r\n\
         \x20   <Exec>\r\n\
         \x20     <Command>{command}</Command>\r\n\
         \x20     <Arguments>{arguments}</Arguments>\r\n\
         \x20     <WorkingDirectory>{working}</WorkingDirectory>\r\n\
         \x20   </Exec>\r\n\
         \x20 </Actions>\r\n\
         </Task>\r\n",
        user = escape(user),
        command = escape(&command),
        arguments = escape(&arguments),
        working = escape(&working),
    )
}

/// The watchdog's one-time task (D-F17-41): the service's document with another name, no
/// trigger — it is started at once with `/Run` — and no restart. A task, so the watchdog runs
/// outside the service's job object and is not ended with it.
pub fn render_once(program: &ServiceProgram, user: &str, name: &str) -> String {
    let logon = format!(
        "\x20 <Triggers>\r\n\
         \x20   <LogonTrigger>\r\n\
         \x20     <Enabled>true</Enabled>\r\n\
         \x20     <UserId>{}</UserId>\r\n\
         \x20   </LogonTrigger>\r\n\
         \x20 </Triggers>\r\n",
        escape(user)
    );
    let restart = "\x20   <RestartOnFailure>\r\n\
                   \x20     <Interval>PT1M</Interval>\r\n\
                   \x20     <Count>3</Count>\r\n\
                   \x20   </RestartOnFailure>\r\n";
    render(program, user)
        .replace(
            &format!("<URI>{TASK_NAME}</URI>"),
            &format!("<URI>{}</URI>", escape(name)),
        )
        .replace(&logon, "\x20 <Triggers />\r\n")
        .replace(restart, "")
}

/// The name of the watchdog's task for `sequence`.
pub fn watchdog_task(sequence: u64) -> String {
    format!("{TASK_NAME} update {sequence}")
}

/// The document as `schtasks.exe /XML` reads it: UTF-16, little-endian, with its mark.
pub fn utf16(text: &str) -> Vec<u8> {
    let mut bytes = vec![0xFF, 0xFE];
    for unit in text.encode_utf16() {
        bytes.extend_from_slice(&unit.to_le_bytes());
    }
    bytes
}

/// One argument as a Windows program reads its command line.
pub(crate) fn windows_quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_owned();
    }
    let mut quoted = String::from('"');
    let mut backslashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => backslashes += 1,
            '"' => {
                quoted.push_str(&"\\".repeat(backslashes * 2 + 1));
                quoted.push('"');
                backslashes = 0;
            }
            other => {
                quoted.push_str(&"\\".repeat(backslashes));
                quoted.push(other);
                backslashes = 0;
            }
        }
    }
    quoted.push_str(&"\\".repeat(backslashes * 2));
    quoted.push('"');
    quoted
}

/// The person's scheduled tasks.
pub struct ScheduledTask<R: CommandRunner> {
    runner: R,
    schtasks: PathBuf,
    user: String,
    scratch: PathBuf,
    /// The `fire` a stop asks the root's server through, and that root (D-F17-83).
    asking: Option<(PathBuf, PathBuf)>,
}

impl<R: CommandRunner> ScheduledTask<R> {
    /// The tasks of `user` (`DOMAIN\name`), through `%SystemRoot%\System32\schtasks.exe`. The
    /// task document is written into `scratch` (the state root's `tmp/`) for `/Create` to read.
    pub fn new(runner: R, system_root: &Path, user: String, scratch: PathBuf) -> Self {
        Self {
            runner,
            schtasks: system_root.join("System32").join("schtasks.exe"),
            user,
            scratch,
            asking: None,
        }
    }

    /// A stop first asks the server of `root` to end in order, through `fire stop` of the
    /// program at `fire` (D-F17-83): ending the task ends the launcher and what it started at
    /// once, in no order.
    #[must_use]
    pub fn asking(mut self, fire: PathBuf, root: &Path) -> Self {
        self.asking = Some((fire, root.to_path_buf()));
        self
    }

    /// Asks the root's server to end in order, and waits for `fire stop` to return. What it
    /// answers is not read: no server, one that cannot be asked and one that does not end in
    /// time are all ended with the task, next.
    fn ask_in_order(&self) {
        if let Some((fire, root)) = &self.asking {
            let args = [
                OsString::from("stop"),
                OsString::from("--state-dir"),
                root.clone().into_os_string(),
            ];
            let _ = self.runner.run(fire, &args);
        }
    }

    fn run(&self, args: &[&str], reason: Reason) -> Result<super::Ran> {
        let tool = tool(&self.runner, &[&self.schtasks.to_string_lossy()])
            .ok_or_else(|| unavailable("this system has no schtasks.exe"))?;
        run_tool(&self.runner, &tool, args, reason)
    }

    fn query(&self) -> Result<Option<super::Ran>> {
        match self.run(
            &["/Query", "/TN", TASK_NAME, "/FO", "LIST", "/V"],
            Reason::ServiceNotRegistered,
        ) {
            Ok(ran) => Ok(Some(ran)),
            Err(UpdateError::Refused {
                reason: Reason::ServiceNotRegistered,
                ..
            }) => Ok(None),
            Err(other) => Err(other),
        }
    }
}

impl<R: CommandRunner> ServiceManager for ScheduledTask<R> {
    fn kind(&self) -> ServiceKind {
        ServiceKind::ScheduledTask
    }

    fn name(&self) -> &'static str {
        TASK_NAME
    }

    fn available(&self) -> Result<()> {
        if self.user.is_empty() {
            return Err(unavailable("the account's name is not known"));
        }
        tool(&self.runner, &[&self.schtasks.to_string_lossy()])
            .map(|_| ())
            .ok_or_else(|| unavailable("this system has no schtasks.exe"))
    }

    fn register(&self, program: &ServiceProgram) -> Result<()> {
        let document = self.scratch.join("ever-fire-task.xml");
        self.runner
            .write(&document, &utf16(&render(program, &self.user)))
            .map_err(|error| {
                UpdateError::refused(
                    Reason::ServiceRegisterFailed,
                    format!("{} cannot be written: {error}", document.display()),
                )
            })?;
        let path = document.to_string_lossy().into_owned();
        let created = self.run(
            &["/Create", "/TN", TASK_NAME, "/XML", &path, "/F"],
            Reason::ServiceRegisterFailed,
        );
        let _ = self.runner.remove(&document);
        created.map(|_| ())
    }

    fn unregister(&self) -> Result<()> {
        if self.query()?.is_none() {
            return Ok(());
        }
        let _ = self.run(&["/End", "/TN", TASK_NAME], Reason::ServiceStopTimeout);
        self.run(
            &["/Delete", "/TN", TASK_NAME, "/F"],
            Reason::ServiceRegisterFailed,
        )
        .map(|_| ())
    }

    fn start(&self) -> Result<()> {
        if self.query()?.is_none() {
            return Err(UpdateError::refused(
                Reason::ServiceNotRegistered,
                "the service is not registered; `fire service install` registers it",
            ));
        }
        self.run(&["/Run", "/TN", TASK_NAME], Reason::ServiceStartFailed)
            .map(|_| ())
    }

    fn stop(&self) -> Result<()> {
        // Only the registered service's server is asked: with no task, a `fire serve` somebody
        // started is theirs, and ending the task says that there is none.
        if self.asking.is_some() && self.query()?.is_some() {
            self.ask_in_order();
        }
        self.run(&["/End", "/TN", TASK_NAME], Reason::ServiceStopTimeout)
            .map(|_| ())
    }

    fn start_watchdog(&self, program: &ServiceProgram, sequence: u64) -> Result<()> {
        let name = watchdog_task(sequence);
        let document = self
            .scratch
            .join(format!("ever-fire-update-{sequence}.xml"));
        self.runner
            .write(&document, &utf16(&render_once(program, &self.user, &name)))
            .map_err(|error| {
                UpdateError::refused(
                    Reason::ServiceStartFailed,
                    format!("{} cannot be written: {error}", document.display()),
                )
            })?;
        let path = document.to_string_lossy().into_owned();
        let created = self.run(
            &["/Create", "/TN", &name, "/XML", &path, "/F"],
            Reason::ServiceStartFailed,
        );
        let _ = self.runner.remove(&document);
        created?;
        self.run(&["/Run", "/TN", &name], Reason::ServiceStartFailed)
            .map(|_| ())
    }

    fn end_watchdog(&self, sequence: u64) -> Result<()> {
        let name = watchdog_task(sequence);
        self.run(
            &["/Delete", "/TN", &name, "/F"],
            Reason::ServiceRegisterFailed,
        )
        .map(|_| ())
    }

    fn status(&self) -> Result<ServiceRegistration> {
        let mut status = match self.query()? {
            Some(ran) => {
                let mut status = parse_query(&ran.stdout);
                status.registered = true;
                status
            }
            None => ServiceRegistration::default(),
        };
        status.kind = Some(ServiceKind::ScheduledTask);
        status.name = Some(TASK_NAME.to_owned());
        Ok(status)
    }
}

/// `schtasks /Query /FO LIST /V` as a registration: `Status: Running`, `Last Result: 0`. The
/// task does not say its process; the server's `lock.json` does.
pub fn parse_query(text: &str) -> ServiceRegistration {
    let mut status = ServiceRegistration::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once(':') else {
            continue;
        };
        match key.trim() {
            "Status" => status.running = value.trim() == "Running",
            "Last Result" => status.last_exit = value.trim().parse().ok(),
            _ => {}
        }
    }
    status
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{Ran, ScriptedRunner};

    fn program() -> ServiceProgram {
        ServiceProgram::serve(
            PathBuf::from(r"C:\Users\you\AppData\Local\Programs\Ever Fire\fire-launch.exe"),
            false,
            None,
        )
    }

    /// `schtasks.exe` under `C:\Windows`, joined as the manager joins it on this system.
    fn exe() -> String {
        Path::new(r"C:\Windows")
            .join("System32")
            .join("schtasks.exe")
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn the_task_document_is_the_fixture_with_priority_5_and_the_launcher() {
        let fixture = include_bytes!("../../tests/fixtures/ever-fire-task.xml");
        let fixture = String::from_utf8_lossy(fixture).replace("\r\n", "\n");
        let rendered = render(&program(), r"DESK\you").replace("\r\n", "\n");
        assert_eq!(rendered, fixture);
        assert!(rendered.contains("<Priority>5</Priority>"));
        assert!(rendered.contains("fire-launch.exe</Command>"));
        let bytes = utf16("<a/>");
        assert_eq!(&bytes[..4], &[0xFF, 0xFE, b'<', 0]);
    }

    #[test]
    fn an_argument_with_a_space_or_a_quote_is_quoted_as_windows_reads_it() {
        assert_eq!(windows_quote("serve"), "serve");
        assert_eq!(windows_quote(r"C:\My Root"), r#""C:\My Root""#);
        assert_eq!(windows_quote(r"C:\dir\"), r"C:\dir\");
        assert_eq!(windows_quote(r"a b\"), r#""a b\\""#);
        assert_eq!(windows_quote(r#"say "hi""#), r#""say \"hi\"""#);
    }

    #[test]
    fn register_writes_the_document_creates_the_task_and_removes_the_document() {
        let runner = ScriptedRunner::new().with_tool(&exe());
        let manager = ScheduledTask::new(
            runner.clone(),
            Path::new(r"C:\Windows"),
            r"DESK\you".to_owned(),
            PathBuf::from(r"C:\state\tmp"),
        );
        manager.available().unwrap();
        manager.register(&program()).unwrap();
        manager.start().unwrap();
        manager.unregister().unwrap();
        let log: Vec<String> = runner
            .log()
            .iter()
            .map(|line| line.replace('/', "\\"))
            .collect();
        let exe = r"C:\Windows\System32\schtasks.exe";
        assert_eq!(
            log,
            [
                r"write C:\state\tmp\ever-fire-task.xml".to_owned(),
                format!(r"{exe} \Create \TN \Ever\Fire \XML C:\state\tmp\ever-fire-task.xml \F"),
                r"remove C:\state\tmp\ever-fire-task.xml".to_owned(),
                format!(r"{exe} \Query \TN \Ever\Fire \FO LIST \V"),
                format!(r"{exe} \Run \TN \Ever\Fire"),
                format!(r"{exe} \Query \TN \Ever\Fire \FO LIST \V"),
                format!(r"{exe} \End \TN \Ever\Fire"),
                format!(r"{exe} \Delete \TN \Ever\Fire \F"),
            ]
        );
    }

    /// D-F17-83 (A-F17-39): a stop asks the root's server to end in order, through `fire stop`
    /// of the program the manager was given, and then ends the task — whatever the asking came
    /// to: the server ended (0), none answered (40), it did not end in time (1), or `fire` was
    /// ended itself.
    #[test]
    fn a_stop_asks_the_server_to_end_in_order_and_then_ends_the_task() {
        let fire = r"C:\Programs\Ever Fire\fire.exe";
        for answered in [Some(0), Some(40), Some(1), None] {
            let runner = ScriptedRunner::new().with_tool(&exe()).answer(
                " stop ",
                Ran {
                    code: answered,
                    ..Ran::default()
                },
            );
            let manager = ScheduledTask::new(
                runner.clone(),
                Path::new(r"C:\Windows"),
                r"DESK\you".to_owned(),
                PathBuf::from(r"C:\state\tmp"),
            )
            .asking(PathBuf::from(fire), Path::new(r"C:\state"));
            manager.stop().unwrap();
            let log: Vec<String> = runner
                .log()
                .iter()
                .map(|line| line.replace('/', "\\"))
                .collect();
            assert_eq!(
                log,
                [
                    r"C:\Windows\System32\schtasks.exe \Query \TN \Ever\Fire \FO LIST \V"
                        .to_owned(),
                    format!(r"{fire} stop --state-dir C:\state"),
                    r"C:\Windows\System32\schtasks.exe \End \TN \Ever\Fire".to_owned(),
                ],
                "fire stop answered {answered:?}"
            );
        }
    }

    /// With no task registered nobody is asked: a `fire serve` somebody started by hand is
    /// not the service's to end.
    #[test]
    fn a_stop_with_no_task_registered_asks_nobody() {
        let runner = ScriptedRunner::new().with_tool(&exe()).answer(
            "/Query",
            Ran {
                code: Some(1),
                stderr: "ERROR: The system cannot find the file specified.".to_owned(),
                ..Ran::default()
            },
        );
        let manager = ScheduledTask::new(
            runner.clone(),
            Path::new(r"C:\Windows"),
            r"DESK\you".to_owned(),
            PathBuf::from(r"C:\state\tmp"),
        )
        .asking(
            PathBuf::from(r"C:\Programs\Ever Fire\fire.exe"),
            Path::new(r"C:\state"),
        );
        let _ = manager.stop();
        let log = runner.log();
        assert_eq!(log.len(), 2, "{log:?}");
        assert!(log[0].contains("/Query"), "{log:?}");
        assert!(log[1].ends_with(r"/End /TN \Ever\Fire"), "{log:?}");
    }

    /// A manager that was given no program to ask through ends the task and asks nothing.
    #[test]
    fn a_stop_with_nothing_to_ask_through_only_ends_the_task() {
        let runner = ScriptedRunner::new().with_tool(&exe());
        let manager = ScheduledTask::new(
            runner.clone(),
            Path::new(r"C:\Windows"),
            r"DESK\you".to_owned(),
            PathBuf::from(r"C:\state\tmp"),
        );
        manager.stop().unwrap();
        let log = runner.log();
        assert_eq!(log.len(), 1, "{log:?}");
        assert!(log[0].ends_with(r"/End /TN \Ever\Fire"), "{log:?}");
    }

    #[test]
    fn a_task_that_is_not_there_is_not_registered() {
        let runner = ScriptedRunner::new().with_tool(&exe()).answer(
            "/Query",
            Ran {
                code: Some(1),
                stderr: "ERROR: The system cannot find the file specified.".to_owned(),
                ..Ran::default()
            },
        );
        let manager = ScheduledTask::new(
            runner,
            Path::new(r"C:\Windows"),
            r"DESK\you".to_owned(),
            PathBuf::from(r"C:\t"),
        );
        assert!(!manager.status().unwrap().registered);
        assert_eq!(
            manager.start().unwrap_err().reason(),
            Some(Reason::ServiceNotRegistered)
        );
        manager.unregister().unwrap();
    }

    #[test]
    fn the_query_is_read_as_a_registration() {
        let status =
            parse_query("TaskName:      \\Ever\\Fire\nStatus:        Running\nLast Result:   0\n");
        assert!(status.running);
        assert_eq!(status.last_exit, Some(0));
        assert!(!parse_query("Status: Ready\n").running);
    }
}

#[cfg(test)]
mod watchdog_tests {
    use super::*;
    use crate::service::ScriptedRunner;

    fn launcher() -> ServiceProgram {
        ServiceProgram {
            program: PathBuf::from(r"C:\state\update\previous\0.7.0-edge.10\fire-launch.exe"),
            args: ["update", "watch", "--sequence", "12"]
                .map(str::to_owned)
                .to_vec(),
        }
    }

    #[test]
    fn the_watchdogs_task_has_its_own_name_no_trigger_and_no_restart() {
        let text = render_once(&launcher(), r"DESK\you", &watchdog_task(12));
        assert!(text.contains(r"<URI>\Ever\Fire update 12</URI>"), "{text}");
        assert!(text.contains("<Triggers />"), "{text}");
        assert!(!text.contains("LogonTrigger"), "{text}");
        assert!(!text.contains("RestartOnFailure"), "{text}");
        assert!(text.contains("<Arguments>update watch --sequence 12</Arguments>"));
        assert!(text.contains("<Priority>5</Priority>"));
    }

    #[test]
    fn the_watchdog_is_created_run_and_deleted_as_a_one_time_task() {
        let exe = Path::new(r"C:\Windows")
            .join("System32")
            .join("schtasks.exe")
            .to_string_lossy()
            .into_owned();
        let runner = ScriptedRunner::new().with_tool(&exe);
        let manager = ScheduledTask::new(
            runner.clone(),
            Path::new(r"C:\Windows"),
            r"DESK\you".to_owned(),
            PathBuf::from(r"C:\state\tmp"),
        );
        manager.start_watchdog(&launcher(), 12).unwrap();
        manager.end_watchdog(12).unwrap();
        let log: Vec<String> = runner
            .log()
            .iter()
            .map(|line| line.replace('/', "\\"))
            .collect();
        assert!(
            log[1].ends_with(
                r"\Create \TN \Ever\Fire update 12 \XML C:\state\tmp\ever-fire-update-12.xml \F"
            ),
            "{log:?}"
        );
        assert!(
            log[3].ends_with(r"\Run \TN \Ever\Fire update 12"),
            "{log:?}"
        );
        assert!(
            log[4].ends_with(r"\Delete \TN \Ever\Fire update 12 \F"),
            "{log:?}"
        );
    }

    /// D-F17-80 (A-F17-36): the task scheduler counts a task's restarts on failure nowhere it says, so the watchdog
    /// counts the exits it sees, with the probation's deadline behind them.
    #[test]
    fn the_task_scheduler_keeps_no_count_of_restarts() {
        assert_eq!(
            ScheduledTask::new(
                ScriptedRunner::new(),
                Path::new(r"C:\Windows"),
                r"DESK\you".to_owned(),
                PathBuf::from(r"C:\state\tmp"),
            )
            .restarts(),
            None
        );
    }
}
