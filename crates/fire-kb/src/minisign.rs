// SPDX-License-Identifier: Apache-2.0
//! Reading and **verifying** minisign signatures (spec F03, D-F03-4).
//!
//! Nothing here can sign: this crate is the trust boundary, and a verifier that can also sign is
//! one mistake away from signing what it should have refused. The bundle builder the tests use
//! has its own signer, behind the `test-support` feature.
//!
//! - Public key file: `untrusted comment: …`, then base64(`Ed` ‖ key id (8) ‖ public key (32)).
//! - Signature block (four lines): untrusted comment, base64(`ED` ‖ key id ‖ Ed25519 over
//!   BLAKE2b-512(file)), `trusted comment: …`, base64(Ed25519 over signature ‖ trusted comment).
//!
//! A `.minisig` file may hold several blocks one after another — one per role, which is how a
//! release carries a maintainer's signature and the knowledge base's CI signature in one asset.
//! A standard minisign tool reads the first.

use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use blake2::{Blake2b512, Digest};
use ed25519_dalek::{Signature, VerifyingKey};

/// The length of a minisign key id.
pub const KEY_ID_LEN: usize = 8;

/// Why a key or a signature could not be read, or did not verify.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SignatureError {
    /// The file is not shaped like a minisign key or signature.
    #[error("{0}")]
    Malformed(String),
    /// The signature does not verify against the key.
    #[error("the signature does not verify")]
    Bad,
}

/// A trusted public key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PublicKey {
    /// The key's id, as eight bytes.
    pub key_id: [u8; KEY_ID_LEN],
    /// The Ed25519 public key.
    pub key: [u8; 32],
}

impl PublicKey {
    /// Reads a minisign public key file, or just its base64 line.
    pub fn parse(text: &str) -> Result<Self, SignatureError> {
        let line = key_line(text)
            .ok_or_else(|| SignatureError::Malformed("the key file has no key line".to_owned()))?;
        let binary = BASE64
            .decode(line)
            .map_err(|_| SignatureError::Malformed("the key line is not base64".to_owned()))?;
        if binary.len() != 42 || &binary[0..2] != b"Ed" {
            return Err(SignatureError::Malformed(
                "not an Ed25519 minisign public key".to_owned(),
            ));
        }
        let mut key_id = [0u8; KEY_ID_LEN];
        key_id.copy_from_slice(&binary[2..10]);
        let mut key = [0u8; 32];
        key.copy_from_slice(&binary[10..42]);
        VerifyingKey::from_bytes(&key)
            .map_err(|_| SignatureError::Malformed("not a valid Ed25519 point".to_owned()))?;
        Ok(Self { key_id, key })
    }

    /// The id as minisign prints it: the eight bytes as a little-endian number, upper-case hex.
    pub fn id_hex(&self) -> String {
        key_id_hex(&self.key_id)
    }
}

/// The id as minisign prints it.
pub fn key_id_hex(id: &[u8; KEY_ID_LEN]) -> String {
    format!("{:016X}", u64::from_le_bytes(*id))
}

/// The first line of a key file that is not a comment.
fn key_line(text: &str) -> Option<&str> {
    text.lines()
        .map(str::trim)
        .find(|line| !line.is_empty() && !line.starts_with("untrusted comment:"))
}

/// One four-line block of a `.minisig` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignatureBlock {
    /// Which key signed.
    pub key_id: [u8; KEY_ID_LEN],
    /// The signature over `BLAKE2b-512(file)`.
    pub signature: [u8; 64],
    /// The trusted comment, which the global signature covers.
    pub trusted_comment: String,
    /// The signature over `signature ‖ trusted comment`.
    pub global: [u8; 64],
}

impl SignatureBlock {
    /// The id of the key that signed, as minisign prints it.
    pub fn key_id_hex(&self) -> String {
        key_id_hex(&self.key_id)
    }

    /// A field of the trusted comment, which is tab-separated `key:value` pairs.
    pub fn comment_field(&self, key: &str) -> Option<&str> {
        self.trusted_comment
            .split('\t')
            .find_map(|pair| pair.strip_prefix(key)?.strip_prefix(':'))
    }
}

