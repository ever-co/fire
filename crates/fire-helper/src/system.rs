// SPDX-License-Identifier: Apache-2.0
//! The system layer: the one trait every effect of an elevated action goes through (spec F04,
//! D-F04-77), and the fake every test uses.
//!
//! The read half is what Fire, as the user, reads before it asks — the `before` of an undo
//! record — and what the helper reads again before it acts. The write half is the helper's
//! alone. The real implementations are in `crate::sys`, one per system; none is run by a test
//! on the build machine.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use fire_types::recipe::{OsSetting, Package, PkgManager, RegistryHive, SettingValue};

/// Why a call to the system did not do what it was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SysError {
    /// The system has no such tool or setting here.
    NotHere(String),
    /// The tool ran and said no; its exit code when it had one.
    Refused {
        /// What was asked, in a few words.
        what: String,
        /// The tool's exit code. `None`: it had none, or it could not be started.
        exit: Option<i32>,
    },
    /// A dry run showed that removing what was asked would remove more.
    WouldRemoveMore(Vec<String>),
    /// Reading or writing a file failed.
    Io(String),
    /// It did not end in the time it was given.
    TimedOut,
}

impl std::fmt::Display for SysError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotHere(what) => write!(f, "not available on this system: {what}"),
            Self::Refused {
                what,
                exit: Some(code),
            } => write!(f, "{what} ended with {code}"),
            Self::Refused { what, exit: None } => write!(f, "{what} did not run"),
            Self::WouldRemoveMore(names) => {
                write!(f, "removing it would also remove {}", names.join(", "))
            }
            Self::Io(why) => write!(f, "{why}"),
            Self::TimedOut => write!(f, "it ran longer than it may"),
        }
    }
}

/// One setting, as a step names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SettingRef {
    /// The kind of setting.
    pub setting: OsSetting,
    /// Which one, in the syntax of its kind (spec F04, D-F04-83).
    pub key: String,
    /// For a registry value: its hive.
    pub hive: Option<RegistryHive>,
}

/// What an installer file is, from its pin's `format` (spec F04, D-F04-82).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallerFormat {
    /// A program that installs.
    Exe,
    /// The system installer service's package (Windows).
    Msi,
    /// The system installer's package (macOS).
    Pkg,
    /// A Debian-family package file.
    Deb,
    /// An RPM package file.
    Rpm,
}

impl InstallerFormat {
    /// The format a pin states, when it is one an installer step carries out.
    pub fn of(format: &str) -> Option<Self> {
        Some(match format {
            "exe" => Self::Exe,
            "msi" => Self::Msi,
            "pkg" => Self::Pkg,
            "deb" => Self::Deb,
            "rpm" => Self::Rpm,
            _ => return None,
        })
    }

    /// Whether the system's package manager installs it, so that it is recorded and undone
    /// as a `pkg` step is.
    pub const fn is_package(self) -> bool {
        matches!(self, Self::Deb | Self::Rpm)
    }
}

/// The operating system, as the helper sees it.
pub trait System {
    // ── the read half ─────────────────────────────────────────────────────────

    /// Each named package's installed version, or `None` when it is not installed.
    fn installed(
        &self,
        manager: PkgManager,
        names: &[String],
    ) -> Result<BTreeMap<String, Option<String>>, SysError>;

    /// Every installed package of a manager, by name, with its version.
    fn installed_all(&self, manager: PkgManager) -> Result<BTreeMap<String, String>, SysError>;

    /// The package manager that installs a `deb` or an `rpm` here.
    fn file_manager(&self, format: InstallerFormat) -> Result<PkgManager, SysError>;

    /// A setting's value now. `None`: it is not set.
    fn setting(&self, setting: &SettingRef) -> Result<Option<SettingValue>, SysError>;

    /// Whether an account is a member of a group.
    fn member(&self, group: &str, account: &str) -> Result<bool, SysError>;

    /// The identity of this boot: it changes when, and only when, the machine restarts.
    fn boot(&self) -> Result<String, SysError>;

    /// Whether the account's own services keep running after it signs out: the service
    /// manager's "linger" on Linux (spec F04, D-F04-101). `None`: the system has no such
    /// thing, or does not say.
    fn lingering(&self, account: &str) -> Result<Option<bool>, SysError>;

