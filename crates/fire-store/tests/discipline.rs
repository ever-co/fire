// SPDX-License-Identifier: Apache-2.0
//! The rules this crate must keep, checked against its own sources (spec F05, A-F05-8).
//!
//! Facts live in code; knowledge lives in the knowledge base. These are the tests that notice
//! when a size, a margin, an engine's name or a model's name finds its way into the catalog or
//! the disk plan — whoever writes it, and however reasonable it looks on the day.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::PathBuf;

/// Every `.rs` file under `src/`, with its path relative to it.
fn sources() -> Vec<(String, String)> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = Vec::new();
    let mut queue = vec![root.clone()];
    while let Some(folder) = queue.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                queue.push(path);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                let name = path
                    .strip_prefix(&root)
                    .unwrap()
                    .to_string_lossy()
                    .replace('\\', "/");
                files.push((name, std::fs::read_to_string(&path).unwrap()));
            }
        }
    }
    assert!(files.len() >= 3, "the crate has a root and two modules");
    files
}

/// The part of a file that ships: everything before its test module.
fn production(text: &str) -> &str {
    text.split_once("#[cfg(test)]")
        .map_or(text, |(code, _)| code)
}

/// Code with its comments and its string literals blanked, so that a number in a sentence is not
/// taken for a number in the arithmetic.
fn code_only(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(found) = chars.next() {
        if in_string {
            if found == '\\' {
                chars.next();
            } else if found == '"' {
                in_string = false;
            }
            out.push(' ');
        } else if found == '"' {
            in_string = true;
            out.push(' ');
        } else if found == '/' && chars.peek() == Some(&'/') {
            for rest in chars.by_ref() {
                if rest == '\n' {
                    out.push('\n');
                    break;
                }
            }
        } else {
            out.push(found);
        }
    }
    out
}

/// Every numeric literal of a piece of code: a run of digits, underscores and one decimal point
/// that does not continue an identifier.
fn numbers(code: &str) -> Vec<String> {
    let mut found = Vec::new();
    let chars: Vec<char> = code.chars().collect();
    let mut at = 0;
    while at < chars.len() {
        let here = chars[at];
        let continues_a_name =
            at > 0 && (chars[at - 1].is_ascii_alphanumeric() || chars[at - 1] == '_');
        if here.is_ascii_digit() && !continues_a_name {
            let start = at;
            while at < chars.len()
                && (chars[at].is_ascii_digit()
                    || chars[at] == '_'
                    || (chars[at] == '.' && chars.get(at + 1).is_some_and(char::is_ascii_digit)))
            {
                at += 1;
            }
            found.push(chars[start..at].iter().collect::<String>().replace('_', ""));
        } else {
            at += 1;
        }
    }
    found
}

/// The names of the `const` items a piece of code declares.
fn constants(code: &str) -> Vec<String> {
    code.lines()
        .filter_map(|line| {
            let line = line.trim_start();
            let rest = line
                .strip_prefix("pub const ")
                .or_else(|| line.strip_prefix("pub(crate) const "))
                .or_else(|| line.strip_prefix("const "))?;
            let name: String = rest
                .chars()
                .take_while(|found| found.is_ascii_alphanumeric() || *found == '_')
                .collect();
            // `const fn` declares a function, not a value.
            (name != "fn" && !name.is_empty()).then_some(name)
        })
        .collect()
}

/// The pure half of the crate: the catalog, the catalogue of the candidates a person took, the
/// disk plan, and the root that declares them (spec F05, D-F05-1, D-F05-14, D-F05-40). Every
/// other source is the store's half, behind its feature, and is held to rules of its own below.
const PURE: [&str; 4] = ["lib.rs", "catalog.rs", "candidates.rs", "disk.rs"];

fn is_pure(name: &str) -> bool {
    PURE.contains(&name)
}

#[test]
fn the_shipped_code_declares_no_constant_and_holds_no_number() {
    // The catalog joins and the disk plan compares. Neither needs a number of its own: every
    // size is the pin's, every free-space figure is the probe's, and the one limit is the
    // thresholds policy's. A constant or a literal appearing here is a decision arriving in the
    // wrong repository.
    for (name, text) in sources() {
        if !is_pure(&name) {
            continue;
        }
        let code = code_only(production(&text));
        assert_eq!(
            constants(&code),
            Vec::<String>::new(),
            "{name} declares a constant; a number the planner needs belongs in the knowledge base"
        );
        assert_eq!(
            numbers(&code),
            Vec::<String>::new(),
            "{name} holds a numeric literal; the catalog and the disk plan compute with the \
             knowledge base's and the probe's numbers only"
        );
    }
}

