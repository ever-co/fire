// SPDX-License-Identifier: Apache-2.0
//! What this crate must not be able to do, checked against its manifest and its sources
//! (spec F12, D-F12-1, D-F12-3 and D-F12-20; acceptance A-F12-20).
//!
//! The server of this milestone is read-only and loopback-only by construction. "By
//! construction" is a claim about what the code *cannot* say, so this test reads the code: a
//! dependency that could fetch, a second socket bound somewhere, a source file that names the
//! write capability or a process — each fails here, in the pull request that adds it, with the
//! sentence that explains what it broke.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

fn crate_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The `[dependencies]` table of the manifest, line by line, without comments.
fn dependencies() -> Vec<String> {
    let manifest = std::fs::read_to_string(crate_dir().join("Cargo.toml")).unwrap();
    let mut inside = false;
    let mut lines = Vec::new();
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[dependencies]";
            continue;
        }
        if inside && !line.is_empty() && !line.starts_with('#') {
            lines.push(line.to_owned());
        }
    }
    assert!(
        !lines.is_empty(),
        "the manifest has no [dependencies] table"
    );
    lines
}

/// Every source file of the crate, with the text that ships: a file's unit tests, which are the
/// last thing in it, are left out, because a test may open a connection or write a scratch file
/// and what is checked here is what the server can do.
fn sources() -> Vec<(PathBuf, String)> {
    fn walk(dir: &Path, found: &mut Vec<(PathBuf, String)>) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(&path, found);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                // A checkout may have turned the line endings into the platform's own.
                let text = std::fs::read_to_string(&path)
                    .unwrap()
                    .replace("\r\n", "\n");
                let shipped = text.split("#[cfg(test)]\nmod tests").next().unwrap();
                found.push((path, shipped.to_owned()));
            }
        }
    }
    let mut found = Vec::new();
    walk(&crate_dir().join("src"), &mut found);
    assert!(found.len() >= 10, "the sources were not found");
    found
}

/// The files in which `needle` appears as a whole name: not as the beginning or the end of a
/// longer one, so that the error class `StateLocked` is not taken for the lock it is named after.
fn count(needle: &str) -> Vec<PathBuf> {
    let part_of_a_name = |c: char| c.is_alphanumeric() || c == '_';
    sources()
        .into_iter()
        .filter(|(_, text)| {
            text.match_indices(needle).any(|(start, found)| {
                let before = text[..start].chars().next_back();
                let after = text[start + found.len()..].chars().next();
                let joined_before =
                    needle.starts_with(part_of_a_name) && before.is_some_and(part_of_a_name);
                let joined_after =
                    needle.ends_with(part_of_a_name) && after.is_some_and(part_of_a_name);
                !(joined_before || joined_after)
            })
        })
        .map(|(path, _)| path)
        .collect()
}

#[test]
fn the_manifest_lists_exactly_the_crates_the_plan_names() {
    let names: BTreeSet<String> = dependencies()
        .iter()
        .map(|line| line.split('=').next().unwrap().trim().to_owned())
        .collect();
    let expected: BTreeSet<String> = [
        // The extra listener's certificate, written here from the machine key (spec F19,
        // D-F19-23): an encoding and a signature, no socket.
        "base64",
        "ed25519-dalek",
        "fire-agent",
        "fire-brain",
        "fire-kb",
        "fire-probe",
        // The model endpoint, mounted on this server's socket (D-F12-32). A library with no
        // listener and no process, which opens a connection to the loopback address only: its
        // own discipline test holds that. Nothing else of this list changed with the mounting.
        "fire-router",
        "fire-state",
        "fire-store",
        // The telemetry and sharing documents (spec F18, D-F18-16): read through `fire-state`;
        // it opens no listener and no connection, starts no process, and what leaves the
        // machine goes through a transport only the `Host` gives it.
        "fire-telemetry",
        "fire-types",
        "getrandom",
        "httparse",
        // The extra listener's TLS 1.3, as a server only (spec F19, D-F19-23): it answers on a
        // socket this crate bound and opens none.
        "rustls",
        "schemars",
        "serde",
        "serde_json",
        "sha2",
        "subtle",
        "thiserror",
    ]
    .into_iter()
    .map(str::to_owned)
    .collect();
    assert_eq!(
        names, expected,
        "a dependency of the server changed: it is a security boundary, so the change belongs \
         in spec F12's plan first"
    );
}

