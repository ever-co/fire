// SPDX-License-Identifier: Apache-2.0
//! The secret check (spec F20, D-F20-16, check 3): patterns of the scan's own, matched as plain
//! bytes — Fire's token prefixes followed by their hexadecimal body, private-key blocks, the
//! signing-key formats of the releases and of the knowledge base, and the token shapes of the
//! code host and of the cloud and model providers the project meets.
//!
//! A finding names the line and the kind of secret, and a fingerprint (the first 12
//! hexadecimal characters of the SHA-256 of what matched) so that the same value can be
//! recognised in several commits. It never holds the text that matched.
//!
//! A value made up for a test is not a secret: a body with fewer than eight different
//! characters, or one that repeats itself (`0123456789abcdef` four times), is skipped
//! (D-F20-31). Real tokens are random, and neither of those.

use sha2::{Digest, Sha256};

/// One secret found in a text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Finding {
    /// The line, from 1.
    pub(crate) line: usize,
    /// The kind of secret.
    pub(crate) kind: &'static str,
    /// The first 12 hexadecimal characters of the SHA-256 of what matched.
    pub(crate) fingerprint: String,
}

/// The characters a token's body is made of.
#[derive(Debug, Clone, Copy)]
enum Body {
    /// `0-9a-f`
    LowerHex,
    /// `A-Z0-9`
    UpperAlnum,
    /// `A-Za-z0-9`
    Alnum,
    /// `A-Za-z0-9_`
    Word,
    /// `A-Za-z0-9_-`
    UrlSafe,
    /// `A-Za-z0-9+/=`
    Base64,
}

impl Body {
    fn has(self, byte: u8) -> bool {
        match self {
            Self::LowerHex => byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte),
            Self::UpperAlnum => byte.is_ascii_uppercase() || byte.is_ascii_digit(),
            Self::Alnum => byte.is_ascii_alphanumeric(),
            Self::Word => byte.is_ascii_alphanumeric() || byte == b'_',
            Self::UrlSafe => byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-',
            Self::Base64 => byte.is_ascii_alphanumeric() || matches!(byte, b'+' | b'/' | b'='),
        }
    }
}

/// A prefix, then a body of `min..=max` characters of one class, then something that is not of
/// that class.
#[derive(Debug, Clone, Copy)]
struct Shape {
    kind: &'static str,
    prefix: &'static str,
    body: Body,
    min: usize,
    max: usize,
}

const fn shape(
    kind: &'static str,
    prefix: &'static str,
    body: Body,
    min: usize,
    max: usize,
) -> Shape {
    Shape {
        kind,
        prefix,
        body,
        min,
        max,
    }
}

/// The shapes, by kind. The kinds are what a finding prints.
const SHAPES: &[Shape] = &[
    // Fire's own: the admin, launch, session, endpoint-key and controller tokens, 256 bits in
    // hexadecimal (F12, F11, F19).
    shape("fire token", "fire_adm_", Body::LowerHex, 32, 128),
    shape("fire token", "fire_lch_", Body::LowerHex, 32, 128),
    shape("fire token", "fire_ses_", Body::LowerHex, 32, 128),
    shape("fire token", "fire_key_", Body::LowerHex, 32, 128),
    shape("fire token", "fire_ctl_", Body::LowerHex, 32, 128),
    // The code host's tokens.
    shape("code host token", "ghp_", Body::Alnum, 36, 40),
    shape("code host token", "gho_", Body::Alnum, 36, 40),
    shape("code host token", "ghu_", Body::Alnum, 36, 40),
    shape("code host token", "ghs_", Body::Alnum, 36, 40),
    shape("code host token", "ghr_", Body::Alnum, 36, 40),
    shape("code host token", "github_pat_", Body::Word, 70, 100),
    // The cloud's tokens: access key ids and a cloud provider's personal, OAuth and refresh
    // tokens.
    shape("cloud token", "AKIA", Body::UpperAlnum, 16, 16),
    shape("cloud token", "ASIA", Body::UpperAlnum, 16, 16),
    shape("cloud token", "dop_v1_", Body::LowerHex, 64, 64),
    shape("cloud token", "doo_v1_", Body::LowerHex, 64, 64),
    shape("cloud token", "dor_v1_", Body::LowerHex, 64, 64),
    // Hosted model providers' keys, as a person pastes them into a brain's settings.
    shape("model provider key", "sk-ant-", Body::UrlSafe, 80, 200),
    shape("model provider key", "sk-proj-", Body::UrlSafe, 80, 200),
    shape("model provider key", "hf_", Body::Alnum, 34, 40),
    shape("model provider key", "AIza", Body::UrlSafe, 35, 35),
    // The knowledge base's signing keys: a minisign secret key, encrypted or not.
    shape("signing key", "RWRTY0Iy", Body::Base64, 100, 400),
    shape("signing key", "RWQAAEIy", Body::Base64, 100, 400),
];

