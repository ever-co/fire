// SPDX-License-Identifier: Apache-2.0
//! Where the state root is, per install scope and operating system (spec F01, D-F01-11).
//!
//! | | User scope | System scope |
//! |---|---|---|
//! | Windows | `%USERPROFILE%\.ever\fire` | `%ProgramData%\Ever\Fire` |
//! | Linux | `$XDG_DATA_HOME/ever-fire` or `~/.local/share/ever-fire` | `/var/lib/ever-fire` |
//! | macOS | `~/Library/Application Support/Ever Fire` | `/Library/Application Support/Ever Fire` |
//!
//! An explicit folder (the `--state-dir` flag, then `FIRE_STATE_DIR`) overrides the table.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

use fire_types::InstallScope;

use crate::{Result, StateError};

/// Environment variable that names the state root.
pub const STATE_DIR_ENV: &str = "FIRE_STATE_DIR";
/// Environment variable that names the install scope.
pub const SCOPE_ENV: &str = "FIRE_SCOPE";

/// The operating-system families Fire runs on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Os {
    /// Windows.
    Windows,
    /// Linux, and other Unix systems that follow the same folder conventions.
    Linux,
    /// macOS.
    Macos,
}

impl Os {
    /// The system this binary was built for.
    pub const fn current() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else if cfg!(target_os = "macos") {
            Self::Macos
        } else {
            Self::Linux
        }
    }

    /// The name used in reports: `windows`, `linux` or `macos`.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Windows => "windows",
            Self::Linux => "linux",
            Self::Macos => "macos",
        }
    }

    const fn separator(self) -> char {
        match self {
            Self::Windows => '\\',
            Self::Linux | Self::Macos => '/',
        }
    }
}

/// What root resolution reads from its surroundings. Injectable, so every operating system's
/// rules can be tested on any host.
pub trait Env {
    /// The value of an environment variable, if it is set.
    fn var(&self, name: &str) -> Option<OsString>;
    /// The user's home folder, if the system knows it.
    fn home_dir(&self) -> Option<PathBuf>;
    /// Windows' machine-wide data folder, independent of the process environment.
    fn program_data(&self) -> Option<String> {
        None
    }
}

/// The real process environment.
#[derive(Debug, Clone, Copy, Default)]
pub struct ProcessEnv;

impl Env for ProcessEnv {
    fn var(&self, name: &str) -> Option<OsString> {
        std::env::var_os(name)
    }

    fn home_dir(&self) -> Option<PathBuf> {
        std::env::home_dir()
    }

    #[cfg(windows)]
    fn program_data(&self) -> Option<String> {
        // The shell's known-folder lookup can expand SystemDrive from the caller. Read
        // the unexpanded machine settings instead (D-F01-62). Neither key is per-user.
        let version = windows_registry::LOCAL_MACHINE
            .open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion")
            .ok()?;
        let configured = version
            .open("ProfileList")
            .ok()?
            .get_string("ProgramData")
            .ok()?;
        machine_data_path(
            &configured,
            version.get_string("SystemRoot").ok().as_deref(),
        )
    }
}

