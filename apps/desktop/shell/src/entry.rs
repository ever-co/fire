// SPDX-License-Identifier: Apache-2.0
//! Where the shell's sign-in entry is kept on this system (spec F16, D-F16-15): the person's `Run`
//! value on Windows, an autostart file on Linux, a launch agent on macOS. The text is
//! `shell_core::sign_in`'s; this only puts it where it goes.

use shell_core::sign_in::Entry;

/// The entry of this system.
pub(crate) struct SystemEntry;

#[cfg(windows)]
impl Entry for SystemEntry {
    fn read(&self) -> Option<String> {
        let key = windows_registry::CURRENT_USER
            .open(shell_core::sign_in::WINDOWS_KEY)
            .ok()?;
        key.get_string(shell_core::sign_in::WINDOWS_VALUE).ok()
    }

    fn write(&self, text: &str) -> std::io::Result<()> {
        windows_registry::CURRENT_USER
            .create(shell_core::sign_in::WINDOWS_KEY)
            .and_then(|key| key.set_string(shell_core::sign_in::WINDOWS_VALUE, text))
            .map_err(std::io::Error::other)
    }

    fn remove(&self) -> std::io::Result<()> {
        let Ok(key) = windows_registry::CURRENT_USER.create(shell_core::sign_in::WINDOWS_KEY)
        else {
            return Ok(());
        };
        if key.get_string(shell_core::sign_in::WINDOWS_VALUE).is_err() {
            return Ok(());
        }
        key.remove_value(shell_core::sign_in::WINDOWS_VALUE)
            .map_err(std::io::Error::other)
    }
}

#[cfg(not(windows))]
impl SystemEntry {
    fn path() -> Option<std::path::PathBuf> {
        let home = std::env::var_os("HOME").map(std::path::PathBuf::from)?;
        if cfg!(target_os = "macos") {
            return Some(
                home.join("Library/LaunchAgents")
                    .join(format!("{}.plist", shell_core::sign_in::MACOS_LABEL)),
            );
        }
        let config = std::env::var_os("XDG_CONFIG_HOME")
            .map(std::path::PathBuf::from)
            .filter(|path| path.is_absolute())
            .unwrap_or_else(|| home.join(".config"));
        Some(
            config
                .join("autostart")
                .join(shell_core::sign_in::LINUX_FILE),
        )
    }
}

#[cfg(not(windows))]
impl Entry for SystemEntry {
    fn read(&self) -> Option<String> {
        std::fs::read_to_string(Self::path()?).ok()
    }

    fn write(&self, text: &str) -> std::io::Result<()> {
        let path = Self::path().ok_or_else(|| std::io::Error::other("no home folder"))?;
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        std::fs::write(path, text)
    }

    fn remove(&self) -> std::io::Result<()> {
        match Self::path() {
            Some(path) if path.exists() => std::fs::remove_file(path),
            _ => Ok(()),
        }
    }
}
