// SPDX-License-Identifier: Apache-2.0
//! The system layer on Linux (spec F04, D-F04-81 … D-F04-84). Compiled for the two Linux
//! targets; run by no test on the build machine (D-F04-96).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::time::Duration;

use fire_types::recipe::{OsSetting, Package, PkgManager, SettingValue};

use super::{output, read_text, succeed, with_line, within, write_text};
use crate::system::{InstallerFormat, SettingRef, SysError, System};

/// The name of every file Fire owns in a system's drop-in folders.
const OWN: &str = "90-ever-fire.conf";

/// The real system, on Linux.
#[derive(Debug, Default)]
pub struct Linux;

fn text(value: &SettingValue, yes: &str, no: &str) -> String {
    match value {
        SettingValue::Bool(true) => yes.to_owned(),
        SettingValue::Bool(false) => no.to_owned(),
        SettingValue::Int(number) => number.to_string(),
        SettingValue::Text(text) => text.clone(),
    }
}

fn exists(program: &str) -> bool {
    Path::new(program).exists()
}

/// Where a setting's line lives, and how its line is spelled.
struct Place {
    file: PathBuf,
    /// Whether a line of the file is this setting's.
    prefix: String,
    /// The line for a value.
    line: fn(&SettingRef, &str) -> String,
    /// What the line holds after the prefix, as the value.
    running: Option<PathBuf>,
}

fn place(setting: &SettingRef) -> Result<Place, SysError> {
    let not_here = || SysError::NotHere(format!("a `{:?}` setting on Linux", setting.setting));
    Ok(match setting.setting {
        OsSetting::Sysctl => Place {
            file: PathBuf::from("/etc/sysctl.d").join(OWN),
            prefix: format!("{} = ", setting.key),
            line: |setting, value| format!("{} = {value}", setting.key),
            running: Some(PathBuf::from("/proc/sys").join(setting.key.replace('.', "/"))),
        },
        OsSetting::KernelModuleOption => {
            let (module, param) = setting.key.split_once('.').ok_or_else(not_here)?;
            Place {
                file: PathBuf::from("/etc/modprobe.d").join(OWN),
                prefix: format!("options {module} {param}="),
                line: |setting, value| {
                    let (module, param) = setting.key.split_once('.').unwrap_or_default();
                    format!("options {module} {param}={value}")
                },
                running: None,
            }
        }
        OsSetting::SystemdDropin => {
            let mut parts = setting.key.splitn(3, '/');
            let (Some(unit), Some(_), Some(option)) = (parts.next(), parts.next(), parts.next())
            else {
                return Err(not_here());
            };
            Place {
                file: PathBuf::from("/etc/systemd/system")
                    .join(format!("{unit}.d"))
                    .join(OWN),
                prefix: format!("{option}="),
                line: |setting, value| {
                    let option = setting.key.rsplit('/').next().unwrap_or_default();
                    format!("{option}={value}")
                },
                running: None,
            }
        }
        OsSetting::UserEnv => {
            let home = std::env::var_os("HOME").ok_or_else(not_here)?;
            Place {
                file: PathBuf::from(home).join(".config/environment.d").join(OWN),
                prefix: format!("{}=", setting.key),
                line: |setting, value| format!("{}={value}", setting.key),
                running: None,
            }
        }
        _ => return Err(not_here()),
    })
}

impl Linux {
    fn rpm_manager() -> Option<PkgManager> {
        if exists("/usr/bin/dnf") {
            Some(PkgManager::Dnf)
        } else if exists("/usr/bin/zypper") {
            Some(PkgManager::Zypper)
        } else {
            None
        }
    }

    fn listed(manager: PkgManager, names: &[String]) -> Result<BTreeMap<String, String>, SysError> {
        let mut args: Vec<&str> = Vec::new();
        let program = match manager {
            PkgManager::Apt => {
                args.extend(["-W", "-f=${Package}\t${Version}\t${db:Status-Abbrev}\n"]);
                if !names.is_empty() {
                    args.push("--");
                }
                "dpkg-query"
            }
            PkgManager::Dnf | PkgManager::Zypper => {
                args.extend(["-q", "--qf", "%{NAME}\t%{VERSION}-%{RELEASE}\tii\n"]);
                if names.is_empty() {
                    args.push("-a");
                }
                "rpm"
            }
            _ => {
                return Err(SysError::NotHere(
                    "this package manager on Linux".to_owned(),
                ));
            }
        };
        args.extend(names.iter().map(String::as_str));
        // Both tools end with a failure when a named package is not installed; what they
        // printed for the others is still the answer.
        let done = output(program, &args)?;
        Ok(String::from_utf8_lossy(&done.stdout)
            .lines()
            .filter_map(|line| {
                let mut fields = line.split('\t');
                let (name, version, status) = (fields.next()?, fields.next()?, fields.next()?);
                status
                    .starts_with("ii")
                    .then(|| (name.to_owned(), version.to_owned()))
            })
            .collect())
    }
}

