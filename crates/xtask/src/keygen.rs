// SPDX-License-Identifier: Apache-2.0
//! `keygen`: an Ed25519 pair for signing Fire's releases (spec F17, D-F17-25).
//!
//! The public half is written as `<role>-<name>.pub`, in the PEM form `openssl` reads, for
//! `crates/fire-update/keys/`. The seed — 64 hexadecimal characters, what `--sign-key-env`
//! reads — goes to a file of the caller's, readable by its owner only, or is printed once. It
//! never enters the repository.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use crate::manifest::hex;

/// A role a key may have: the file name binds it.
pub(crate) fn role_ok(role: &str) -> bool {
    matches!(role, "dev" | "release")
}

/// What `keygen` made.
pub(crate) struct Made {
    /// The public half's file.
    pub(crate) public: PathBuf,
    /// The key id.
    pub(crate) key_id: String,
    /// The seed, when it was not written to a file.
    pub(crate) seed: Option<String>,
}

/// Makes a pair from the system's randomness.
pub(crate) fn keygen(
    role: &str,
    name: &str,
    out: &Path,
    seed_file: Option<&Path>,
) -> Result<Made, String> {
    let mut seed = [0_u8; 32];
    getrandom::fill(&mut seed).map_err(|error| format!("no randomness: {error}"))?;
    write_pair(role, name, out, seed_file, &seed)
}

/// Writes the pair of `seed`.
pub(crate) fn write_pair(
    role: &str,
    name: &str,
    out: &Path,
    seed_file: Option<&Path>,
    seed: &[u8; 32],
) -> Result<Made, String> {
    if !role_ok(role) {
        return Err(format!("--role must be dev or release, not `{role}`"));
    }
    if name.is_empty()
        || !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
    {
        return Err("--name is lower-case letters, digits and `-`".to_owned());
    }
    let public = ed25519_dalek::SigningKey::from_bytes(seed)
        .verifying_key()
        .to_bytes();
    let path = out.join(format!("{role}-{name}.pub"));
    if path.exists() {
        return Err(format!(
            "{} exists: a key is never overwritten",
            path.display()
        ));
    }
    std::fs::create_dir_all(out).map_err(|e| format!("cannot make {}: {e}", out.display()))?;
    std::fs::write(&path, fire_update::keys::to_pem(&public))
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    let seed_hex = hex(seed);
    let seed = match seed_file {
        Some(file) => {
            write_owner_only(file, &seed_hex)?;
            None
        }
        None => Some(seed_hex),
    };
    Ok(Made {
        public: path,
        key_id: fire_update::keys::key_id(&public),
        seed,
    })
}

fn write_owner_only(path: &Path, text: &str) -> Result<(), String> {
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let mut file = options
        .open(path)
        .map_err(|e| format!("cannot create {} (it must not exist): {e}", path.display()))?;
    let mut line = String::new();
    let _ = writeln!(line, "{text}");
    std::io::Write::write_all(&mut file, line.as_bytes())
        .map_err(|e| format!("cannot write {}: {e}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pair_is_written_once_and_its_public_half_is_a_key_fire_reads() {
        let dir = tempfile::tempdir().unwrap();
        let seed_file = dir.path().join("seed.txt");
        let made = write_pair("dev", "ci", dir.path(), Some(&seed_file), &[5; 32]).unwrap();
        assert!(made.seed.is_none());
        let text = std::fs::read_to_string(&made.public).unwrap();
        let key = fire_update::keys::parse_key_file("dev-ci.pub", &text).unwrap();
        assert_eq!(key.key_id, made.key_id);
        assert_eq!(
            std::fs::read_to_string(&seed_file).unwrap().trim(),
            hex(&[5; 32])
        );
        // Never overwritten; a bad role or name is refused.
        assert!(write_pair("dev", "ci", dir.path(), None, &[6; 32]).is_err());
        assert!(write_pair("owner", "x", dir.path(), None, &[6; 32]).is_err());
        assert!(write_pair("dev", "Bad Name", dir.path(), None, &[6; 32]).is_err());
        let printed = write_pair("release", "next", dir.path(), None, &[7; 32]).unwrap();
        assert_eq!(printed.seed.as_deref(), Some(hex(&[7; 32]).as_str()));
    }
}
