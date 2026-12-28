// SPDX-License-Identifier: Apache-2.0
//! The environment a program is started with: built from nothing, never inherited (spec F10,
//! D-F10-10).
//!
//! It holds three things and no fourth:
//!
//! 1. a short, closed set of names a system needs for a program to run at all;
//! 2. the home, cache, configuration and temporary folders, pointed **into the folder the
//!    program was given**, so that what it caches is under the state root and goes when its
//!    folder does;
//! 3. what the caller states — a service definition's `env`, or a `run` step's.
//!
//! No proxy setting, no credential and nothing of the user's shell reaches the child. A
//! caller may not state a name that changes what code a process loads or where it finds
//! programs, nor one of the names above ([`EnvError::Reserved`], `ENV_RESERVED`).

use std::collections::BTreeMap;
use std::path::Path;

/// The family of operating system an environment is built for. The tables are data, so the
/// table of every system can be read and tested on any of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum System {
    /// Windows.
    Windows,
    /// Linux.
    Linux,
    /// macOS.
    Macos,
}

impl System {
    /// The system this build runs on.
    pub const HOST: Self = if cfg!(windows) {
        Self::Windows
    } else if cfg!(target_os = "macos") {
        Self::Macos
    } else {
        Self::Linux
    };

    /// Every system, for the names that are reserved on all of them.
    pub const ALL: [Self; 3] = [Self::Windows, Self::Linux, Self::Macos];

    /// Names whose value is a fact about the machine, copied from Fire's own environment.
    ///
    /// On Windows a program cannot open a socket or find the system's own libraries without
    /// the system's root folder. The other systems need nothing of this kind.
    pub const fn machine_names(self) -> &'static [&'static str] {
        match self {
            Self::Windows => &["SystemRoot", "SystemDrive", "windir"],
            Self::Linux | Self::Macos => &[],
        }
    }

    /// Names given one fixed value.
    ///
    /// Where a search path is absent, the C library of some systems falls back to one that
    /// begins with the working folder; stating the system's own two folders closes that.
    pub const fn fixed(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Windows => &[],
            Self::Linux | Self::Macos => &[("PATH", "/usr/bin:/bin")],
        }
    }

    /// The folders a program looks for by name, and where each is inside the folder the
    /// program was given (with forward slashes). The launcher creates them.
    pub const fn folders(self) -> &'static [(&'static str, &'static str)] {
        match self {
            Self::Windows => &[
                ("USERPROFILE", "home"),
                ("APPDATA", "home/AppData/Roaming"),
                ("LOCALAPPDATA", "home/AppData/Local"),
                ("TEMP", "tmp"),
                ("TMP", "tmp"),
            ],
            Self::Linux => &[
                ("HOME", "home"),
                ("XDG_CACHE_HOME", "cache"),
                ("XDG_CONFIG_HOME", "config"),
                ("XDG_DATA_HOME", "data"),
                ("TMPDIR", "tmp"),
            ],
            Self::Macos => &[("HOME", "home"), ("TMPDIR", "tmp")],
        }
    }
}

/// Names that decide where a system finds programs, on any system.
const SEARCH_NAMES: &[&str] = &["PATH", "PATHEXT", "COMSPEC"];
/// Prefixes of the names a system's loader reads to decide what code a process loads.
const LOADER_PREFIXES: &[&str] = &["LD_", "DYLD_"];
/// The names an interpreter reads to decide what code it loads: to an interpreter what the
/// loader's are to a native program (spec F10, D-F10-80, D-F10-95).
const INTERPRETER_NAMES: &[&str] = &[
    "PYTHONPATH",
    "PYTHONHOME",
    "PYTHONSTARTUP",
    "PYTHONUSERBASE",
    "PYTHONEXECUTABLE",
    "PYTHONPLATLIBDIR",
];

/// The two reserved names a definition may set to a folder of the program's own unpack (spec
/// F10, D-F10-121): where an interpreter the program carries finds its own library. They reach a
/// process only through the supervisor's check, never as a caller's own value.
pub const INTERPRETER_HOMES: [&str; 2] = ["PYTHONHOME", "PYTHONPATH"];

/// Whether `name` is one of [`INTERPRETER_HOMES`], in any case.
pub fn is_interpreter_home(name: &str) -> bool {
    INTERPRETER_HOMES
        .iter()
        .any(|home| home.eq_ignore_ascii_case(name))
}

/// Why an environment cannot be built.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EnvError {
    /// The caller states a name that changes what a process loads or where it finds
    /// programs, or one of the names Fire sets itself (`ENV_RESERVED`).
    #[error("the environment name `{name}` is reserved")]
    Reserved {
        /// The name as it was stated.
        name: String,
    },
    /// A name or a value no system can carry: an empty name, a `=` in a name, or a NUL.
    #[error("the environment variable `{name}` cannot be passed to a program")]
    Unusable {
        /// The name as it was stated.
        name: String,
    },
}

/// Whether a caller may not state `name`. The same names are reserved on every system, and
/// they compare without regard to case, as the strictest system compares them.
pub fn is_reserved(name: &str) -> bool {
    let same = |other: &str| name.eq_ignore_ascii_case(other);
    let upper = name.to_ascii_uppercase();
    SEARCH_NAMES.iter().any(|other| same(other))
        || INTERPRETER_NAMES.iter().any(|other| same(other))
        || LOADER_PREFIXES
            .iter()
            .any(|prefix| upper.starts_with(prefix))
        || System::ALL.iter().any(|system| {
            system.machine_names().iter().any(|other| same(other))
                || system.fixed().iter().any(|(other, _)| same(other))
                || system.folders().iter().any(|(other, _)| same(other))
        })
}