/// Names that, followed by `=` or `:` and 64 hexadecimal characters, hold a release signing
/// seed (D-F17-25: the seed is 64 hexadecimal characters and `--sign-key-env` reads it).
const SEED_NAMES: &[&str] = &["seed", "sign_key", "signing_key", "sign-key", "signing-key"];

/// Whether a token's body is one a person made up: few different characters, or a short run
/// repeated.
fn made_up(body: &[u8]) -> bool {
    let mut seen = [false; 256];
    for byte in body {
        seen[usize::from(*byte)] = true;
    }
    if seen.iter().filter(|seen| **seen).count() < 8 {
        return true;
    }
    (1..=body.len() / 2).any(|period| {
        body.len().is_multiple_of(period)
            && body.chunks(period).all(|chunk| chunk == &body[..period])
    })
}

/// Values of a secret's shape that are public by design, by fingerprint, each with why. The
/// list is short on purpose: a test makes its values up (as these tests do) rather than adding
/// here.
const PUBLIC: &[(&str, &str)] = &[(
    "099da475a54a",
    "the secret key of the first Ed25519 test vector of RFC 8032, published with the standard",
)];

fn fingerprint(matched: &[u8]) -> String {
    crate::manifest::hex(&Sha256::digest(matched))[..12].to_owned()
}

