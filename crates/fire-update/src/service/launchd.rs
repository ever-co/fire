// SPDX-License-Identifier: Apache-2.0
//! macOS: a launchd agent, `~/Library/LaunchAgents/co.ever.fire.plist` (spec F17, D-F17-34), or at
//! system scope a launchd daemon, `/Library/LaunchDaemons/co.ever.fire.plist`, run as root from
//! boot (D-F17-68).

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fire_types::{ServiceKind, ServiceRegistration};

use super::{
    CommandRunner, LAUNCHD_LABEL, ServiceManager, ServiceProgram, run_tool, tool, unavailable,
};
use crate::error::{Reason, Result, UpdateError};

/// Where `launchctl` is, never through `PATH`.
const LAUNCHCTL: [&str; 1] = ["/bin/launchctl"];
/// Where the system's daemons are read from (D-F17-68).
pub const DAEMONS_DIR: &str = "/Library/LaunchDaemons";

/// The property list (D-F17-34): started at load, kept alive unless it exited with success,
/// throttled to ten seconds, an interactive process so inference is not throttled as background
/// work, and abandoning its process group so a watchdog it starts outlives it (D-F17-41).
pub fn render(program: &ServiceProgram) -> String {
    render_for(program, false)
}

/// The daemon's property list (D-F17-68): the agent's keys, read by the system's launchd, run as
/// root because it names no `UserName`.
pub fn render_daemon(program: &ServiceProgram) -> String {
    render_for(program, true)
}

fn render_for(program: &ServiceProgram, daemon: bool) -> String {
    let mut arguments = format!(
        "    <string>{}</string>\n",
        escape(&program.program.to_string_lossy())
    );
    for arg in &program.args {
        let _ = writeln!(arguments, "    <string>{}</string>", escape(arg));
    }
    let written_by = if daemon {
        "`fire service install --scope system`); `fire service uninstall --scope system`"
    } else {
        "`fire service install`); `fire service uninstall`"
    };
    format!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n\
         <!DOCTYPE plist PUBLIC \"-//Apple//DTD PLIST 1.0//EN\" \
         \"http://www.apple.com/DTDs/PropertyList-1.0.dtd\">\n\
         <!-- Written by Ever Fire ({written_by} removes it. -->\n\
         <plist version=\"1.0\">\n\
         <dict>\n\
         \x20 <key>Label</key>\n\
         \x20 <string>{LAUNCHD_LABEL}</string>\n\
         \x20 <key>ProgramArguments</key>\n\
         \x20 <array>\n\
         {arguments}\
         \x20 </array>\n\
         \x20 <key>RunAtLoad</key>\n\
         \x20 <true/>\n\
         \x20 <key>KeepAlive</key>\n\
         \x20 <dict>\n\
         \x20   <key>SuccessfulExit</key>\n\
         \x20   <false/>\n\
         \x20 </dict>\n\
         \x20 <key>ThrottleInterval</key>\n\
         \x20 <integer>10</integer>\n\
         \x20 <key>ProcessType</key>\n\
         \x20 <string>Interactive</string>\n\
         \x20 <key>AbandonProcessGroup</key>\n\
         \x20 <true/>\n\
         </dict>\n\
         </plist>\n"
    )
}

/// Text for an XML element.
pub(crate) fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// Which launchd domain the service is in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Domain {
    /// A person's graphical session: an agent.
    Gui(u32),
    /// The system's: a daemon.
    System,
}

/// A launchd service: a person's agent, or at system scope the system's daemon.
pub struct Launchd<R: CommandRunner> {
    runner: R,
    dir: PathBuf,
    domain: Domain,
}

/// The person's launchd agents.
pub type LaunchdAgent<R> = Launchd<R>;

impl<R: CommandRunner> Launchd<R> {
    /// The agent of the person `uid`, whose agents live in `agents_dir`
    /// (`~/Library/LaunchAgents`).
    pub fn new(runner: R, agents_dir: PathBuf, uid: u32) -> Self {
        Self {
            runner,
            dir: agents_dir,
            domain: Domain::Gui(uid),
        }
    }

    /// The system's daemon, its property list in `/Library/LaunchDaemons` (D-F17-68).
    pub fn daemon(runner: R) -> Self {
        Self {
            runner,
            dir: PathBuf::from(DAEMONS_DIR),
            domain: Domain::System,
        }
    }

