// SPDX-License-Identifier: Apache-2.0
//! The machine key (spec F19, D-F19-23, D-F19-39, D-F19-53): the Ed25519 key the extra
//! listener's certificate is made from. Its private half is in the secret store under
//! [`fire_server::tls::MACHINE_KEY_SECRET`], as hexadecimal; its public half is in `fire.json`
//! (`InstallRecord.machine_key`). It is made on first need — by the attach or the change that names
//! an extra address — and never changes after, so the pin a controller keeps stays good.

use base64::Engine as _;
use fire_state::{
    FileSecretStore, RelPath, Scrub, SecretName, SecretStore, SecretValue, StateDir, StateError,
    StateLock, layout,
};
use fire_types::{InstallRecord, MachineKey, MachineKeyAlgorithm};

use crate::exit::CliError;

/// Makes the machine key when the root holds none, or holds one half without the other. A key
/// whose two halves are there is kept as it is.
pub(crate) fn ensure(dir: &StateDir, lock: &StateLock) -> Result<(), CliError> {
    let rel = RelPath::new(layout::files::INSTALL)?;
    let mut record: InstallRecord =
        dir.read_json(&rel)?
            .ok_or_else(|| StateError::NotInitialised {
                root: dir.root().to_path_buf(),
            })?;
    let name = SecretName::new(fire_server::tls::MACHINE_KEY_SECRET)?;
    let mut store = FileSecretStore::open_for_write(dir, lock)?;
    if record.machine_key.is_some() && store.get(&name)?.is_some() {
        return Ok(());
    }
    let mut seed = [0_u8; 32];
    getrandom::fill(&mut seed).map_err(|error| {
        CliError::from(StateError::Random {
            reason: error.to_string(),
        })
    })?;
    let public = ed25519_dalek::SigningKey::from_bytes(&seed)
        .verifying_key()
        .to_bytes();
    let hex = seed
        .iter()
        .fold(String::with_capacity(64), |mut text, byte| {
            use std::fmt::Write as _;
            let _ = write!(text, "{byte:02x}");
            text
        });
    store.set(&name, &SecretValue::new(&hex))?;
    record.machine_key = Some(MachineKey {
        algorithm: MachineKeyAlgorithm::Ed25519,
        public: base64::engine::general_purpose::STANDARD.encode(public),
    });
    dir.write_json(lock, &rel, &record, Scrub::Secrets)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;

    #[test]
    fn the_key_is_made_once_and_its_halves_agree() {
        let temp = tempfile::tempdir().unwrap();
        let options = fire_state::InitOptions {
            scope: fire_types::InstallScope::User,
            version: "0.0.0".to_owned(),
            channel: fire_types::Channel::Edge,
        };
        fire_state::layout::init_guarded(temp.path(), &options, None).unwrap();
        let dir = StateDir::new(temp.path());
        let lock = StateLock::acquire(temp.path(), "test", "0.0.0").unwrap();
        ensure(&dir, &lock).unwrap();
        let rel = RelPath::new(layout::files::INSTALL).unwrap();
        let first: InstallRecord = dir.read_json(&rel).unwrap().unwrap();
        ensure(&dir, &lock).unwrap();
        let second: InstallRecord = dir.read_json(&rel).unwrap().unwrap();
        assert_eq!(first.machine_key, second.machine_key, "made once");
        let key = fire_server::tls::MachineKeyPair::read(&dir).unwrap();
        assert_eq!(
            base64::engine::general_purpose::STANDARD.encode(key.public()),
            second.machine_key.unwrap().public
        );
        let text = std::fs::read_to_string(temp.path().join("fire.json")).unwrap();
        assert!(
            !text.contains(&key.secret_hex()),
            "the private half is not in fire.json"
        );
    }
}
