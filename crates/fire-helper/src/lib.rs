// SPDX-License-Identifier: Apache-2.0
//! `fire-helper`: the only code of Ever Fire that runs as an administrator (spec F04, §11).
//!
//! One invocation carries out one action of a signed recipe, after its own checks (D-F04-75):
//! the release verified with the keys compiled into it, the step resolved here from the values
//! the recipe allows, every artifact copied and hashed before it runs, and the machine read
//! again. What it did, and what it read before, goes into a ledger only it writes, which is
//! what an elevated inverse trusts.
//!
//! - [`Helper`] — the checks, the effect, the ledger lines.
//! - [`System`] — every effect on the operating system, behind one trait; [`FakeSystem`] is
//!   what every test runs over, and [`Native`] the real one, which no test runs on the build
//!   machine (D-F04-96).
//! - [`launch`] — starting the helper the system's way, from Fire as the user (D-F04-73).
//! - [`placed`] — where it is placed, whether it may be started elevated, and what a per-user
//!   service's registration says of lingering (spec F17, D-F17-13, D-F17-14, D-F17-20).
//! - [`engine_account`] — the account engines run as at system scope on Windows, made and
//!   removed by `fire install`/`fire uninstall --scope system` as an administrator (spec F19,
//!   D-F19-66).
//!
//! Unsafe code is allowed in the `sys` modules alone, with a reason at every use (Q-F01-9).

#![deny(unsafe_code)]

#[cfg(any(windows, test))]
mod descriptor;
pub mod engine_account;
mod held;
mod helper;
pub mod launch;
mod ledger;
pub mod placed;
pub mod resume;
mod sys;
mod system;

pub use helper::{
    Handled, Helper, HelperLimits, RESTART_NEEDED, before_of, read_request, restore_personal,
    set_personal,
};
pub use ledger::{Entry, FLOOR, LEDGER, Ledger};
pub use placed::{LingerNote, linger_note};
pub use resume::ResumeHooks;
#[cfg(windows)]
pub use sys::SystemRootAccess;
pub use sys::{Native, system_tools_only};
pub use system::{Call, FakeSystem, InstallerFormat, SettingRef, SysError, System, linger_of};

/// The helper's folder under the system state root of every system (spec F01, D-F01-11 and
/// D-F01-32): where its ledger is, whoever reads it — the helper, which writes it, and Fire,
/// which reads how an action ended from it.
pub fn helper_folder() -> std::io::Result<std::path::PathBuf> {
    fire_state::default_root(
        fire_state::Os::current(),
        fire_types::InstallScope::System,
        &fire_state::ProcessEnv,
    )
    .map(|root| root.join("helper"))
    .map_err(std::io::Error::other)
}

/// The account that asked for this invocation, as the system names it: the user number the
/// system's own tool set (`PKEXEC_UID`, `SUDO_UID`), which the caller cannot, or this process's
/// own; on Windows the security identifier of the user it runs as (D-F04-76).
#[cfg(unix)]
pub fn invoking_account() -> String {
    ["PKEXEC_UID", "SUDO_UID"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok().filter(|uid| !uid.is_empty()))
        .or_else(|| {
            sys::output("id", &["-u"])
                .ok()
                .map(|done| String::from_utf8_lossy(&done.stdout).trim().to_owned())
        })
        .unwrap_or_default()
}

/// The account that asked for this invocation (D-F04-76).
#[cfg(windows)]
pub fn invoking_account() -> String {
    sys::invoking_account()
}

/// Makes the helper's folder and refuses one that someone else could have written: owned by
/// root, and writable by nobody else, on the folder and on every folder above it up to the
/// system state root (spec F01, D-F01-32).
#[cfg(unix)]
pub fn secure_folder(folder: &std::path::Path) -> Result<(), String> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    if !folder.exists() {
        std::fs::create_dir_all(folder).map_err(|error| error.to_string())?;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o755))
            .map_err(|error| error.to_string())?;
    }
    for at in [Some(folder), folder.parent()].into_iter().flatten() {
        let metadata = std::fs::symlink_metadata(at).map_err(|error| error.to_string())?;
        if metadata.file_type().is_symlink() || metadata.uid() != 0 || metadata.mode() & 0o022 != 0
        {
            return Err(format!(
                "{} is a link, is not root's, or others may write it",
                at.display()
            ));
        }
    }
    Ok(())
}

/// Makes the helper's folder and gives it its access list (spec F01, D-F01-32).
#[cfg(windows)]
pub fn secure_folder(folder: &std::path::Path) -> Result<(), String> {
    sys::secure_folder(folder)
}