/// Whether `name` is letters, digits and underscores, and does not begin with a digit: a name
/// every program that is handed it reads as that one variable (D-F10-132).
pub fn is_plain(name: &str) -> bool {
    let plain = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    let begins_plain = name
        .bytes()
        .next()
        .is_some_and(|byte| !byte.is_ascii_digit());
    begins_plain && name.bytes().all(plain)
}

/// Checks what a caller states, before anything is created.
pub fn check(own: &BTreeMap<String, String>) -> Result<(), EnvError> {
    for (name, value) in own {
        if name.is_empty() || name.contains(['=', '\0']) || value.contains('\0') {
            return Err(EnvError::Unusable { name: name.clone() });
        }
        if is_reserved(name) {
            return Err(EnvError::Reserved { name: name.clone() });
        }
    }
    Ok(())
}

/// The whole environment of a program whose folder is `folder`.
///
/// `machine` reads one name of Fire's own environment; a name the machine does not have is
/// left out, never set to an empty value.
pub fn build(
    system: System,
    folder: &Path,
    own: &BTreeMap<String, String>,
    machine: impl Fn(&str) -> Option<String>,
) -> Result<BTreeMap<String, String>, EnvError> {
    check(own)?;
    let mut environment = BTreeMap::new();
    for name in system.machine_names() {
        if let Some(value) = machine(name) {
            environment.insert((*name).to_owned(), value);
        }
    }
    for (name, value) in system.fixed() {
        environment.insert((*name).to_owned(), (*value).to_owned());
    }
    for (name, inside) in system.folders() {
        let mut path = folder.to_path_buf();
        path.extend(inside.split('/'));
        environment.insert((*name).to_owned(), path.to_string_lossy().into_owned());
    }
    environment.extend(
        own.iter()
            .map(|(name, value)| (name.clone(), value.clone())),
    );
    Ok(environment)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn own(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
            .collect()
    }

    #[test]
    fn a_reserved_name_is_refused() {
        for name in [
            "PATH",
            "Path",
            "LD_PRELOAD",
            "ld_library_path",
            "DYLD_INSERT_LIBRARIES",
            "PATHEXT",
            "ComSpec",
            "HOME",
            "USERPROFILE",
            "TMPDIR",
            "temp",
            "SystemRoot",
            "XDG_CACHE_HOME",
            "PYTHONPATH",
            "PythonHome",
            "pythonstartup",
            "PYTHONUSERBASE",
            "PyThOnExEcUtAbLe",
            "PYTHONPLATLIBDIR",
        ] {
            assert_eq!(
                check(&own(&[(name, "x")])),
                Err(EnvError::Reserved {
                    name: name.to_owned()
                }),
                "{name}"
            );
        }
        assert_eq!(
            check(&own(&[
                ("ITS_OWN_SETTING", "1"),
                ("PATHS", "x"),
                ("PYTHONUNBUFFERED", "1")
            ])),
            Ok(())
        );
    }

    /// D-F10-132: what a container's secret may be named by, so that a runtime reads the name as
    /// one variable and nothing else.
    #[test]
    fn a_plain_name_is_letters_digits_and_underscores() {
        for name in ["EXAMPLE_KEY", "_KEY", "key2"] {
            assert!(is_plain(name), "{name}");
        }
        for name in [
            "",
            "*",
            "EXAMPLE_*",
            "2KEY",
            "A=B",
            "A B",
            "A-B",
            "A.B",
            "CLÉ",
        ] {
            assert!(!is_plain(name), "{name:?}");
        }
    }

    #[test]
    fn a_name_no_system_can_carry_is_refused() {
        for (name, value) in [("", "x"), ("A=B", "x"), ("A", "x\0y"), ("A\0", "x")] {
            assert!(
                matches!(
                    check(&own(&[(name, value)])),
                    Err(EnvError::Unusable { .. })
                ),
                "{name:?}"
            );
        }
    }

    #[test]
    fn the_environment_is_the_three_parts_and_nothing_else() {
        let folder = Path::new("root").join("services").join("one");
        for system in System::ALL {
            let stated = own(&[("ITS_OWN_SETTING", "1")]);
            // A machine that has every name anybody could ask for: only the closed set is read.
            let built = build(system, &folder, &stated, |name| {
                Some(format!("machine {name}"))
            })
            .unwrap();
            let mut expected: Vec<&str> = vec!["ITS_OWN_SETTING"];
            expected.extend(system.machine_names());
            expected.extend(system.fixed().iter().map(|(name, _)| *name));
            expected.extend(system.folders().iter().map(|(name, _)| *name));
            expected.sort_unstable();
            let names: Vec<&str> = built.keys().map(String::as_str).collect();
            assert_eq!(names, expected, "{system:?}");
            for (name, _) in system.folders() {
                assert!(
                    Path::new(&built[*name]).starts_with(&folder),
                    "{system:?}: {name} is outside the program's folder"
                );
            }
        }
    }

    #[test]
    fn what_the_machine_does_not_have_is_left_out_and_not_empty() {
        let built = build(System::Windows, Path::new("x"), &BTreeMap::new(), |_| None).unwrap();
        for name in System::Windows.machine_names() {
            assert!(!built.contains_key(*name), "{name}");
        }
    }

    #[test]
    fn every_system_keeps_home_and_temporary_files_inside() {
        // A-F10-5 asks for the home and the temporary folder on every system.
        for system in System::ALL {
            let places: Vec<&str> = system.folders().iter().map(|(_, place)| *place).collect();
            assert!(
                places.contains(&"home") && places.contains(&"tmp"),
                "{system:?}"
            );
        }
    }
}