    /// The property list's path.
    pub fn plist_path(&self) -> PathBuf {
        self.dir.join(format!("{LAUNCHD_LABEL}.plist"))
    }

    fn domain(&self) -> String {
        match self.domain {
            Domain::Gui(uid) => format!("gui/{uid}"),
            Domain::System => "system".to_owned(),
        }
    }

    fn target(&self) -> String {
        format!("{}/{LAUNCHD_LABEL}", self.domain())
    }

    const fn kind_here(&self) -> ServiceKind {
        match self.domain {
            Domain::Gui(_) => ServiceKind::LaunchdAgent,
            Domain::System => ServiceKind::LaunchdDaemon,
        }
    }

    fn launchctl(&self) -> Result<PathBuf> {
        tool(&self.runner, &LAUNCHCTL).ok_or_else(|| unavailable("this system has no launchctl"))
    }

    fn ctl(&self, args: &[&str], reason: Reason) -> Result<super::Ran> {
        run_tool(&self.runner, &self.launchctl()?, args, reason)
    }

    fn loaded(&self) -> Result<Option<super::Ran>> {
        let target = self.target();
        match self.ctl(&["print", &target], Reason::ServiceManagerUnavailable) {
            Ok(ran) => Ok(Some(ran)),
            Err(UpdateError::Refused {
                reason: Reason::ServiceManagerUnavailable,
                ..
            }) => Ok(None),
            Err(other) => Err(other),
        }
    }
}

impl<R: CommandRunner> ServiceManager for Launchd<R> {
    fn kind(&self) -> ServiceKind {
        self.kind_here()
    }

    fn name(&self) -> &'static str {
        LAUNCHD_LABEL
    }

    fn available(&self) -> Result<()> {
        // The person's graphical domain exists while they are signed in at the screen; over SSH
        // alone it does not, and an agent cannot be bootstrapped into it. The system's domain is
        // always there.
        let domain = self.domain();
        let daemon = self.domain == Domain::System;
        self.ctl(&["print", &domain], Reason::ServiceManagerUnavailable)
            .map(|_| ())
            .map_err(|_| {
                unavailable(if daemon {
                    "launchd did not answer for the system domain"
                } else {
                    "this account has no graphical launchd session to register an agent in (a \
                     remote login without one); run `fire serve` instead"
                })
            })
    }

    fn register(&self, program: &ServiceProgram) -> Result<()> {
        // Replaced, not added to: a loaded service is booted out first.
        if self.loaded()?.is_some() {
            let target = self.target();
            self.ctl(&["bootout", &target], Reason::ServiceRegisterFailed)?;
        }
        let path = self.plist_path();
        self.runner
            .write(
                &path,
                render_for(program, self.domain == Domain::System).as_bytes(),
            )
            .map_err(|error| {
                UpdateError::refused(
                    Reason::ServiceRegisterFailed,
                    format!("{} cannot be written: {error}", path.display()),
                )
            })?;
        let domain = self.domain();
        let plist = path.to_string_lossy().into_owned();
        self.ctl(
            &["bootstrap", &domain, &plist],
            Reason::ServiceRegisterFailed,
        )?;
        Ok(())
    }

    fn unregister(&self) -> Result<()> {
        if self.loaded()?.is_some() {
            let target = self.target();
            self.ctl(&["bootout", &target], Reason::ServiceRegisterFailed)?;
        }
        let path = self.plist_path();
        self.runner.remove(&path).map_err(|error| {
            UpdateError::refused(
                Reason::ServiceRegisterFailed,
                format!("{} cannot be removed: {error}", path.display()),
            )
        })
    }

    fn start(&self) -> Result<()> {
        if !self.runner.exists(&self.plist_path()) {
            return Err(UpdateError::refused(
                Reason::ServiceNotRegistered,
                if self.domain == Domain::System {
                    "the service is not registered; `fire service install --scope system` \
                     registers it"
                } else {
                    "the service is not registered; `fire service install` registers it"
                },
            ));
        }
        let target = self.target();
        self.ctl(&["kickstart", &target], Reason::ServiceStartFailed)
            .map(|_| ())
    }

    fn stop(&self) -> Result<()> {
        // `kill` stops the process; `KeepAlive` does not start it again after a signal it asked
        // for, because the exit is then not a failure of the program's.
        let target = self.target();
        self.ctl(&["kill", "SIGTERM", &target], Reason::ServiceStopTimeout)
            .map(|_| ())
    }

    fn start_watchdog(&self, program: &ServiceProgram, sequence: u64) -> Result<()> {
        // A session of its own: the service abandons its process group (D-F17-34), so the
        // watchdog outlives the service it stops.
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

    fn restarts(&self) -> Option<u64> {
        // How many times launchd has run the job (D-F17-80): `KeepAlive` runs it again after it ends.
        self.loaded()
            .ok()
            .flatten()
            .and_then(|ran| parse_runs(&ran.stdout))
    }

    fn status(&self) -> Result<ServiceRegistration> {
        let registered = self.runner.exists(&self.plist_path());
        let mut status = match self.loaded()? {
            Some(ran) => parse_print(&ran.stdout),
            None => ServiceRegistration::default(),
        };
        status.registered = registered;
        status.kind = Some(self.kind_here());
        status.name = Some(LAUNCHD_LABEL.to_owned());
        Ok(status)
    }
}

