// SPDX-License-Identifier: Apache-2.0
//! A system root is its owner's alone (spec F01, D-F01-32).
//!
//! A state root at system scope lives in a folder of the whole machine. Everything in it —
//! the admin token, the secrets, the runs — is the system service's and its administrators',
//! and nobody else may read it. This crate makes no system call of its own (D-F01-23), so how
//! a folder is kept to its owner is a trait: the Unix implementation is here, over the standard
//! library's modes; the Windows one, which reads and writes an access list, is the helper's
//! (`fire-helper`), and the command line hands it in. Every test uses [`FakeGuard`] or a folder
//! of its own.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use crate::{Result, StateError};

/// How a system root is kept to its owner.
pub trait AccessGuard {
    /// Gives `root` its owner-only access, before anything is written in it.
    fn make(&self, root: &Path) -> Result<()>;

    /// Refuses a root that grants anyone but its owner any right:
    /// [`StateError::AccessTooWide`].
    fn check(&self, root: &Path) -> Result<()>;
}

/// The Unix rule: the root folder is mode `0700`, readable, writable and searchable by its
/// owner alone. A file Fire creates in it is already its owner's only (D-F01-12).
#[cfg(unix)]
#[derive(Debug, Clone, Copy, Default)]
pub struct OwnerOnlyModes;

#[cfg(unix)]
impl AccessGuard for OwnerOnlyModes {
    fn make(&self, root: &Path) -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(root, std::fs::Permissions::from_mode(0o700))
            .map_err(|error| StateError::io("restrict", root, error))
    }

    fn check(&self, root: &Path) -> Result<()> {
        use std::os::unix::fs::MetadataExt;
        let metadata =
            std::fs::symlink_metadata(root).map_err(|error| StateError::io("read", root, error))?;
        if metadata.file_type().is_symlink() || metadata.mode() & 0o077 != 0 {
            return Err(StateError::AccessTooWide {
                path: root.to_path_buf(),
            });
        }
        Ok(())
    }
}

/// The Unix rule of the modes at every open of a system root (D-F01-54, amended by F19
/// D-F19-63): `0700`; or `0710` when the root's group is `engines`, the engines' account's group,
/// which may pass through to its own folders. Any other right of the group, any right of others,
/// a link, or the group of another account is [`StateError::AccessTooWide`].
#[cfg(unix)]
pub fn check_system_modes(root: &Path, engines: Option<u32>) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let metadata =
        std::fs::symlink_metadata(root).map_err(|error| StateError::io("read", root, error))?;
    let wider = metadata.mode() & 0o077;
    let passes = wider == 0 || (wider == 0o010 && Some(metadata.gid()) == engines);
    if metadata.file_type().is_symlink() || !passes {
        return Err(StateError::AccessTooWide {
            path: root.to_path_buf(),
        });
    }
    Ok(())
}

/// The other half of the Unix rule at every open (D-F01-54): the root folder is owned by root,
/// or by `opener`, the account that opens it. A root another account owns is refused
/// ([`StateError::AccessTooWide`]): the system service, which is root, would otherwise trust
/// that account's files. `opener` is `None` when the account could not be read; then only root
/// may own it.
#[cfg(unix)]
pub fn check_owner(root: &Path, opener: Option<u32>) -> Result<()> {
    use std::os::unix::fs::MetadataExt;
    let metadata =
        std::fs::symlink_metadata(root).map_err(|error| StateError::io("read", root, error))?;
    let owner = metadata.uid();
    if owner == 0 || Some(owner) == opener {
        return Ok(());
    }
    Err(StateError::AccessTooWide {
        path: root.to_path_buf(),
    })
}

/// A guard kept in memory, for tests: it records what it was asked, and says a root is too
/// wide when told to.
#[derive(Debug, Default)]
pub struct FakeGuard {
    /// Every call, in order: `make` or `check`, with the root.
    pub calls: RefCell<Vec<(&'static str, PathBuf)>>,
    /// Whether `check` refuses.
    pub too_wide: bool,
}

impl AccessGuard for FakeGuard {
    fn make(&self, root: &Path) -> Result<()> {
        self.calls.borrow_mut().push(("make", root.to_path_buf()));
        Ok(())
    }

    fn check(&self, root: &Path) -> Result<()> {
        self.calls.borrow_mut().push(("check", root.to_path_buf()));
        if self.too_wide {
            return Err(StateError::AccessTooWide {
                path: root.to_path_buf(),
            });
        }
        Ok(())
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    #[test]
    fn the_fake_records_and_refuses_when_told() {
        let guard = FakeGuard {
            too_wide: true,
            ..FakeGuard::default()
        };
        let root = Path::new("root");
        guard.make(root).unwrap();
        assert!(matches!(
            guard.check(root),
            Err(StateError::AccessTooWide { .. })
        ));
        assert_eq!(
            guard
                .calls
                .borrow()
                .iter()
                .map(|(call, _)| *call)
                .collect::<Vec<_>>(),
            ["make", "check"]
        );
    }

    /// On a folder of the test's own: a folder others may read is refused, and made owner-only
    /// it is not.
    #[cfg(unix)]
    #[test]
    fn a_folder_others_may_read_is_refused_and_owner_only_is_not() {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(0o755)).unwrap();
        assert!(matches!(
            OwnerOnlyModes.check(folder.path()),
            Err(StateError::AccessTooWide { .. })
        ));
        OwnerOnlyModes.make(folder.path()).unwrap();
        OwnerOnlyModes.check(folder.path()).unwrap();
    }

    /// F19's A-F19-26 on a folder of the test's own: `0710` passes only when its group is the
    /// engines' account's; `0700` always; `0750` never.
    #[cfg(unix)]
    #[test]
    fn a_root_the_engines_group_may_pass_through_passes_and_no_other() {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        let folder = tempfile::tempdir().unwrap();
        let group = std::fs::metadata(folder.path()).unwrap().gid();
        let set = |mode: u32| {
            std::fs::set_permissions(folder.path(), std::fs::Permissions::from_mode(mode)).unwrap();
        };
        set(0o710);
        check_system_modes(folder.path(), Some(group)).unwrap();
        for other in [None, Some(group.wrapping_add(1))] {
            assert!(matches!(
                check_system_modes(folder.path(), other),
                Err(StateError::AccessTooWide { .. })
            ));
        }
        set(0o750);
        assert!(matches!(
            check_system_modes(folder.path(), Some(group)),
            Err(StateError::AccessTooWide { .. })
        ));
        set(0o700);
        check_system_modes(folder.path(), None).unwrap();
    }

    /// D-F01-54 on a folder of the test's own: owned by the account that opens it, it passes;
    /// for an opener that is another account (and the folder not root's), it is refused.
    #[cfg(unix)]
    #[test]
    fn a_root_another_account_owns_is_refused() {
        use std::os::unix::fs::MetadataExt;
        let folder = tempfile::tempdir().unwrap();
        let owner = std::fs::metadata(folder.path()).unwrap().uid();
        check_owner(folder.path(), Some(owner)).unwrap();
        if owner != 0 {
            assert!(matches!(
                check_owner(folder.path(), Some(owner + 1)),
                Err(StateError::AccessTooWide { .. })
            ));
            assert!(matches!(
                check_owner(folder.path(), None),
                Err(StateError::AccessTooWide { .. })
            ));
        }
    }
}
