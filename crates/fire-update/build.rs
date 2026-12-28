// SPDX-License-Identifier: Apache-2.0
//! Compiles the public keys under `keys/` into the binary (spec F17, D-F17-25): every
//! `<role>-<name>.pub` file becomes one line of `COMPILED_IN`, so adding or rotating a key is a
//! file in a commit and nothing else.

use std::fmt::Write as _;
use std::path::Path;

fn main() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("keys");
    println!("cargo::rerun-if-changed={}", dir.display());
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .map(|entries| {
            entries
                .filter_map(Result::ok)
                .map(|entry| entry.file_name().to_string_lossy().into_owned())
                .filter(|name| {
                    std::path::Path::new(name)
                        .extension()
                        .is_some_and(|e| e == "pub")
                })
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let mut code = format!(
        "/// The compiled-in key files, as `(file name, contents)`.\n\
         const COMPILED_IN: [(&str, &str); {}] = [\n",
        names.len()
    );
    for name in &names {
        let path = dir.join(name);
        println!("cargo::rerun-if-changed={}", path.display());
        let _ = writeln!(
            code,
            "    ({name:?}, include_str!({:?})),",
            path.to_string_lossy()
        );
    }
    code.push_str("];\n");
    let out = Path::new(&std::env::var("OUT_DIR").unwrap_or_default()).join("compiled_keys.rs");
    if let Err(error) = std::fs::write(&out, code) {
        panic!("cannot write {}: {error}", out.display());
    }
}
