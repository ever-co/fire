// SPDX-License-Identifier: Apache-2.0
//! Linux: a systemd user unit, `~/.config/systemd/user/ever-fire.service` (spec F17, D-F17-34), or
//! at system scope a system unit, `/etc/systemd/system/ever-fire.service`, run as root from boot
//! (D-F17-68).

use std::path::{Path, PathBuf};

use fire_types::{ServiceKind, ServiceRegistration, Timestamp};

use super::{
    CommandRunner, SYSTEMD_UNIT, ServiceManager, ServiceProgram, run_tool, tool, unavailable,
};
use crate::error::{Reason, Result, UpdateError};

/// Where `systemctl` is looked for, never through `PATH`.
const SYSTEMCTL: [&str; 2] = ["/usr/bin/systemctl", "/bin/systemctl"];
/// Where `systemd-run` is looked for.
const SYSTEMD_RUN: [&str; 2] = ["/usr/bin/systemd-run", "/bin/systemd-run"];
/// Where the system's manager reads the units an administrator adds (D-F17-68).
pub const SYSTEM_UNIT_DIR: &str = "/etc/systemd/system";

/// The unit file (D-F17-34): restarted on failure ten seconds later, wanted by the person's
/// default target.
pub fn render(program: &ServiceProgram) -> String {
    render_for(program, false)
}

/// The system unit (D-F17-68): the same service, run as root — there is no `User=` — from boot,
/// once the network is up, wanted by the multi-user target.
pub fn render_system(program: &ServiceProgram) -> String {
    render_for(program, true)
}

fn render_for(program: &ServiceProgram, system: bool) -> String {
    let mut exec = quote(&program.program.to_string_lossy());
    for arg in &program.args {
        exec.push(' ');
        exec.push_str(&quote(arg));
    }
    let (written_by, after, wanted_by) = if system {
        (
            "`fire service install --scope system`); `fire service uninstall --scope system`",
            "After=network-online.target\nWants=network-online.target\n",
            "multi-user.target",
        )
    } else {
        (
            "`fire service install`); `fire service uninstall`",
            "",
            "default.target",
        )
    };
    format!(
        "# Written by Ever Fire ({written_by} removes it.\n\
         [Unit]\n\
         Description=Ever Fire\n\
         {after}\
         \n\
         [Service]\n\
         Type=simple\n\
         ExecStart={exec}\n\
         Restart=on-failure\n\
         RestartSec=10\n\
         \n\
         [Install]\n\
         WantedBy={wanted_by}\n"
    )
}