impl System for Linux {
    fn installed(
        &self,
        manager: PkgManager,
        names: &[String],
    ) -> Result<BTreeMap<String, Option<String>>, SysError> {
        let listed = Self::listed(manager, names)?;
        Ok(names
            .iter()
            .map(|name| (name.clone(), listed.get(name).cloned()))
            .collect())
    }

    fn installed_all(&self, manager: PkgManager) -> Result<BTreeMap<String, String>, SysError> {
        Self::listed(manager, &[])
    }

    fn file_manager(&self, format: InstallerFormat) -> Result<PkgManager, SysError> {
        match format {
            InstallerFormat::Deb if exists("/usr/bin/apt-get") => Ok(PkgManager::Apt),
            InstallerFormat::Rpm => Self::rpm_manager()
                .ok_or_else(|| SysError::NotHere("a manager for an RPM package".to_owned())),
            _ => Err(SysError::NotHere("a manager for this file".to_owned())),
        }
    }

    fn setting(&self, setting: &SettingRef) -> Result<Option<SettingValue>, SysError> {
        if setting.setting == OsSetting::PowerPlan {
            let plan = succeed("powerprofilesctl", &["get"])?;
            return Ok(Some(SettingValue::Text(
                match plan.trim() {
                    "power-saver" => "power_saver",
                    other => other,
                }
                .to_owned(),
            )));
        }
        let place = place(setting)?;
        if let Some(running) = &place.running {
            return Ok(read_text(running)?.map(|value| SettingValue::Text(value.trim().to_owned())));
        }
        Ok(read_text(&place.file)?.and_then(|text| {
            text.lines()
                .find_map(|line| line.strip_prefix(place.prefix.as_str()))
                .map(|value| SettingValue::Text(value.trim().to_owned()))
        }))
    }

    fn member(&self, group: &str, account: &str) -> Result<bool, SysError> {
        let groups = succeed("id", &["-nG", account])?;
        Ok(groups.split_whitespace().any(|found| found == group))
    }

    fn lingering(&self, account: &str) -> Result<Option<bool>, SysError> {
        let printed = output("loginctl", &["show-user", account, "--property=Linger"])?;
        Ok(crate::system::linger_of(&String::from_utf8_lossy(
            &printed.stdout,
        )))
    }

    /// The firewall rule of D-F10-68 is Windows' only: elsewhere the kernel's rules or a
    /// profile keep an engine off the network, without an administrator.
    fn firewall_rule(&self, _name: &str) -> Result<Option<String>, SysError> {
        Err(SysError::NotHere("a firewall rule".to_owned()))
    }

    fn add_firewall_rule(
        &mut self,
        _name: &str,
        _program: &std::path::Path,
    ) -> Result<(), SysError> {
        Err(SysError::NotHere("a firewall rule".to_owned()))
    }

    fn remove_firewall_rule(&mut self, _name: &str) -> Result<(), SysError> {
        Err(SysError::NotHere("a firewall rule".to_owned()))
    }

    fn boot(&self) -> Result<String, SysError> {
        read_text(Path::new("/proc/sys/kernel/random/boot_id"))?
            .map(|id| id.trim().to_owned())
            .ok_or_else(|| SysError::NotHere("the boot's identity".to_owned()))
    }

    fn install(&mut self, manager: PkgManager, packages: &[Package]) -> Result<(), SysError> {
        let pinned: Vec<String> = packages
            .iter()
            .map(|package| match manager {
                PkgManager::Dnf => format!("{}-{}", package.name, package.version),
                _ => format!("{}={}", package.name, package.version),
            })
            .collect();
        let mut args: Vec<&str> = match manager {
            PkgManager::Apt => vec!["install", "--yes", "--no-install-recommends", "--"],
            PkgManager::Dnf => vec!["install", "--assumeyes", "--"],
            PkgManager::Zypper => vec!["--non-interactive", "install", "--"],
            _ => {
                return Err(SysError::NotHere(
                    "this package manager on Linux".to_owned(),
                ));
            }
        };
        args.extend(pinned.iter().map(String::as_str));
        let program = match manager {
            PkgManager::Apt => "apt-get",
            PkgManager::Dnf => "dnf",
            _ => "zypper",
        };
        let done = super::command(program)
            .args(&args)
            .env("DEBIAN_FRONTEND", "noninteractive")
            .status()
            .map_err(|error| SysError::NotHere(format!("{program}: {error}")))?;
        if !done.success() {
            return Err(SysError::Refused {
                what: program.to_owned(),
                exit: done.code(),
            });
        }
        Ok(())
    }

