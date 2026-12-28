// SPDX-License-Identifier: Apache-2.0
//! The rules this crate must keep, checked against its own sources and its manifest
//! (spec F04, A-F04-12 and A-F04-13).
//!
//! Facts live in code; knowledge lives in the knowledge base. This crate knows what a
//! download, an unpacked folder and a started process are. It must not come to know one
//! engine, one model, one option of any program, or one number that says when something is
//! too much — whoever writes it, and however reasonable it looks on the day. And its model
//! half starts no process, opens no socket and holds no function from text to an action.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Every `.rs` file under `folder`, with its path relative to the crate, forward slashes.
fn sources_under(folder: &str) -> Vec<(String, String)> {
    let root = manifest_dir();
    let mut files = Vec::new();
    let mut queue = vec![root.join(folder)];
    while let Some(dir) = queue.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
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
    files.sort();
    assert!(!files.is_empty(), "{folder} holds sources");
    files
}

/// The part of a file that ships: everything before its test module.
fn production(text: &str) -> &str {
    text.split_once("#[cfg(test)]")
        .map_or(text, |(code, _)| code)
}

/// Code with its comments and its string literals blanked, so that a word in a sentence is not
/// taken for a word in the code.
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
            // A quote between two apostrophes is one character, and opens no string.
            in_string = !(out.ends_with('\'') && chars.peek() == Some(&'\''));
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

/// Whether the modules of the executor are what `name` is: they are held to their own rule,
/// since calling the launcher and the store is their job.
fn of_the_executor(name: &str) -> bool {
    name.starts_with("src/exec/")
}

#[test]
fn sources_name_no_process_socket_or_shell() {
    for (name, text) in sources_under("src") {
        if of_the_executor(&name) {
            continue;
        }
        let code = code_only(production(&text));
        for reach in [
            "std::process",
            "Command",
            "std::net",
            "TcpStream",
            "TcpListener",
            "UdpSocket",
            "std::fs",
            "std::env",
            "File::",
            "SystemTime",
            "Instant",
            "fire_net",
            "fire_state",
            "fire_store",
            "fire_engines",
        ] {
            assert!(
                !code.contains(reach),
                "{name} uses `{reach}`: the model half is data in and data out"
            );
        }
        // No shell, by any of its names, and no command line put together from strings.
        let lowered = text.to_lowercase();
        for shell in ["cmd.exe", "powershell", "/bin/sh", "bash -c", "sh -c"] {
            assert!(!lowered.contains(shell), "{name} names `{shell}`");
        }
    }
}

/// The executor writes files, reads a clock, calls the store, hands a program to the launcher
/// and an instance to the supervisor: that is its job. What it may not do is create a process
/// or open a connection of its own. A download goes through the store, which is handed its
/// transport; a program is started by the launcher and an engine by the supervisor, and by
/// nothing else; and the one request this crate makes — to an instance the supervisor holds,
/// on the loopback address — goes through the loopback client, from one module.
#[test]
fn the_executor_starts_a_program_only_through_the_launcher() {
    let mut seen = 0_usize;
    let mut launches = Vec::new();
    let mut asks = Vec::new();
    for (name, text) in sources_under("src") {
        if !of_the_executor(&name) {
            continue;
        }
        seen += 1;
        let code = code_only(production(&text));
        for reach in [
            "std::process",
            "Command",
            "std::net",
            "TcpStream",
            "TcpListener",
            "UdpSocket",
            "std::env",
            "fire_net::download",
            "fire_net::HttpClient",
            "fire_server",
        ] {
            assert!(
                !code.contains(reach),
                "{name} uses `{reach}`: the executor creates no process and connects to \
                 nothing by itself"
            );
        }
        if code.contains("fire_engines") {
            launches.push(name.clone());
        }
        if code.contains("fire_net") {
            asks.push(name.clone());
        }
        let lowered = text.to_lowercase();
        for shell in ["cmd.exe", "powershell", "/bin/sh", "bash -c", "sh -c"] {
            assert!(!lowered.contains(shell), "{name} names `{shell}`");
        }
    }
    assert!(seen > 0, "the executor has sources");
    assert_eq!(
        launches,
        ["src/exec/mod.rs", "src/exec/run.rs", "src/exec/service.rs"],
        "the launcher is called from one module, the supervisor from another, and the \
         executor names the supervisor's bounds"
    );
    assert_eq!(
        asks,
        ["src/exec/service.rs"],
        "the loopback client is called from one module"
    );
}