/// One word of `ExecStart=`, quoted when it must be, with `%` doubled (a specifier otherwise).
fn quote(word: &str) -> String {
    let escaped = word.replace('%', "%%");
    if !escaped.is_empty()
        && escaped
            .chars()
            .all(|c| !c.is_whitespace() && !matches!(c, '"' | '\'' | '\\' | ';'))
    {
        return escaped;
    }
    let mut quoted = String::from('"');
    for c in escaped.chars() {
        if matches!(c, '"' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    quoted.push('"');
    quoted
}

/// A systemd manager: the person's own (`systemctl --user`), or at system scope the system's.
pub struct Systemd<R: CommandRunner> {
    runner: R,
    unit_dir: PathBuf,
    system: bool,
}

/// The systemd user manager of the person running Fire.
pub type SystemdUser<R> = Systemd<R>;

impl<R: CommandRunner> Systemd<R> {
    /// The person's manager, whose units live in `unit_dir` (`~/.config/systemd/user`).
    pub fn new(runner: R, unit_dir: PathBuf) -> Self {
        Self {
            runner,
            unit_dir,
            system: false,
        }
    }

    /// The system's manager, whose units an administrator adds in `/etc/systemd/system`
    /// (D-F17-68).
    pub fn system(runner: R) -> Self {
        Self {
            runner,
            unit_dir: PathBuf::from(SYSTEM_UNIT_DIR),
            system: true,
        }
    }

    /// The unit's path.
    pub fn unit_path(&self) -> PathBuf {
        self.unit_dir.join(SYSTEMD_UNIT)
    }

    fn systemctl(&self) -> Result<PathBuf> {
        tool(&self.runner, &SYSTEMCTL).ok_or_else(|| unavailable("this system has no systemctl"))
    }

    /// `systemctl [--user] <args>`.
    fn ctl(&self, args: &[&str], reason: Reason) -> Result<super::Ran> {
        let mut all = Vec::with_capacity(args.len() + 1);
        if !self.system {
            all.push("--user");
        }
        all.extend_from_slice(args);
        run_tool(&self.runner, &self.systemctl()?, &all, reason)
    }

    const fn kind_here(&self) -> ServiceKind {
        if self.system {
            ServiceKind::SystemdSystem
        } else {
            ServiceKind::SystemdUser
        }
    }
}

impl<R: CommandRunner> ServiceManager for Systemd<R> {
    fn kind(&self) -> ServiceKind {
        self.kind_here()
    }

    fn name(&self) -> &'static str {
        SYSTEMD_UNIT
    }

    fn available(&self) -> Result<()> {
        // A person's manager answers `show-environment`; over a bare SSH session with no user
        // manager it does not, nor does the system's in a container systemd did not boot.
        let system = self.system;
        self.ctl(&["show-environment"], Reason::ServiceManagerUnavailable)
            .map(|_| ())
            .map_err(|_| {
                unavailable(if system {
                    "this machine was not booted with systemd (a container, for one), so there is \
                     no system manager to register with; run `fire serve --scope system` under \
                     the machine's own supervisor instead"
                } else {
                    "this account has no systemd user manager (a session without one, such as \
                     some remote logins); run `fire serve` instead"
                })
            })
    }

    fn register(&self, program: &ServiceProgram) -> Result<()> {
        let path = self.unit_path();
        self.runner
            .write(&path, render_for(program, self.system).as_bytes())
            .map_err(|error| {
                UpdateError::refused(
                    Reason::ServiceRegisterFailed,
                    format!("{} cannot be written: {error}", path.display()),
                )
            })?;
        self.ctl(&["daemon-reload"], Reason::ServiceRegisterFailed)?;
        self.ctl(&["enable", SYSTEMD_UNIT], Reason::ServiceRegisterFailed)?;
        Ok(())
    }

    fn unregister(&self) -> Result<()> {
        let path = self.unit_path();
        if !self.runner.exists(&path) {
            return Ok(());
        }
        self.ctl(
            &["disable", "--now", SYSTEMD_UNIT],
            Reason::ServiceRegisterFailed,
        )?;
        self.runner.remove(&path).map_err(|error| {
            UpdateError::refused(
                Reason::ServiceRegisterFailed,
                format!("{} cannot be removed: {error}", path.display()),
            )
        })?;
        self.ctl(&["daemon-reload"], Reason::ServiceRegisterFailed)?;
        Ok(())
    }

    fn start(&self) -> Result<()> {
        if !self.runner.exists(&self.unit_path()) {
            return Err(not_registered(self.system));
        }
        self.ctl(&["start", SYSTEMD_UNIT], Reason::ServiceStartFailed)
            .map(|_| ())
    }

    fn stop(&self) -> Result<()> {
        self.ctl(&["stop", SYSTEMD_UNIT], Reason::ServiceStopTimeout)
            .map(|_| ())
    }

    fn start_watchdog(&self, program: &ServiceProgram, sequence: u64) -> Result<()> {
        // A transient unit of its own: not the service's, so stopping the service leaves it.
        let run = tool(&self.runner, &SYSTEMD_RUN)
            .ok_or_else(|| unavailable("this system has no systemd-run"))?;
        let unit = format!("--unit=ever-fire-update-{sequence}");
        let program_text = program.program.to_string_lossy().into_owned();
        let mut args = Vec::new();
        if !self.system {
            args.push("--user");
        }
        args.extend(["--collect", "--quiet", unit.as_str(), program_text.as_str()]);
        args.extend(program.args.iter().map(String::as_str));
        run_tool(&self.runner, &run, &args, Reason::ServiceStartFailed).map(|_| ())
    }

    fn restarts(&self) -> Option<u64> {
        // The restarts `Restart=` made (D-F17-80); a unit not loaded, or a systemd too old to say, says nothing.
        self.ctl(
            &["show", SYSTEMD_UNIT, "--property=NRestarts", "--value"],
            Reason::ServiceManagerUnavailable,
        )
        .ok()
        .and_then(|ran| ran.stdout.trim().parse().ok())
    }

    fn status(&self) -> Result<ServiceRegistration> {
        let registered = self.runner.exists(&self.unit_path());
        let ran = self.ctl(
            &[
                "show",
                SYSTEMD_UNIT,
                "--property=ActiveState,MainPID,ExecMainStatus,ActiveEnterTimestampMonotonic",
                "--timestamp=unix",
                "--property=ActiveEnterTimestamp",
            ],
            Reason::ServiceManagerUnavailable,
        )?;
        let mut status = parse_show(&ran.stdout);
        status.registered = registered;
        status.kind = Some(self.kind_here());
        status.name = Some(SYSTEMD_UNIT.to_owned());
        Ok(status)
    }
}

/// `systemctl [--user] show` as a registration: `running`, `pid`, `last_exit`, `since`.
pub fn parse_show(text: &str) -> ServiceRegistration {
    let mut status = ServiceRegistration::default();
    for line in text.lines() {
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        match key {
            "ActiveState" => status.running = value == "active" || value == "activating",
            "MainPID" => status.pid = value.parse().ok().filter(|pid: &u32| *pid != 0),
            "ExecMainStatus" => status.last_exit = value.parse().ok(),
            "ActiveEnterTimestamp" => {
                status.since = value
                    .strip_prefix('@')
                    .and_then(|seconds| seconds.parse::<i64>().ok())
                    .filter(|seconds| *seconds > 0)
                    .and_then(|seconds| Timestamp::from_unix_millis(seconds * 1000));
            }
            _ => {}
        }
    }
    if !status.running {
        status.pid = None;
        status.since = None;
    }
    status
}

fn not_registered(system: bool) -> UpdateError {
    UpdateError::refused(
        Reason::ServiceNotRegistered,
        if system {
            "the service is not registered; `fire service install --scope system` registers it"
        } else {
            "the service is not registered; `fire service install` registers it"
        },
    )
}

/// The folder a person's user units live in: `$XDG_CONFIG_HOME/systemd/user`, else
/// `~/.config/systemd/user`.
pub fn unit_dir(home: &Path, xdg_config_home: Option<&Path>) -> PathBuf {
    xdg_config_home
        .filter(|dir| dir.has_root())
        .map_or_else(|| home.join(".config"), Path::to_path_buf)
        .join("systemd")
        .join("user")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::service::{Ran, ScriptedRunner};

    fn program() -> ServiceProgram {
        ServiceProgram::serve(PathBuf::from("/home/you/.local/bin/fire"), false, None)
    }

    #[test]
    fn the_unit_is_the_fixture() {
        let fixture = include_str!("../../tests/fixtures/ever-fire.service");
        assert_eq!(render(&program()), fixture.replace("\r\n", "\n"));
    }

    #[test]
    fn the_system_unit_is_the_fixture() {
        let fixture = include_str!("../../tests/fixtures/ever-fire-system.service");
        let program =
            ServiceProgram::serve_system(PathBuf::from("/usr/local/bin/fire"), false, None);
        assert_eq!(render_system(&program), fixture.replace("\r\n", "\n"));
        // Root, from boot: no account is named, and the unit is wanted at boot, not at sign-in.
        let unit = render_system(&program);
        assert!(!unit.contains("User="), "{unit}");
        assert!(unit.contains("WantedBy=multi-user.target\n"), "{unit}");
    }

    #[test]
    fn a_path_with_a_space_or_a_percent_is_quoted() {
        let program = ServiceProgram::serve(
            PathBuf::from("/home/you/My Apps/Ever-Fire.AppImage"),
            true,
            Some(Path::new("/srv/100%")),
        );
        let unit = render(&program);
        assert!(
            unit.contains(
                "ExecStart=\"/home/you/My Apps/Ever-Fire.AppImage\" fire serve --service \
                 --state-dir /srv/100%%\n"
            ),
            "{unit}"
        );
    }

    fn runner() -> ScriptedRunner {
        ScriptedRunner::new().with_tool(SYSTEMCTL[0])
    }

    #[test]
    fn register_writes_the_unit_reloads_and_enables_and_unregister_takes_it_back() {
        let runner = runner();
        let manager = SystemdUser::new(
            runner.clone(),
            PathBuf::from("/home/you/.config/systemd/user"),
        );
        manager.available().unwrap();
        manager.register(&program()).unwrap();
        manager.start().unwrap();
        manager.unregister().unwrap();
        let log: Vec<String> = runner
            .log()
            .iter()
            .map(|line| line.replace('\\', "/"))
            .collect();
        assert_eq!(
            log,
            [
                "/usr/bin/systemctl --user show-environment",
                "write /home/you/.config/systemd/user/ever-fire.service",
                "/usr/bin/systemctl --user daemon-reload",
                "/usr/bin/systemctl --user enable ever-fire.service",
                "/usr/bin/systemctl --user start ever-fire.service",
                "/usr/bin/systemctl --user disable --now ever-fire.service",
                "remove /home/you/.config/systemd/user/ever-fire.service",
                "/usr/bin/systemctl --user daemon-reload",
            ]
        );
        assert!(manager.start().is_err());
    }

    /// D-F17-68: the system's manager, without `--user`, its unit in `/etc/systemd/system`, the
    /// unit written being the system one, and the kind the system kind.
    #[test]
    fn the_system_manager_registers_the_system_unit_without_user() {
        let runner = runner();
        let manager = Systemd::system(runner.clone());
        assert_eq!(manager.kind(), ServiceKind::SystemdSystem);
        let program =
            ServiceProgram::serve_system(PathBuf::from("/usr/local/bin/fire"), false, None);
        manager.available().unwrap();
        manager.register(&program).unwrap();
        let written = runner
            .file(Path::new("/etc/systemd/system/ever-fire.service"))
            .unwrap();
        assert_eq!(String::from_utf8(written).unwrap(), render_system(&program));
        manager.start().unwrap();
        let status = manager.status().unwrap();
        assert_eq!(status.kind, Some(ServiceKind::SystemdSystem));
        assert!(status.registered);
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
                "/usr/bin/systemctl show-environment",
                "write /etc/systemd/system/ever-fire.service",
                "/usr/bin/systemctl daemon-reload",
                "/usr/bin/systemctl enable ever-fire.service",
                "/usr/bin/systemctl start ever-fire.service",
                "/usr/bin/systemctl show ever-fire.service \
                 --property=ActiveState,MainPID,ExecMainStatus,ActiveEnterTimestampMonotonic \
                 --timestamp=unix --property=ActiveEnterTimestamp",
                "/usr/bin/systemctl stop ever-fire.service",
                "/usr/bin/systemctl disable --now ever-fire.service",
                "remove /etc/systemd/system/ever-fire.service",
                "/usr/bin/systemctl daemon-reload",
            ]
        );
        assert_eq!(
            runner.file(Path::new("/etc/systemd/system/ever-fire.service")),
            None
        );
    }

    #[test]
    fn no_user_manager_is_unavailable_and_a_failed_start_says_so() {
        let runner = ScriptedRunner::new().answer(
            "show-environment",
            Ran {
                code: Some(1),
                stderr: "Failed to connect to bus".to_owned(),
                ..Ran::default()
            },
        );
        let manager = SystemdUser::new(runner.with_tool(SYSTEMCTL[0]), PathBuf::from("/u"));
        assert_eq!(
            manager.available().unwrap_err().reason(),
            Some(Reason::ServiceManagerUnavailable)
        );
        let runner = ScriptedRunner::new().answer(
            "start",
            Ran {
                code: Some(1),
                ..Ran::default()
            },
        );
        let manager = SystemdUser::new(runner.with_tool(SYSTEMCTL[0]), PathBuf::from("/u"));
        manager.register(&program()).unwrap();
        assert_eq!(
            manager.start().unwrap_err().reason(),
            Some(Reason::ServiceStartFailed)
        );
    }

    /// A container systemd did not boot has no system manager: unavailable, before anything is
    /// written.
    #[test]
    fn a_machine_systemd_did_not_boot_has_no_system_manager() {
        let runner = ScriptedRunner::new()
            .answer(
                "show-environment",
                Ran {
                    code: Some(1),
                    stderr: "System has not been booted with systemd as init system".to_owned(),
                    ..Ran::default()
                },
            )
            .with_tool(SYSTEMCTL[1]);
        let manager = Systemd::system(runner.clone());
        let refused = manager.available().unwrap_err();
        assert_eq!(refused.reason(), Some(Reason::ServiceManagerUnavailable));
        assert!(refused.to_string().contains("--scope system"), "{refused}");
        assert_eq!(runner.log(), ["/bin/systemctl show-environment"]);
    }

    /// D-F17-80 (A-F17-36): the restarts `Restart=` made are systemd's own `NRestarts`; a systemd that
    /// says nothing gives no count.
    #[test]
    fn the_restarts_are_systemds_own_count() {
        let counting = runner().answer(
            "--property=NRestarts",
            Ran {
                code: Some(0),
                stdout: "3\n".to_owned(),
                ..Ran::default()
            },
        );
        let manager = SystemdUser::new(counting.clone(), PathBuf::from("/u"));
        assert_eq!(manager.restarts(), Some(3));
        assert!(
            counting
                .log()
                .iter()
                .any(|line| line.ends_with("show ever-fire.service --property=NRestarts --value")),
            "{:?}",
            counting.log()
        );
        assert_eq!(
            SystemdUser::new(runner(), PathBuf::from("/u")).restarts(),
            None
        );
    }

    #[test]
    fn show_is_read_as_a_registration() {
        let running = parse_show(
            "ActiveState=active\nMainPID=4242\nExecMainStatus=0\nActiveEnterTimestamp=@1794571200\n",
        );
        assert!(running.running);
        assert_eq!(running.pid, Some(4242));
        assert_eq!(running.last_exit, Some(0));
        assert_eq!(
            running.since.map(|t| t.to_string()).as_deref(),
            Some("2026-11-13T12:00:00.000Z")
        );
        let failed = parse_show("ActiveState=failed\nMainPID=0\nExecMainStatus=3\n");
        assert!(!failed.running);
        assert_eq!(failed.pid, None);
        assert_eq!(failed.last_exit, Some(3));
    }

    #[test]
    fn the_unit_folder_follows_xdg_config_home() {
        assert_eq!(
            unit_dir(Path::new("/home/you"), None),
            Path::new("/home/you/.config/systemd/user")
        );
        assert_eq!(
            unit_dir(Path::new("/home/you"), Some(Path::new("/cfg"))),
            Path::new("/cfg/systemd/user")
        );
        assert_eq!(
            unit_dir(Path::new("/home/you"), Some(Path::new("relative"))),
            Path::new("/home/you/.config/systemd/user")
        );
    }
}