/// Reads every block of a `.minisig` file.
///
/// Only pre-hashed (`ED`) signatures are accepted: a legacy block signs the file directly, which
/// needs the whole file in memory at verification time and is not what the knowledge base writes.
pub fn parse_blocks(text: &str) -> Result<Vec<SignatureBlock>, SignatureError> {
    let lines: Vec<&str> = text
        .lines()
        .filter(|line| !line.trim().is_empty())
        .collect();
    if lines.is_empty() || !lines.len().is_multiple_of(4) {
        return Err(SignatureError::Malformed(
            "a minisign file is made of blocks of four lines".to_owned(),
        ));
    }
    let mut out = Vec::with_capacity(lines.len() / 4);
    for block in lines.chunks(4) {
        if !block[0].starts_with("untrusted comment:") {
            return Err(SignatureError::Malformed(
                "a block starts with an untrusted comment".to_owned(),
            ));
        }
        let first = BASE64.decode(block[1].trim()).map_err(|_| {
            SignatureError::Malformed("the signature line is not base64".to_owned())
        })?;
        if first.len() != 74 {
            return Err(SignatureError::Malformed(
                "the signature line has the wrong length".to_owned(),
            ));
        }
        if &first[0..2] != b"ED" {
            return Err(SignatureError::Malformed(
                "only pre-hashed (ED) signatures are accepted".to_owned(),
            ));
        }
        let comment = block[2].strip_prefix("trusted comment: ").ok_or_else(|| {
            SignatureError::Malformed("a block has no trusted comment".to_owned())
        })?;
        let second = BASE64.decode(block[3].trim()).map_err(|_| {
            SignatureError::Malformed("the global signature line is not base64".to_owned())
        })?;
        if second.len() != 64 {
            return Err(SignatureError::Malformed(
                "the global signature has the wrong length".to_owned(),
            ));
        }
        let mut key_id = [0u8; KEY_ID_LEN];
        key_id.copy_from_slice(&first[2..10]);
        let mut signature = [0u8; 64];
        signature.copy_from_slice(&first[10..74]);
        let mut global = [0u8; 64];
        global.copy_from_slice(&second);
        out.push(SignatureBlock {
            key_id,
            signature,
            trusted_comment: comment.to_owned(),
            global,
        });
    }
    Ok(out)
}

/// Verifies one block over `data` with `key`.
///
/// Both halves must verify: the file signature over `BLAKE2b-512(data)`, and the global signature
/// over `signature ‖ trusted comment`. The second is what stops a trusted comment — which names
/// the channel, the release and the role — from being edited after the fact.
///
/// Verification is strict, so a small-order or non-canonical point fails rather than verifying
/// against anything.
pub fn verify_block(
    key: &PublicKey,
    data: &[u8],
    block: &SignatureBlock,
) -> Result<(), SignatureError> {
    let verifying = VerifyingKey::from_bytes(&key.key).map_err(|_| SignatureError::Bad)?;
    let digest = Blake2b512::digest(data);
    let signature = Signature::from_bytes(&block.signature);
    verifying
        .verify_strict(&digest, &signature)
        .map_err(|_| SignatureError::Bad)?;
    let mut global_message = block.signature.to_vec();
    global_message.extend_from_slice(block.trusted_comment.as_bytes());
    let global = Signature::from_bytes(&block.global);
    verifying
        .verify_strict(&global_message, &global)
        .map_err(|_| SignatureError::Bad)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The `edge` development key, as it is committed under `crates/fire-kb/keys/`.
    const EDGE_KEY: &str = include_str!("../keys/edge/dev-edge-ci.pub");

    #[test]
    fn reads_the_committed_edge_key() {
        let key = PublicKey::parse(EDGE_KEY).unwrap();
        assert_eq!(key.id_hex(), "405932B47B907F16");
        assert_eq!(PublicKey::parse(EDGE_KEY).unwrap(), key);
    }

    #[test]
    fn refuses_a_key_file_that_is_not_one() {
        for bad in [
            "",
            "untrusted comment: only a comment\n",
            "untrusted comment: x\nnot base64!!\n",
            "untrusted comment: x\nQUJD\n",
        ] {
            assert!(PublicKey::parse(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn refuses_a_signature_file_that_is_not_one() {
        for bad in [
            "",
            "one line\n",
            "untrusted comment: x\nQUJD\ntrusted comment: y\nQUJD\n",
            "no comment\nQUJD\ntrusted comment: y\nQUJD\n",
        ] {
            assert!(parse_blocks(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn reads_the_fields_of_a_trusted_comment() {
        let block = SignatureBlock {
            key_id: [0; KEY_ID_LEN],
            signature: [0; 64],
            trusted_comment:
                "timestamp:1794474000\tfile:manifest.json\tchannel:edge\trelease:7\trole:dev"
                    .to_owned(),
            global: [0; 64],
        };
        assert_eq!(block.comment_field("channel"), Some("edge"));
        assert_eq!(block.comment_field("release"), Some("7"));
        assert_eq!(block.comment_field("role"), Some("dev"));
        assert_eq!(block.comment_field("file"), Some("manifest.json"));
        assert_eq!(block.comment_field("nothing"), None);
    }
}
