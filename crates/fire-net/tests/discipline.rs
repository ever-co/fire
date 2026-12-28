// SPDX-License-Identifier: Apache-2.0
//! The rules this crate must keep, checked against its own sources (spec F05, A-F05-20).
//!
//! This crate fetches bytes from an address it is given. It takes no decision about which
//! address: the hosts are the release's signed policy, the caller's to ask. So its shipped
//! code names no host, no engine and no model, and reads nothing from the environment — a
//! variable in a shell must not be able to put a third machine between Fire and a host the
//! release names.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use serde_json::Value;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Every `.rs` file under `src/`, with its name.
fn sources() -> Vec<(String, String)> {
    let dir = manifest_dir().join("src");
    let mut files: Vec<(String, String)> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|kind| kind == "rs"))
        .map(|path| {
            (
                path.file_name().unwrap().to_string_lossy().into_owned(),
                std::fs::read_to_string(&path).unwrap(),
            )
        })
        .collect();
    files.sort();
    assert!(
        files.len() >= 4,
        "the crate has a root, a client, a download and its errors"
    );
    files
}

/// The part of a file that ships: everything before its test module.
fn production(text: &str) -> &str {
    text.split_once("#[cfg(test)]")
        .map_or(text, |(code, _)| code)
}

/// Code with its comments blanked and only the text of its string literals kept apart.
fn split(text: &str) -> (String, Vec<String>) {
    let mut code = String::with_capacity(text.len());
    let mut literals = Vec::new();
    let mut literal = String::new();
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(found) = chars.next() {
        if in_string {
            if found == '\\' {
                literal.extend(chars.next());
            } else if found == '"' {
                in_string = false;
                literals.push(std::mem::take(&mut literal));
            } else {
                literal.push(found);
            }
            code.push(' ');
        } else if found == '\'' && {
            // A double quote written as a character opens no string.
            let mut ahead = chars.clone();
            ahead.next() == Some('"') && ahead.next() == Some('\'')
        } {
            chars.next();
            chars.next();
            code.push_str("   ");
        } else if found == '"' {
            in_string = true;
            code.push(' ');
        } else if found == '/' && chars.peek() == Some(&'/') {
            for rest in chars.by_ref() {
                if rest == '\n' {
                    code.push('\n');
                    break;
                }
            }
        } else {
            code.push(found);
        }
    }
    (code, literals)
}

/// Whether a string literal names a host: a name with a dot and a top-level label of letters,
/// as an address or on its own. The loopback address is a number, and is not a host's name.
fn names_a_host(literal: &str) -> bool {
    literal
        .split(|found: char| !(found.is_ascii_alphanumeric() || found == '.' || found == '-'))
        .any(|word| {
            let labels: Vec<&str> = word.split('.').collect();
            labels.len() >= 2
                && labels.iter().all(|label| !label.is_empty())
                && labels.last().is_some_and(|last| {
                    last.len() >= 2 && last.chars().all(|found| found.is_ascii_lowercase())
                })
                && labels[0].chars().all(|found| found.is_ascii_alphanumeric() || found == '-')
                // A file's extension and a dotted word of Rust are not a host.
                && !["rs", "json", "toml", "md"].contains(labels.last().unwrap_or(&""))
        })
}

#[test]
fn the_shipped_code_names_no_host() {
    for (name, text) in sources() {
        // The loopback server is a test's, and the module says so.
        if name == "test_support.rs" {
            continue;
        }
        let (_, literals) = split(production(&text));
        for literal in literals {
            assert!(
                !names_a_host(&literal),
                "{name} names a host in `{literal}`; the hosts are the release's policy"
            );
        }
    }
    // The rule finds what it is for.
    assert!(names_a_host("https://example.org/x"));
    assert!(names_a_host("objects.example.org"));
    assert!(!names_a_host("http://127.0.0.1:8080/x"));
    assert!(!names_a_host("bytes={}-"));
}

#[test]
fn nothing_is_read_from_the_environment_and_a_download_takes_no_proxy() {
    for (name, text) in sources() {
        let (code, literals) = split(production(&text));
        for reach in ["std::env", "env::var", "try_from_env", "option_env!"] {
            assert!(!code.contains(reach), "{name} uses `{reach}`");
        }
        for literal in literals {
            let upper = literal.to_uppercase();
            assert!(
                !upper.contains("_PROXY") && !upper.contains("PROXY_"),
                "{name} names a proxy variable in `{literal}`"
            );
        }
    }
    // The download's client is told so in as many words: the library it is built on reads a
    // proxy from the environment unless it is told not to.
    let download = std::fs::read_to_string(manifest_dir().join("src/download.rs")).unwrap();
    let (code, _) = split(production(&download));
    assert!(code.contains(".proxy(None)"), "a download reads no proxy");
    // And so is the client the knowledge base is synced with. It once was not: a sync went
    // through whatever proxy the environment named while a download refused one.
    let client = std::fs::read_to_string(manifest_dir().join("src/client.rs")).unwrap();
    let (client, _) = split(production(&client));
    assert!(client.contains(".proxy(None)"), "a sync reads no proxy");
    assert!(
        code.contains(".max_redirects(0)"),
        "a download follows no redirect"
    );
    assert!(
        !code.contains("timeout_global") && !code.contains("timeout_recv_body"),
        "a download has no limit on the whole body"
    );
}

fn index(name: &str) -> Value {
    let path = manifest_dir()
        .join("../fire-types/tests/kb/edge-66/index")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap())
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// The names a real release gives its engines, runtimes, families, models and services, and
/// the hosts its pins and its policy name — read out of the compiled indices rather than
/// written here, because writing them here would be the very thing this test forbids.
fn names_of_a_real_release() -> BTreeSet<String> {
    let models = index("models.json");
    let recipes = index("recipes.json");
    let services = index("services.json");
    let policy = index("policy.json");
    let mut ids: Vec<String> = Vec::new();
    let mut names = BTreeSet::new();
    for family in models["families"].as_array().unwrap() {
        ids.push(family["id"].as_str().unwrap().to_owned());
    }
    for model in models["models"].as_array().unwrap() {
        ids.push(model["id"].as_str().unwrap().to_owned());
    }
    for entry in recipes["items"].as_array().unwrap() {
        ids.push(entry["recipe"]["subject"].as_str().unwrap().to_owned());
    }
    for entry in services["items"].as_array().unwrap() {
        ids.push(entry["engine"].as_str().unwrap().to_owned());
        names.insert(entry["service"]["id"].as_str().unwrap().to_owned());
    }
    for id in ids {
        if let Some((_, slug)) = id.split_once('.') {
            names.insert(slug.to_owned());
        }
    }
    for host in policy["hosts"]["hosts"].as_array().unwrap() {
        names.insert(host["host"].as_str().unwrap().to_owned());
    }
    names.retain(|name| name.len() >= 4);
    assert!(names.len() >= 10, "found only {names:?}");
    names
}

#[test]
fn no_engine_model_or_host_of_a_real_release_is_named_in_the_shipped_code() {
    let names = names_of_a_real_release();
    for (name, text) in sources() {
        let lowered = production(&text).to_lowercase();
        for forbidden in &names {
            assert!(
                !lowered.contains(&forbidden.to_lowercase()),
                "{name} names `{forbidden}`, which is knowledge-base data"
            );
        }
    }
}
