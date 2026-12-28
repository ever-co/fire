// SPDX-License-Identifier: Apache-2.0
//! Compiles the setup view into the server (spec F12, D-F12-53).
//!
//! `web/manifest.json` lists every file of the view's build with its path, media type, size and
//! SHA-256; `scripts/embed.ts` of `apps/web` writes the folder and the manifest, and they are
//! checked in. This script reads that folder and nothing else, refuses a manifest that lists a
//! path the server must not serve without a token — anything but `index.html` and a file under
//! `assets/` — or a file whose size is not the manifest's, and writes a table of
//! `include_bytes!` for `src/page.rs`. A folder that is absent is a build with no page.
//!
//! The rules are in `src/page/manifest.rs`, which this script includes so that the build and the
//! crate's tests read a manifest with one function.

// A build script says what is wrong by stopping the build.
#![allow(clippy::expect_used, clippy::panic, clippy::unwrap_used)]

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

#[path = "src/page/manifest.rs"]
mod manifest;

fn main() {
    let crate_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").expect("set by cargo"));
    let web = crate_dir.join("web");
    let out = PathBuf::from(std::env::var_os("OUT_DIR").expect("set by cargo")).join("page.rs");
    println!("cargo:rerun-if-changed=web");
    println!("cargo:rerun-if-changed=src/page/manifest.rs");

    let table = match std::fs::read(web.join("manifest.json")) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::from("&[]"),
        Err(error) => panic!("web/manifest.json cannot be read: {error}"),
        Ok(text) => match manifest::Manifest::read(&text) {
            Ok(manifest) => table(&web, &manifest),
            Err(refusal) => panic!("web/manifest.json is refused: {refusal}"),
        },
    };
    let code = format!(
        "/// Every file of the page, as `web/manifest.json` lists it. Written by `build.rs`.\n\
         pub(crate) static PAGE: &[crate::page::File] = {table};\n"
    );
    std::fs::write(&out, code).expect("OUT_DIR is writable");
}

fn table(web: &Path, manifest: &manifest::Manifest) -> String {
    let mut rows = String::from("&[\n");
    for file in &manifest.files {
        let path = web.join(&file.path);
        let size = std::fs::metadata(&path)
            .unwrap_or_else(|error| {
                panic!("web/{} is listed and cannot be read: {error}", file.path)
            })
            .len();
        assert_eq!(
            size, file.bytes,
            "web/{} is {size} bytes and the manifest says {}",
            file.path, file.bytes
        );
        println!("cargo:rerun-if-changed={}", path.display());
        let _ = writeln!(
            rows,
            "    crate::page::File {{ path: {:?}, media_type: {:?}, sha256: {:?}, bytes: include_bytes!({:?}) }},",
            file.path,
            file.media_type,
            file.sha256,
            path.display().to_string()
        );
    }
    rows.push(']');
    rows
}
