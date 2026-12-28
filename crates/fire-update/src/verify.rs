// SPDX-License-Identifier: Apache-2.0
//! A signed document's signatures, held to the keys trusted for its channel (spec F17,
//! D-F17-25).
//!
//! One valid signature by a key trusted for the channel is required. A signature by a key id
//! this build does not know is ignored. A signature by a trusted key that does not verify
//! refuses the document at once: a forged line is a reason to stop, not to look further.

use base64::Engine as _;
use fire_types::{Channel, ReleaseSignature, ReleaseTrust};

use crate::error::{Reason, Result, UpdateError};
use crate::keys::Keyring;

/// Holds `signatures` over `payload` to `keys` for `channel`. With `allow_unsigned`, a document
/// with no valid signature is accepted as `unsigned`; a signature that fails still refuses.
pub fn signatures(
    signed: bool,
    signatures: &[ReleaseSignature],
    payload: &[u8],
    channel: Channel,
    keys: &Keyring,
    allow_unsigned: bool,
) -> Result<ReleaseTrust> {
    let mut valid = false;
    let mut known_elsewhere = false;
    for signature in signatures {
        let Some(key) = keys.by_id(&signature.key_id) else {
            continue;
        };
        if !key.role.trusted_on(channel) {
            known_elsewhere = true;
            continue;
        }
        if !holds(signature, &key.public, payload) {
            return Err(UpdateError::refused(
                Reason::ReleaseSignatureInvalid,
                format!(
                    "the signature by {} ({}) does not verify: the document was changed after it \
                     was signed",
                    key.name, key.key_id
                ),
            ));
        }
        valid = true;
    }
    if valid && signed {
        return Ok(keys.trust());
    }
    if allow_unsigned {
        return Ok(ReleaseTrust::Unsigned);
    }
    if signatures.is_empty() || !signed {
        return Err(UpdateError::refused(
            Reason::ReleaseUnsigned,
            "the release is not signed",
        ));
    }
    let why = if known_elsewhere {
        format!(
            "it is signed only by a key that is not trusted on `{}`: the development key signs \
             `edge` alone",
            channel.as_str()
        )
    } else {
        "no signature is by a key this build of Fire trusts".to_owned()
    };
    Err(UpdateError::refused(Reason::ReleaseKeyUntrusted, why))
}

/// Whether one signature is an Ed25519 signature of `public` over `payload`.
fn holds(signature: &ReleaseSignature, public: &[u8; 32], payload: &[u8]) -> bool {
    if signature.algorithm != "ed25519" {
        return false;
    }
    let Ok(key) = ed25519_dalek::VerifyingKey::from_bytes(public) else {
        return false;
    };
    base64::engine::general_purpose::STANDARD
        .decode(&signature.value)
        .ok()
        .and_then(|raw| ed25519_dalek::Signature::from_slice(&raw).ok())
        .is_some_and(|value| key.verify_strict(payload, &value).is_ok())
}

/// The signature of `payload` by the key of `seed`, as a document carries it.
pub fn sign(payload: &[u8], seed: &[u8; 32]) -> ReleaseSignature {
    use ed25519_dalek::Signer as _;
    let key = ed25519_dalek::SigningKey::from_bytes(seed);
    ReleaseSignature {
        key_id: crate::keys::key_id(&key.verifying_key().to_bytes()),
        algorithm: "ed25519".to_owned(),
        value: base64::engine::general_purpose::STANDARD.encode(key.sign(payload).to_bytes()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{KeyRole, TrustedKey, key_id};

    fn key(seed: u8, role: KeyRole) -> TrustedKey {
        let public = ed25519_dalek::SigningKey::from_bytes(&[seed; 32])
            .verifying_key()
            .to_bytes();
        TrustedKey {
            role,
            name: format!("key-{seed}"),
            key_id: key_id(&public),
            public,
        }
    }

    fn reason(result: Result<ReleaseTrust>) -> Option<Reason> {
        result.err().and_then(|error| error.reason())
    }

    #[test]
    fn one_trusted_signature_is_enough_and_an_unknown_one_is_ignored() {
        let keys = Keyring::of(vec![key(1, KeyRole::Release)], false);
        let payload = b"{\"a\":1}";
        let good = sign(payload, &[1; 32]);
        let stranger = sign(payload, &[9; 32]);
        let trust = signatures(
            true,
            &[stranger, good],
            payload,
            Channel::Stable,
            &keys,
            false,
        )
        .unwrap();
        assert_eq!(trust, ReleaseTrust::Verified);
    }

    #[test]
    fn a_trusted_signature_that_fails_refuses_even_beside_a_valid_one() {
        let keys = Keyring::of(
            vec![key(1, KeyRole::Release), key(2, KeyRole::Release)],
            false,
        );
        let payload = b"{\"a\":1}";
        let good = sign(payload, &[1; 32]);
        let forged = sign(b"{\"a\":2}", &[2; 32]);
        for order in [vec![good.clone(), forged.clone()], vec![forged, good]] {
            assert_eq!(
                reason(signatures(
                    true,
                    &order,
                    payload,
                    Channel::Stable,
                    &keys,
                    false
                )),
                Some(Reason::ReleaseSignatureInvalid)
            );
        }
    }

    #[test]
    fn the_dev_key_counts_on_edge_alone() {
        let keys = Keyring::of(vec![key(1, KeyRole::Dev)], false);
        let payload = b"x";
        let by_dev = [sign(payload, &[1; 32])];
        assert!(signatures(true, &by_dev, payload, Channel::Edge, &keys, false).is_ok());
        for channel in [Channel::Beta, Channel::Stable] {
            assert_eq!(
                reason(signatures(true, &by_dev, payload, channel, &keys, false)),
                Some(Reason::ReleaseKeyUntrusted)
            );
        }
    }

    #[test]
    fn unsigned_and_untrusted_are_told_apart_and_allow_unsigned_accepts_both() {
        let keys = Keyring::of(vec![key(1, KeyRole::Release)], false);
        let payload = b"x";
        assert_eq!(
            reason(signatures(false, &[], payload, Channel::Edge, &keys, false)),
            Some(Reason::ReleaseUnsigned)
        );
        let stranger = [sign(payload, &[9; 32])];
        assert_eq!(
            reason(signatures(
                true,
                &stranger,
                payload,
                Channel::Edge,
                &keys,
                false
            )),
            Some(Reason::ReleaseKeyUntrusted)
        );
        assert_eq!(
            signatures(false, &[], payload, Channel::Edge, &keys, true).unwrap(),
            ReleaseTrust::Unsigned
        );
        assert_eq!(
            signatures(true, &stranger, payload, Channel::Edge, &keys, true).unwrap(),
            ReleaseTrust::Unsigned
        );
        // `signed: false` beside a valid signature is not a signed document.
        let good = [sign(payload, &[1; 32])];
        assert_eq!(
            reason(signatures(
                false,
                &good,
                payload,
                Channel::Edge,
                &keys,
                false
            )),
            Some(Reason::ReleaseUnsigned)
        );
    }

    #[test]
    fn a_development_keyring_gives_development_trust() {
        let keys = Keyring::of(vec![key(1, KeyRole::Dev)], true);
        let payload = b"x";
        let trust = signatures(
            true,
            &[sign(payload, &[1; 32])],
            payload,
            Channel::Edge,
            &keys,
            false,
        )
        .unwrap();
        assert_eq!(trust, ReleaseTrust::Development);
    }
}
