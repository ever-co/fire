// SPDX-License-Identifier: Apache-2.0
//! Every profile under `tests/profiles/` keeps the contract (spec F02, A-F02-1 and A-F02-3).
//!
//! "Validates against the schema" means exactly what this file checks and nothing more: the
//! document deserialises into the generated types, which enforces every closed enumeration and
//! every type; it re-serialises to the same JSON, which proves no field was dropped; and it
//! carries every field the generated schema lists as `required`, walked recursively. A full
//! JSON-Schema validator is not a dependency of this crate's product code (spec F02, A-F02-1);
//! `kb_profile_contract.rs` uses one, in tests only, against the knowledge base's own schema.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use fire_types::MachineProfile;
use serde_json::Value;

/// The blocks whose `null` fields must each have an entry in `unknown[]`.
///
/// A model file's absent header field is not a fact about the machine, so the files a store
/// holds are outside the walk; so are the lists that describe what was *not* kept.
const FACT_BLOCKS: &[&str] = &[
    "os",
    "cpu",
    "memory",
    "power",
    "network",
    "gpus",
    "storage",
    "accelerators",
    "engines",
    "model_stores",
];

fn profiles() -> Vec<(String, Value, MachineProfile)> {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/profiles");
    let mut found = Vec::new();
    for entry in std::fs::read_dir(&folder).expect("the profiles folder exists") {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|kind| kind != "json") {
            continue;
        }
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let text = std::fs::read_to_string(&path).unwrap();
        let json: Value = serde_json::from_str(&text)
            .unwrap_or_else(|error| panic!("{name} is not JSON: {error}"));
        let profile: MachineProfile = serde_json::from_value(json.clone())
            .unwrap_or_else(|error| panic!("{name} is not a machine profile: {error}"));
        found.push((name, json, profile));
    }
    assert!(
        found.len() >= 4,
        "the fixture set is the product's, not one test's"
    );
    found
}

/// Every machine profile Fire keeps: the probe's, the agent's, the evaluation's (the knowledge
/// base's, copied) and the view's recordings — every JSON file under those folders that says it
/// is one.
fn profiles_everywhere() -> Vec<(String, Value)> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut found = Vec::new();
    let mut queue: Vec<PathBuf> = ["crates", "apps/web/fixtures", "apps/web/src"]
        .iter()
        .map(|folder| root.join(folder))
        .collect();
    while let Some(folder) = queue.pop() {
        let Ok(entries) = std::fs::read_dir(&folder) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.is_dir() {
                // The evaluation's machines are the knowledge base's (`eval/`), copied here byte
                // for byte (spec F09 §7): they are walked too, so a machine the knowledge base
                // writes wrongly fails here when its copy arrives.
                if name != "target" && name != "node_modules" {
                    queue.push(path);
                }
            } else if path
                .extension()
                .is_some_and(|kind| kind.eq_ignore_ascii_case("json"))
            {
                let Ok(text) = std::fs::read_to_string(&path) else {
                    continue;
                };
                let Ok(json) = serde_json::from_str::<Value>(&text) else {
                    continue;
                };
                let mut documents = Vec::new();
                profiles_in(&json, &mut documents);
                for document in documents {
                    found.push((path.display().to_string(), document));
                }
            }
        }
    }
    found
}

/// The machine profiles inside a JSON document, at any depth: a recording holds them inside a
/// server's answer.
fn profiles_in(json: &Value, into: &mut Vec<Value>) {
    match json {
        Value::Object(object) => {
            if object.get("schema").and_then(Value::as_str) == Some(fire_probe::PROFILE_SCHEMA) {
                into.push(json.clone());
                return;
            }
            for value in object.values() {
                profiles_in(value, into);
            }
        }
        Value::Array(items) => {
            for item in items {
                profiles_in(item, into);
            }
        }
        _ => {}
    }
}

