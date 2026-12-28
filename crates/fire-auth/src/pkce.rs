// SPDX-License-Identifier: Apache-2.0
//! The proof key, and the small encodings around it (spec F08, D-F08-3).
//!
//! A fresh 32-byte verifier from the operating system's random source, base64url without
//! padding; the challenge is its SHA-256, the same way. Nothing here is a dependency: base64url
//! and percent-encoding are twenty lines each, and a crate for either would be one more thing to
//! cross-build for six targets.

use sha2::{Digest, Sha256};

use crate::error::AuthError;

/// How many random bytes a verifier is made of. Base64url of 32 bytes is 43 characters, which is
/// inside the 43-to-128 the specification allows.
pub const VERIFIER_BYTES: usize = 32;

/// The alphabet of base64url.
const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Base64url without padding.
pub fn base64url(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).map_or(0, |byte| u32::from(*byte));
        let b2 = chunk.get(2).map_or(0, |byte| u32::from(*byte));
        let triple = (b0 << 16) | (b1 << 8) | b2;
        let indices = [
            (triple >> 18) & 0x3f,
            (triple >> 12) & 0x3f,
            (triple >> 6) & 0x3f,
            triple & 0x3f,
        ];
        let keep = chunk.len() + 1;
        for index in indices.into_iter().take(keep) {
            out.push(char::from(ALPHABET[index as usize]));
        }
    }
    out
}

/// `count` bytes from the operating system's random source, as base64url.
pub fn random_token(count: usize) -> Result<String, AuthError> {
    let mut bytes = vec![0u8; count];
    getrandom::fill(&mut bytes).map_err(|error| AuthError::Random {
        reason: error.to_string(),
    })?;
    Ok(base64url(&bytes))
}

/// Percent-encodes everything outside the unreserved set, for a query string.
pub fn urlencode(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.as_bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(char::from(*byte));
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{byte:02X}");
        }
    }
    out
}

/// Decodes a percent-encoded query value.
pub fn urldecode(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'+' => {
                out.push(b' ');
                index += 1;
            }
            b'%' if index + 2 < bytes.len() => {
                let pair = std::str::from_utf8(&bytes[index + 1..index + 3]).unwrap_or("");
                if let Ok(byte) = u8::from_str_radix(pair, 16) {
                    out.push(byte);
                    index += 3;
                } else {
                    out.push(bytes[index]);
                    index += 1;
                }
            }
            byte => {
                out.push(byte);
                index += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The proof key: kept for one flow and never written down.
#[derive(Clone, PartialEq, Eq)]
pub struct Verifier(String);

impl Verifier {
    /// A fresh verifier.
    pub fn generate() -> Result<Self, AuthError> {
        Ok(Self(random_token(VERIFIER_BYTES)?))
    }

    /// A verifier Fire already has, for a flow that was begun earlier.
    pub fn from_text(text: impl Into<String>) -> Self {
        Self(text.into())
    }

    /// The verifier, to send once in the token exchange.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The challenge that goes in the authorization request: SHA-256, base64url, no padding.
    pub fn challenge(&self) -> String {
        let digest = Sha256::digest(self.0.as_bytes());
        base64url(&digest)
    }
}

impl std::fmt::Debug for Verifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Verifier([redacted])")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_specifications_own_example_comes_out_right() {
        // RFC 7636 appendix B: this verifier has this challenge.
        let verifier = Verifier::from_text("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk");
        assert_eq!(
            verifier.challenge(),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
    }

    #[test]
    fn a_verifier_is_long_enough_unreserved_and_different_every_time() {
        let first = Verifier::generate().unwrap();
        let second = Verifier::generate().unwrap();
        assert_ne!(first.as_str(), second.as_str());
        for verifier in [&first, &second] {
            let text = verifier.as_str();
            assert!((43..=128).contains(&text.len()), "{}", text.len());
            assert!(
                text.bytes().all(|byte| byte.is_ascii_alphanumeric()
                    || matches!(byte, b'-' | b'.' | b'_' | b'~')),
                "{text}"
            );
        }
    }

    #[test]
    fn a_verifier_never_shows_in_debug_output() {
        let verifier = Verifier::from_text("do-not-print-me");
        let shown = format!("{verifier:?}");
        assert!(!shown.contains("do-not-print-me"));
        assert!(shown.contains("[redacted]"));
    }

    #[test]
    fn base64url_has_no_padding_and_no_awkward_characters() {
        assert_eq!(base64url(b""), "");
        assert_eq!(base64url(b"f"), "Zg");
        assert_eq!(base64url(b"fo"), "Zm8");
        assert_eq!(base64url(b"foo"), "Zm9v");
        assert_eq!(base64url(b"foob"), "Zm9vYg");
        assert_eq!(base64url(&[251, 255, 190]), "-_--");
        assert!(!base64url(&[255; 32]).contains('='));
    }

    #[test]
    fn query_values_round_trip() {
        for text in [
            "fire:setup",
            "https://127.0.0.1:1234/callback",
            "a b&c=d",
            "ünïcode",
        ] {
            assert_eq!(urldecode(&urlencode(text)), text, "{text}");
        }
        assert_eq!(urlencode("fire:setup"), "fire%3Asetup");
        assert_eq!(urldecode("a+b"), "a b");
        assert_eq!(urldecode("%zz"), "%zz", "a broken escape is left alone");
    }
}