#[cfg(test)]
mod watchdog_tests {
    use super::*;
    use crate::service::ScriptedRunner;

    fn watch() -> ServiceProgram {
        ServiceProgram {
            program: PathBuf::from("/s/update/previous/0.7.0-edge.10/fire"),
            args: ["update", "watch", "--sequence", "12"]
                .map(str::to_owned)
                .to_vec(),
        }
    }

    #[test]
    fn the_watchdog_runs_as_a_transient_unit_of_its_own() {
        let runner = ScriptedRunner::new().with_tool(SYSTEMD_RUN[0]);
        let manager = SystemdUser::new(runner.clone(), PathBuf::from("/u"));
        manager.start_watchdog(&watch(), 12).unwrap();
        let log: Vec<String> = runner.log().iter().map(|l| l.replace('\\', "/")).collect();
        assert_eq!(
            log,
            [
                "/usr/bin/systemd-run --user --collect --quiet --unit=ever-fire-update-12 \
              /s/update/previous/0.7.0-edge.10/fire update watch --sequence 12"
            ]
        );
    }

    /// At system scope the watchdog is a transient unit of the system's manager.
    #[test]
    fn the_system_watchdog_is_a_transient_unit_of_the_system_manager() {
        let runner = ScriptedRunner::new().with_tool(SYSTEMD_RUN[0]);
        let manager = Systemd::system(runner.clone());
        manager.start_watchdog(&watch(), 12).unwrap();
        let log: Vec<String> = runner.log().iter().map(|l| l.replace('\\', "/")).collect();
        assert_eq!(
            log,
            [
                "/usr/bin/systemd-run --collect --quiet --unit=ever-fire-update-12 \
              /s/update/previous/0.7.0-edge.10/fire update watch --sequence 12"
            ]
        );
    }
}
