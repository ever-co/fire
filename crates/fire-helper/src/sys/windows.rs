// SPDX-License-Identifier: Apache-2.0
//! The system layer on Windows (spec F04, D-F04-81 … D-F04-84). Compiled for the two Windows
//! targets; run by no test on the build machine (D-F04-96).

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use fire_types::recipe::{OsSetting, Package, PkgManager, RegistryHive, SettingValue};

use super::{output, succeed, within};
use crate::system::{InstallerFormat, SettingRef, SysError, System};

/// The real system, on Windows.
#[derive(Debug, Default)]
pub struct Windows;

/// The system directory comes from Windows, independent of the invoking process's environment.
#[allow(unsafe_code)]
fn tool(name: &str) -> Result<String, SysError> {
    use windows::Win32::System::SystemInformation::GetSystemDirectoryW;

    let mut buffer = [0_u16; 1024];
    // SAFETY: the binding passes the writable buffer and its length together.
    let count = unsafe { GetSystemDirectoryW(Some(&mut buffer)) } as usize;
    let missing = || SysError::NotHere(format!("the Windows system directory for {name}"));
    let path = buffer
        .get(..count)
        .filter(|s| !s.is_empty() && count < buffer.len())
        .ok_or_else(missing)?;
    let directory = String::from_utf16(path).map_err(|_| missing())?;
    if !Path::new(&directory).is_absolute() {
        return Err(missing());
    }
    Ok(format!(r"{directory}\{name}"))
}

/// `winget` as its package is installed for the machine, in the programs' `WindowsApps` folder,
/// which only Windows' own installer writes; never one found through a search path (spec F04,
/// D-F04-187).
fn winget() -> Result<String, SysError> {
    let apps = programs_folder()?.join("WindowsApps");
    let missing =
        |why: String| SysError::NotHere(format!("winget, installed for the machine: {why}"));
    let names = std::fs::read_dir(&apps)
        .map_err(|error| missing(format!("{}: {error}", apps.display())))?
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok());
    let arch = if cfg!(target_arch = "aarch64") {
        "arm64"
    } else {
        "x64"
    };
    let folder = super::newest_winget(names, arch)
        .ok_or_else(|| missing(format!("none in {}", apps.display())))?;
    let program = apps.join(folder).join("winget.exe");
    if !program.is_file() {
        return Err(missing(format!("{} is not there", program.display())));
    }
    only_administrators_could_replace(&program).map_err(missing)?;
    Ok(program.display().to_string())
}

/// Read the machine's native Program Files directory without expanding any variables from
/// the calling process. Only a fixed, absolute local path can supply a package.
#[allow(unsafe_code)]
fn programs_folder() -> Result<std::path::PathBuf, SysError> {
    use std::path::{Component, Prefix};
    use windows::Win32::System::Registry::{
        HKEY_LOCAL_MACHINE, RRF_NOEXPAND, RRF_RT_REG_SZ, RRF_SUBKEY_WOW6464KEY, RegGetValueW,
    };
    use windows::core::w;

    let missing = || SysError::NotHere("the machine's Program Files directory".to_owned());
    let mut buffer = [0_u16; 1024];
    let mut bytes = u32::try_from(std::mem::size_of_val(&buffer)).map_err(|_| missing())?;
    // SAFETY: both names are constants and the byte count is the size of the writable buffer.
    unsafe {
        RegGetValueW(
            HKEY_LOCAL_MACHINE,
            w!(r"SOFTWARE\Microsoft\Windows\CurrentVersion"),
            w!("ProgramFilesDir"),
            RRF_RT_REG_SZ | RRF_NOEXPAND | RRF_SUBKEY_WOW6464KEY,
            None,
            Some(buffer.as_mut_ptr().cast()),
            Some(&raw mut bytes),
        )
    }
    .ok()
    .map_err(|_| missing())?;
    let units = buffer
        .get(..bytes as usize / 2)
        .and_then(|s| s.strip_suffix(&[0]))
        .filter(|s| bytes.is_multiple_of(2) && !s.contains(&0))
        .ok_or_else(missing)?;
    let path = std::path::PathBuf::from(String::from_utf16(units).map_err(|_| missing())?);
    if !path.is_absolute()
        || !matches!(path.components().next(), Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::Disk(_)))
        || path.components().any(|part| part == Component::ParentDir)
    {
        return Err(missing());
    }
    Ok(path)
}

/// The system's registry tool, by its full path, with an argument array.
pub(crate) fn reg(args: &[&str]) -> Result<(), SysError> {
    succeed(&tool("reg.exe")?, args).map(|_| ())
}

/// The power plans by the aliases the system's power tool takes.
fn scheme(plan: &str) -> Option<&'static str> {
    match plan {
        "performance" => Some("SCHEME_MIN"),
        "balanced" => Some("SCHEME_BALANCED"),
        "power_saver" => Some("SCHEME_MAX"),
        _ => None,
    }
}

/// A registry value's key and name, from `<subkey>:<value name>` (D-F04-83).
fn registry(setting: &SettingRef) -> Result<(String, String), SysError> {
    let hive = match setting.hive {
        Some(RegistryHive::Hkcu) => "HKCU",
        Some(RegistryHive::Hklm) => "HKLM",
        None => {
            return Err(SysError::NotHere(
                "a registry value with no hive".to_owned(),
            ));
        }
    };
    let (subkey, name) = setting
        .key
        .rsplit_once(':')
        .ok_or_else(|| SysError::NotHere("a registry key without a value name".to_owned()))?;
    Ok((format!(r"{hive}\{subkey}"), name.to_owned()))
}