#[test]
fn sources_hold_no_function_from_text_to_an_action() {
    // The constructor's name, put together here so that this file does not hold it whole.
    let constructor = ["resolved_by", "_fire_recipe"].concat();
    for (name, text) in sources_under("src")
        .into_iter()
        .chain(sources_under("tests"))
    {
        let code = code_only(production(&text));
        let calls = code.matches(&constructor).count();
        if name == "src/resolve.rs" {
            // Five callers, each from typed values: a step of a selected variant with its
            // resolved parameters; the built-in model fetch from a pin of the release; the
            // built-in that lays a build's folder out, from the files the catalog joined and
            // each held to its pin of the release (spec F04, D-F04-175); one step of a checked
            // recipe from values its parameters allow, which is how the helper makes the action
            // it is asked for again (spec F04, D-F04-94); and the built-in firewall rule from
            // the program a registered spec names, which the helper makes again the same way
            // (spec F10, D-F10-75).
            assert_eq!(calls, 5, "{name} makes an action in {calls} places");
        } else {
            assert_eq!(calls, 0, "{name} makes an action");
        }
        if !name.starts_with("src/") {
            continue;
        }
        // Text becomes a type through seven typed doors and nowhere else: the recipe in `read`,
        // a service definition and a pin's stated restriction in `class`, and — in the
        // executor — the list of files an unpack wrote beside what it unpacked, read back to
        // tell a folder that is in place from one nobody accounts for; the record a Python
        // environment Fire built keeps of what it was built from, read back for the same
        // (D-F04-163); an instance's answer to a check, of which one member is compared; and
        // the request an elevated effect was asked with, read back to ask the helper for its
        // inverse — a claim the helper checks again in full (spec F04, D-F04-75); and the
        // record a folder a `run` step kept holds of what made it, read back to tell a folder
        // that is in place from another (D-F04-176). None is an action, and no source reads
        // one back.
        let reads = ["from_value", "from_str(", "from_slice", "from_reader"]
            .iter()
            .any(|door| code.contains(door));
        if reads {
            assert!(
                [
                    "src/read.rs",
                    "src/class.rs",
                    "src/exec/unpack.rs",
                    "src/exec/pyenv.rs",
                    "src/exec/kept.rs",
                    "src/exec/service.rs",
                    "src/exec/elevated.rs"
                ]
                .contains(&name.as_str()),
                "{name} reads text into a type"
            );
        }
        assert!(
            !code.contains("Deserialize"),
            "{name} derives or implements `Deserialize`: nothing of this crate is read back"
        );
    }
}

fn index(name: &str) -> Value {
    let path = manifest_dir()
        .join("../fire-types/tests/kb/edge-66/index")
        .join(name);
    serde_json::from_str(&std::fs::read_to_string(&path).unwrap())
        .unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

/// Every literal argument that is an option, and every environment name, anywhere under
/// `value`: what a program is started with, as a release really writes it.
fn options_and_environment(value: &Value, out: &mut BTreeSet<String>) {
    match value {
        Value::Object(fields) => {
            for (key, inner) in fields {
                match (key.as_str(), inner) {
                    ("args", Value::Array(items)) => {
                        for item in items {
                            if let Some(text) = item.as_str()
                                && text.starts_with('-')
                            {
                                out.insert(text.to_owned());
                            }
                        }
                    }
                    ("env", Value::Object(names)) => out.extend(names.keys().cloned()),
                    _ => {}
                }
                options_and_environment(inner, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                options_and_environment(item, out);
            }
        }
        _ => {}
    }
}

/// The names a real release gives its engines, runtimes, families, models, quantisations and
/// services, and the options and environment names its programs are started with — read out of
/// the compiled indices rather than written here, because writing them here would be the very
/// thing this test forbids.
fn names_of_a_real_release() -> BTreeSet<String> {
    let models = index("models.json");
    let recipes = index("recipes.json");
    let services = index("services.json");

    let mut ids: Vec<String> = Vec::new();
    let mut names = BTreeSet::new();
    for family in models["families"].as_array().unwrap() {
        ids.push(family["id"].as_str().unwrap().to_owned());
    }
    for model in models["models"].as_array().unwrap() {
        ids.push(model["id"].as_str().unwrap().to_owned());
        for file in model["artifacts"].as_array().unwrap() {
            for engine in file["engines"].as_array().unwrap() {
                ids.push(engine.as_str().unwrap().to_owned());
            }
            if let Some(quant) = file["quant"].as_str() {
                names.insert(quant.to_owned());
            }
        }
    }
    for entry in recipes["items"].as_array().unwrap() {
        ids.push(entry["recipe"]["subject"].as_str().unwrap().to_owned());
    }
    for entry in services["items"].as_array().unwrap() {
        ids.push(entry["engine"].as_str().unwrap().to_owned());
        names.insert(entry["service"]["id"].as_str().unwrap().to_owned());
    }
    // An id is `<type>.<slug>`; the slug is the name.
    for id in ids {
        if let Some((_, slug)) = id.split_once('.') {
            names.insert(slug.to_owned());
        }
    }
    options_and_environment(&recipes, &mut names);
    options_and_environment(&services, &mut names);

    // A very short name would match by accident inside an ordinary word.
    names.retain(|name| name.len() >= 4);
    assert!(
        names.len() >= 30,
        "the release names engines, models, services and options; found only {names:?}"
    );
    assert!(
        names.iter().any(|name| name.starts_with("--")),
        "the release starts a program with options"
    );
    names
}

#[test]
fn sources_hold_no_engine_model_or_option() {
    let names = names_of_a_real_release();
    for (name, text) in sources_under("src")
        .into_iter()
        .chain(sources_under("tests"))
    {
        let lowered = text.to_lowercase();
        for forbidden in &names {
            assert!(
                !lowered.contains(&forbidden.to_lowercase()),
                "{name} names `{forbidden}`, which is knowledge-base data and may not be in \
                 this crate's sources, tests included"
            );
        }
    }

    for (name, text) in sources_under("src") {
        let code = code_only(production(&text));
        // No word that sounds like a decision the knowledge base owns.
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
            "_BUDGET",
            "HEADROOM",
        ] {
            assert!(
                !code.contains(word),
                "{name} holds `{word}`, which sounds like a decision the knowledge base owns"
            );
        }
        // No number that could read as a judgement about a machine. The bounds of the
        // mechanism are one value, `Limits`, in one module; everywhere else a number of two
        // digits or more has no business in the code. Two more files hold numbers, and none
        // of them is a decision: the sizes and offsets of an archive format's fixed records,
        // and the unit a decoder's memory bound is given in.
        if ["src/effects.rs", "src/exec/zip.rs", "src/exec/streams.rs"].contains(&name.as_str()) {
            continue;
        }
        let mut previous = ' ';
        let mut digits = 0_usize;
        let mut starts_a_number = false;
        for found in code.chars().chain(std::iter::once(' ')) {
            if found.is_ascii_digit() {
                if digits == 0 {
                    starts_a_number = !(previous.is_alphanumeric() || previous == '_');
                }
                digits += 1;
            } else {
                assert!(
                    !(starts_a_number && digits >= 2),
                    "{name} holds a number of {digits} digits outside `Limits`"
                );
                digits = 0;
            }
            previous = found;
        }
    }
}

/// The `[dependencies]` table of a manifest: every name with the rest of its line.
fn dependencies(manifest: &str) -> Vec<(String, String)> {
    let mut found = Vec::new();
    let mut inside = false;
    for line in manifest.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            inside = line == "[dependencies]";
            continue;
        }
        if inside
            && !line.starts_with('#')
            && let Some((name, rest)) = line.split_once('=')
        {
            found.push((name.trim().to_owned(), rest.trim().to_owned()));
        }
    }
    found
}