    fn remove(&mut self, manager: PkgManager, names: &[String]) -> Result<(), SysError> {
        let names_only: Vec<&str> = names.iter().map(String::as_str).collect();
        match manager {
            PkgManager::Apt => {
                let mut dry = vec!["remove", "--simulate", "--"];
                dry.extend(&names_only);
                let plan = succeed("apt-get", &dry)?;
                let more: Vec<String> = plan
                    .lines()
                    .filter_map(|line| line.strip_prefix("Remv "))
                    .filter_map(|rest| rest.split_whitespace().next())
                    .filter(|name| !names.iter().any(|wanted| wanted == name))
                    .map(str::to_owned)
                    .collect();
                if !more.is_empty() {
                    return Err(SysError::WouldRemoveMore(more));
                }
                let mut real = vec!["remove", "--yes", "--"];
                real.extend(&names_only);
                succeed("apt-get", &real).map(|_| ())
            }
            PkgManager::Dnf | PkgManager::Zypper => {
                // The package database refuses to remove what something else still needs, and
                // removes exactly what it is given: the test run says which.
                let mut dry = vec!["-e", "--test", "--"];
                dry.extend(&names_only);
                let tested = output("rpm", &dry)?;
                if !tested.status.success() {
                    return Err(SysError::WouldRemoveMore(vec![
                        String::from_utf8_lossy(&tested.stderr).trim().to_owned(),
                    ]));
                }
                let mut real = vec!["-e", "--"];
                real.extend(&names_only);
                succeed("rpm", &real).map(|_| ())
            }
            _ => Err(SysError::NotHere(
                "this package manager on Linux".to_owned(),
            )),
        }
    }

    fn run_installer(
        &mut self,
        installer: &Path,
        format: InstallerFormat,
        args: &[String],
        timeout: Duration,
    ) -> Result<i32, SysError> {
        let manager = self.file_manager(format)?;
        let mut command = super::command(match manager {
            PkgManager::Apt => "apt-get",
            PkgManager::Dnf => "dnf",
            _ => "zypper",
        });
        match manager {
            PkgManager::Apt => command.args(["install", "--yes"]),
            PkgManager::Dnf => command.args(["install", "--assumeyes"]),
            _ => command.args(["--non-interactive", "install"]),
        };
        command.args(args).arg(installer);
        command.env("DEBIAN_FRONTEND", "noninteractive");
        within(command, timeout, |pid| {
            let _ = output("kill", &["-KILL", &format!("-{pid}")]);
        })
    }

    fn set_setting(&mut self, setting: &SettingRef, value: &SettingValue) -> Result<(), SysError> {
        if setting.setting == OsSetting::PowerPlan {
            let plan = text(value, "", "").replace('_', "-");
            return succeed("powerprofilesctl", &["set", &plan]).map(|_| ());
        }
        let place = place(setting)?;
        let rendered = match setting.setting {
            OsSetting::KernelModuleOption => text(value, "Y", "N"),
            _ => text(value, "yes", "no"),
        };
        let current = read_text(&place.file)?.unwrap_or_default();
        let line = (place.line)(setting, &rendered);
        write_text(
            &place.file,
            &with_line(
                &current,
                |existing| existing.starts_with(&place.prefix),
                Some(&line),
            ),
        )?;
        if let Some(running) = &place.running {
            write_text(running, &format!("{rendered}\n"))?;
        }
        if setting.setting == OsSetting::SystemdDropin {
            succeed("systemctl", &["daemon-reload"])?;
        }
        Ok(())
    }

    fn restore_setting(
        &mut self,
        setting: &SettingRef,
        previous: Option<&SettingValue>,
    ) -> Result<(), SysError> {
        if setting.setting == OsSetting::PowerPlan {
            return match previous {
                Some(previous) => self.set_setting(setting, previous),
                None => Ok(()),
            };
        }
        let place = place(setting)?;
        let current = read_text(&place.file)?.unwrap_or_default();
        write_text(
            &place.file,
            &with_line(
                &current,
                |existing| existing.starts_with(&place.prefix),
                None,
            ),
        )?;
        if let (Some(running), Some(previous)) = (&place.running, previous) {
            write_text(running, &format!("{}\n", text(previous, "1", "0")))?;
        }
        if setting.setting == OsSetting::SystemdDropin {
            succeed("systemctl", &["daemon-reload"])?;
        }
        Ok(())
    }

    fn set_member(&mut self, group: &str, account: &str, member: bool) -> Result<(), SysError> {
        let name = succeed("id", &["-nu", account])?;
        let name = name.trim();
        if member {
            succeed("usermod", &["--append", "--groups", group, "--", name]).map(|_| ())
        } else {
            succeed("gpasswd", &["--delete", name, group]).map(|_| ())
        }
    }

    fn set_linger(&mut self, account: &str, on: bool) -> Result<(), SysError> {
        // Asks nobody: as the person, a policy that refuses is a refusal, never a prompt.
        let verb = if on {
            "enable-linger"
        } else {
            "disable-linger"
        };
        succeed("loginctl", &["--no-ask-password", verb, account]).map(|_| ())
    }

    fn restart(&mut self, grace: Duration) -> Result<(), SysError> {
        let minutes = format!("+{}", grace.as_secs().div_ceil(60));
        succeed("shutdown", &["--reboot", &minutes]).map(|_| ())
    }
}