/// `launchctl print <domain>/co.ever.fire` as a registration.
pub fn parse_print(text: &str) -> ServiceRegistration {
    let mut status = ServiceRegistration::default();
    for line in text.lines() {
        let Some((key, value)) = line.trim().split_once(" = ") else {
            continue;
        };
        match key {
            "state" => status.running = value == "running",
            "pid" => status.pid = value.trim().parse().ok(),
            "last exit code" => status.last_exit = value.trim().parse().ok(),
            _ => {}
        }
    }
    if !status.running {
        status.pid = None;
    }
    status
}

/// The `runs = <n>` line of `launchctl print`: how many times launchd has run the job (D-F17-80).
pub fn parse_runs(text: &str) -> Option<u64> {
    text.lines().find_map(|line| {
        let (key, value) = line.trim().split_once(" = ")?;
        (key == "runs").then(|| value.trim().parse().ok()).flatten()
    })
}

/// The folder a person's agents live in: `~/Library/LaunchAgents`.
pub fn agents_dir(home: &Path) -> PathBuf {
    home.join("Library").join("LaunchAgents")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{Ran, ScriptedRunner};

    fn program() -> ServiceProgram {
        ServiceProgram::serve(
            PathBuf::from("/Applications/Ever Fire.app/Contents/MacOS/fire"),
            false,
            None,
        )
    }

    #[test]
    fn the_property_list_is_the_fixture() {
        let fixture = include_str!("../../tests/fixtures/co.ever.fire.plist");
        assert_eq!(render(&program()), fixture.replace("\r\n", "\n"));
    }

    #[test]
    fn the_daemons_property_list_is_the_fixture() {
        let fixture = include_str!("../../tests/fixtures/co.ever.fire-daemon.plist");
        let program =
            ServiceProgram::serve_system(PathBuf::from("/usr/local/bin/fire"), false, None);
        let daemon = render_daemon(&program);
        assert_eq!(daemon, fixture.replace("\r\n", "\n"));
        assert!(!daemon.contains("UserName"), "root: no account is named");
    }

    #[test]
    fn register_boots_out_a_loaded_agent_then_bootstraps_the_new_one() {
        let runner = ScriptedRunner::new().with_tool(LAUNCHCTL[0]);
        let manager = LaunchdAgent::new(
            runner.clone(),
            PathBuf::from("/Users/you/Library/LaunchAgents"),
            501,
        );
        manager.available().unwrap();
        manager.register(&program()).unwrap();
        manager.start().unwrap();
        manager.stop().unwrap();
        let log: Vec<String> = runner
            .log()
            .iter()
            .map(|line| line.replace('\\', "/"))
            .collect();
        assert_eq!(
            log,
            [
                "/bin/launchctl print gui/501",
                "/bin/launchctl print gui/501/co.ever.fire",
                "/bin/launchctl bootout gui/501/co.ever.fire",
                "write /Users/you/Library/LaunchAgents/co.ever.fire.plist",
                "/bin/launchctl bootstrap gui/501 /Users/you/Library/LaunchAgents/co.ever.fire.plist",
                "/bin/launchctl kickstart gui/501/co.ever.fire",
                "/bin/launchctl kill SIGTERM gui/501/co.ever.fire",
            ]
        );
    }

    /// D-F17-68: the daemon is bootstrapped into the system domain from `/Library/LaunchDaemons`,
    /// and its kind is the daemon's.
    #[test]
    fn the_daemon_is_bootstrapped_into_the_system_domain() {
        let runner = ScriptedRunner::new().with_tool(LAUNCHCTL[0]);
        let manager = Launchd::daemon(runner.clone());
        assert_eq!(manager.kind(), ServiceKind::LaunchdDaemon);
        let program =
            ServiceProgram::serve_system(PathBuf::from("/usr/local/bin/fire"), false, None);
        manager.available().unwrap();
        manager.register(&program).unwrap();
        assert_eq!(
            runner
                .file(Path::new("/Library/LaunchDaemons/co.ever.fire.plist"))
                .map(String::from_utf8)
                .unwrap()
                .unwrap(),
            render_daemon(&program)
        );
        manager.start().unwrap();
        manager.stop().unwrap();
        manager.unregister().unwrap();
        let log: Vec<String> = runner
            .log()
            .iter()
            .map(|line| line.replace('\\', "/"))
            .collect();
        assert_eq!(
            log,
            [
                "/bin/launchctl print system",
                "/bin/launchctl print system/co.ever.fire",
                "/bin/launchctl bootout system/co.ever.fire",
                "write /Library/LaunchDaemons/co.ever.fire.plist",
                "/bin/launchctl bootstrap system /Library/LaunchDaemons/co.ever.fire.plist",
                "/bin/launchctl kickstart system/co.ever.fire",
                "/bin/launchctl kill SIGTERM system/co.ever.fire",
                "/bin/launchctl print system/co.ever.fire",
                "/bin/launchctl bootout system/co.ever.fire",
                "remove /Library/LaunchDaemons/co.ever.fire.plist",
            ]
        );
    }

    #[test]
    fn no_graphical_session_is_unavailable() {
        let runner = ScriptedRunner::new().with_tool(LAUNCHCTL[0]).answer(
            "print gui/501",
            Ran {
                code: Some(113),
                ..Ran::default()
            },
        );
        let manager = LaunchdAgent::new(runner, PathBuf::from("/a"), 501);
        assert_eq!(
            manager.available().unwrap_err().reason(),
            Some(Reason::ServiceManagerUnavailable)
        );
    }

    #[test]
    fn print_is_read_as_a_registration() {
        let text = "gui/501/co.ever.fire = {\n\tactive count = 1\n\tstate = running\n\tpid = 812\n\tlast exit code = 0\n}\n";
        let status = parse_print(text);
        assert!(status.running);
        assert_eq!(status.pid, Some(812));
        assert_eq!(status.last_exit, Some(0));
        let stopped = parse_print("\tstate = not running\n\tlast exit code = 5\n");
        assert!(!stopped.running);
        assert_eq!(stopped.last_exit, Some(5));
    }

    /// D-F17-80 (A-F17-36): how many times launchd has run the job is its `runs`, read through
    /// `launchctl print`; a job it does not know gives no count.
    #[test]
    fn the_restarts_are_launchds_runs() {
        assert_eq!(
            parse_runs("\tstate = running\n\truns = 4\n\tpid = 812\n"),
            Some(4)
        );
        assert_eq!(parse_runs("\tstate = running\n"), None);
        let runner = ScriptedRunner::new().with_tool(LAUNCHCTL[0]).answer(
            "print",
            Ran {
                code: Some(0),
                stdout: "system/co.ever.fire = {\n\truns = 7\n}\n".to_owned(),
                ..Ran::default()
            },
        );
        assert_eq!(Launchd::daemon(runner).restarts(), Some(7));
    }
}

#[cfg(test)]
mod watchdog_tests {
    use super::*;
    use crate::service::ScriptedRunner;

    #[test]
    fn the_watchdog_is_started_in_a_session_of_its_own() {
        let runner = ScriptedRunner::new().with_tool(LAUNCHCTL[0]);
        let manager = LaunchdAgent::new(runner.clone(), PathBuf::from("/a"), 501);
        let program = ServiceProgram {
            program: PathBuf::from("/s/update/previous/0.7.0-edge.10/fire"),
            args: ["update", "watch"].map(str::to_owned).to_vec(),
        };
        manager.start_watchdog(&program, 12).unwrap();
        let log: Vec<String> = runner.log().iter().map(|l| l.replace('\\', "/")).collect();
        assert_eq!(
            log,
            ["spawn /s/update/previous/0.7.0-edge.10/fire update watch"]
        );
    }
}
