// SPDX-License-Identifier: Apache-2.0
//! The system layer on macOS (spec F04, D-F04-81 … D-F04-84). Compiled for the two macOS
//! targets; run by no test on the build machine (D-F04-96).

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use fire_types::recipe::{OsSetting, Package, PkgManager, SettingValue};

use super::{output, succeed, within};
use crate::system::{InstallerFormat, SettingRef, SysError, System};

/// The real system, on macOS.
#[derive(Debug, Default)]
pub struct Macos;

/// What `pmset` calls the three plans: the low-power mode, on or off.
fn low_power(plan: &str) -> Option<&'static str> {
    match plan {
        "power_saver" => Some("1"),
        "balanced" | "performance" => Some("0"),
        _ => None,
    }
}

impl System for Macos {
    fn installed(
        &self,
        manager: PkgManager,
        names: &[String],
    ) -> Result<BTreeMap<String, Option<String>>, SysError> {
        let all = self.installed_all(manager)?;
        Ok(names
            .iter()
            .map(|name| (name.clone(), all.get(name).cloned()))
            .collect())
    }

    fn installed_all(&self, manager: PkgManager) -> Result<BTreeMap<String, String>, SysError> {
        if manager != PkgManager::Brew {
            return Err(SysError::NotHere(
                "this package manager on macOS".to_owned(),
            ));
        }
        let listed = succeed("brew", &["list", "--formula", "--versions"])?;
        Ok(listed
            .lines()
            .filter_map(|line| {
                let mut words = line.split_whitespace();
                Some((words.next()?.to_owned(), words.next()?.to_owned()))
            })
            .collect())
    }

    fn file_manager(&self, _format: InstallerFormat) -> Result<PkgManager, SysError> {
        Err(SysError::NotHere(
            "a package manager for this file on macOS".to_owned(),
        ))
    }

    fn setting(&self, setting: &SettingRef) -> Result<Option<SettingValue>, SysError> {
        match setting.setting {
            OsSetting::PowerPlan => {
                let shown = succeed("pmset", &["-g"])?;
                let on = shown
                    .lines()
                    .find_map(|line| line.trim().strip_prefix("lowpowermode"))
                    .is_some_and(|value| value.trim() == "1");
                Ok(Some(SettingValue::Text(
                    if on { "power_saver" } else { "balanced" }.to_owned(),
                )))
            }
            OsSetting::LaunchdEnv => {
                let value = output("launchctl", &["getenv", &setting.key])?;
                let text = String::from_utf8_lossy(&value.stdout).trim().to_owned();
                Ok((!text.is_empty()).then_some(SettingValue::Text(text)))
            }
            _ => Err(SysError::NotHere(format!(
                "a `{:?}` setting on macOS",
                setting.setting
            ))),
        }
    }

    fn member(&self, group: &str, account: &str) -> Result<bool, SysError> {
        let groups = succeed("id", &["-Gn", account])?;
        Ok(groups.split_whitespace().any(|found| found == group))
    }

    /// A person's services do not stop at sign-out here: there is nothing to keep.
    fn lingering(&self, _account: &str) -> Result<Option<bool>, SysError> {
        Ok(None)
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
        Ok(succeed("sysctl", &["-n", "kern.boottime"])?
            .trim()
            .to_owned())
    }

    fn install(&mut self, manager: PkgManager, packages: &[Package]) -> Result<(), SysError> {
        if manager != PkgManager::Brew {
            return Err(SysError::NotHere(
                "this package manager on macOS".to_owned(),
            ));
        }
        for package in packages {
            succeed("brew", &["install", "--formula", "--", &package.name])?;
            let version = self.installed(manager, std::slice::from_ref(&package.name))?;
            if version.get(&package.name).and_then(Option::as_deref) != Some(&package.version) {
                return Err(SysError::Refused {
                    what: format!("`{}` is not at the version the recipe pins", package.name),
                    exit: None,
                });
            }
        }
        Ok(())
    }

    fn remove(&mut self, manager: PkgManager, names: &[String]) -> Result<(), SysError> {
        if manager != PkgManager::Brew {
            return Err(SysError::NotHere(
                "this package manager on macOS".to_owned(),
            ));
        }
        let mut uses = vec!["uses", "--installed", "--formula", "--"];
        uses.extend(names.iter().map(String::as_str));
        let needed: Vec<String> = succeed("brew", &uses)?
            .split_whitespace()
            .filter(|name| !names.iter().any(|wanted| wanted == name))
            .map(str::to_owned)
            .collect();
        if !needed.is_empty() {
            return Err(SysError::WouldRemoveMore(needed));
        }
        let mut args = vec!["uninstall", "--formula", "--"];
        args.extend(names.iter().map(String::as_str));
        succeed("brew", &args).map(|_| ())
    }

    fn run_installer(
        &mut self,
        installer: &Path,
        format: InstallerFormat,
        args: &[String],
        timeout: Duration,
    ) -> Result<i32, SysError> {
        if format != InstallerFormat::Pkg {
            return Err(SysError::NotHere(
                "an installer of this format on macOS".to_owned(),
            ));
        }
        let mut command = super::command("/usr/sbin/installer");
        command
            .arg("-pkg")
            .arg(installer)
            .args(["-target", "/"])
            .args(args);
        within(command, timeout, |pid| {
            let _ = output("kill", &["-KILL", &format!("-{pid}")]);
        })
    }

    fn set_setting(&mut self, setting: &SettingRef, value: &SettingValue) -> Result<(), SysError> {
        let text = match value {
            SettingValue::Text(text) => text.clone(),
            SettingValue::Int(number) => number.to_string(),
            SettingValue::Bool(yes) => if *yes { "1" } else { "0" }.to_owned(),
        };
        match setting.setting {
            OsSetting::PowerPlan => {
                let mode = low_power(&text)
                    .ok_or_else(|| SysError::NotHere("this power plan on macOS".to_owned()))?;
                succeed("pmset", &["-a", "lowpowermode", mode]).map(|_| ())
            }
            OsSetting::LaunchdEnv => {
                succeed("launchctl", &["setenv", &setting.key, &text]).map(|_| ())
            }
            _ => Err(SysError::NotHere(format!(
                "a `{:?}` setting on macOS",
                setting.setting
            ))),
        }
    }

    fn restore_setting(
        &mut self,
        setting: &SettingRef,
        previous: Option<&SettingValue>,
    ) -> Result<(), SysError> {
        match (setting.setting, previous) {
            (_, Some(previous)) => self.set_setting(setting, previous),
            (OsSetting::LaunchdEnv, None) => {
                succeed("launchctl", &["unsetenv", &setting.key]).map(|_| ())
            }
            _ => Ok(()),
        }
    }

    fn set_member(&mut self, group: &str, account: &str, member: bool) -> Result<(), SysError> {
        let name = succeed("id", &["-un", account])?;
        let operation = if member { "-a" } else { "-d" };
        succeed(
            "dseditgroup",
            &["-o", "edit", operation, name.trim(), "-t", "user", group],
        )
        .map(|_| ())
    }

    fn set_linger(&mut self, _account: &str, _on: bool) -> Result<(), SysError> {
        Err(SysError::NotHere("lingering, which is Linux's".to_owned()))
    }

    fn restart(&mut self, grace: Duration) -> Result<(), SysError> {
        let minutes = format!("+{}", grace.as_secs().div_ceil(60));
        succeed("shutdown", &["-r", &minutes]).map(|_| ())
    }
}
