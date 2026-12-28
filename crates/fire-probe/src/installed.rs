// SPDX-License-Identifier: Apache-2.0
//! What the system can install with and run containers in, which boot this is, and the shared
//! runtimes an engine build loads from the system (spec F02, D-F02-54 … D-F02-56).
//!
//! Every reading here is behind a small trait or takes its input as text, so that the tables
//! and the parsers are tested on every system from recorded answers. Nothing is started, the
//! search path is never read, and the document holds kinds and versions, never a path
//! (D-F02-10).

use std::path::{Path, PathBuf};

use fire_types::recipe::PkgManager;
use fire_types::{ContainerRuntime, OsFamily, RuntimeStatus, SharedRuntime};

/// Whether a file is where the system keeps it. `None`: the place could not be read, which is
/// not the same answer as "not there".
pub trait Places {
    /// Whether `path` is a file.
    fn is_file(&self, path: &Path) -> Option<bool>;
}

/// The file system as it is.
#[derive(Debug, Clone, Copy, Default)]
pub struct Disk;

impl Places for Disk {
    fn is_file(&self, path: &Path) -> Option<bool> {
        match std::fs::metadata(path) {
            Ok(found) => Some(found.is_file()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Some(false),
            Err(_) => None,
        }
    }
}

/// The folders the tables are relative to on Windows, from the system's own variables.
#[derive(Debug, Clone, Default)]
pub struct Folders {
    /// `%SystemRoot%`.
    pub system_root: Option<PathBuf>,
    /// `%ProgramFiles%`.
    pub program_files: Option<PathBuf>,
    /// `%LOCALAPPDATA%`, the person's own.
    pub local_app_data: Option<PathBuf>,
}

impl Folders {
    /// The folders of this process's environment.
    pub fn of_this_process() -> Self {
        let var = |name: &str| {
            std::env::var_os(name)
                .map(PathBuf::from)
                .filter(|path| path.is_absolute())
        };
        Self {
            system_root: var("SystemRoot"),
            program_files: var("ProgramFiles"),
            local_app_data: var("LOCALAPPDATA"),
        }
    }