#[test]
fn without_exec_the_manifest_links_no_launcher() {
    let manifest = std::fs::read_to_string(manifest_dir().join("Cargo.toml")).unwrap();
    let dependencies = dependencies(&manifest);
    let optional = |rest: &str| rest.contains("optional = true");
    let always: Vec<&str> = dependencies
        .iter()
        .filter(|(_, rest)| !optional(rest))
        .map(|(name, _)| name.as_str())
        .collect();
    // Everything the model half links. Anything more is a decision, and is made here.
    assert_eq!(always, ["fire-kb", "fire-types", "serde", "serde_json"]);
    // Everything the executor adds, and each of it only through the feature: the state root,
    // the store, a digest, what reads the four archive formats, and the launcher a `run` step's
    // program is started by. No supervisor and no server is among them in this build; the day
    // one is, this test is taught its name. The program the tests start in place of an engine
    // is no dependency at all: it is named under the tests' own table and nowhere else.
    let with_exec: Vec<&str> = dependencies
        .iter()
        .filter(|(_, rest)| optional(rest))
        .map(|(name, _)| name.as_str())
        .collect();
    assert_eq!(
        with_exec,
        [
            "crc32fast",
            "fire-engines",
            "fire-net",
            "fire-state",
            "fire-store",
            "flate2",
            "lzma-rust2",
            "ruzstd",
            "sha2",
            "tar"
        ]
    );
    let feature: Vec<String> = manifest
        .split_once("\nexec = [")
        .and_then(|(_, rest)| rest.split_once(']'))
        .map(|(inside, _)| {
            inside
                .split(',')
                .map(|item| item.trim().trim_matches('"').to_owned())
                .filter(|item| !item.is_empty())
                .collect()
        })
        .expect("the manifest has an `exec` feature");
    let expected: Vec<String> = with_exec.iter().map(|name| format!("dep:{name}")).collect();
    assert_eq!(
        feature, expected,
        "`exec` turns on exactly what is optional"
    );
    // The knowledge-base client comes without its network feature: no TLS stack.
    let kb = &dependencies
        .iter()
        .find(|(name, _)| name == "fire-kb")
        .unwrap()
        .1;
    assert!(kb.contains("default-features = false"), "{kb}");
    assert!(!kb.contains("\"net\""), "{kb}");

    // The executor is a feature, and it is off by default.
    assert!(manifest.contains("default = []"));
    let lib = std::fs::read_to_string(manifest_dir().join("src/lib.rs")).unwrap();
    assert!(lib.contains("#[cfg(feature = \"exec\")]\npub mod exec;"));
    assert!(lib.contains("#![forbid(unsafe_code)]"));
    // And nothing of the model half reaches into it.
    for (name, text) in sources_under("src") {
        if !of_the_executor(&name) && name != "src/lib.rs" {
            assert!(
                !code_only(production(&text)).contains("exec::"),
                "{name} reaches into the executor"
            );
        }
    }
    assert!(Path::new(&manifest_dir().join("src/exec/mod.rs")).is_file());
}
