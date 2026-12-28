// SPDX-License-Identifier: Apache-2.0
//! The setup view, compiled into the server and served at its own origin (spec F12, D-F12-53).
//!
//! `GET /` is the page's `index.html`, and `GET /assets/<name>` each file of the build's
//! manifest by its exact name. These are the only paths besides `/health` and `/ready` that need
//! no token: the files are the same bytes in every copy of this build and hold nothing about the
//! machine, and a browser's navigation cannot carry a header. Nothing is read from disk: the
//! bytes are in the binary (`build.rs`), so a program that can write a folder cannot change what
//! is served.
//!
//! The checks that run first are those of every request: the `Host`, the page that asks (a
//! `Sec-Fetch-Site` of `cross-site` or `same-site` is refused), no credential in the address.
//! Then: `GET` only, no query, no body. A path that only resembles one of the page's — another
//! name under `/assets/`, `/index.html`, `/favicon.svg` — is not answered here and goes on to the
//! token, so it gets the one `401` a caller without a token gets everywhere.

pub(crate) mod manifest;

/// One file of the page.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct File {
    /// Its path under the server's origin, without the leading `/`.
    pub(crate) path: &'static str,
    /// Its media type.
    pub(crate) media_type: &'static str,
    /// The SHA-256 the manifest gives it.
    pub(crate) sha256: &'static str,
    /// Its bytes.
    pub(crate) bytes: &'static [u8],
}

include!(concat!(env!("OUT_DIR"), "/page.rs"));

/// The content-security policy of the page and its files (D-F12-53): its own scripts, styles and
/// images, requests to its own origin, nothing inline and nothing else.
pub(crate) const PAGE_POLICY: &str = "default-src 'none'; script-src 'self'; style-src 'self'; \
                                      img-src 'self'; connect-src 'self'; base-uri 'none'; \
                                      form-action 'none'; frame-ancestors 'none'";

/// The file a path names, if it is one of the page's: `/` is `index.html`, and `/assets/<name>`
/// is that file when the manifest lists it. Anything else is no file of the page.
pub(crate) fn file_of(files: &'static [File], path: &str) -> Option<&'static File> {
    let wanted = if path == "/" {
        manifest::INDEX
    } else {
        let name = path.strip_prefix('/')?;
        if !name.starts_with(manifest::ASSETS) {
            return None;
        }
        name
    };
    files.iter().find(|file| file.path == wanted)
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILES: &[File] = &[
        File {
            path: "index.html",
            media_type: "text/html; charset=utf-8",
            sha256: "",
            bytes: b"<!doctype html>",
        },
        File {
            path: "assets/index-a1.js",
            media_type: "text/javascript; charset=utf-8",
            sha256: "",
            bytes: b"x",
        },
    ];

    #[test]
    fn the_page_has_exactly_its_paths() {
        assert_eq!(file_of(FILES, "/").unwrap().path, "index.html");
        assert_eq!(
            file_of(FILES, "/assets/index-a1.js").unwrap().path,
            "assets/index-a1.js"
        );
        for not_a_file in [
            "/index.html",
            "/favicon.svg",
            "/assets/",
            "/assets/index-a2.js",
            "/assets/../index.html",
            "//assets/index-a1.js",
            "/Assets/index-a1.js",
            "/assets/index-a1.js/",
            "",
        ] {
            assert!(file_of(FILES, not_a_file).is_none(), "{not_a_file}");
        }
    }

    /// Every file compiled in is the manifest's, byte for byte (A-F12-31's half that a Rust build
    /// can check: the view's gate checks the other half, that the copy is a fresh build's).
    #[test]
    fn every_file_compiled_in_has_the_digest_the_manifest_gives_it() {
        use sha2::{Digest, Sha256};
        for file in PAGE {
            let digest = Sha256::digest(file.bytes)
                .iter()
                .fold(String::new(), |mut text, byte| {
                    use std::fmt::Write as _;
                    let _ = write!(text, "{byte:02x}");
                    text
                });
            assert_eq!(digest, file.sha256, "{}", file.path);
        }
    }
}
