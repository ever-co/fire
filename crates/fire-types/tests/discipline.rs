// SPDX-License-Identifier: Apache-2.0
//! The rules the first path's types must keep, checked against the sources themselves
//! (spec F04, A-F04-13 and D-F04-16; spec F10 and F11, the same rule).
//!
//! Facts live in code; knowledge lives in the knowledge base. The modules that say what a
//! recipe, an action, a service and a request are must not come to know one engine, one model
//! or one option of any program — whoever writes it, and however reasonable it looks on the
//! day. And an `Action` is made in one place.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The modules the types of M3 live in, relative to `src/`.
const MODULES: [&str; 6] = [
    "recipe.rs",
    "action.rs",
    "service.rs",
    "measure.rs",
    "endpoint.rs",
    "kb/schema_recipes.rs",
];

fn manifest_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// The modules' sources, with their names.
fn sources() -> Vec<(&'static str, String)> {
    MODULES
        .into_iter()
        .map(|name| {
            let path = manifest_dir().join("src").join(name);
            let text = std::fs::read_to_string(&path)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            (name, text)
        })
        .collect()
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

fn index(name: &str) -> Value {
    let path = manifest_dir().join("tests/kb/edge-66/index").join(name);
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
fn no_engine_model_service_or_option_is_named_anywhere_in_the_sources() {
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
fn the_shipped_code_touches_no_file_no_socket_no_process_and_no_clock() {
    // The crate holds no behaviour (spec F01, D-F01-1). A new timestamp is stamped by
    // `Timestamp::now`, in the one module that reads the clock; none of these modules does.
    for (name, text) in sources() {
        let code = code_only(production(&text));
        for reach in [
            "std::fs",
            "std::net",
            "std::env",
            "std::process",
            "SystemTime",
            "Instant",
            "Timestamp::now",
        ] {
            assert!(
                !code.contains(reach),
                "{name} uses `{reach}`; the shared types read nothing and start nothing"
            );
        }
    }
}

/// Every `.rs` file under a crate's `src/` and `tests/`, with its path relative to `crates/`.
fn workspace_sources() -> Vec<(String, String)> {
    let crates = manifest_dir().join("..");
    let mut files = Vec::new();
    let mut queue: Vec<PathBuf> = std::fs::read_dir(&crates)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .flat_map(|krate| [krate.join("src"), krate.join("tests")])
        .filter(|path| path.is_dir())
        .collect();
    while let Some(folder) = queue.pop() {
        for entry in std::fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                queue.push(path);
            } else if path.extension().is_some_and(|kind| kind == "rs") {
                files.push((
                    relative(&crates, &path),
                    std::fs::read_to_string(&path).unwrap(),
                ));
            }
        }
    }
    assert!(files.len() >= 50, "the workspace has many sources");
    files
}

/// `path` relative to `crates/`, with forward slashes, whatever spelling of `..` got us there.
fn relative(crates: &Path, path: &Path) -> String {
    let crates = crates.canonicalize().unwrap();
    let path = path.canonicalize().unwrap();
    path.strip_prefix(&crates)
        .unwrap()
        .to_string_lossy()
        .replace('\\', "/")
}

#[test]
fn an_action_is_made_in_one_place() {
    // The constructor's name, put together here so that this file does not hold it whole.
    let constructor = ["resolved_by", "_fire_recipe"].concat();
    let allowed = [
        // Where it is defined, and where its own tests call it.
        "fire-types/src/action.rs",
        // Its one caller (spec F04, D-F04-16). Nothing else: not the executor, not the run
        // machine, not a test of another crate.
        "fire-recipe/src/resolve.rs",
    ];
    let mut defined = false;
    for (name, text) in workspace_sources() {
        if text.contains(&constructor) {
            assert!(
                allowed.contains(&name.as_str()),
                "{name} names `Action::{constructor}`. An action is made by \
                 `fire_recipe::resolve` and by nothing else; build the action through it."
            );
            defined |= name == allowed[0];
        }
    }
    assert!(defined, "the constructor is where this test says it is");

    // And the type cannot be made any other way: it has no `Deserialize`, no `Default`, no
    // `From`, and no field another crate can name.
    let action = std::fs::read_to_string(manifest_dir().join("src/action.rs")).unwrap();
    let code = code_only(production(&action));
    let declaration = code
        .split("pub struct Action {")
        .nth(1)
        .and_then(|rest| rest.split('}').next())
        .expect("`Action` is declared in action.rs");
    assert!(
        !declaration.contains("pub "),
        "a field of `Action` is public: `{}`",
        declaration.trim()
    );
    let before: String = code
        .split("pub struct Action {")
        .next()
        .unwrap()
        .lines()
        .rev()
        .take_while(|line| line.trim_start().starts_with('#') || line.trim().is_empty())
        .collect();
    assert!(
        before.contains("derive"),
        "the derives of `Action` were not found"
    );
    for forbidden in ["Deserialize", "Default"] {
        assert!(
            !before.contains(forbidden),
            "`Action` derives `{forbidden}`: an action is never read back or made from nothing"
        );
    }
    for forbidden in ["for Action {", "for Action<"] {
        for line in code.lines().filter(|line| line.contains(forbidden)) {
            assert!(
                !line.contains("From<")
                    && !line.contains("Deserialize")
                    && !line.contains("Default"),
                "`{}` makes an `Action` from something else",
                line.trim()
            );
        }
    }
}