#[test]
fn no_profile_states_a_usable_vulkan_device_without_its_vulkan_version() {
    // spec F02, A-F02-64 (D-F02-78 (1), the knowledge base's R-K15-5): the probe writes both in
    // one step, so a profile that has one without the other was written by hand, wrongly.
    let everywhere = profiles_everywhere();
    assert!(
        everywhere.len() >= 10,
        "the walk found the repository's profiles"
    );
    let mut wrong = Vec::new();
    for (file, profile) in everywhere {
        for (index, gpu) in profile["gpus"].as_array().into_iter().flatten().enumerate() {
            if gpu["backends"]["vulkan"] == "ok" && !gpu["driver"]["vulkan_api"].is_string() {
                wrong.push(format!("{file}: gpus[{index}]"));
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

#[test]
fn every_profile_parses_and_keeps_every_field() {
    for (name, json, profile) in profiles() {
        let again = serde_json::to_value(&profile).unwrap();
        assert_eq!(
            again, json,
            "{name} loses or renames a field when it is read back"
        );
        assert_eq!(profile.schema, fire_probe::PROFILE_SCHEMA, "{name}");
        assert_eq!(profile.schema_version, fire_types::SCHEMA_VERSION, "{name}");
    }
}

#[test]
fn every_profile_carries_the_fields_the_schema_requires() {
    let schema = schema();
    for (name, json, _) in profiles() {
        let mut missing = Vec::new();
        check_required(&schema, &schema, &json, "", &mut missing);
        assert!(missing.is_empty(), "{name} is missing {missing:?}");
    }
}

#[test]
fn every_null_fact_is_listed_once_and_every_listed_fact_is_null() {
    for (name, json, profile) in profiles() {
        let listed: BTreeSet<&str> = profile
            .unknown
            .iter()
            .map(|fact| fact.fact.as_str())
            .collect();
        assert_eq!(
            listed.len(),
            profile.unknown.len(),
            "{name} lists a fact twice"
        );

        let mut nulls = Vec::new();
        for block in FACT_BLOCKS {
            collect_nulls(block, &json[block], &mut nulls);
        }
        for path in &nulls {
            assert!(
                listed.contains(path.as_str()),
                "{name}: {path} is null and not listed in unknown[]"
            );
        }
        let found: BTreeSet<&str> = nulls.iter().map(String::as_str).collect();
        for fact in &listed {
            // A list that is empty, or a whole block that is absent, is reported by its own
            // name; everything else must resolve to a field that is null.
            // A whole block, a list that holds nothing, a field that is `null`, and a closed
            // enumeration whose value is `unknown` are all honest ways of saying "this was not
            // read"; the entry in `unknown[]` is what says why (spec F02, D-F02-4).
            let whole_block = FACT_BLOCKS.contains(fact) || fact.contains("[]");
            assert!(
                whole_block
                    || found.contains(fact)
                    || !resolves(&json, fact)
                    || empty_list(&json, fact)
                    || says_unknown(&json, fact),
                "{name}: {fact} is listed as unknown and is not null"
            );
        }
    }
}

#[test]
fn every_provenance_entry_names_a_field_that_was_read() {
    for (name, json, _) in profiles() {
        for block in FACT_BLOCKS {
            match &json[block] {
                Value::Object(_) => check_sources(&name, block, &json[block]),
                Value::Array(entries) => {
                    for (index, entry) in entries.iter().enumerate() {
                        check_sources(&name, &format!("{block}[{index}]"), entry);
                    }
                }
                _ => {}
            }
        }
    }
}

#[test]
fn the_hash_of_every_profile_is_the_hash_of_its_own_hardware() {
    for (name, _, profile) in profiles() {
        assert_eq!(
            profile.profile_hash,
            fire_probe::ident::profile_hash(&profile),
            "{name} carries a hash that is not its own"
        );
    }
}

#[test]
fn no_profile_carries_a_name_that_identifies_a_person_or_a_machine() {
    let host = gethost();
    let user = std::env::var("USERNAME")
        .or_else(|_| std::env::var("USER"))
        .unwrap_or_default();
    let home = std::env::home_dir()
        .map(|home| home.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();

    for (name, json, _) in profiles() {
        let text = json.to_string().to_ascii_lowercase();
        for secret in [host.as_str(), user.as_str(), home.as_str()] {
            if secret.len() < 3 {
                continue;
            }
            assert!(
                !text.contains(&secret.to_ascii_lowercase()),
                "{name} carries something that identifies this machine or its user"
            );
        }
        // The type has no field for these at all; this is the second net.
        for field in [
            "hostname",
            "host_name",
            "username",
            "user_name",
            "serial",
            "mac_address",
        ] {
            assert!(!text.contains(field), "{name} carries a `{field}` field");
        }
    }
}

#[test]
fn the_written_profiles_say_that_they_are_written() {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/profiles");
    for (name, _, _) in profiles() {
        let note = folder.join(format!("{}.note.md", name.trim_end_matches(".json")));
        let text = std::fs::read_to_string(&note)
            .unwrap_or_else(|_| panic!("{name} has no note saying where it came from"));
        let recorded = text.contains("**Recorded**");
        let written = text.contains("**Written**");
        assert!(
            recorded ^ written,
            "{name}'s note must say it is recorded or written, and not both"
        );
    }
}

fn gethost() -> String {
    // The test needs the machine's own name to prove it is not in the document.
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_default()
}

fn schema() -> Value {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../schemas/machine-profile.schema.json");
    let text = std::fs::read_to_string(Path::new(&path)).expect("the schema is checked in");
    serde_json::from_str(&text).unwrap()
}

/// Walks the schema and the document together, collecting the required fields that are absent.
fn check_required(
    root: &Value,
    schema: &Value,
    value: &Value,
    path: &str,
    missing: &mut Vec<String>,
) {
    let schema = resolve(root, schema);
    if let Some(branches) = schema.get("anyOf").and_then(Value::as_array) {
        // `Option<T>` is "this, or null"; a null value satisfies it, a value follows the branch.
        if value.is_null() {
            return;
        }
        for branch in branches {
            if branch.get("type").and_then(Value::as_str) == Some("null") {
                continue;
            }
            check_required(root, branch, value, path, missing);
        }
        return;
    }
    if let Some(items) = schema.get("items")
        && let Some(entries) = value.as_array()
    {
        for (index, entry) in entries.iter().enumerate() {
            check_required(root, items, entry, &format!("{path}[{index}]"), missing);
        }
        return;
    }
    let Some(object) = value.as_object() else {
        return;
    };
    if let Some(required) = schema.get("required").and_then(Value::as_array) {
        for name in required.iter().filter_map(Value::as_str) {
            if !object.contains_key(name) {
                missing.push(format!("{path}.{name}"));
            }
        }
    }
    if let Some(properties) = schema.get("properties").and_then(Value::as_object) {
        for (name, property) in properties {
            if let Some(field) = object.get(name) {
                check_required(root, property, field, &format!("{path}.{name}"), missing);
            }
        }
    }
}

fn resolve<'a>(root: &'a Value, schema: &'a Value) -> &'a Value {
    let Some(reference) = schema.get("$ref").and_then(Value::as_str) else {
        return schema;
    };
    let name = reference.trim_start_matches("#/$defs/");
    root.get("$defs")
        .and_then(|defs| defs.get(name))
        .unwrap_or(schema)
}

/// Every `null` leaf under `value`, as a dotted path, skipping what is not a machine fact.
fn collect_nulls(prefix: &str, value: &Value, found: &mut Vec<String>) {
    match value {
        Value::Null => found.push(prefix.to_owned()),
        Value::Object(fields) => {
            for (name, field) in fields {
                // Provenance describes the facts; the files a store holds are not machine facts.
                if name == "sources" || name == "models" {
                    continue;
                }
                collect_nulls(&format!("{prefix}.{name}"), field, found);
            }
        }
        Value::Array(entries) => {
            for (index, entry) in entries.iter().enumerate() {
                collect_nulls(&format!("{prefix}[{index}]"), entry, found);
            }
        }
        _ => {}
    }
}

/// Whether a dotted path resolves to a closed enumeration whose value is "unknown".
fn says_unknown(json: &Value, path: &str) -> bool {
    at(json, path).is_some_and(|value| value.as_str() == Some("unknown"))
}

/// Whether a dotted path resolves to a list that holds nothing.
fn empty_list(json: &Value, path: &str) -> bool {
    at(json, path).is_some_and(|value| value.as_array().is_some_and(std::vec::Vec::is_empty))
}

/// Whether a dotted path resolves to something in the document.
fn resolves(json: &Value, path: &str) -> bool {
    at(json, path).is_some()
}

/// What a dotted path resolves to.
fn at<'a>(json: &'a Value, path: &str) -> Option<&'a Value> {
    let mut here = json;
    for part in path.split('.') {
        // An index that is not a position — `measurements[gpu:0]` names a step for one
        // device, not a field — resolves to nothing. Dropping it would resolve such a name to
        // the whole block before it: a block that is there and not null, so a full-depth
        // recording that listed the step as not done would fail this contract.
        let (name, index) = match part.split_once('[') {
            Some((name, rest)) => (
                name,
                Some(rest.trim_end_matches(']').parse::<usize>().ok()?),
            ),
            None => (part, None),
        };
        let next = here.get(name)?;
        here = match index {
            Some(index) => next.get(index)?,
            None => next,
        };
    }
    Some(here)
}

/// Every key of a block's `sources` map names a field of that block, and that field was read.
fn check_sources(file: &str, block: &str, value: &Value) {
    let Some(sources) = value.get("sources").and_then(Value::as_object) else {
        return;
    };
    for field in sources.keys() {
        let mut here = value;
        for part in field.split('.') {
            here = here.get(part).unwrap_or_else(|| {
                panic!("{file}: {block}.sources names `{field}`, which is not a field of the block")
            });
        }
        assert!(
            !here.is_null(),
            "{file}: {block}.sources names `{field}`, which was not read"
        );
    }
}

#[test]
fn a_step_that_was_not_done_for_one_device_is_not_a_field_that_must_be_null() {
    // What a full probe writes on a machine whose graphics memory budget cannot be read a
    // second time: the measurements are there, and the step for that device is listed.
    let json = serde_json::json!({
        "storage": [{ "seq_read_mbps": null }],
        "measurements": { "taken_at": "2026-11-14T10:00:00Z", "entries": [] }
    });
    assert!(!resolves(&json, "measurements[gpu:pci:0000:01:00.0]"));
    assert!(!resolves(&json, "measurements[gpu:0]"));
    // A position still resolves, and a field of the block does.
    assert!(resolves(&json, "storage[0].seq_read_mbps"));
    assert!(resolves(&json, "measurements.entries"));
    assert!(!resolves(&json, "storage[1].seq_read_mbps"));
}