impl System for Windows {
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
        if manager != PkgManager::Winget {
            return Err(SysError::NotHere(
                "this package manager on Windows".to_owned(),
            ));
        }
        // The package manager's own export lists ids with their versions as JSON.
        let file =
            std::env::temp_dir().join(format!("ever-fire-winget-{}.json", std::process::id()));
        let path = file.to_string_lossy().into_owned();
        succeed(
            &winget()?,
            &[
                "export",
                "--output",
                &path,
                "--include-versions",
                "--accept-source-agreements",
                "--disable-interactivity",
            ],
        )?;
        let text =
            std::fs::read_to_string(&file).map_err(|error| SysError::Io(error.to_string()))?;
        let _ = std::fs::remove_file(&file);
        let exported: serde_json::Value =
            serde_json::from_str(&text).map_err(|error| SysError::Io(error.to_string()))?;
        Ok(exported["Sources"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|source| source["Packages"].as_array().cloned().unwrap_or_default())
            .filter_map(|package| {
                Some((
                    package["PackageIdentifier"].as_str()?.to_owned(),
                    package["Version"].as_str()?.to_owned(),
                ))
            })
            .collect())
    }

    fn file_manager(&self, _format: InstallerFormat) -> Result<PkgManager, SysError> {
        Err(SysError::NotHere(
            "a package manager for this file on Windows".to_owned(),
        ))
    }

    fn setting(&self, setting: &SettingRef) -> Result<Option<SettingValue>, SysError> {
        match setting.setting {
            OsSetting::PowerPlan => {
                let powercfg = tool("powercfg.exe")?;
                let active = succeed(&powercfg, &["/getactivescheme"])?;
                let plan = ["SCHEME_MIN", "SCHEME_BALANCED", "SCHEME_MAX"]
                    .into_iter()
                    .zip(["performance", "balanced", "power_saver"])
                    .find(|(alias, _)| {
                        succeed(&powercfg, &["/query", alias])
                            .is_ok_and(|shown| shown.lines().next() == active.lines().next())
                    })
                    .map(|(_, plan)| plan);
                Ok(plan.map(|plan| SettingValue::Text(plan.to_owned())))
            }
            OsSetting::RegistryValue | OsSetting::UserEnv => {
                let (key, name) = if setting.setting == OsSetting::UserEnv {
                    (r"HKCU\Environment".to_owned(), setting.key.clone())
                } else {
                    registry(setting)?
                };
                let shown = output(&tool("reg.exe")?, &["query", &key, "/v", &name])?;
                if !shown.status.success() {
                    return Ok(None);
                }
                let text = String::from_utf8_lossy(&shown.stdout);
                Ok(text.lines().find_map(|line| {
                    let mut words = line.split_whitespace();
                    let _name = words.next()?;
                    let kind = words.next()?;
                    let data = words.collect::<Vec<_>>().join(" ");
                    Some(match kind {
                        "REG_DWORD" => SettingValue::Int(
                            i64::from_str_radix(data.trim_start_matches("0x"), 16).ok()?,
                        ),
                        _ => SettingValue::Text(data),
                    })
                }))
            }
            _ => Err(SysError::NotHere(format!(
                "a `{:?}` setting on Windows",
                setting.setting
            ))),
        }
    }

    fn member(&self, group: &str, account: &str) -> Result<bool, SysError> {
        let members = succeed(&tool("net.exe")?, &["localgroup", group])?;
        Ok(members
            .lines()
            .any(|line| line.trim().eq_ignore_ascii_case(account)))
    }

    /// A person's services do not stop at sign-out here: there is nothing to keep.
    fn lingering(&self, _account: &str) -> Result<Option<bool>, SysError> {
        Ok(None)
    }

    fn firewall_rule(&self, name: &str) -> Result<Option<String>, SysError> {
        firewall::rule(name)
    }

    fn add_firewall_rule(&mut self, name: &str, program: &Path) -> Result<(), SysError> {
        firewall::add(name, program)
    }

    fn remove_firewall_rule(&mut self, name: &str) -> Result<(), SysError> {
        firewall::remove(name)
    }

    fn boot(&self) -> Result<String, SysError> {
        let shown = succeed(&tool("wbem\\WMIC.exe")?, &["os", "get", "lastbootuptime"])
            .or_else(|_| {
                succeed(
                    &tool("WindowsPowerShell\\v1.0\\powershell.exe")?,
                    &[
                        "-NoProfile",
                        "-Command",
                        "(Get-CimInstance Win32_OperatingSystem).LastBootUpTime.ToUniversalTime().ToString('o')",
                    ],
                )
            })?;
        shown
            .lines()
            .map(str::trim)
            .rfind(|line| {
                line.chars()
                    .next()
                    .is_some_and(|first| first.is_ascii_digit())
            })
            .map(str::to_owned)
            .ok_or_else(|| SysError::NotHere("the boot's time".to_owned()))
    }

    fn install(&mut self, manager: PkgManager, packages: &[Package]) -> Result<(), SysError> {
        if manager != PkgManager::Winget {
            return Err(SysError::NotHere(
                "this package manager on Windows".to_owned(),
            ));
        }
        for package in packages {
            succeed(
                &winget()?,
                &[
                    "install",
                    "--exact",
                    "--id",
                    &package.name,
                    "--version",
                    &package.version,
                    "--scope",
                    "machine",
                    "--silent",
                    "--accept-source-agreements",
                    "--accept-package-agreements",
                    "--disable-interactivity",
                ],
            )?;
        }
        Ok(())
    }

    fn remove(&mut self, manager: PkgManager, names: &[String]) -> Result<(), SysError> {
        if manager != PkgManager::Winget {
            return Err(SysError::NotHere(
                "this package manager on Windows".to_owned(),
            ));
        }
        for name in names {
            succeed(
                &winget()?,
                &[
                    "uninstall",
                    "--exact",
                    "--id",
                    name,
                    "--silent",
                    "--disable-interactivity",
                ],
            )?;
        }
        Ok(())
    }

    fn run_installer(
        &mut self,
        installer: &Path,
        format: InstallerFormat,
        args: &[String],
        timeout: Duration,
    ) -> Result<i32, SysError> {
        let mut command = match format {
            InstallerFormat::Exe => super::command(installer),
            InstallerFormat::Msi => {
                let log = installer.with_extension("log");
                let mut command = super::command(tool("msiexec.exe")?);
                command
                    .arg("/i")
                    .arg(installer)
                    .args(["/qn", "/norestart", "/l*v"])
                    .arg(log);
                command
            }
            _ => {
                return Err(SysError::NotHere(
                    "an installer of this format on Windows".to_owned(),
                ));
            }
        };
        command.args(args);
        let taskkill = tool("taskkill.exe")?;
        within(command, timeout, |pid| {
            let _ = output(&taskkill, &["/T", "/F", "/PID", &pid.to_string()]);
        })
    }

    fn set_setting(&mut self, setting: &SettingRef, value: &SettingValue) -> Result<(), SysError> {
        match setting.setting {
            OsSetting::PowerPlan => {
                let plan = match value {
                    SettingValue::Text(plan) => scheme(plan),
                    _ => None,
                }
                .ok_or_else(|| SysError::NotHere("this power plan".to_owned()))?;
                succeed(&tool("powercfg.exe")?, &["/setactive", plan]).map(|_| ())
            }
            OsSetting::RegistryValue | OsSetting::UserEnv => {
                let (key, name) = if setting.setting == OsSetting::UserEnv {
                    (r"HKCU\Environment".to_owned(), setting.key.clone())
                } else {
                    registry(setting)?
                };
                let (kind, data) = match value {
                    SettingValue::Int(number) => ("REG_DWORD", number.to_string()),
                    SettingValue::Bool(yes) => ("REG_DWORD", u8::from(*yes).to_string()),
                    SettingValue::Text(text) => ("REG_SZ", text.clone()),
                };
                succeed(
                    &tool("reg.exe")?,
                    &["add", &key, "/v", &name, "/t", kind, "/d", &data, "/f"],
                )
                .map(|_| ())
            }
            _ => Err(SysError::NotHere(format!(
                "a `{:?}` setting on Windows",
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
            (OsSetting::RegistryValue | OsSetting::UserEnv, None) => {
                let (key, name) = if setting.setting == OsSetting::UserEnv {
                    (r"HKCU\Environment".to_owned(), setting.key.clone())
                } else {
                    registry(setting)?
                };
                succeed(&tool("reg.exe")?, &["delete", &key, "/v", &name, "/f"]).map(|_| ())
            }
            _ => Ok(()),
        }
    }

    fn set_member(&mut self, group: &str, account: &str, member: bool) -> Result<(), SysError> {
        let operation = if member { "/add" } else { "/delete" };
        succeed(
            &tool("net.exe")?,
            &["localgroup", group, account, operation],
        )
        .map(|_| ())
    }

    fn set_linger(&mut self, _account: &str, _on: bool) -> Result<(), SysError> {
        Err(SysError::NotHere("lingering, which is Linux's".to_owned()))
    }

    fn restart(&mut self, grace: Duration) -> Result<(), SysError> {
        succeed(
            &tool("shutdown.exe")?,
            &[
                "/r",
                "/t",
                &grace.as_secs().to_string(),
                "/c",
                "Ever Fire restarts the computer, as the setup you approved asked.",
            ],
        )
        .map(|_| ())
    }
}

/// Starts the helper through the shell's `runas` verb, which shows the system's elevation
/// prompt, and waits for it (spec F04, D-F04-73). The one argument is the request's path in
/// quotes: a path on Windows cannot hold a quote, so it stays one argument.
#[allow(unsafe_code)]
pub(crate) fn run_elevated(helper: &Path, request: &Path) -> crate::launch::Ended {
    use std::os::windows::ffi::OsStrExt;

    use crate::launch::Ended;
    use windows::Win32::Foundation::{CloseHandle, ERROR_CANCELLED};
    use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
    use windows::Win32::UI::Shell::{
        SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use windows::core::{PCWSTR, w};

    let wide = |text: &std::ffi::OsStr| -> Vec<u16> {
        text.encode_wide().chain(std::iter::once(0)).collect()
    };
    let file = wide(helper.as_os_str());
    let mut quoted = std::ffi::OsString::from("\"");
    quoted.push(request.as_os_str());
    quoted.push("\"");
    let parameters = wide(&quoted);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: u32::try_from(std::mem::size_of::<SHELLEXECUTEINFOW>()).unwrap_or(u32::MAX),
        fMask: SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC,
        lpVerb: w!("runas"),
        lpFile: PCWSTR(file.as_ptr()),
        lpParameters: PCWSTR(parameters.as_ptr()),
        // Shown normally: the helper says what it verified and did in its own window.
        nShow: 1,
        ..Default::default()
    };
    // SAFETY: `info` is a fully initialised structure of the size it states; the strings it
    // points at are zero-terminated and outlive the call.
    if let Err(error) = unsafe { ShellExecuteExW(&raw mut info) } {
        if error.code() == ERROR_CANCELLED.to_hresult() {
            return Ended::Declined;
        }
        return Ended::Unavailable(error.message());
    }
    if info.hProcess.is_invalid() {
        return Ended::Unavailable("the helper's process was not handed back".to_owned());
    }
    let mut code = 0_u32;
    // SAFETY: `hProcess` is the valid handle the call above returned, owned here and closed
    // once below; `code` is a live `u32` for the call to write.
    let read = unsafe {
        WaitForSingleObject(info.hProcess, INFINITE);
        let read = GetExitCodeProcess(info.hProcess, &raw mut code);
        let _ = CloseHandle(info.hProcess);
        read
    };
    match read {
        Ok(()) => Ended::Ran(i32::from_ne_bytes(code.to_ne_bytes())),
        Err(error) => Ended::Unavailable(error.message()),
    }
}

/// The groups of this process's token, as `whoami` lists them in CSV with no header: what
/// tells an elevated process by its mandatory label (spec F01, D-F01-40). `None`: the tool
/// could not be run.
pub(crate) fn groups() -> Option<String> {
    succeed(&tool("whoami.exe").ok()?, &["/groups", "/fo", "csv", "/nh"]).ok()
}

/// The account that asked: the security identifier of the user the helper runs as (spec F04,
/// D-F04-76).
pub(crate) fn invoking_account() -> String {
    tool("whoami.exe")
        .and_then(|program| succeed(&program, &["/user", "/fo", "csv", "/nh"]))
        .ok()
        .and_then(|line| {
            line.trim()
                .rsplit(',')
                .next()
                .map(|sid| sid.trim_matches('"').to_owned())
        })
        .unwrap_or_default()
}

/// Gives the one folder at `path` an access list of its own, with nothing inherited from above,
/// and the Administrators group as its owner.
fn restrict(path: &Path, grants: &[&str]) -> Result<(), SysError> {
    let path = path.to_string_lossy();
    let icacls = tool("icacls.exe")?;
    succeed(&icacls, &[&path, "/setowner", "*S-1-5-32-544", "/Q"])?;
    let mut arguments = vec![&*path, "/inheritance:r", "/grant:r"];
    arguments.extend(grants);
    arguments.push("/Q");
    succeed(&icacls, &arguments).map(|_| ())
}

/// The security descriptor of `path` as text, its owner and its access list, and whether it is a
/// link. Both are of what lies at `path` itself, and of one and the same thing: a link is not
/// followed, and the path is opened once.
#[allow(unsafe_code)]
fn descriptor(path: &Path) -> std::io::Result<(String, bool)> {
    use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
    use std::os::windows::io::AsRawHandle;

    use windows::Win32::Foundation::{HANDLE, HLOCAL, LocalFree};
    use windows::Win32::Security::Authorization::{
        ConvertSecurityDescriptorToStringSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
        SE_FILE_OBJECT,
    };
    use windows::Win32::Security::{
        DACL_SECURITY_INFORMATION, OWNER_SECURITY_INFORMATION, PSECURITY_DESCRIPTOR,
    };
    use windows::core::PWSTR;

    const READ_CONTROL: u32 = 0x0002_0000;
    const FILE_READ_ATTRIBUTES: u32 = 0x0000_0080;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

    let file = std::fs::OpenOptions::new()
        .access_mode(READ_CONTROL | FILE_READ_ATTRIBUTES)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)?;
    // A reparse point need not be a symbolic link. Never accept a junction or any
    // other redirector on a privileged path.
    let link = file.metadata()?.file_attributes() & 0x400 != 0;
    let wanted = OWNER_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION;
    let mut found = PSECURITY_DESCRIPTOR::default();
    // SAFETY: the handle is the live one `file` owns; `found` is a live place for the descriptor,
    // which the system allocates and which is released below.
    let read = unsafe {
        GetSecurityInfo(
            HANDLE(file.as_raw_handle()),
            SE_FILE_OBJECT,
            wanted,
            None,
            None,
            None,
            None,
            Some(&raw mut found),
        )
    };
    read.ok().map_err(std::io::Error::other)?;
    let mut text = PWSTR::null();
    // SAFETY: `found` is the descriptor the call above made; `text` is a live place for the
    // string, which the system allocates and which is released below.
    let told = unsafe {
        ConvertSecurityDescriptorToStringSecurityDescriptorW(
            found,
            SDDL_REVISION_1,
            wanted,
            &raw mut text,
            None,
        )
    };
    let told = told.map_err(std::io::Error::other).and_then(|()| {
        // SAFETY: the call succeeded, so `text` is a string that ends in a NUL.
        unsafe { text.to_string() }.map_err(std::io::Error::other)
    });
    // SAFETY: both were allocated by the calls above, are released once, and are not read again.
    unsafe {
        LocalFree(Some(HLOCAL(found.0)));
        LocalFree(Some(HLOCAL(text.0.cast())));
    }
    told.map(|text| (text, link))
}

/// Read the owner without following a link. The owner can change the access list.
fn folder_owner(path: &Path) -> Result<String, String> {
    let (descriptor, link) =
        descriptor(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if link {
        return Err(format!("{} is a link", path.display()));
    }
    crate::descriptor::owner(&descriptor)
        .map(str::to_owned)
        .ok_or_else(|| format!("{} has no known owner", path.display()))
}

fn the_administrators_own(path: &Path) -> Result<(), String> {
    let owner = folder_owner(path)?;
    if !crate::descriptor::administrators(&owner) {
        return Err(format!(
            "{} belongs to another account ({owner}), which may change it",
            path.display()
        ));
    }
    Ok(())
}

/// The folders on the way to `folder`, itself the last, that Fire makes in the machine's data
/// folder, where every account may make one. Elsewhere `folder` alone: what lies above it is
/// whoever's choice it was.
fn made_by_fire(folder: &Path) -> Result<Vec<&Path>, String> {
    let data = fire_state::Env::program_data(&fire_state::ProcessEnv)
        .ok_or("Windows' machine data folder is unknown")?;
    let data = Path::new(&data);
    let is_data = |above: &&Path| above.as_os_str().eq_ignore_ascii_case(data.as_os_str());
    let below = folder.ancestors().position(|above| is_data(&above));
    let count = below.unwrap_or(1).max(1);
    let mut folders: Vec<&Path> = folder.ancestors().take(count).collect();
    folders.reverse();
    Ok(folders)
}

/// Makes `folder` where it is missing, and refuses one another account owns: from the top, so
/// that each is looked at in a folder nobody else may put another one into the place of.
fn administrators_folder(folder: &Path) -> Result<(), String> {
    for at in made_by_fire(folder)? {
        std::fs::create_dir_all(at).map_err(|error| format!("{}: {error}", at.display()))?;
        let owner = folder_owner(at)?;
        if crate::descriptor::administrators(&owner) {
            continue;
        }
        // Only a positively identified empty folder of another account is eligible. A link
        // or an unreadable descriptor has already stopped us without removing anything.
        if std::fs::remove_dir(at).is_err() || std::fs::create_dir(at).is_err() {
            return Err(format!(
                "{} belongs to another account ({owner})",
                at.display()
            ));
        }
        the_administrators_own(at)?;
    }
    Ok(())
}

/// Refuses a folder that holds something another account put there. Asked once nobody else may
/// add to the folder any more.
fn nothing_of_others(folder: &Path) -> Result<(), String> {
    let failed = |error: std::io::Error| format!("{}: {error}", folder.display());
    for entry in std::fs::read_dir(folder).map_err(failed)? {
        the_administrators_own(&entry.map_err(failed)?.path())?;
    }
    Ok(())
}

/// Read what Windows actually granted. A successful `/grant:r` replaces grants only for the
/// accounts named in the command. An explicit grant to another account can survive.
fn check_helper_item(path: &Path) -> Result<(), String> {
    let (text, link) = descriptor(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if link {
        return Err(format!("{} is a link", path.display()));
    }
    if !crate::descriptor::helper_writers_only(&text) {
        return Err(format!(
            "{}: cannot confirm that only administrators may write here",
            path.display()
        ));
    }
    Ok(())
}

/// Makes the helper's folder and gives it its access list: SYSTEM and the Administrators
/// group may change it, everyone else may only read it, and nothing is inherited from above
/// (spec F01, D-F01-32). One that another account made, or put something into, is refused
/// (D-F01-62).
pub(crate) fn secure_folder(folder: &Path) -> Result<(), String> {
    administrators_folder(folder)?;
    restrict(
        folder,
        &[
            "*S-1-5-18:(OI)(CI)F",
            "*S-1-5-32-544:(OI)(CI)F",
            "*S-1-5-32-545:(OI)(CI)RX",
        ],
    )
    .map_err(|error| error.to_string())?;
    check_helper_item(folder)?;
    nothing_of_others(folder)?;
    let failed = |error: std::io::Error| format!("{}: {error}", folder.display());
    let mut items = std::fs::read_dir(folder).map_err(failed)?.peekable();
    if items.peek().is_none() {
        return Ok(());
    }
    let children = format!(r"{}\*", folder.display());
    let icacls = tool("icacls.exe").map_err(|error| error.to_string())?;
    succeed(&icacls, &[&children, "/reset", "/T", "/Q"]).map_err(|error| error.to_string())?;
    for item in items {
        check_helper_item(&item.map_err(failed)?.path())?;
    }
    Ok(())
}

/// Whether only the machine's administrators could replace the program at `path`: the file and
/// every folder above it (spec F17, D-F17-88). `Err` says which fails and why.
pub(crate) fn only_administrators_could_replace(path: &Path) -> Result<(), String> {
    use crate::descriptor::{Place, replaceable};
    if !path.is_absolute() {
        return Err(format!("{} is not an absolute path", path.display()));
    }
    for (depth, at) in path.ancestors().enumerate() {
        let (descriptor, link) = descriptor(at)
            .map_err(|error| format!("{} could not be read: {error}", at.display()))?;
        let place = if depth <= 1 {
            Place::ProgramOrItsFolder
        } else {
            Place::Above
        };
        let why = if link {
            Some("is a link")
        } else {
            replaceable(&descriptor, place)
        };
        if let Some(why) = why {
            return Err(format!("{} {why}", at.display()));
        }
    }
    Ok(())
}

/// The access list of a system state root on Windows (spec F01, D-F01-32): SYSTEM and the
/// Administrators group, full control, inherited by everything below, and nobody else. It is
/// what `fire-helper` gives the root when it makes it, elevated; no test runs it.
#[derive(Debug, Clone, Copy, Default)]
pub struct SystemRootAccess;

impl fire_state::AccessGuard for SystemRootAccess {
    fn make(&self, root: &Path) -> fire_state::Result<()> {
        let too_wide = |_| fire_state::StateError::AccessTooWide {
            path: root.to_path_buf(),
        };
        administrators_folder(root).map_err(too_wide)?;
        if self.check(root).is_ok() {
            return Ok(());
        }
        restrict(root, &["*S-1-5-18:(OI)(CI)F", "*S-1-5-32-544:(OI)(CI)F"]).map_err(|error| {
            fire_state::StateError::io("restrict", root, std::io::Error::other(error.to_string()))
        })?;
        // Until now others may have been let in: what is there must not be theirs.
        nothing_of_others(root).map_err(too_wide)?;
        self.check(root)
    }

    fn check(&self, root: &Path) -> fire_state::Result<()> {
        let too_wide = || fire_state::StateError::AccessTooWide {
            path: root.to_path_buf(),
        };
        let (descriptor, _) = descriptor(root)
            .map_err(|error| fire_state::StateError::io("read the access list of", root, error))?;
        if !crate::descriptor::owners_only(&descriptor) {
            return Err(too_wide());
        }
        for at in made_by_fire(root).map_err(|_| too_wide())? {
            the_administrators_own(at).map_err(|_| too_wide())?;
        }
        Ok(())
    }
}

/// The final path the system gives an open file or folder, every link resolved, with the drive
/// letter (`\\?\C:\…`): what the held way of the helper compares (spec F04, D-F04-169). It reads
/// and changes nothing, so the held way's tests call it on folders of their own.
#[allow(unsafe_code)]
pub(crate) fn final_path(file: &std::fs::File) -> std::io::Result<std::path::PathBuf> {
    use std::os::windows::ffi::OsStringExt;
    use std::os::windows::io::AsRawHandle;

    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::Storage::FileSystem::{FILE_NAME_NORMALIZED, GetFinalPathNameByHandleW};

    let handle = HANDLE(file.as_raw_handle());
    let mut buffer = vec![0_u16; 512];
    loop {
        // SAFETY: `handle` is the live handle `file` owns, borrowed for the call; the call writes
        // at most `buffer.len()` units into the buffer it is handed and returns how many it wrote,
        // or the size it needs when the buffer is too small.
        let written =
            unsafe { GetFinalPathNameByHandleW(handle, &mut buffer, FILE_NAME_NORMALIZED) };
        let written = usize::try_from(written).unwrap_or(usize::MAX);
        if written == 0 {
            return Err(std::io::Error::last_os_error());
        }
        if written < buffer.len() {
            buffer.truncate(written);
            return Ok(std::ffi::OsString::from_wide(&buffer).into());
        }
        if written > 1 << 16 {
            return Err(std::io::Error::other(
                "the final path is longer than a path can be",
            ));
        }
        buffer.resize(written + 1, 0);
    }
}

/// Makes the empty folder `link` a junction to the folder `target`, as any account may on its
/// own folders: what the held way's tests put on a way to show that it is refused. Never called
/// outside a test.
#[cfg(test)]
#[allow(unsafe_code)]
pub(crate) fn make_junction(
    link: &std::path::Path,
    target: &std::path::Path,
) -> std::io::Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::AsRawHandle;

    use windows::Win32::Foundation::HANDLE;
    use windows::Win32::System::IO::DeviceIoControl;

    const FSCTL_SET_REPARSE_POINT: u32 = 0x0009_00A4;
    const IO_REPARSE_TAG_MOUNT_POINT: u32 = 0xA000_0003;
    const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

    let units = |text: &str| -> Vec<u16> { text.encode_utf16().collect() };
    let print = target.to_string_lossy().into_owned();
    let substitute = units(&format!(r"\??\{print}"));
    let print = units(&print);
    let size = |count: usize| u16::try_from(count * 2).map_err(std::io::Error::other);
    let path_bytes = size(substitute.len() + 1 + print.len() + 1)?;
    let mut buffer: Vec<u8> = Vec::new();
    buffer.extend_from_slice(&IO_REPARSE_TAG_MOUNT_POINT.to_le_bytes());
    buffer.extend_from_slice(&(8 + path_bytes).to_le_bytes());
    buffer.extend_from_slice(&0_u16.to_le_bytes());
    buffer.extend_from_slice(&0_u16.to_le_bytes());
    buffer.extend_from_slice(&size(substitute.len())?.to_le_bytes());
    buffer.extend_from_slice(&size(substitute.len() + 1)?.to_le_bytes());
    buffer.extend_from_slice(&size(print.len())?.to_le_bytes());
    for unit in substitute.iter().chain(&[0]).chain(&print).chain(&[0]) {
        buffer.extend_from_slice(&unit.to_le_bytes());
    }
    std::fs::create_dir(link)?;
    let folder = std::fs::OpenOptions::new()
        .write(true)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
        .open(link)?;
    let length = u32::try_from(buffer.len()).map_err(std::io::Error::other)?;
    // SAFETY: the handle is the live one `folder` owns; the input buffer is a whole mount-point
    // reparse buffer of `length` bytes that outlives the call; no output is asked for.
    unsafe {
        DeviceIoControl(
            HANDLE(folder.as_raw_handle()),
            FSCTL_SET_REPARSE_POINT,
            Some(buffer.as_ptr().cast()),
            length,
            None,
            0,
            None,
            None,
        )
    }
    .map_err(|error| std::io::Error::other(error.message()))
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    /// Read the actual machine settings in a fresh process. This never creates the folder,
    /// changes the registry or mutates variables in the process running the other tests.
    #[test]
    fn machine_folder_ignores_a_callers_variables() {
        const EXPECTED: &str = "FIRE_TEST_EXPECTED_HELPER";
        const SYSTEM_TOOL: &str = "FIRE_TEST_SYSTEM_TOOL";
        const PACKAGES: &str = "FIRE_TEST_PACKAGE_ROOT";
        let tool = super::tool("whoami.exe").unwrap();
        let programs = super::programs_folder().unwrap();
        let helper = crate::helper_folder().unwrap();
        if let Some(expected) = std::env::var_os(EXPECTED) {
            assert_eq!(tool, std::env::var(SYSTEM_TOOL).unwrap());
            assert_eq!(programs, PathBuf::from(std::env::var_os(PACKAGES).unwrap()));
            assert_eq!(helper, PathBuf::from(expected));
            let root = fire_state::default_root(
                fire_state::Os::Windows,
                fire_types::InstallScope::System,
                &fire_state::ProcessEnv,
            )
            .unwrap();
            assert_eq!(root.join("helper"), helper);
            assert_eq!(super::made_by_fire(&helper).unwrap().len(), 3);
            return;
        }
        let other = if helper.starts_with(r"Z:\") {
            "Y:"
        } else {
            "Z:"
        };
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .arg("machine_folder_ignores_a_callers_variables")
            .env(EXPECTED, helper)
            .env(SYSTEM_TOOL, tool)
            .env(PACKAGES, programs)
            .env("SystemRoot", r"Z:\untrusted")
            .env("ProgramFiles", r"Z:\untrusted")
            .env("ProgramData", r"Z:\untrusted")
            .env("ALLUSERSPROFILE", r"Z:\untrusted")
            .env("SystemDrive", other)
            .env("FIRE_STATE_DIR", r"Z:\state")
            .output()
            .unwrap();
        assert!(
            output.status.success() && String::from_utf8_lossy(&output.stdout).contains("1 passed"),
            "{output:?}"
        );
    }

    #[test]
    fn fires_folders_in_the_machines_data_folder_are_looked_at_from_the_top() {
        let data = PathBuf::from(fire_state::Env::program_data(&fire_state::ProcessEnv).unwrap());
        let root = data.join("Ever").join("Fire");
        let helper = root.join("helper");
        let expected = [data.join("Ever"), root, helper.clone()];
        assert_eq!(super::made_by_fire(&helper).unwrap(), expected);
        // Elsewhere the folder itself, and the machine's data folder is never Fire's to skip.
        let own = Path::new(r"D:\fire\state");
        assert_eq!(super::made_by_fire(own).unwrap(), [own]);
        assert_eq!(super::made_by_fire(&data).unwrap(), [data.as_path()]);
    }

    /// On Windows' own folders, which are read, and on folders of the test's own.
    #[test]
    fn who_owns_a_folder_is_read_from_the_folder_itself() {
        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        super::the_administrators_own(&windows).unwrap();
        let (descriptor, link) = super::descriptor(&windows).unwrap();
        assert!(!link && descriptor.starts_with("O:"), "{descriptor}");

        let mine = tempfile::tempdir().unwrap();
        let link = mine.path().join("link");
        super::make_junction(&link, &windows).unwrap();
        // What it points to is the administrators'; the link is refused all the same.
        let why = super::the_administrators_own(&link).unwrap_err();
        assert!(why.ends_with("is a link"), "{why}");
        let why = super::nothing_of_others(mine.path()).unwrap_err();
        assert!(why.ends_with("is a link"), "{why}");
        assert!(super::the_administrators_own(&mine.path().join("none")).is_err());
    }

    /// In folders of the test's own, and only where the tests run as an administrator: no other
    /// account may give a folder another owner.
    #[test]
    fn an_administrator_takes_no_folder_over_that_another_account_filled() {
        use fire_state::AccessGuard as _;
        if !crate::launch::administrator() {
            return;
        }
        let folder = tempfile::tempdir().unwrap();
        let at = |name: &str| folder.path().join(name);
        let give = |path: &Path| {
            let path = path.to_string_lossy();
            let users = [&*path, "/setowner", "*S-1-5-32-545", "/Q"];
            super::succeed(&super::tool("icacls.exe").unwrap(), &users).unwrap();
        };
        let guard = super::SystemRootAccess;
        let refused = |root: &Path| {
            let made = guard.make(root);
            let too_wide = matches!(made, Err(fire_state::StateError::AccessTooWide { .. }));
            assert!(too_wide, "{made:?}");
        };

        // One that is not there, and an empty one of another account, become the administrators'.
        std::fs::create_dir(at("empty")).unwrap();
        give(&at("empty"));
        for name in ["new", "empty"] {
            guard.make(&at(name)).unwrap();
            guard.check(&at(name)).unwrap();
            super::secure_folder(&at(name).join("helper")).unwrap();
        }

        // One that holds something, and one that holds something of another account.
        std::fs::create_dir(at("theirs")).unwrap();
        std::fs::write(at("theirs").join("kept"), "kept").unwrap();
        give(&at("theirs"));
        refused(&at("theirs"));
        assert!(super::secure_folder(&at("theirs")).is_err());
        std::fs::create_dir(at("ours")).unwrap();
        std::fs::write(at("ours").join("kept"), "kept").unwrap();
        give(&at("ours").join("kept"));
        refused(&at("ours"));
        assert!(super::secure_folder(&at("ours")).is_err());
        for name in ["theirs", "ours"] {
            let kept = at(name).join("kept");
            assert_eq!(std::fs::read_to_string(&kept).unwrap(), "kept");
        }
        assert!(super::the_administrators_own(&at("ours").join("kept")).is_err());
    }

    #[test]
    fn a_program_others_may_replace_is_told_from_windows_own() {
        let windows = PathBuf::from(std::env::var_os("SystemRoot").unwrap());
        let system = windows.join("System32").join("icacls.exe");
        super::only_administrators_could_replace(&system).unwrap();

        let mine = tempfile::tempdir().unwrap();
        let program = mine.path().join("fire.exe");
        std::fs::write(&program, "a program").unwrap();
        let folder = mine.path().to_string_lossy().into_owned();
        let everybody = ["/grant", "*S-1-1-0:(OI)(CI)M", "/Q"];
        let arguments: Vec<&str> = std::iter::once(&*folder).chain(everybody).collect();
        super::succeed(&super::tool("icacls.exe").unwrap(), &arguments).unwrap();
        assert!(super::only_administrators_could_replace(&program).is_err());
        assert!(super::only_administrators_could_replace(Path::new("fire.exe")).is_err());
    }

    /// Read from text alone: no access list of the machine is read or written.
    #[test]
    fn an_access_list_for_the_owners_alone_passes_and_any_other_principal_does_not() {
        assert!(crate::descriptor::owners_only(
            "C:\\root\r\nD:PAI(A;OICI;FA;;;SY)(A;OICI;FA;;;BA)\r\n"
        ));
        assert!(crate::descriptor::owners_only(
            "D:P(A;OICI;FA;;;S-1-5-18)(A;OICI;FA;;;S-1-5-32-544)(D;;FA;;;WD)"
        ));
        for wide in [
            "D:PAI(A;OICI;FA;;;SY)(A;OICI;0x1200a9;;;BU)",
            "D:AI(A;OICIID;FA;;;SY)(A;OICIID;FA;;;S-1-5-21-1-2-3-1001)",
            "D:PAI(A;OICI;FA;;;WD)",
            "D:P",
            "no descriptor at all",
        ] {
            assert!(!crate::descriptor::owners_only(wide), "{wide}");
        }
    }
}

/// The system's firewall, through its own interface (spec F10, D-F10-68): no tool is started
/// and no text a tool prints is read back, so nothing depends on the system's language. Run by
/// no test on the build machine; its proof waits for a Windows test machine.
#[allow(unsafe_code)]
mod firewall {
    use std::path::Path;

    use windows::Win32::Foundation::{ERROR_FILE_NOT_FOUND, VARIANT_TRUE};
    use windows::Win32::NetworkManagement::WindowsFirewall::{
        INetFwPolicy2, INetFwRule, INetFwRules, NET_FW_ACTION_BLOCK, NET_FW_PROFILE2_ALL,
        NET_FW_RULE_DIR_OUT, NetFwPolicy2, NetFwRule,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
    };
    use windows::core::{BSTR, HRESULT};

    use crate::system::SysError;

    fn failed(what: &str) -> impl Fn(windows::core::Error) -> SysError + '_ {
        move |error| SysError::Io(format!("{what}: {error}"))
    }

    /// The firewall's rules.
    fn rules() -> Result<INetFwRules, SysError> {
        // SAFETY: plain values. The call prepares this thread for the system's components; a
        // thread already prepared answers so, and either way the calls below can be made.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        // SAFETY: the class and the interface are the system's own, created in this process.
        let policy: INetFwPolicy2 =
            unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER) }
                .map_err(failed("the firewall's policy"))?;
        // SAFETY: `policy` is a live interface of the system's.
        unsafe { policy.Rules() }.map_err(failed("the firewall's rules"))
    }

    /// The program the rule `name` blocks every outgoing connection of.
    pub(super) fn rule(name: &str) -> Result<Option<String>, SysError> {
        let rules = rules()?;
        // SAFETY: `rules` is a live interface; the name is an owned string of the system's
        // kind, alive for the call.
        let found = match unsafe { rules.Item(&BSTR::from(name)) } {
            Ok(rule) => rule,
            Err(error) if error.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0) => {
                return Ok(None);
            }
            Err(error) => return Err(failed("a firewall rule")(error)),
        };
        // SAFETY: `found` is a live interface of a rule; each call reads one of its members.
        let (direction, action, enabled, program) = unsafe {
            (
                found.Direction(),
                found.Action(),
                found.Enabled(),
                found.ApplicationName(),
            )
        };
        let ours = direction.is_ok_and(|direction| direction == NET_FW_RULE_DIR_OUT)
            && action.is_ok_and(|action| action == NET_FW_ACTION_BLOCK)
            && enabled.is_ok_and(|enabled| enabled == VARIANT_TRUE);
        match program {
            Ok(program) if ours && !program.is_empty() => Ok(Some(program.to_string())),
            _ => Err(SysError::NotHere(format!(
                "a firewall rule named `{name}` that is not an enabled block of one program's \
                 outgoing connections"
            ))),
        }
    }

    /// Adds the rule `name`: every outgoing connection of `program` blocked, on every profile.
    pub(super) fn add(name: &str, program: &Path) -> Result<(), SysError> {
        let rules = rules()?;
        // SAFETY: the class and the interface are the system's own, created in this process.
        let rule: INetFwRule = unsafe { CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER) }
            .map_err(failed("a new firewall rule"))?;
        let path = program.to_string_lossy();
        let description = format!("Keeps {path} off the network (Ever Fire)");
        // SAFETY: `rule` and `rules` are live interfaces; every string is owned and alive for
        // its call.
        unsafe {
            rule.SetName(&BSTR::from(name))
                .and_then(|()| rule.SetDescription(&BSTR::from(description.as_str())))
                .and_then(|()| rule.SetApplicationName(&BSTR::from(path.as_ref())))
                .and_then(|()| rule.SetDirection(NET_FW_RULE_DIR_OUT))
                .and_then(|()| rule.SetAction(NET_FW_ACTION_BLOCK))
                .and_then(|()| rule.SetProfiles(NET_FW_PROFILE2_ALL.0))
                .and_then(|()| rule.SetEnabled(VARIANT_TRUE))
                .and_then(|()| rules.Add(&rule))
        }
        .map_err(failed("the firewall rule"))
    }

    /// Removes the rule `name`.
    pub(super) fn remove(name: &str) -> Result<(), SysError> {
        let rules = rules()?;
        // SAFETY: `rules` is a live interface; the name is owned and alive for the call.
        unsafe { rules.Remove(&BSTR::from(name)) }.map_err(failed("the firewall rule"))
    }
}