    /// The program a rule of the system's firewall named `name` blocks every outgoing
    /// connection of, as the rule names it (spec F10, D-F10-68). `None`: no rule has that
    /// name. A rule of that name that is not an enabled outgoing block of one program is
    /// [`SysError::NotHere`]: Fire does not count it as its own. Windows only.
    fn firewall_rule(&self, name: &str) -> Result<Option<String>, SysError>;

    // ── the write half: the helper's alone ────────────────────────────────────

    /// Installs exactly these packages at exactly these versions.
    fn install(&mut self, manager: PkgManager, packages: &[Package]) -> Result<(), SysError>;

    /// Removes exactly these packages, after a dry run shows that it would remove nothing
    /// else ([`SysError::WouldRemoveMore`] otherwise, and nothing is removed).
    fn remove(&mut self, manager: PkgManager, names: &[String]) -> Result<(), SysError>;

    /// Runs an installer file with its arguments, bounded by `timeout`, and answers its exit
    /// code.
    fn run_installer(
        &mut self,
        installer: &Path,
        format: InstallerFormat,
        args: &[String],
        timeout: Duration,
    ) -> Result<i32, SysError>;

    /// Gives a setting a value: in the file Fire owns for its kind, and where the kind has
    /// one, as the running value too.
    fn set_setting(&mut self, setting: &SettingRef, value: &SettingValue) -> Result<(), SysError>;

    /// Puts a setting back as it was before Fire set it: its line taken out of Fire's file,
    /// and the running value, where the kind has one, back to `previous`. `None`: there was
    /// no value before.
    fn restore_setting(
        &mut self,
        setting: &SettingRef,
        previous: Option<&SettingValue>,
    ) -> Result<(), SysError>;

    /// Adds an account to a group, or takes it out.
    fn set_member(&mut self, group: &str, account: &str, member: bool) -> Result<(), SysError>;

    /// Turns the account's lingering on or off (Linux; spec F04, D-F04-101, D-F04-142), asking
    /// nobody: run as the person, a system whose policy does not let the account change its own
    /// is [`SysError::Refused`], and the helper is then asked.
    fn set_linger(&mut self, account: &str, on: bool) -> Result<(), SysError>;

    /// Restarts the machine after the system's own notice of `grace`.
    fn restart(&mut self, grace: Duration) -> Result<(), SysError>;

    /// Adds a rule of the system's firewall named `name` that blocks every outgoing
    /// connection of the program at `program`, on every profile and every protocol (spec F10,
    /// D-F10-68). Windows only.
    fn add_firewall_rule(&mut self, name: &str, program: &Path) -> Result<(), SysError>;

    /// Removes the firewall rule named `name`. Windows only.
    fn remove_firewall_rule(&mut self, name: &str) -> Result<(), SysError>;
}

/// One call to the write half, as [`FakeSystem`] records it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Call {
    /// [`System::install`].
    Install(PkgManager, Vec<Package>),
    /// [`System::remove`].
    Remove(PkgManager, Vec<String>),
    /// [`System::run_installer`]: the format, the arguments, and the bytes of the file it ran.
    Installer(InstallerFormat, Vec<String>, Vec<u8>),
    /// [`System::set_setting`].
    SetSetting(SettingRef, SettingValue),
    /// [`System::restore_setting`].
    RestoreSetting(SettingRef, Option<SettingValue>),
    /// [`System::set_member`].
    SetMember(String, String, bool),
    /// [`System::set_linger`].
    SetLinger(String, bool),
    /// [`System::restart`].
    Restart,
    /// [`System::add_firewall_rule`]: the rule's name and the program, as given.
    AddFirewallRule(String, String),
    /// [`System::remove_firewall_rule`].
    RemoveFirewallRule(String),
}

