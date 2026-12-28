// SPDX-License-Identifier: Apache-2.0
//! `web/manifest.json`: the files of the setup view's build, and the rules a manifest must keep
//! (spec F12, D-F12-53). Read by `build.rs`, which includes this file, and by the crate's tests.
//!
//! ```json
//! { "files": [
//!   { "path": "index.html", "media_type": "text/html; charset=utf-8", "bytes": 612, "sha256": "…" },
//!   { "path": "assets/index-DuqRNhEo.js", "media_type": "text/javascript; charset=utf-8", … }
//! ] }
//! ```
//!
//! The server serves exactly these files without a token, so the rules are about what it must
//! never serve: a path that is not `index.html` or one file directly under `assets/`, a path
//! that could mean another place (`..`, a backslash, a character outside a small set), a media
//! type outside a closed list, a path listed twice.

#![allow(dead_code)]

use serde::Deserialize;

/// The manifest.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    /// Every file, `index.html` among them.
    pub(crate) files: Vec<Entry>,
}

/// One file of the build.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Entry {
    /// Its path under `web/`, and under the server's origin.
    pub(crate) path: String,
    /// Its media type, as the server states it.
    pub(crate) media_type: String,
    /// Its size, in bytes.
    pub(crate) bytes: u64,
    /// The SHA-256 of its bytes, in lower-case hexadecimal.
    pub(crate) sha256: String,
}

/// The page itself.
pub(crate) const INDEX: &str = "index.html";
/// The folder every other file is in.
pub(crate) const ASSETS: &str = "assets/";

/// The media types a file of the page may have: those `scripts/embed.ts` of the view gives.
pub(crate) const MEDIA_TYPES: [&str; 4] = [
    "text/html; charset=utf-8",
    "text/javascript; charset=utf-8",
    "text/css; charset=utf-8",
    "image/svg+xml",
];

impl Manifest {
    /// Reads a manifest and holds it to every rule.
    pub(crate) fn read(bytes: &[u8]) -> Result<Self, String> {
        let manifest: Self =
            serde_json::from_slice(bytes).map_err(|error| format!("not a manifest: {error}"))?;
        let mut seen: Vec<&str> = Vec::new();
        for entry in &manifest.files {
            entry.check()?;
            if seen.contains(&entry.path.as_str()) {
                return Err(format!("`{}` is listed twice", entry.path));
            }
            seen.push(&entry.path);
        }
        if !seen.contains(&INDEX) {
            return Err(String::from("`index.html` is not listed"));
        }
        Ok(manifest)
    }
}

impl Entry {
    /// Holds one file to the rules.
    pub(crate) fn check(&self) -> Result<(), String> {
        let path = self.path.as_str();
        let name = if path == INDEX {
            INDEX
        } else if let Some(name) = path.strip_prefix(ASSETS) {
            name
        } else {
            return Err(format!(
                "`{path}` is neither `index.html` nor a file under `assets/`: the server serves \
                 no other path without a token"
            ));
        };
        let plain = !name.is_empty()
            && name.len() <= 128
            && !name.starts_with('.')
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'));
        if !plain {
            return Err(format!(
                "`{path}` is not one plain file name of letters, digits, `.`, `_` and `-`"
            ));
        }
        if !MEDIA_TYPES.contains(&self.media_type.as_str()) {
            return Err(format!(
                "`{path}` has the media type `{}`, which is not one the page may have",
                self.media_type
            ));
        }
        let digest = self.sha256.len() == 64
            && self
                .sha256
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b));
        if !digest {
            return Err(format!(
                "`{path}` has no SHA-256 of 64 lower-case hexadecimal characters"
            ));
        }
        Ok(())
    }
}