    /// The native system folder, where a 64-bit process loads a system library from.
    pub fn system32(&self) -> Option<PathBuf> {
        self.system_root.as_ref().map(|root| root.join("System32"))
    }
}

/// Where each package manager's programs are on `family`: a manager is there when **every**
/// program of its row is (D-F02-55).
pub fn manager_places(family: OsFamily, folders: &Folders) -> Vec<(PkgManager, Vec<PathBuf>)> {
    let at = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<Vec<_>>();
    match family {
        OsFamily::Linux => vec![
            (
                PkgManager::Apt,
                at(&["/usr/bin/apt-get", "/usr/bin/dpkg-query"]),
            ),
            (PkgManager::Dnf, at(&["/usr/bin/dnf", "/usr/bin/rpm"])),
            (PkgManager::Zypper, at(&["/usr/bin/zypper"])),
            (PkgManager::Pacman, at(&["/usr/bin/pacman"])),
        ],
        OsFamily::Windows => folders
            .local_app_data
            .as_ref()
            .map(|local| {
                vec![(
                    PkgManager::Winget,
                    vec![
                        local
                            .join("Microsoft")
                            .join("WindowsApps")
                            .join("winget.exe"),
                    ],
                )]
            })
            .unwrap_or_default(),
        OsFamily::Macos => vec![(PkgManager::Brew, at(&["/opt/homebrew/bin/brew"]))],
        OsFamily::Other => Vec::new(),
    }
}

/// The places Homebrew may be on a Mac besides the first: it is one manager wherever it is.
fn more_brew() -> PathBuf {
    PathBuf::from("/usr/local/bin/brew")
}

/// Where each container runtime's program may be on `family`: a runtime is there when **any**
/// place of its row holds it (D-F02-55).
pub fn runtime_places(
    family: OsFamily,
    folders: &Folders,
) -> Vec<(ContainerRuntime, Vec<PathBuf>)> {
    let at = |paths: &[&str]| paths.iter().map(PathBuf::from).collect::<Vec<_>>();
    match family {
        OsFamily::Linux | OsFamily::Macos => vec![
            (
                ContainerRuntime::Docker,
                at(&["/usr/bin/docker", "/usr/local/bin/docker"]),
            ),
            (
                ContainerRuntime::Podman,
                at(&["/usr/bin/podman", "/usr/local/bin/podman"]),
            ),
        ],
        OsFamily::Windows => folders
            .program_files
            .as_ref()
            .map(|files| {
                vec![
                    (
                        ContainerRuntime::Docker,
                        vec![
                            files
                                .join("Docker")
                                .join("Docker")
                                .join("resources")
                                .join("bin")
                                .join("docker.exe"),
                        ],
                    ),
                    (
                        ContainerRuntime::Podman,
                        vec![files.join("RedHat").join("Podman").join("podman.exe")],
                    ),
                ]
            })
            .unwrap_or_default(),
        OsFamily::Other => Vec::new(),
    }
}

/// The program of a container runtime, from the same table the probe reads (D-F02-55): what
/// the executor starts when `container` is built, never the document's word for it.
pub fn program(kind: ContainerRuntime) -> Option<PathBuf> {
    let folders = Folders::of_this_process();
    runtime_places(crate::os::family(), &folders)
        .into_iter()
        .find(|(found, _)| *found == kind)
        .and_then(|(_, paths)| {
            paths
                .into_iter()
                .find(|path| Disk.is_file(path) == Some(true))
        })
}

/// The package managers found: each whose every program is at its place. `None`: a place
/// could not be read, so the list would read as complete when it is not.
pub fn managers(
    places: &dyn Places,
    family: OsFamily,
    folders: &Folders,
) -> Option<Vec<PkgManager>> {
    let mut found = Vec::new();
    for (manager, paths) in manager_places(family, folders) {
        let mut all = true;
        for path in &paths {
            all &= places.is_file(path)?;
        }
        if manager == PkgManager::Brew && !all {
            all = places.is_file(&more_brew())?;
        }
        if all {
            found.push(manager);
        }
    }
    Some(found)
}

/// The container runtimes found: each with a program at one of its places. `None`: a place
/// could not be read.
pub fn runtimes(
    places: &dyn Places,
    family: OsFamily,
    folders: &Folders,
) -> Option<Vec<ContainerRuntime>> {
    let mut found = Vec::new();
    for (runtime, paths) in runtime_places(family, folders) {
        let mut any = false;
        for path in &paths {
            any |= places.is_file(path)?;
        }
        if any {
            found.push(runtime);
        }
    }
    Some(found)
}

/// The two files of the Visual C++ runtime every Windows engine build imports (D-F02-56).
pub const VC_RUNTIME_FILES: [&str; 2] = ["vcruntime140.dll", "msvcp140.dll"];

/// The Visual C++ runtime in `system32`: `present` when both of its files are there, with
/// `version`, the first file's own; `missing` when either is not. `None`: the folder is not
/// known or could not be read.
pub fn vc_runtime(
    places: &dyn Places,
    system32: Option<&Path>,
    version: impl FnOnce(&Path) -> Option<String>,
) -> Option<SharedRuntime> {
    let folder = system32?;
    let mut both = true;
    for file in VC_RUNTIME_FILES {
        both &= places.is_file(&folder.join(file))?;
    }
    Some(if both {
        SharedRuntime {
            status: RuntimeStatus::Present,
            version: version(&folder.join(VC_RUNTIME_FILES[0])),
        }
    } else {
        SharedRuntime {
            status: RuntimeStatus::Missing,
            version: None,
        }
    })
}

/// A time in seconds since the Unix epoch, as the document writes a boot's: RFC 3339, to the
/// second.
pub fn boot_time(seconds: i64) -> Option<String> {
    fire_types::Timestamp::from_unix_millis(seconds.checked_mul(1000)?).map(|at| at.to_string())
}

/// The kernel's identifier of this boot, as `/proc/sys/kernel/random/boot_id` holds it: one
/// line of 36 characters, hexadecimal digits and four dashes. Anything else is not read.
pub fn linux_boot_id(text: &str) -> Option<String> {
    let id = text.trim();
    let shaped = id.len() == 36
        && id.char_indices().all(|(at, character)| match at {
            8 | 13 | 18 | 23 => character == '-',
            _ => character.is_ascii_hexdigit(),
        });
    shaped.then(|| id.to_ascii_lowercase())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;

    /// A file system recorded as a set of files, with places that cannot be read.
    #[derive(Default)]
    struct Recorded {
        files: BTreeSet<PathBuf>,
        unreadable: BTreeSet<PathBuf>,
    }

    impl Places for Recorded {
        fn is_file(&self, path: &Path) -> Option<bool> {
            if self.unreadable.contains(path) {
                return None;
            }
            Some(self.files.contains(path))
        }
    }

    fn with(files: &[&str]) -> Recorded {
        Recorded {
            files: files.iter().map(PathBuf::from).collect(),
            ..Recorded::default()
        }
    }

    /// A place under `folder`, joined as the tables join it: a Windows path's separators are
    /// only text on the other systems these tests run on.
    fn under(folder: &str, parts: &[&str]) -> PathBuf {
        parts
            .iter()
            .fold(PathBuf::from(folder), |path, part| path.join(part))
    }

    fn holding(files: &[PathBuf]) -> Recorded {
        Recorded {
            files: files.iter().cloned().collect(),
            ..Recorded::default()
        }
    }

    /// A-F02-40: nothing here reads the search path or starts a program.
    #[test]
    fn no_search_path_is_read_and_no_program_is_started() {
        let source = include_str!("installed.rs");
        for refused in [
            ["var_os(\"", "PATH\")"].concat(),
            ["var(\"", "PATH\")"].concat(),
            ["Command", "::new"].concat(),
            ["wh", "ich"].concat() + "(",
        ] {
            assert!(!source.contains(&refused), "{refused}");
        }
    }

    #[test]
    fn a_manager_is_there_when_every_program_of_its_row_is() {
        let folders = Folders::default();
        let debian = with(&["/usr/bin/apt-get", "/usr/bin/dpkg-query", "/usr/bin/rpm"]);
        assert_eq!(
            managers(&debian, OsFamily::Linux, &folders),
            Some(vec![PkgManager::Apt])
        );
        let none = with(&[]);
        assert_eq!(managers(&none, OsFamily::Linux, &folders), Some(Vec::new()));
        let mut blind = with(&["/usr/bin/apt-get"]);
        blind
            .unreadable
            .insert(PathBuf::from("/usr/bin/dpkg-query"));
        assert_eq!(
            managers(&blind, OsFamily::Linux, &folders),
            None,
            "unknown is never none"
        );
        let mac = with(&["/usr/local/bin/brew"]);
        assert_eq!(
            managers(&mac, OsFamily::Macos, &folders),
            Some(vec![PkgManager::Brew])
        );
        let local = r"C:\Users\someone\AppData\Local";
        let windows = Folders {
            local_app_data: Some(PathBuf::from(local)),
            ..Folders::default()
        };
        let alias = holding(&[under(local, &["Microsoft", "WindowsApps", "winget.exe"])]);
        assert_eq!(
            managers(&alias, OsFamily::Windows, &windows),
            Some(vec![PkgManager::Winget])
        );
        // On a system it cannot exist on, a manager is not looked for.
        assert_eq!(
            managers(&alias, OsFamily::Linux, &folders),
            Some(Vec::new())
        );
    }

    #[test]
    fn a_runtime_is_there_when_one_of_its_places_holds_it() {
        let files = r"C:\Program Files";
        let folders = Folders {
            program_files: Some(PathBuf::from(files)),
            ..Folders::default()
        };
        let desktop = holding(&[under(
            files,
            &["Docker", "Docker", "resources", "bin", "docker.exe"],
        )]);
        assert_eq!(
            runtimes(&desktop, OsFamily::Windows, &folders),
            Some(vec![ContainerRuntime::Docker])
        );
        let both = with(&["/usr/local/bin/docker", "/usr/bin/podman"]);
        assert_eq!(
            runtimes(&both, OsFamily::Linux, &Folders::default()),
            Some(vec![ContainerRuntime::Docker, ContainerRuntime::Podman])
        );
        let mut blind = with(&[]);
        blind.unreadable.insert(PathBuf::from("/usr/bin/docker"));
        assert_eq!(runtimes(&blind, OsFamily::Linux, &Folders::default()), None);
    }

    #[test]
    fn the_visual_cpp_runtime_needs_both_files_and_states_the_first_ones_version() {
        let system32 = r"C:\Windows\System32";
        let folder = PathBuf::from(system32);
        let both = holding(&[
            under(system32, &["vcruntime140.dll"]),
            under(system32, &["msvcp140.dll"]),
        ]);
        let found = vc_runtime(&both, Some(&folder), |file| {
            assert!(file.ends_with("vcruntime140.dll"));
            Some("14.50.35719.0".to_owned())
        });
        assert_eq!(
            found,
            Some(SharedRuntime {
                status: RuntimeStatus::Present,
                version: Some("14.50.35719.0".to_owned()),
            })
        );
        let one = holding(&[under(system32, &["vcruntime140.dll"])]);
        assert_eq!(
            vc_runtime(&one, Some(&folder), |_| None).map(|found| found.status),
            Some(RuntimeStatus::Missing)
        );
        assert_eq!(vc_runtime(&one, None, |_| None), None);
    }

    #[test]
    fn a_boot_is_written_as_the_document_states() {
        assert_eq!(boot_time(0).as_deref(), Some("1970-01-01T00:00:00.000Z"));
        assert_eq!(
            linux_boot_id("6F9619FF-8B86-D011-B42D-00C04FC964FF\n").as_deref(),
            Some("6f9619ff-8b86-d011-b42d-00c04fc964ff")
        );
        assert_eq!(linux_boot_id("not a boot"), None);
        assert_eq!(linux_boot_id(""), None);
    }
}