/// Accept a local drive path or the standard drive token, resolved from the registered Windows
/// directory. Unknown variables or missing values must never redirect an elevated write.
#[cfg(any(windows, test))]
fn machine_data_path(configured: &str, windows: Option<&str>) -> Option<String> {
    fn drive(path: &str) -> Option<&str> {
        let bytes = path.as_bytes();
        (bytes.first()?.is_ascii_alphabetic() && bytes.get(1..3)? == br":\").then(|| &path[..2])
    }
    let data = configured.trim_end_matches('\\');
    let (prefix, rest) = data.split_once('\\')?;
    let path = if prefix.eq_ignore_ascii_case("%SystemDrive%") {
        format!(r"{}\{rest}", drive(windows?)?)
    } else {
        drive(data)?;
        data.to_owned()
    };
    if rest.contains(['%', ':', '/', '\0'])
        || rest.split('\\').any(|part| matches!(part, "" | "." | ".."))
    {
        return None;
    }
    Some(path)
}

/// A fixed environment, for tests.
#[derive(Debug, Clone, Default)]
pub struct FixedEnv {
    vars: BTreeMap<String, String>,
    home: Option<PathBuf>,
    program_data: Option<String>,
}

impl FixedEnv {
    /// An environment with no variable and no home folder.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a variable.
    #[must_use]
    pub fn with_var(mut self, name: &str, value: &str) -> Self {
        self.vars.insert(name.to_owned(), value.to_owned());
        self
    }

    /// Sets the home folder.
    #[must_use]
    pub fn with_home(mut self, home: &str) -> Self {
        self.home = Some(PathBuf::from(home));
        self
    }

    /// Sets the machine's Windows data folder, independently of any variables.
    #[must_use]
    pub fn with_program_data(mut self, path: &str) -> Self {
        self.program_data = Some(path.to_owned());
        self
    }
}

impl Env for FixedEnv {
    fn var(&self, name: &str) -> Option<OsString> {
        self.vars.get(name).map(OsString::from)
    }

    fn home_dir(&self) -> Option<PathBuf> {
        self.home.clone()
    }

    fn program_data(&self) -> Option<String> {
        self.program_data.clone()
    }
}

/// How the state root was chosen.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RootSource {
    /// The `--state-dir` flag.
    Flag,
    /// The `FIRE_STATE_DIR` environment variable.
    Env,
    /// The default for the scope and operating system.
    Default,
}

impl RootSource {
    /// The name used in reports.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Flag => "flag",
            Self::Env => "env",
            Self::Default => "default",
        }
    }
}

/// A resolved state root and scope.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// The state root.
    pub root: PathBuf,
    /// How it was chosen.
    pub root_source: RootSource,
    /// The install scope.
    pub scope: InstallScope,
}

/// The default state root for a scope on an operating system.
pub fn default_root(os: Os, scope: InstallScope, env: &dyn Env) -> Result<PathBuf> {
    let joined = match (os, scope) {
        (Os::Windows, InstallScope::User) => {
            let profile = non_empty(env, "USERPROFILE")
                .or_else(|| home_text(env))
                .ok_or_else(|| no_root("the user profile folder is unknown (USERPROFILE)"))?;
            join(os, &profile, &[".ever", "fire"])
        }
        (Os::Windows, InstallScope::System) => {
            let data = env
                .program_data()
                .ok_or_else(|| no_root("Windows' machine data folder is unknown"))?;
            join(os, &data, &["Ever", "Fire"])
        }
        (Os::Linux, InstallScope::User) => match non_empty(env, "XDG_DATA_HOME") {
            // The variable counts only when it holds an absolute path.
            Some(data) if data.starts_with('/') => join(os, &data, &["ever-fire"]),
            _ => join(os, &unix_home(env)?, &[".local", "share", "ever-fire"]),
        },
        (Os::Linux, InstallScope::System) => "/var/lib/ever-fire".to_owned(),
        (Os::Macos, InstallScope::User) => join(
            os,
            &unix_home(env)?,
            &["Library", "Application Support", "Ever Fire"],
        ),
        (Os::Macos, InstallScope::System) => "/Library/Application Support/Ever Fire".to_owned(),
    };
    Ok(PathBuf::from(joined))
}

/// Resolves the state root and the scope.
///
/// Root: `dir_flag`, then `FIRE_STATE_DIR`, then the default for the scope. Scope: `scope_flag`,
/// then `FIRE_SCOPE`, then the install record of an explicitly named root, then `user`.
pub fn resolve(
    dir_flag: Option<&Path>,
    scope_flag: Option<InstallScope>,
    os: Os,
    env: &dyn Env,
) -> Result<Resolved> {
    let explicit_scope = match scope_flag {
        Some(scope) => Some(scope),
        None => scope_from_env(env)?,
    };
    let named = dir_flag
        .map(|dir| (dir.to_path_buf(), RootSource::Flag))
        .or_else(|| non_empty(env, STATE_DIR_ENV).map(|dir| (PathBuf::from(dir), RootSource::Env)));

    if let Some((dir, root_source)) = named {
        let root = std::path::absolute(&dir).map_err(|e| StateError::io("resolve", &dir, e))?;
        let scope = explicit_scope
            .or_else(|| recorded_scope(&root))
            .unwrap_or(InstallScope::User);
        return Ok(Resolved {
            root,
            root_source,
            scope,
        });
    }

    let scope = explicit_scope.unwrap_or(InstallScope::User);
    Ok(Resolved {
        root: default_root(os, scope, env)?,
        root_source: RootSource::Default,
        scope,
    })
}