#[test]
fn nothing_the_server_links_can_fetch_or_run_a_runtime() {
    let lines = dependencies();
    // The knowledge-base client would bring the HTTPS client and the TLS stack with its default
    // features; the server reads a release from disk and must link neither.
    let kb = lines
        .iter()
        .find(|line| line.starts_with("fire-kb"))
        .expect("fire-kb is a dependency");
    assert!(
        kb.contains("default-features = false"),
        "fire-kb must be listed with its default features off: {kb}"
    );
    assert!(
        !kb.contains("\"net\""),
        "fire-kb's network feature is on: {kb}"
    );

    for banned in [
        "fire-net",
        "fire-auth",
        "fire-cli",
        "ureq",
        "reqwest",
        "hyper",
        "tokio",
        "async-std",
        "smol",
        // `rustls` is linked as a server for the extra listener (spec F19, D-F19-23); the HTTPS
        // clients above, which would bring it as a client, stay out.
        "openssl",
        "native-tls",
        "axum",
        "tiny_http",
    ] {
        assert!(
            !lines.iter().any(|line| line.starts_with(banned)),
            "`{banned}` is a dependency of the server"
        );
    }
}

#[test]
fn the_crate_forbids_unsafe_code() {
    let lib = std::fs::read_to_string(crate_dir().join("src").join("lib.rs")).unwrap();
    assert!(lib.contains("#![forbid(unsafe_code)]"));
}

#[test]
fn no_source_file_names_the_write_capability_a_file_writing_call_or_a_process() {
    for needle in [
        // F01's single-writer lock: every write under the state root takes a reference to it.
        "StateLock",
        "write_json",
        "ensure_dir",
        // Writing, creating, moving and removing files.
        "fs::write",
        "File::create",
        "OpenOptions",
        "create_dir",
        "remove_file",
        "remove_dir",
        "fs::rename",
        "fs::copy",
        "set_permissions",
        // Starting anything.
        "std::process",
        "Command::new",
        // Sockets other than the one listener.
        "UdpSocket",
        "Ipv6Addr",
        "UNSPECIFIED",
    ] {
        let found = count(needle);
        assert!(
            found.is_empty(),
            "`{needle}` appears in {found:?}; the server of this milestone reads and never \
             writes, starts nothing and has one socket (spec F12, D-F12-20)"
        );
    }
}

#[test]
fn one_socket_is_bound_and_its_address_is_the_loopback_constant() {
    let binds = count("TcpListener::bind");
    assert_eq!(
        binds.len(),
        2,
        "the loopback listener and the extra listener bind a socket: {binds:?}"
    );
    assert!(binds.iter().any(|path| path.ends_with("server.rs")));
    // The extra listener of an attached machine (spec F19, D-F19-22) binds the address the
    // attachment names, and only one the type's check allows: never an unspecified one.
    let extra = sources()
        .into_iter()
        .find(|(path, _)| path.ends_with("extra.rs"))
        .expect("the extra listener's source")
        .1;
    assert_eq!(extra.matches("TcpListener::bind").count(), 1);
    assert!(extra.contains("TcpListener::bind(SocketAddr::new(wanted.address, wanted.port))"));
    assert!(extra.contains("if check_listen_extra(&extra).is_err() {"));

    let server = sources()
        .into_iter()
        .find(|(path, _)| path.ends_with("server.rs"))
        .unwrap()
        .1;
    assert_eq!(server.matches("TcpListener::bind").count(), 1);
    assert!(
        server.contains("TcpListener::bind(SocketAddrV4::new(LOOPBACK, config.port))"),
        "the one bind call does not bind the loopback constant"
    );
    assert!(server.contains("const LOOPBACK: Ipv4Addr = Ipv4Addr::LOCALHOST;"));

    // The only connection the server ever opens is to its own port, to wake its own accepting
    // thread when it is told to stop.
    let connects = count("TcpStream::connect");
    assert_eq!(connects.len(), 1, "{connects:?}");
    assert!(connects[0].ends_with("server.rs"));
    assert_eq!(server.matches("TcpStream::connect").count(), 1);
    assert!(server.contains("TcpStream::connect(self.address())"));
}

#[test]
fn no_response_header_grants_cross_origin_access_anywhere_in_the_sources() {
    // The check is on the header as it would be written; the words appear in comments and in
    // tests as the thing that is absent, always in lower case with a trailing hyphen.
    for (path, text) in sources() {
        assert!(
            !text.contains("Access-Control-Allow"),
            "{} writes a cross-origin grant",
            path.display()
        );
    }
}

#[test]
fn the_environment_is_never_read() {
    // No variable can change where the server listens or what it accepts, because none is read.
    for needle in ["env::var", "std::env"] {
        let found = count(needle);
        assert!(found.is_empty(), "`{needle}` appears in {found:?}");
    }
    // One read of the build's environment, at compile time: where the build script put the
    // page's table of `include_bytes!` (spec F12, D-F12-77). It names a folder of this build and
    // is read by nothing when the server runs.
    let page = r#"include!(concat!(env!("OUT_DIR"), "/page.rs"));"#;
    for (path, text) in sources() {
        let reads = text.matches("env!(").count();
        if path.ends_with("page.rs") {
            assert_eq!(reads, 1, "{}", path.display());
            assert!(text.contains(page), "{}", path.display());
        } else {
            assert_eq!(reads, 0, "`env!(` appears in {}", path.display());
        }
    }
}