/// The system kept in memory: what every test of the helper and of the elevated kinds runs
/// over. It applies what it is asked, records each call in order, and can be told to fail a
/// call or to change between two readings.
#[derive(Debug, Default, Clone)]
pub struct FakeSystem {
    /// Installed packages, by manager (as the recipe spells it) and name, with their versions.
    pub packages: BTreeMap<(String, String), String>,
    /// What installing a package also brings in: its dependencies, with their versions.
    pub dependencies: BTreeMap<String, Vec<Package>>,
    /// What else depends on a package, so that removing it would remove that too.
    pub dependents: BTreeMap<String, Vec<String>>,
    /// Settings that are set, with their values.
    pub settings: Vec<(SettingRef, SettingValue)>,
    /// Group members.
    pub members: BTreeMap<String, Vec<String>>,
    /// The exit code the next installer ends with.
    pub installer_exit: i32,
    /// The boot's identity.
    pub boot_id: String,
    /// Whether the account's services outlive its session. `None`: not said.
    pub lingering: Option<bool>,
    /// Whether the system's policy refuses that the account changes its own lingering: what a
    /// person meets where only an administrator may (D-F04-142).
    pub linger_refused: bool,
    /// The firewall's rules of Fire's kind, by name, with the program each blocks.
    pub firewall: BTreeMap<String, String>,
    /// A call of the write half that fails, by its index in [`FakeSystem::calls`].
    pub fail_call: Option<usize>,
    /// Every call of the write half, in order.
    pub calls: Vec<Call>,
}

/// A package manager as a key of [`FakeSystem::packages`].
pub(crate) type PkgManagerKey = String;

