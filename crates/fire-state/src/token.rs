// SPDX-License-Identifier: Apache-2.0
//! The admin token file (spec F01, D-F01-21).
//!
//! `admin.token` holds one line: `fire_adm_` and 64 hexadecimal characters from the operating
//! system's random source. It is readable only by its owner. It is written by this module's
//! owner-only writer and never by the redactor, because its content is the secret.

use std::fmt::Write as _;
use std::fs;
use std::path::Path;

use crate::atomic::{self, AtomicOptions};
use crate::layout::files;
use crate::{RelPath, Result, SecretValue, StateDir, StateError, StateLock};

/// What every admin token starts with.
pub const TOKEN_PREFIX: &str = "fire_adm_";
/// Random bytes in a token.
const TOKEN_BYTES: usize = 32;

/// Creates `admin.token` if it does not exist. Returns whether it was created.
///
/// The token is not returned: whoever needs it reads the file.
pub fn create(dir: &StateDir, lock: &StateLock) -> Result<bool> {
    dir.check_lock(lock)?;
    let path = dir.path(&RelPath::new(files::ADMIN_TOKEN)?);
    if path.exists() {
        return Ok(false);
    }
    let mut line = generate()?;
    line.push('\n');
    atomic::write_atomic(&path, line.as_bytes(), AtomicOptions { owner_only: true })?;
    Ok(true)
}

/// Reads the admin token.
///
/// On Linux and macOS this fails when the file is readable by the group or by others.
pub fn read(dir: &StateDir) -> Result<SecretValue> {
    let path = dir.path(&RelPath::new(files::ADMIN_TOKEN)?);
    check_owner_only(&path)?;
    let text = fs::read_to_string(&path).map_err(|e| StateError::io("read", &path, e))?;
    let token = text.trim();
    if !is_well_formed(token) {
        return Err(StateError::Corrupt {
            path,
            line: None,
            reason: "the file does not hold an admin token".to_owned(),
        });
    }
    Ok(SecretValue::new(token))
}

/// Fails when `path` is readable by more than its owner. Checks nothing on Windows, where the
/// file has the access list of its folder (spec F01, §4).
#[cfg_attr(not(unix), allow(clippy::unnecessary_wraps))]
pub(crate) fn check_owner_only(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let metadata = fs::metadata(path).map_err(|e| StateError::io("inspect", path, e))?;
        let mode = metadata.permissions().mode() & 0o777;
        if mode & 0o077 != 0 {
            return Err(StateError::InsecurePermissions {
                path: path.to_path_buf(),
                mode,
            });
        }
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn generate() -> Result<String> {
    let mut bytes = [0_u8; TOKEN_BYTES];
    getrandom::fill(&mut bytes).map_err(|e| StateError::Random {
        reason: e.to_string(),
    })?;
    let mut token = String::with_capacity(TOKEN_PREFIX.len() + TOKEN_BYTES * 2);
    token.push_str(TOKEN_PREFIX);
    for byte in bytes {
        let _ = write!(token, "{byte:02x}");
    }
    Ok(token)
}

fn is_well_formed(token: &str) -> bool {
    token.strip_prefix(TOKEN_PREFIX).is_some_and(|hex| {
        hex.len() == TOKEN_BYTES * 2
            && hex
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Scrub;

    #[test]
    fn a_token_has_the_stated_shape_and_is_created_once() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();

        assert!(create(&dir, &lock).unwrap());
        let token = read(&dir).unwrap();
        assert_eq!(token.expose().len(), TOKEN_PREFIX.len() + 64);
        assert!(is_well_formed(token.expose()));

        assert!(!create(&dir, &lock).unwrap());
        assert_eq!(read(&dir).unwrap().expose(), token.expose());
    }

    #[test]
    fn two_tokens_differ_and_the_redactor_knows_the_shape() {
        let (a, b) = (generate().unwrap(), generate().unwrap());
        assert_ne!(a, b);
        let line = format!("the token is {a}");
        assert_eq!(
            crate::Redactor::default().redact_str(&line, Scrub::Secrets),
            "the token is [redacted]"
        );
    }

    #[test]
    fn a_file_that_is_not_a_token_is_refused() {
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let path = root.path().join(files::ADMIN_TOKEN);
        atomic::write_atomic(&path, b"fire_adm_xyz\n", AtomicOptions { owner_only: true }).unwrap();
        assert!(matches!(read(&dir), Err(StateError::Corrupt { .. })));
    }

    #[cfg(unix)]
    #[test]
    fn the_file_is_mode_0600_and_wider_permissions_are_refused() {
        use std::os::unix::fs::PermissionsExt;
        let root = tempfile::tempdir().unwrap();
        let dir = StateDir::new(root.path());
        let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
        create(&dir, &lock).unwrap();

        let path = root.path().join(files::ADMIN_TOKEN);
        let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);

        fs::set_permissions(&path, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(matches!(
            read(&dir),
            Err(StateError::InsecurePermissions { mode: 0o644, .. })
        ));
    }
}
