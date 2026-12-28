// SPDX-License-Identifier: Apache-2.0
//! Where the helper is placed, and whether it may be started elevated (spec F17, D-F17-13 and
//! D-F17-14); and what registering a per-user service says of lingering (D-F17-20).

use std::path::{Path, PathBuf};

use crate::system::System;

/// The helper's file name on this system.
pub const PROGRAM: &str = if cfg!(windows) {
    "fire-helper.exe"
} else {
    "fire-helper"
};

/// The system's own place for the helper, looked at after the folder `fire` itself is in
/// (D-F17-13). `None`: the system has none — on Windows the helper is always beside `fire.exe`.
pub fn system_place() -> Option<PathBuf> {
    if cfg!(target_os = "linux") {
        Some(PathBuf::from("/usr/libexec/ever-fire/fire-helper"))
    } else if cfg!(target_os = "macos") {
        Some(PathBuf::from("/usr/local/libexec/ever-fire/fire-helper"))
    } else {
        None
    }
}

/// One file or folder on the way to the helper, as D-F17-14's rule reads it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Held {
    /// Whether it is a symbolic link (which is not followed).
    pub link: bool,
    /// The number of the account that owns it.
    pub owner: u32,
    /// Its permission bits.
    pub mode: u32,
}

/// Why an entry on the way to the helper could be changed by an account other than root, or
/// `None` when only root could: not a link, root's, and writable by no group and no other
/// account — the rule `sudo` keeps for its own files.
pub const fn replaceable(held: Held) -> Option<&'static str> {
    if held.link {
        Some("is a link")
    } else if held.owner != 0 {
        Some("is not root's")
    } else if held.mode & 0o022 != 0 {
        Some("may be written by an account other than root")
    } else {
        None
    }
}

/// Whether only root could replace the program at `path`: the file and every folder above it
/// pass [`replaceable`] (D-F17-14). `Err` says which entry fails and why. A helper that fails is
/// never started elevated: the prompt would approve whatever a program running as the person
/// put there.
#[cfg(unix)]
pub fn only_root_could_replace(path: &Path) -> Result<(), String> {
    use std::os::unix::fs::MetadataExt;
    if !path.is_absolute() {
        return Err(format!("{} is not an absolute path", path.display()));
    }
    let mut at = Some(path);
    while let Some(here) = at {
        let metadata = std::fs::symlink_metadata(here)
            .map_err(|error| format!("{} could not be read: {error}", here.display()))?;
        let held = Held {
            link: metadata.file_type().is_symlink(),
            owner: metadata.uid(),
            mode: metadata.mode(),
        };
        if let Some(why) = replaceable(held) {
            return Err(format!("{} {why}", here.display()));
        }
        at = here.parent();
    }
    Ok(())
}

/// On Windows the system's prompt names the helper's publisher from its signature; the check
/// that it is `fire.exe`'s own comes with the first signed build (D-F17-14).
#[cfg(not(unix))]
pub const fn only_root_could_replace(_path: &Path) -> Result<(), String> {
    Ok(())
}

/// The program at `path` as a service of the machine is to start it, every link on the way to it
/// resolved, when only the machine's administrators could replace it (D-F17-88). Such a service
/// starts as the administrator account, at every start of the computer and with nobody asked.
/// `Err` says which file or folder somebody else could change.
#[cfg(unix)]
pub fn for_the_machine(path: &Path) -> Result<PathBuf, String> {
    let resolved = std::fs::canonicalize(path)
        .map_err(|error| format!("{} could not be read: {error}", path.display()))?;
    only_root_could_replace(&resolved)?;
    Ok(resolved)
}

/// The program at `path` as a service of the machine is to start it, when only the machine's
/// administrators could replace it (D-F17-88). A link on the way to it is refused. Such a service
/// starts as SYSTEM, at every start of the computer and with nobody asked. `Err` says which file
/// or folder somebody else could change.
#[cfg(windows)]
pub fn for_the_machine(path: &Path) -> Result<PathBuf, String> {
    crate::sys::only_administrators_could_replace(path)?;
    Ok(path.to_path_buf())
}

/// Where the helper is for the `fire` at `program`: beside it, then the system's place — the
/// first that is a file and that only root could replace (D-F17-13, D-F17-14). `Err` names a
/// helper that is there and is not used, and why; `Ok(None)`: none is there.
pub fn find(program: &Path) -> Result<Option<PathBuf>, String> {
    let beside = program.with_file_name(PROGRAM);
    let mut refused = None;
    for candidate in std::iter::once(beside).chain(system_place()) {
        if !candidate.is_file() {
            continue;
        }
        match only_root_could_replace(&candidate) {
            Ok(()) => return Ok(Some(candidate)),
            Err(why) => {
                refused.get_or_insert(why);
            }
        }
    }
    refused.map_or(Ok(None), Err)
}