fn scope_from_env(env: &dyn Env) -> Result<Option<InstallScope>> {
    match non_empty(env, SCOPE_ENV).as_deref() {
        None => Ok(None),
        Some("user") => Ok(Some(InstallScope::User)),
        Some("system") => Ok(Some(InstallScope::System)),
        Some(other) => Err(no_root(&format!(
            "{SCOPE_ENV} must be `user` or `system`, not `{other}`"
        ))),
    }
}

/// The scope an existing root was installed with, if its install record can be read.
fn recorded_scope(root: &Path) -> Option<InstallScope> {
    crate::layout::inspect(root)
        .ok()
        .and_then(|inspection| inspection.install)
        .map(|install| install.scope)
}

fn non_empty(env: &dyn Env, name: &str) -> Option<String> {
    env.var(name)
        .map(|value| value.to_string_lossy().into_owned())
        .filter(|value| !value.is_empty())
}

fn home_text(env: &dyn Env) -> Option<String> {
    env.home_dir()
        .map(|home| home.to_string_lossy().into_owned())
        .filter(|home| !home.is_empty())
}

fn unix_home(env: &dyn Env) -> Result<String> {
    non_empty(env, "HOME")
        .or_else(|| home_text(env))
        .ok_or_else(|| no_root("the home folder is unknown (HOME)"))
}

fn no_root(reason: &str) -> StateError {
    StateError::NoRoot {
        reason: reason.to_owned(),
    }
}