#[test]
fn no_word_that_sounds_like_a_decision() {
    for (name, text) in sources() {
        let code = code_only(production(&text));
        for word in [
            "MINIMUM_",
            "MIN_",
            "MAX_",
            "_THRESHOLD",
            "TIER_",
            "ENOUGH",
            "_MARGIN",
            "_FLOOR",
            "_WEIGHT",
            "_LIMIT",
            "_BUDGET",
            "DEFAULT_",
            "HEADROOM",
        ] {
            assert!(
                !code.contains(word),
                "{name} holds `{word}`, which sounds like a decision the knowledge base owns"
            );
        }
    }
}

#[test]
fn the_shipped_code_touches_no_file_no_socket_and_no_clock() {
    for (name, text) in sources() {
        if !is_pure(&name) {
            continue;
        }
        let code = code_only(production(&text));
        for reach in [
            "std::fs",
            "use std::fs",
            "fs::",
            "std::net",
            "std::env",
            "std::process",
            "SystemTime",
            "Instant",
            "fire_state",
            "fire_net",
            "fire_kb",
        ] {
            assert!(
                !code.contains(reach),
                "{name} uses `{reach}`; the catalog and the disk plan are arithmetic over data \
                 (spec F05, D-F05-1)"
            );
        }
    }
}

/// The text of every string literal of a piece of code.
fn literals(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    let mut literal = String::new();
    let mut chars = text.chars().peekable();
    let mut in_string = false;
    while let Some(here) = chars.next() {
        if in_string {
            if here == '\\' {
                literal.extend(chars.next());
            } else if here == '"' {
                in_string = false;
                found.push(std::mem::take(&mut literal));
            } else {
                literal.push(here);
            }
        } else if here == '\'' && {
            // A double quote written as a character opens no string.
            let mut ahead = chars.clone();
            ahead.next() == Some('"') && ahead.next() == Some('\'')
        } {
            chars.next();
            chars.next();
        } else if here == '"' {
            in_string = true;
        } else if here == '/' && chars.peek() == Some(&'/') {
            for rest in chars.by_ref() {
                if rest == '\n' {
                    break;
                }
            }
        }
    }
    found
}

/// Whether a string literal names a host: a dotted name whose last label is letters.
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
                && !["rs", "json", "toml", "md", "part"].contains(labels.last().unwrap_or(&""))
        })
}

#[test]
fn the_store_half_opens_no_socket_starts_no_process_and_reads_no_environment() {
    // The store writes files under the state root and asks `fire-net` for bytes. It opens no
    // connection of its own, starts nothing, and takes no setting from a shell: a proxy read
    // from the environment would put a third machine between Fire and a host the release
    // names.
    let mut seen = 0;
    for (name, text) in sources() {
        if is_pure(&name) {
            continue;
        }
        seen += 1;
        let code = code_only(production(&text));
        for reach in [
            "std::net",
            "TcpStream",
            "TcpListener",
            "std::process",
            "Command",
            "std::env",
            "env::var",
            "ureq",
        ] {
            assert!(!code.contains(reach), "{name} uses `{reach}`");
        }
        for literal in literals(production(&text)) {
            let upper = literal.to_uppercase();
            assert!(
                !upper.contains("PROXY"),
                "{name} names a proxy in `{literal}`"
            );
            // The hosts are the release's policy: none is written in the code.
            assert!(
                !names_a_host(&literal),
                "{name} names a host in `{literal}`"
            );
        }
    }
    assert_eq!(
        seen, 8,
        "the store, its fetch, folders, adoption, found files, source, live media and limits"
    );
    assert!(names_a_host("https://example.org/files/x.bin"));
    assert!(!names_a_host("store/blobs"));
    assert!(!names_a_host("{folder}/{sha256}{suffix}"));
}

