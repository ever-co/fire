// SPDX-License-Identifier: Apache-2.0
//! The rules this crate must keep, checked against its own sources (spec F11, A-F11-14 and
//! A-F11-15; D-F11-14, D-F11-15, D-F11-17, D-F11-25).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::PathBuf;

fn folder() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Every source file of the crate, by its name.
fn sources() -> BTreeMap<String, String> {
    let mut files = BTreeMap::new();
    for entry in std::fs::read_dir(folder().join("src")).unwrap() {
        let path = entry.unwrap().path();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        files.insert(name, std::fs::read_to_string(&path).unwrap());
    }
    assert!(
        files.len() >= 12,
        "the crate has at least twelve source files"
    );
    files
}

/// The part of a file that is shipped, without its comments.
fn code(text: &str) -> String {
    let shipped = text
        .split_once("#[cfg(test)]")
        .map_or(text, |(code, _)| code);
    shipped
        .lines()
        .map(|line| line.split_once("//").map_or(line, |(code, _)| code))
        .collect::<Vec<_>>()
        .join("\n")
}

#[test]
fn sources_open_a_connection_through_the_loopback_client_only() {
    let mut asks_the_loopback = false;
    for (name, text) in sources() {
        let code = code(&text);
        for other in [
            "std::net",
            "TcpStream",
            "TcpListener",
            "UdpSocket",
            "ureq",
            "HttpClient",
        ] {
            assert!(
                !code.contains(other),
                "src/{name} names `{other}`: the router reaches an engine through \
                 `fire_net::loopback` and has no other way to open a connection (D-F11-17)"
            );
        }
        // A proxy setting in the environment must not send a prompt off the machine: nothing
        // here reads the environment at all.
        assert!(
            !code.contains("std::env"),
            "src/{name} reads the environment"
        );
        asks_the_loopback |= code.contains("loopback::begin(");
    }
    assert!(asks_the_loopback);

    // The client itself reads no environment and names no host: the address is the loopback
    // address by its type.
    let client = std::fs::read_to_string(folder().join("../fire-net/src/loopback.rs")).unwrap();
    let client = code(&client);
    assert!(!client.contains("env::") && !client.contains("proxy"));
    assert!(client.contains("Ipv4Addr::LOCALHOST"));

    // And the crate takes `fire-net` without its HTTPS client.
    let manifest = std::fs::read_to_string(folder().join("Cargo.toml")).unwrap();
    assert!(manifest.contains(r#"fire-net = { path = "../fire-net", default-features = false }"#));
    for other in ["fire-engines", "fire-probe", "fire-kb", "ureq", "tokio"] {
        assert!(
            !manifest.lines().any(|line| line.starts_with(other)),
            "the crate depends on `{other}`"
        );
    }
}

#[test]
fn sources_name_no_process_and_one_file() {
    for (name, text) in sources() {
        let code = code(&text);
        for other in ["std::process", "Command::", "thread::spawn", "std::thread"] {
            assert!(
                !code.contains(other),
                "src/{name} names `{other}` (D-F11-25)"
            );
        }
        // Two kinds of file are written, each by one module: `keys.json` through F01's
        // owner-only writer, and a job's folder under `jobs/` (spec F11, D-F11-60).
        let writes = [
            "write_atomic",
            "write_json",
            "File::create",
            "fs::write",
            "OpenOptions",
        ]
        .iter()
        .any(|write| code.contains(write));
        assert_eq!(
            writes,
            ["keys.rs", "jobs.rs"].contains(&name.as_str()),
            "src/{name}"
        );
        assert_eq!(code.contains("StateLock"), name == "keys.rs", "src/{name}");
    }
    assert!(sources()["keys.rs"].contains(r#"const FILE: &str = "keys.json";"#));
    let jobs = sources()["jobs.rs"].clone();
    assert!(jobs.contains(r#"const RECORD: &str = "job.json";"#));
    assert!(jobs.contains("fire_state::layout::files::JOBS"));
}

/// The names a real release gives its engines, families and models, read out of the compiled
/// indices rather than written here.
fn names_of_a_real_release() -> Vec<String> {
    let index = folder().join("../fire-types/tests/kb/edge-43/index/models.json");
    let models: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(index).unwrap()).unwrap();
    let mut ids: Vec<&str> = Vec::new();
    for family in models["families"].as_array().unwrap() {
        ids.push(family["id"].as_str().unwrap());
    }
    for model in models["models"].as_array().unwrap() {
        ids.push(model["id"].as_str().unwrap());
        for file in model["artifacts"].as_array().unwrap() {
            for engine in file["engines"].as_array().unwrap() {
                ids.push(engine.as_str().unwrap());
            }
        }
    }
    let mut names: Vec<String> = ids
        .iter()
        .filter_map(|id| id.split_once('.'))
        .map(|(_, slug)| slug.to_lowercase())
        .filter(|slug| slug.len() >= 4)
        .collect();
    names.sort();
    names.dedup();
    assert!(names.len() >= 10, "found only {names:?}");
    names
}

/// The members of the public shapes a structure read from a body may have: the `shape`
/// module's (spec F11, D-F11-60), and the engine's own counts.
const READ_MEMBERS: [&str; 6] = [
    "model",
    "stream",
    "response_format",
    "usage",
    "prompt_tokens",
    "completion_tokens",
];

#[test]
fn sources_hold_no_engine_name_route_or_field() {
    let names = names_of_a_real_release();
    // The paths the crate may name are the table's (spec F11 §11.1), and only `shape` names
    // them (D-F11-60).
    let own: Vec<&str> = fire_types::endpoint::Route::ALL
        .iter()
        .flat_map(|route| route.paths().iter().map(|row| row.path))
        .collect();
    for (name, text) in sources() {
        let lowered = text.to_lowercase();
        for forbidden in &names {
            assert!(
                !lowered.contains(forbidden),
                "src/{name} names `{forbidden}`, which is knowledge-base data"
            );
        }
        let code = code(&text);
        let mut rest = code.as_str();
        while let Some(at) = rest.find("\"/") {
            let literal = &rest[at + 1..];
            let literal = &literal[..literal.find('"').unwrap_or(literal.len())];
            assert!(
                own.contains(&literal),
                "src/{name} holds the path `{literal}`: an engine's route is its adapter's"
            );
            assert_eq!(
                name, "shape.rs",
                "src/{name} holds the path `{literal}`: the public paths are `shape`'s"
            );
            rest = &rest[at + 2..];
        }
        // An engine's answer is read for one member, `usage`, and its two counts; a request
        // for `model`, `stream` and `response_format`. No other field of either is named: the
        // structures that are read from a body have these members and no others.
        let mut rest = code.as_str();
        while let Some(at) = rest.find("#[derive(Deserialize)]") {
            let after = &rest[at..];
            let body = &after[after.find('{').unwrap() + 1..after.find('}').unwrap()];
            for member in body.lines().filter_map(|line| line.trim().split_once(':')) {
                let member = member.0.trim();
                assert!(
                    READ_MEMBERS.contains(&member),
                    "src/{name} reads the field `{member}` of a body"
                );
            }
            rest = &after[1..];
        }
    }
}

#[test]
fn no_serialiser_is_applied_to_a_body() {
    // Fire's own documents are written by a serialiser: an answer of the table, the list of
    // models, `keys.json`. A request that is forwarded and an answer that is relayed never
    // are: the modules that carry them name no way to write JSON at all.
    for (name, text) in sources() {
        let code = code(&text);
        let writes = ["to_vec", "to_string(&", "to_writer", "json!"]
            .iter()
            .any(|write| code.contains(&format!("serde_json::{write}")) || code.contains("json!("));
        let may = ["answers.rs", "models.rs", "keys.rs", "jobs.rs"].contains(&name.as_str());
        assert!(
            may || !writes,
            "src/{name} writes JSON: a body is forwarded as it came, never printed again"
        );
        // And a body is never parsed into a value that could be printed again: the copy two
        // fields are read from is read into two fields.
        if [
            "forward.rs",
            "router.rs",
            "admit.rs",
            "adapter.rs",
            "form.rs",
            "routes.rs",
        ]
        .contains(&name.as_str())
        {
            assert!(
                !code.contains("serde_json::Value"),
                "src/{name} holds a parsed body"
            );
        }
    }
}

/// Spec F11, A-F11-31: the public members the crate names are `shape`'s, and `shape` names no
/// path that is not the table's.
#[test]
fn the_public_shapes_are_named_in_one_module() {
    let shape = code(&sources()["shape.rs"]);
    for route in fire_types::endpoint::Route::ALL {
        for row in route.paths() {
            if row.path.contains("{job_id}") {
                continue;
            }
            let named = shape.contains(&format!("\"{}\"", row.path));
            // The three paths of M3 are named for the server's log; the others are the table's.
            if matches!(route.as_str(), "chat" | "completions" | "models") {
                assert!(named, "{} is not named in shape.rs", row.path);
            }
        }
    }
    for member in &READ_MEMBERS[..3] {
        assert!(
            shape.contains(&format!("\"{member}\"")),
            "{member} is not named in shape.rs"
        );
    }
}

/// The media helpers' decoders, each with its licence as its package states it (spec F11,
/// D-F11-46, A-F11-31): pure Rust, permissive, and the only ones the crate may depend on.
const DECODERS: [(&str, &str); 6] = [
    ("claxon", "Apache-2.0"),
    ("hound", "Apache-2.0"),
    ("image", "MIT OR Apache-2.0"),
    ("lewton", "MIT OR Apache-2.0"),
    ("nanomp3", "MIT OR Apache-2.0"),
    ("ogg", "BSD-3-Clause"),
];

/// Spec F11, A-F11-31: no decoder is named outside the helper module, and the manifest names
/// no decoder but those of the table — whose licences `deny.toml` holds in the pipeline.
#[test]
fn a_decoder_is_named_by_the_helper_module_alone() {
    for (name, text) in sources() {
        if name == "media.rs" {
            continue;
        }
        let code = code(&text);
        for (decoder, _) in DECODERS {
            assert!(
                !code.contains(&format!("{decoder}::")),
                "src/{name} names the decoder `{decoder}`: only media.rs may"
            );
        }
    }
    let media = code(&sources()["media.rs"]);
    for (decoder, _) in DECODERS {
        assert!(
            media.contains(&format!("{decoder}::")),
            "{decoder} is not used"
        );
    }
    // The manifest's dependencies are the crate's own few and the table's decoders.
    let manifest = std::fs::read_to_string(folder().join("Cargo.toml")).unwrap();
    let dependencies = manifest
        .split("[dependencies]")
        .nth(1)
        .and_then(|rest| rest.split("\n[").next())
        .unwrap();
    let named: Vec<&str> = dependencies
        .lines()
        .filter(|line| !line.starts_with('#') && line.contains('='))
        .map(|line| line.split('=').next().unwrap().trim())
        .collect();
    for name in &named {
        let own = [
            "fire-types",
            "fire-state",
            "fire-net",
            "getrandom",
            "serde",
            "serde_json",
            "sha2",
            "thiserror",
        ];
        assert!(
            own.contains(name) || DECODERS.iter().any(|(decoder, _)| decoder == name),
            "the crate depends on `{name}`, which is neither its own nor a decoder of the table"
        );
    }
    for (decoder, licence) in DECODERS {
        assert!(named.contains(&decoder), "{decoder} is not in the manifest");
        assert!(
            ["Apache-2.0", "BSD-3-Clause", "MIT OR Apache-2.0"].contains(&licence),
            "{decoder}: {licence}"
        );
    }
}