fn is_word(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// The shaped tokens on one line.
fn shaped(line: &[u8], number: usize, found: &mut Vec<Finding>) {
    for shape in SHAPES {
        let prefix = shape.prefix.as_bytes();
        let mut from = 0;
        while let Some(at) = find(&line[from..], prefix).map(|at| at + from) {
            from = at + prefix.len();
            if at > 0 && is_word(line[at - 1]) {
                continue;
            }
            let body_start = at + prefix.len();
            let length = line[body_start..]
                .iter()
                .take_while(|byte| shape.body.has(**byte))
                .count();
            if length < shape.min || length > shape.max {
                continue;
            }
            let body = &line[body_start..body_start + length];
            if made_up(body) {
                continue;
            }
            found.push(Finding {
                line: number,
                kind: shape.kind,
                fingerprint: fingerprint(&line[at..body_start + length]),
            });
        }
    }
}

/// A private-key block's first line.
fn private_key_block(line: &[u8], number: usize, found: &mut Vec<Finding>) {
    let Some(begin) = find(line, b"-----BEGIN ") else {
        return;
    };
    let rest = &line[begin..];
    if find(rest, b"PRIVATE KEY-----").is_some() {
        found.push(Finding {
            line: number,
            kind: "private key",
            fingerprint: fingerprint(rest),
        });
    }
}

/// A release signing seed: a name of [`SEED_NAMES`], `=` or `:`, then 64 hexadecimal
/// characters (in quotes or not).
fn seed(line: &[u8], number: usize, found: &mut Vec<Finding>) {
    let lower = line.to_ascii_lowercase();
    if !SEED_NAMES
        .iter()
        .any(|name| find(&lower, name.as_bytes()).is_some())
    {
        return;
    }
    for (at, byte) in line.iter().enumerate() {
        if !matches!(byte, b'=' | b':') {
            continue;
        }
        let value = &line[at + 1..];
        let skipped = value
            .iter()
            .take_while(|byte| matches!(byte, b' ' | b'"' | b'\''))
            .count();
        let value = &value[skipped..];
        let length = value
            .iter()
            .take_while(|byte| byte.is_ascii_hexdigit())
            .count();
        if length == 64 && !made_up(&value[..64]) {
            found.push(Finding {
                line: number,
                kind: "release signing seed",
                fingerprint: fingerprint(&value[..64]),
            });
        }
    }
}

fn find(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || haystack.len() < needle.len() {
        return None;
    }
    haystack
        .windows(needle.len())
        .position(|window| window == needle)
}

/// Every secret in a text, by line.
pub(crate) fn scan(text: &str) -> Vec<Finding> {
    let mut found = Vec::new();
    for (index, line) in text.lines().enumerate() {
        let line = line.as_bytes();
        shaped(line, index + 1, &mut found);
        private_key_block(line, index + 1, &mut found);
        seed(line, index + 1, &mut found);
    }
    found.retain(|finding| {
        !PUBLIC
            .iter()
            .any(|(known, _)| *known == finding.fingerprint)
    });
    found
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// A random-looking body of `length` characters of `alphabet`, made here so that no file of
    /// the repository holds a token's shape.
    pub(crate) fn body(alphabet: &str, length: usize, seed: u64) -> String {
        let alphabet = alphabet.as_bytes();
        let mut state = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        (0..length)
            .map(|_| {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                let at = usize::try_from(state >> 33).unwrap() % alphabet.len();
                char::from(alphabet[at])
            })
            .collect()
    }

    pub(crate) const HEX: &str = "0123456789abcdef";
    const ALNUM: &str = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";

    /// A fire admin token of the real shape, made at run time.
    pub(crate) fn fire_token() -> String {
        format!("{}{}", ["fire", "adm_"].join("_"), body(HEX, 64, 7))
    }

    #[test]
    fn finds_each_kind_and_never_holds_the_text() {
        let code_host = format!("{}{}", ["gh", "p_"].concat(), body(ALNUM, 36, 1));
        let cloud = format!(
            "{}{}",
            ["AK", "IA"].concat(),
            body("ABCDEFGHIJKLMNOPQRSTUVWXYZ234567", 16, 2)
        );
        let provider = format!("{}{}", ["sk", "-ant-"].concat(), body(ALNUM, 90, 3));
        let block = format!("-----BEGIN {} KEY-----", ["OPENSSH", "PRIVATE"].join(" "));
        let seed_line = format!(
            "FIRE_RELEASE_{}={}",
            ["SIGNING", "KEY"].join("_"),
            body(HEX, 64, 4)
        );
        let text = format!(
            "first line\nauthorization: Bearer {}\n{code_host} and more\nkey = \"{cloud}\"\n\
             {provider}\n{block}\n{seed_line}\n",
            fire_token()
        );
        let found = scan(&text);
        let kinds: Vec<(usize, &str)> = found.iter().map(|f| (f.line, f.kind)).collect();
        assert_eq!(
            kinds,
            [
                (2, "fire token"),
                (3, "code host token"),
                (4, "cloud token"),
                (5, "model provider key"),
                (6, "private key"),
                (7, "release signing seed"),
            ]
        );
        for finding in &found {
            assert_eq!(finding.fingerprint.len(), 12);
            assert!(!text.contains(&finding.fingerprint));
        }
        // The same value has the same fingerprint wherever it is.
        let again = scan(&format!("x {}", fire_token()));
        assert_eq!(again[0].fingerprint, found[0].fingerprint);
    }

    #[test]
    fn made_up_values_prefixes_alone_and_public_keys_are_not_secrets() {
        let prefix = ["fire", "adm_"].join("_");
        for text in [
            format!("{prefix}{}", "0".repeat(64)),
            format!("{prefix}{}", HEX.repeat(4)),
            format!("const PREFIX: &str = \"{prefix}\";"),
            format!("{prefix}{}", body(HEX, 16, 9)),
            format!("x{}{}", ["gh", "p_"].concat(), body(ALNUM, 36, 1)),
            "-----BEGIN PUBLIC KEY-----".to_owned(),
            format!("sha256 = \"{}\"", body(HEX, 64, 5)),
            format!("seed = {}", "ab".repeat(32)),
            // RFC 8032's first test vector: public by design.
            format!(
                "let seed = \"{}\";",
                [
                    "9d61b19deffd5a60ba844af492ec2cc4",
                    "4449c5697b326919703bac031cae7f60"
                ]
                .concat()
            ),
        ] {
            assert_eq!(scan(&text), Vec::new(), "{text}");
        }
    }
}
