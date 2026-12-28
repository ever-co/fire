// SPDX-License-Identifier: Apache-2.0
//! The install manifest, `install.json`: where Fire finds it from its own program's path, and
//! what it says about whether Fire may update itself (spec F17, D-F17-29).

use std::path::{Path, PathBuf};

use fire_state::{RelPath, StateDir};
use fire_types::{InstallManifest, InstallMethod, InstallScope, InstallSummary};

use crate::error::Result;

/// The file name.
pub const MANIFEST: &str = "install.json";

/// The family of system a path rule is for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Family {
    /// Windows: the manifest sits beside `fire.exe`.
    Windows,
    /// Linux and macOS: `<prefix>/share/ever-fire/install.json` for `<prefix>/bin/fire`.
    Unix,
}

impl Family {
    /// This system's.
    pub const fn this() -> Self {
        if cfg!(windows) {
            Self::Windows
        } else {
            Self::Unix
        }
    }
}

/// Where the program at `program` keeps its install manifest, when it keeps one beside it.
pub fn beside(program: &Path, family: Family) -> Option<PathBuf> {
    let dir = program.parent()?;
    match family {
        Family::Windows => Some(dir.join(MANIFEST)),
        Family::Unix => {
            // `<prefix>/bin/fire`: the manifest is under `<prefix>/share/ever-fire/`.
            if dir.file_name()? != "bin" {
                return None;
            }
            Some(dir.parent()?.join("share").join("ever-fire").join(MANIFEST))
        }
    }
}

/// An install as Fire found it.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    /// The manifest, when there is one.
    pub manifest: Option<InstallManifest>,
    /// Where it was read from.
    pub path: Option<PathBuf>,
}

impl Found {
    /// The method: `unmanaged` without a manifest.
    pub fn method(&self) -> InstallMethod {
        self.manifest
            .as_ref()
            .map_or(InstallMethod::Unmanaged, |manifest| manifest.method)
    }

    /// The summary `GET /fire/v1/update` shows, and whether this install may update itself
    /// (D-F17-29's last column).
    pub fn summary(&self) -> InstallSummary {
        let Some(manifest) = &self.manifest else {
            return InstallSummary {
                method: InstallMethod::Unmanaged,
                scope: InstallScope::User,
                writable: false,
                dir: None,
            };
        };
        // Whatever the scope: a system install is updated by the process that may write its
        // folder — the system service, or a controller's command run as an administrator
        // (D-F17-72); a person who may not gets notices.
        let updatable = matches!(
            manifest.method,
            InstallMethod::Script | InstallMethod::Desktop
        );
        InstallSummary {
            method: manifest.method,
            scope: manifest.scope,
            writable: updatable && writable(Path::new(&manifest.dir)),
            dir: Some(manifest.dir.clone()),
        }
    }
}

/// Finds the install of the program at `program`: beside it first, then the state root's
/// `update/install.json` (a bundle whose folder may not be written). A manifest that does not
/// parse is an install Fire cannot vouch for: unmanaged.
pub fn find(program: &Path, family: Family, root: Option<&StateDir>) -> Result<Found> {
    if let Some(path) = beside(program, family)
        && let Some(manifest) = read(&path)
    {
        return Ok(Found {
            manifest: Some(manifest),
            path: Some(path),
        });
    }
    if let Some(dir) = root {
        let rel = RelPath::new(crate::records::INSTALL)?;
        if let Ok(Some(manifest)) = dir.read_json::<InstallManifest>(&rel) {
            return Ok(Found {
                manifest: Some(manifest),
                path: Some(dir.path(&rel)),
            });
        }
    }
    Ok(Found {
        manifest: None,
        path: None,
    })
}

fn read(path: &Path) -> Option<InstallManifest> {
    let bytes = std::fs::read(path).ok()?;
    serde_json::from_slice(&bytes).ok()
}

/// Whether this process may create a file in `dir`: a file is made and removed again. No
/// elevation is ever attempted (D-F17-48, `INSTALL_NOT_WRITABLE`).
pub fn writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".fire-write-check-{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&probe)
    {
        Ok(file) => {
            drop(file);
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fire_types::{Channel, ReleaseTrust, Timestamp};

    pub(crate) fn manifest(method: InstallMethod, dir: &Path) -> InstallManifest {
        InstallManifest {
            schema_version: 1,
            method,
            scope: InstallScope::User,
            channel: Channel::Edge,
            version: "0.7.0-edge.10".to_owned(),
            sequence: 10,
            trust: ReleaseTrust::Verified,
            installed_at: Timestamp::now(),
            dir: dir.to_string_lossy().into_owned(),
            files: Vec::new(),
            helper: None,
            service: None,
            extra: std::collections::BTreeMap::new(),
        }
    }

    #[test]
    fn the_manifest_is_beside_the_program_on_windows_and_under_share_elsewhere() {
        let windows = beside(
            Path::new("C:/Users/you/AppData/Local/Programs/Ever Fire/fire.exe"),
            Family::Windows,
        );
        assert_eq!(
            windows.unwrap(),
            Path::new("C:/Users/you/AppData/Local/Programs/Ever Fire/install.json")
        );
        let unix = beside(Path::new("/home/you/.local/bin/fire"), Family::Unix).unwrap();
        assert_eq!(
            unix,
            Path::new("/home/you/.local/share/ever-fire/install.json")
        );
        let package = beside(Path::new("/usr/bin/fire"), Family::Unix).unwrap();
        assert_eq!(package, Path::new("/usr/share/ever-fire/install.json"));
        assert_eq!(beside(Path::new("/opt/x/fire"), Family::Unix), None);
    }

    #[test]
    fn found_beside_first_then_in_the_root_and_unmanaged_without_either() {
        let tmp = tempfile::tempdir().unwrap();
        let bin = tmp.path().join("p").join("bin");
        std::fs::create_dir_all(&bin).unwrap();
        let program = bin.join("fire");
        let none = find(&program, Family::Unix, None).unwrap();
        assert_eq!(none.method(), InstallMethod::Unmanaged);
        assert!(!none.summary().writable);

        let share = tmp.path().join("p").join("share").join("ever-fire");
        std::fs::create_dir_all(&share).unwrap();
        let script = manifest(InstallMethod::Script, &bin);
        std::fs::write(share.join(MANIFEST), serde_json::to_vec(&script).unwrap()).unwrap();
        let found = find(&program, Family::Unix, None).unwrap();
        assert_eq!(found.method(), InstallMethod::Script);
        let summary = found.summary();
        assert!(summary.writable);
        // The probe leaves nothing behind.
        assert_eq!(std::fs::read_dir(&bin).unwrap().count(), 0);

        // A system install is updated by whoever may write its folder (D-F17-72).
        let mut system = manifest(InstallMethod::Script, &bin);
        system.scope = InstallScope::System;
        std::fs::write(share.join(MANIFEST), serde_json::to_vec(&system).unwrap()).unwrap();
        let found = find(&program, Family::Unix, None).unwrap();
        assert_eq!(found.summary().scope, InstallScope::System);
        assert!(found.summary().writable);

        // A package is never written by Fire, whatever the folder allows.
        let package = manifest(InstallMethod::Package, &bin);
        std::fs::write(share.join(MANIFEST), serde_json::to_vec(&package).unwrap()).unwrap();
        assert!(
            !find(&program, Family::Unix, None)
                .unwrap()
                .summary()
                .writable
        );
    }
}