fn key(manager: PkgManager) -> PkgManagerKey {
    serde_json::to_value(manager)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

impl FakeSystem {
    /// A machine with nothing installed and nothing set, on its first boot.
    pub fn new() -> Self {
        Self {
            boot_id: "boot-1".to_owned(),
            ..Self::default()
        }
    }

    /// Marks a package installed.
    #[must_use]
    pub fn with_package(mut self, manager: PkgManager, name: &str, version: &str) -> Self {
        self.packages
            .insert((key(manager), name.to_owned()), version.to_owned());
        self
    }

    /// Whether a package is installed, and at which version.
    pub fn version(&self, manager: PkgManager, name: &str) -> Option<&str> {
        self.packages
            .get(&(key(manager), name.to_owned()))
            .map(String::as_str)
    }

    /// Records a write and answers whether it is the one told to fail.
    fn write(&mut self, call: Call) -> Result<(), SysError> {
        let failing = self.fail_call == Some(self.calls.len());
        self.calls.push(call);
        if failing {
            return Err(SysError::Refused {
                what: "the fake was told to fail this call".to_owned(),
                exit: Some(1),
            });
        }
        Ok(())
    }
}

impl System for FakeSystem {
    fn installed(
        &self,
        manager: PkgManager,
        names: &[String],
    ) -> Result<BTreeMap<String, Option<String>>, SysError> {
        Ok(names
            .iter()
            .map(|name| (name.clone(), self.version(manager, name).map(str::to_owned)))
            .collect())
    }

    fn installed_all(&self, manager: PkgManager) -> Result<BTreeMap<String, String>, SysError> {
        let wanted = key(manager);
        Ok(self
            .packages
            .iter()
            .filter(|((manager, _), _)| *manager == wanted)
            .map(|((_, name), version)| (name.clone(), version.clone()))
            .collect())
    }

    fn file_manager(&self, format: InstallerFormat) -> Result<PkgManager, SysError> {
        match format {
            InstallerFormat::Deb => Ok(PkgManager::Apt),
            InstallerFormat::Rpm => Ok(PkgManager::Dnf),
            _ => Err(SysError::NotHere(
                "a package manager for this file".to_owned(),
            )),
        }
    }

    fn setting(&self, setting: &SettingRef) -> Result<Option<SettingValue>, SysError> {
        Ok(self
            .settings
            .iter()
            .find(|(set, _)| set == setting)
            .map(|(_, value)| value.clone()))
    }

    fn member(&self, group: &str, account: &str) -> Result<bool, SysError> {
        Ok(self
            .members
            .get(group)
            .is_some_and(|members| members.iter().any(|member| member == account)))
    }

    fn boot(&self) -> Result<String, SysError> {
        Ok(self.boot_id.clone())
    }

    fn lingering(&self, _account: &str) -> Result<Option<bool>, SysError> {
        Ok(self.lingering)
    }

    fn firewall_rule(&self, name: &str) -> Result<Option<String>, SysError> {
        Ok(self.firewall.get(name).cloned())
    }

    fn install(&mut self, manager: PkgManager, packages: &[Package]) -> Result<(), SysError> {
        self.write(Call::Install(manager, packages.to_vec()))?;
        for package in packages {
            let mut brought = vec![package.clone()];
            brought.extend(
                self.dependencies
                    .get(&package.name)
                    .cloned()
                    .unwrap_or_default(),
            );
            for added in brought {
                self.packages
                    .entry((key(manager), added.name.clone()))
                    .or_insert(added.version);
            }
        }
        Ok(())
    }

    fn remove(&mut self, manager: PkgManager, names: &[String]) -> Result<(), SysError> {
        let more: Vec<String> = names
            .iter()
            .flat_map(|name| self.dependents.get(name).cloned().unwrap_or_default())
            .filter(|dependent| !names.contains(dependent))
            .collect();
        if !more.is_empty() {
            return Err(SysError::WouldRemoveMore(more));
        }
        self.write(Call::Remove(manager, names.to_vec()))?;
        for name in names {
            self.packages.remove(&(key(manager), name.clone()));
        }
        Ok(())
    }

    fn run_installer(
        &mut self,
        installer: &Path,
        format: InstallerFormat,
        args: &[String],
        _timeout: Duration,
    ) -> Result<i32, SysError> {
        let bytes = std::fs::read(installer).map_err(|error| SysError::Io(error.to_string()))?;
        self.write(Call::Installer(format, args.to_vec(), bytes))?;
        Ok(self.installer_exit)
    }

    fn set_setting(&mut self, setting: &SettingRef, value: &SettingValue) -> Result<(), SysError> {
        self.write(Call::SetSetting(setting.clone(), value.clone()))?;
        self.settings.retain(|(set, _)| set != setting);
        self.settings.push((setting.clone(), value.clone()));
        Ok(())
    }

    fn restore_setting(
        &mut self,
        setting: &SettingRef,
        previous: Option<&SettingValue>,
    ) -> Result<(), SysError> {
        self.write(Call::RestoreSetting(setting.clone(), previous.cloned()))?;
        self.settings.retain(|(set, _)| set != setting);
        if let Some(previous) = previous {
            self.settings.push((setting.clone(), previous.clone()));
        }
        Ok(())
    }

    fn set_member(&mut self, group: &str, account: &str, member: bool) -> Result<(), SysError> {
        self.write(Call::SetMember(
            group.to_owned(),
            account.to_owned(),
            member,
        ))?;
        let members = self.members.entry(group.to_owned()).or_default();
        members.retain(|existing| existing != account);
        if member {
            members.push(account.to_owned());
        }
        Ok(())
    }

    fn set_linger(&mut self, account: &str, on: bool) -> Result<(), SysError> {
        if self.linger_refused {
            return Err(SysError::Refused {
                what: "the system's policy lets only an administrator change lingering".to_owned(),
                exit: Some(1),
            });
        }
        self.write(Call::SetLinger(account.to_owned(), on))?;
        self.lingering = Some(on);
        Ok(())
    }

    fn restart(&mut self, _grace: Duration) -> Result<(), SysError> {
        self.write(Call::Restart)
    }

    fn add_firewall_rule(&mut self, name: &str, program: &Path) -> Result<(), SysError> {
        let program = program.to_string_lossy().into_owned();
        self.write(Call::AddFirewallRule(name.to_owned(), program.clone()))?;
        self.firewall.insert(name.to_owned(), program);
        Ok(())
    }

    fn remove_firewall_rule(&mut self, name: &str) -> Result<(), SysError> {
        self.write(Call::RemoveFirewallRule(name.to_owned()))?;
        self.firewall.remove(name);
        Ok(())
    }
}

/// What `loginctl show-user <account> --property=Linger` printed, read: `Some(true)` for `Linger=yes`,
/// `Some(false)` for `Linger=no`, `None` for anything else — which is not read as either.
pub fn linger_of(printed: &str) -> Option<bool> {
    printed.lines().find_map(|line| match line.trim() {
        "Linger=yes" => Some(true),
        "Linger=no" => Some(false),
        _ => None,
    })
}

#[cfg(test)]
mod tests {
    use super::linger_of;

    /// Recorded answers of the service manager's sign-in tool, as text.
    #[test]
    fn linger_is_read_from_what_the_tool_printed_and_nothing_else_is_guessed() {
        assert_eq!(linger_of("Linger=yes\n"), Some(true));
        assert_eq!(linger_of("Linger=no\n"), Some(false));
        assert_eq!(
            linger_of("Name=someone\nLinger=no\nState=active\n"),
            Some(false)
        );
        for unknown in [
            "",
            "Linger=\n",
            "Linger=maybe\n",
            "Failed to get user: No such user\n",
        ] {
            assert_eq!(linger_of(unknown), None, "{unknown:?}");
        }
    }
}
