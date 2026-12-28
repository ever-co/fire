// SPDX-License-Identifier: Apache-2.0
//! Whether the server on a port serves a given state root, proven without showing its token
//! (spec F12, D-F12-75; F15 `AR-F15-F16-1`).
//!
//! `fire open` hands a launch token to whatever answers on a port, and mints it with the admin
//! token. A program that listens on that port while Fire does not — a squatter — would be sent
//! the admin token if `fire open` asked it for a launch token first. So it asks something that
//! needs no token: `GET /health` with a fresh random challenge in `Fire-Challenge`. A server of
//! the root answers with `Fire-Proof`: an HMAC-SHA256, keyed by the SHA-256 of the admin token,
//! over a fixed label, the port the server is bound to and the challenge. The asker computes the
//! same from the token it read and compares; only then does it present the token.
//!
//! - A program that does not hold the token cannot make the proof: HMAC-SHA256 is a
//!   pseudo-random function of its key, and its output says nothing of the key.
//! - A squatter that relays the challenge to Fire's real server, on another port, gets a proof
//!   over *that* port, which the asker — who asked this one — refuses. Fire's server proves only
//!   the port it is bound to.
//! - The key is the digest the server already compares tokens by: a proof can be checked by
//!   whoever can read the token, and the key itself is no token (presenting it fails).

use sha2::{Digest, Sha256};
use subtle::ConstantTimeEq;

use crate::error::ApiError;

/// The request header that carries a challenge.
pub const CHALLENGE_HEADER: &str = "Fire-Challenge";
/// The answer header that carries the proof.
pub const PROOF_HEADER: &str = "Fire-Proof";
/// What every proof is taken over first, so that it can never be the MAC of anything else.
const LABEL: &str = "ever-fire identity v1";

/// Whether `text` is a challenge: 64 lower-case hexadecimal characters (32 random bytes).
pub fn is_a_challenge(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// A new challenge, from the operating system's random source.
pub fn challenge() -> Result<String, ApiError> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| ApiError::failed())?;
    Ok(hex(&bytes))
}

/// The proof a server of the root whose admin token is `admin_token`, bound to `port`, gives for
/// `challenge`.
pub fn proof(admin_token: &str, port: u16, challenge: &str) -> String {
    proof_keyed(&key_of(admin_token), port, challenge)
}

/// Whether `presented` is the proof for `challenge` from the server of the root whose admin token
/// is `admin_token`, on `port`. Compared in constant time.
pub fn verify(admin_token: &str, port: u16, challenge: &str, presented: &str) -> bool {
    let expected = proof(admin_token, port, challenge);
    expected.len() == presented.len() && bool::from(expected.as_bytes().ct_eq(presented.as_bytes()))
}

/// The key: the SHA-256 of the admin token, the digest the server compares tokens by.
pub(crate) fn key_of(admin_token: &str) -> [u8; 32] {
    Sha256::digest(admin_token.as_bytes()).into()
}

/// The proof, from the key the server holds.
pub(crate) fn proof_keyed(key: &[u8; 32], port: u16, challenge: &str) -> String {
    let message = format!("{LABEL}\n127.0.0.1:{port}\n{challenge}");
    hex(&hmac_sha256(key, message.as_bytes()))
}

/// HMAC-SHA256 (RFC 2104).
fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    const BLOCK: usize = 64;
    let mut block = [0_u8; BLOCK];
    if key.len() > BLOCK {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|byte| byte ^ 0x36));
    inner.update(message);
    let inner = inner.finalize();
    let mut outer = Sha256::new();
    outer.update(block.map(|byte| byte ^ 0x5c));
    outer.update(inner);
    outer.finalize().into()
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        text.push(char::from(DIGITS[usize::from(byte >> 4)]));
        text.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    /// RFC 4231, test cases 1, 2 and 6.
    #[test]
    fn the_mac_is_hmac_sha256() {
        assert_eq!(
            hex(&hmac_sha256(&[0x0b; 20], b"Hi There")),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            hex(&hmac_sha256(b"Jefe", b"what do ya want for nothing?")),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );
        assert_eq!(
            hex(&hmac_sha256(
                &[0xaa; 131],
                b"Test Using Larger Than Block-Size Key - Hash Key First"
            )),
            "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54"
        );
    }

    #[test]
    fn a_proof_holds_for_its_token_its_port_and_its_challenge_only() {
        let token = "fire_adm_the-admin-token";
        let challenge = "ab".repeat(32);
        let made = proof(token, 3473, &challenge);
        assert_eq!(made.len(), 64);
        assert!(verify(token, 3473, &challenge, &made));
        // Another root, another port (a relay to Fire's own server elsewhere), another
        // challenge (a replay): each is refused.
        assert!(!verify("fire_adm_another-root", 3473, &challenge, &made));
        assert!(!verify(token, 3474, &challenge, &made));
        assert!(!verify(token, 3473, &"cd".repeat(32), &made));
        assert!(!verify(token, 3473, &challenge, ""));
        assert!(!verify(token, 3473, &challenge, &made.to_uppercase()));
        // The proof holds nothing of the token.
        assert!(!made.contains("admin"));
    }

    #[test]
    fn a_challenge_is_64_lower_case_hexadecimal_characters() {
        let fresh = challenge().unwrap();
        assert!(is_a_challenge(&fresh));
        assert_ne!(fresh, challenge().unwrap());
        assert!(!is_a_challenge(&fresh.to_uppercase()));
        assert!(!is_a_challenge(&fresh[..63]));
        assert!(!is_a_challenge(&format!("{fresh}0")));
    }
}