#[test]
fn the_store_half_holds_its_numbers_in_one_place() {
    // The bounds of the mechanism are one value, `Limits`. Anywhere else a number of two
    // digits or more is a status a host may answer with, which is the protocol's and not a
    // decision of ours.
    let statuses = ["401", "403", "404", "416"];
    for (name, text) in sources() {
        if is_pure(&name) || name == "limits.rs" {
            continue;
        }
        for number in numbers(&code_only(production(&text))) {
            assert!(
                number.len() < 2 || statuses.contains(&number.as_str()),
                "{name} holds the number {number} outside `Limits`"
            );
        }
    }
}

#[test]
fn without_its_feature_the_crate_links_neither_the_state_root_nor_the_network() {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let manifest = std::fs::read_to_string(root.join("Cargo.toml")).unwrap();
    let mut inside = false;
    let mut always = Vec::new();
    let mut optional = Vec::new();
    for line in manifest.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == "[dependencies]";
            continue;
        }
        if inside
            && !line.starts_with('#')
            && let Some((name, rest)) = line.split_once('=')
        {
            if rest.contains("optional = true") {
                optional.push(name.trim().to_owned());
            } else {
                always.push(name.trim().to_owned());
            }
        }
    }
    // What a planner links: the shared types, and nothing that reads a file or a socket.
    assert_eq!(always, ["fire-types", "serde_json"]);
    assert_eq!(
        optional,
        ["fire-kb", "fire-net", "fire-state", "serde", "sha2"]
    );
    assert!(manifest.contains("default = []"));
    // The knowledge-base client comes without its network feature even then.
    let kb = manifest
        .lines()
        .find(|line| line.starts_with("fire-kb ="))
        .unwrap();
    assert!(kb.contains("default-features = false"), "{kb}");

    // And every module of the store's half is declared behind the feature.
    let lib = std::fs::read_to_string(root.join("src/lib.rs")).unwrap();
    for module in ["fetch", "limits", "source", "store"] {
        assert!(
            lib.contains(&format!("#[cfg(feature = \"store\")]\nmod {module};")),
            "`{module}` is built without the feature"
        );
    }
    for (name, text) in sources() {
        if is_pure(&name) && name != "lib.rs" {
            let code = code_only(production(&text));
            for reach in [
                "crate::store",
                "crate::fetch",
                "crate::source",
                "crate::limits",
            ] {
                assert!(
                    !code.contains(reach),
                    "{name} reaches into the store's half"
                );
            }
        }
    }
}

/// The names a real release gives its engines, families, models and quantisations, read out of
/// the compiled indices rather than written here — writing them here would be the very thing
/// this test forbids.
fn names_of_a_real_release() -> BTreeSet<String> {
    let folder =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fire-types/tests/kb/edge-43/index");
    let models: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(folder.join("models.json")).unwrap())
            .unwrap();

    let mut ids: Vec<&str> = Vec::new();
    let mut names = BTreeSet::new();
    for family in models["families"].as_array().unwrap() {
        ids.push(family["id"].as_str().unwrap());
    }
    for model in models["models"].as_array().unwrap() {
        ids.push(model["id"].as_str().unwrap());
        for file in model["artifacts"].as_array().unwrap() {
            for engine in file["engines"].as_array().unwrap() {
                ids.push(engine.as_str().unwrap());
            }
            if let Some(quant) = file["quant"].as_str() {
                names.insert(quant.to_owned());
            }
        }
    }
    // An id is `<type>.<slug>`; the slug is the name.
    for id in ids {
        if let Some((_, slug)) = id.split_once('.') {
            names.insert(slug.to_owned());
        }
    }
    // A very short slug would match by accident inside an ordinary word.
    names.retain(|name| name.len() >= 4);
    assert!(
        names.len() >= 20,
        "the release names engines, families, models and quantisations; found only {names:?}"
    );
    names
}

#[test]
fn no_engine_model_or_quantisation_is_named_anywhere_in_the_sources() {
    let names = names_of_a_real_release();
    for (name, text) in sources() {
        let lowered = text.to_lowercase();
        for forbidden in &names {
            assert!(
                !lowered.contains(&forbidden.to_lowercase()),
                "{name} names `{forbidden}`, which is knowledge-base data and may not be in \
                 this crate's sources, tests included"
            );
        }
    }
}