/// Joins with the separator of the target system, whatever the host is.
fn join(os: Os, base: &str, parts: &[&str]) -> String {
    let separator = os.separator();
    let mut joined = base.trim_end_matches(['/', '\\']).to_owned();
    for part in parts {
        joined.push(separator);
        joined.push_str(part);
    }
    joined
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(os: Os, scope: InstallScope, env: &FixedEnv) -> String {
        default_root(os, scope, env)
            .unwrap()
            .to_string_lossy()
            .into_owned()
    }

    #[test]
    fn windows_roots() {
        let env = FixedEnv::new()
            .with_var("USERPROFILE", "C:\\Users\\sam")
            .with_var("ProgramData", "Z:\\Untrusted")
            .with_var("SystemDrive", "Z:")
            .with_program_data("D:\\ProgramData");
        assert_eq!(
            root(Os::Windows, InstallScope::User, &env),
            "C:\\Users\\sam\\.ever\\fire"
        );
        assert_eq!(
            root(Os::Windows, InstallScope::System, &env),
            "D:\\ProgramData\\Ever\\Fire"
        );
        let unknown = FixedEnv::new().with_var("ProgramData", "Z:\\Untrusted");
        assert!(default_root(Os::Windows, InstallScope::System, &unknown).is_err());
    }

    #[test]
    fn the_registered_drive_and_a_relocated_machine_folder_are_both_respected() {
        let windows = Some(r"F:\Windows");
        for (configured, expected) in [
            (r"%SystemDrive%\ProgramData", r"F:\ProgramData"),
            (r"%systemdrive%\Other Data\", r"F:\Other Data"),
            (r"D:\Shared\Data", r"D:\Shared\Data"),
        ] {
            assert_eq!(
                machine_data_path(configured, windows).as_deref(),
                Some(expected)
            );
        }
        assert_eq!(
            machine_data_path(r"E:\Data", None).as_deref(),
            Some(r"E:\Data")
        );
        assert_eq!(machine_data_path(r"%SystemDrive%\ProgramData", None), None);
        assert_eq!(
            machine_data_path(r"%SystemDrive%\Data", Some("x:relative")),
            None
        );
        for path in [
            "",
            r"data",
            r"D:relative",
            r"\data",
            r"\\server\share",
            r"%Other%\data",
            r"E:\%Other%\Data",
            r"F:\Common\..\Data",
            r"F:\",
            r"F:\Data:stream",
        ] {
            assert_eq!(machine_data_path(path, windows), None, "{path}");
        }
    }

    #[test]
    fn linux_roots() {
        let env = FixedEnv::new().with_var("HOME", "/home/sam");
        assert_eq!(
            root(Os::Linux, InstallScope::User, &env),
            "/home/sam/.local/share/ever-fire"
        );
        assert_eq!(
            root(Os::Linux, InstallScope::System, &env),
            "/var/lib/ever-fire"
        );
    }

    #[test]
    fn linux_honours_xdg_data_home_only_when_absolute() {
        let absolute = FixedEnv::new()
            .with_var("HOME", "/home/sam")
            .with_var("XDG_DATA_HOME", "/data/sam/");
        assert_eq!(
            root(Os::Linux, InstallScope::User, &absolute),
            "/data/sam/ever-fire"
        );
        for ignored in ["relative/dir", ""] {
            let env = FixedEnv::new()
                .with_var("HOME", "/home/sam")
                .with_var("XDG_DATA_HOME", ignored);
            assert_eq!(
                root(Os::Linux, InstallScope::User, &env),
                "/home/sam/.local/share/ever-fire"
            );
        }
    }

    #[test]
    fn macos_roots() {
        let env = FixedEnv::new().with_home("/Users/sam");
        assert_eq!(
            root(Os::Macos, InstallScope::User, &env),
            "/Users/sam/Library/Application Support/Ever Fire"
        );
        assert_eq!(
            root(Os::Macos, InstallScope::System, &env),
            "/Library/Application Support/Ever Fire"
        );
    }

    #[test]
    fn a_user_root_without_a_home_is_an_error() {
        for os in [Os::Windows, Os::Linux, Os::Macos] {
            assert!(matches!(
                default_root(os, InstallScope::User, &FixedEnv::new()),
                Err(StateError::NoRoot { .. })
            ));
        }
    }

    #[test]
    fn the_flag_wins_over_the_variable_and_the_variable_over_the_default() {
        let temp = tempfile::tempdir().unwrap();
        let from_flag = temp.path().join("flag");
        let from_env = temp.path().join("env");
        let env = FixedEnv::new()
            .with_var("HOME", "/home/sam")
            .with_var(STATE_DIR_ENV, &from_env.to_string_lossy());

        let resolved = resolve(Some(&from_flag), None, Os::Linux, &env).unwrap();
        assert_eq!(resolved.root, from_flag);
        assert_eq!(resolved.root_source, RootSource::Flag);

        let resolved = resolve(None, None, Os::Linux, &env).unwrap();
        assert_eq!(resolved.root, from_env);
        assert_eq!(resolved.root_source, RootSource::Env);

        let plain = FixedEnv::new().with_var("HOME", "/home/sam");
        let resolved = resolve(None, None, Os::Linux, &plain).unwrap();
        assert_eq!(resolved.root_source, RootSource::Default);
        assert_eq!(resolved.scope, InstallScope::User);
    }

    #[test]
    fn scope_comes_from_the_flag_then_the_variable() {
        let env = FixedEnv::new()
            .with_var("HOME", "/home/sam")
            .with_var(SCOPE_ENV, "system");
        let resolved = resolve(None, None, Os::Linux, &env).unwrap();
        assert_eq!(resolved.scope, InstallScope::System);
        assert_eq!(resolved.root, PathBuf::from("/var/lib/ever-fire"));

        let resolved = resolve(None, Some(InstallScope::User), Os::Linux, &env).unwrap();
        assert_eq!(resolved.scope, InstallScope::User);

        let bad = FixedEnv::new().with_var(SCOPE_ENV, "everyone");
        assert!(resolve(None, None, Os::Linux, &bad).is_err());
    }

    #[test]
    fn a_relative_override_becomes_absolute() {
        let resolved = resolve(
            Some(Path::new("some/relative/root")),
            None,
            Os::current(),
            &FixedEnv::new(),
        )
        .unwrap();
        assert!(resolved.root.is_absolute());
    }
}