/// What registering a per-user service says of the account's lingering (D-F17-20, spec F04
/// D-F04-101).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LingerNote {
    /// Lingering is on: the service keeps running after the person signs out.
    Keeps,
    /// Lingering is off: the service stops at sign-out, and the `linger` step is offered.
    StopsAtSignOut,
    /// The read gave nothing: it is said that this is not known, and nothing is offered.
    Unknown,
    /// Not Linux: a person's own service runs while they are signed in, and no switch keeps it.
    NotApplicable,
}

impl LingerNote {
    /// The sentence the registration says.
    pub const fn sentence(self) -> &'static str {
        match self {
            Self::Keeps => {
                "The service keeps running after you sign out: lingering is on for your account."
            }
            Self::StopsAtSignOut => {
                "The service stops when you sign out. Fire can keep it running with one change \
                 that needs an administrator (lingering for your account), which is never made \
                 without asking."
            }
            Self::Unknown => "Whether the service keeps running after you sign out is not known.",
            Self::NotApplicable => {
                "On this system a service of your own runs while you are signed in, and stops \
                 when you sign out."
            }
        }
    }

    /// Whether the `linger` step is offered: only when lingering is known to be off.
    pub const fn offers_linger(self) -> bool {
        matches!(self, Self::StopsAtSignOut)
    }
}

/// What the registration of a per-user service says for `account` on a system of `family`
/// (`windows`, `linux`, `macos`), from the system layer's read of lingering.
pub fn linger_note(system: &impl System, account: &str, family: &str) -> LingerNote {
    if family != "linux" {
        return LingerNote::NotApplicable;
    }
    match system.lingering(account) {
        Ok(Some(true)) => LingerNote::Keeps,
        Ok(Some(false)) => LingerNote::StopsAtSignOut,
        Ok(None) | Err(_) => LingerNote::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::FakeSystem;

    #[test]
    fn only_an_entry_root_alone_could_change_passes() {
        let root = |mode| Held {
            link: false,
            owner: 0,
            mode,
        };
        assert_eq!(replaceable(root(0o100_755)), None);
        assert_eq!(replaceable(root(0o040_755)), None);
        assert_eq!(replaceable(root(0o100_555)), None);
        assert!(
            replaceable(root(0o100_775)).is_some(),
            "the group may write"
        );
        assert!(replaceable(root(0o100_757)).is_some(), "others may write");
        assert!(
            replaceable(root(0o041_777)).is_some(),
            "a shared temporary folder"
        );
        assert!(
            replaceable(Held {
                owner: 1000,
                ..root(0o100_755)
            })
            .is_some(),
            "a person's file"
        );
        assert!(
            replaceable(Held {
                link: true,
                ..root(0o120_777)
            })
            .is_some(),
            "a link"
        );
    }

    #[cfg(unix)]
    #[test]
    fn a_helper_in_a_folder_of_the_test_is_not_started_elevated() {
        // Unless the tests run as root in folders only root writes, a file a test made is
        // the person's, which is exactly what the rule refuses.
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("fire");
        std::fs::write(&program, b"").unwrap();
        std::fs::write(folder.path().join(PROGRAM), b"").unwrap();
        let running_as_root = std::fs::metadata(&program)
            .is_ok_and(|metadata| std::os::unix::fs::MetadataExt::uid(&metadata) == 0);
        if !running_as_root {
            assert!(find(&program).is_err());
        }
        assert!(only_root_could_replace(Path::new("relative/fire-helper")).is_err());
    }

    #[test]
    fn no_helper_anywhere_is_none() {
        let folder = tempfile::tempdir().unwrap();
        let program = folder.path().join("fire");
        if system_place().is_none_or(|place| !place.is_file()) {
            assert_eq!(find(&program), Ok(None));
        }
    }

    #[test]
    fn the_registration_says_one_of_four_things() {
        let mut system = FakeSystem::default();
        assert_eq!(
            linger_note(&system, "person", "windows"),
            LingerNote::NotApplicable
        );
        assert_eq!(
            linger_note(&system, "person", "macos"),
            LingerNote::NotApplicable
        );
        assert_eq!(linger_note(&system, "person", "linux"), LingerNote::Unknown);
        system.lingering = Some(false);
        let off = linger_note(&system, "person", "linux");
        assert_eq!(off, LingerNote::StopsAtSignOut);
        assert!(off.offers_linger());
        system.lingering = Some(true);
        let on = linger_note(&system, "person", "linux");
        assert_eq!(on, LingerNote::Keeps);
        assert!(!on.offers_linger());
        for note in [
            LingerNote::Keeps,
            LingerNote::StopsAtSignOut,
            LingerNote::Unknown,
            LingerNote::NotApplicable,
        ] {
            assert!(note.sentence().ends_with('.'));
        }
    }
}
