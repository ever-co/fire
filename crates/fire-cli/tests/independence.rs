// SPDX-License-Identifier: Apache-2.0
//! Two tests keep Fire free of any controller (spec F19, D-F19-29; acceptance A-F19-21).
//!
//! 1. *The dependency graph.* Every package `fire` and `fire-helper` are built from comes from the
//!    public registry with a checksum in `Cargo.lock`, or is a member of this workspace, and none
//!    is named for a controller. The test reads `Cargo.lock` — the resolved graph `cargo
//!    metadata --locked` reports — rather than running cargo inside a test (D-F19-42).
//! 2. *The vocabulary.* No property name and no enumerated value of the generated OpenAPI
//!    document or of a schema in `schemas/` is a word of a controller's own model: whole names
//!    only, so `numa_node` passes and `node` does not.
//!
//! Each check is a function over text, and each has the fixture that makes it fail.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use serde_json::Value;

/// The words of a controller's own model that never name a part of Fire's contract.
const FOREIGN_WORDS: &[&str] = &[
    "workspace",
    "project",
    "tenant",
    "organisation",
    "organization",
    "installation",
    "node",
    "cluster",
    "fleet",
];

/// The only registry a package may come from.
const REGISTRY: &str = "registry+https://github.com/rust-lang/crates.io-index";

fn repository() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .expect("the crate is two folders below the repository")
        .to_path_buf()
}

/// One `[[package]]` of a lock file.
#[derive(Debug, Default, Clone)]
struct Locked {
    name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
    dependencies: Vec<String>,
}

/// The packages of a lock file, read line by line: the file's own simple form.
fn packages(lock: &str) -> Vec<Locked> {
    let mut all = Vec::new();
    let mut current: Option<Locked> = None;
    let mut in_dependencies = false;
    let unquote = |text: &str| text.trim().trim_matches('"').to_owned();
    for line in lock.lines() {
        let line = line.trim();
        if line == "[[package]]" {
            all.extend(current.take());
            current = Some(Locked::default());
            in_dependencies = false;
            continue;
        }
        let Some(package) = current.as_mut() else {
            continue;
        };
        if in_dependencies {
            if line.starts_with(']') {
                in_dependencies = false;
            } else if !line.is_empty() {
                package
                    .dependencies
                    .push(unquote(line.trim_end_matches(',')));
            }
            continue;
        }
        if let Some((key, value)) = line.split_once(" = ") {
            match key {
                "name" => package.name = unquote(value),
                "version" => package.version = unquote(value),
                "source" => package.source = Some(unquote(value)),
                "checksum" => package.checksum = Some(unquote(value)),
                "dependencies" => {
                    let value = value.trim();
                    if value == "[" {
                        in_dependencies = true;
                    } else {
                        package.dependencies.extend(
                            value
                                .trim_matches(['[', ']'])
                                .split(',')
                                .map(unquote)
                                .filter(|d| !d.is_empty()),
                        );
                    }
                }
                _ => {}
            }
        }
    }
    all.extend(current);
    all
}

/// What is wrong with the graph `roots` are built from: a package from a source other than the
/// registry or the workspace, a registry package without a checksum, a package named for a
/// controller. Empty: nothing.
fn graph_problems(lock: &str, roots: &[&str]) -> Vec<String> {
    let all = packages(lock);
    // A dependency is written `name`, `name version` or `name version (source)`.
    let find = |reference: &str| -> Option<&Locked> {
        let mut words = reference.split_whitespace();
        let name = words.next()?;
        let version = words.next();
        all.iter()
            .find(|p| p.name == name && version.is_none_or(|v| p.version == v))
    };
    let mut seen: BTreeMap<(String, String), &Locked> = BTreeMap::new();
    let mut queue: Vec<&Locked> = roots.iter().filter_map(|root| find(root)).collect();
    let mut problems = Vec::new();
    if queue.len() != roots.len() {
        problems.push(format!("a root of {roots:?} is not in the lock file"));
    }
    while let Some(package) = queue.pop() {
        let key = (package.name.clone(), package.version.clone());
        if seen.insert(key, package).is_some() {
            continue;
        }
        for dependency in &package.dependencies {
            match find(dependency) {
                Some(next) => queue.push(next),
                None => problems.push(format!(
                    "{} names {dependency}, which the lock file does not hold",
                    package.name
                )),
            }
        }
    }
    for package in seen.values() {
        let lower = package.name.to_ascii_lowercase();
        if lower.starts_with("ever-one") || lower.starts_with("ever_one") {
            problems.push(format!(
                "{} is named for a controller: Fire depends on no controller (D-F19-29)",
                package.name
            ));
        }
        match &package.source {
            None => {} // a member of this workspace
            Some(source) if source == REGISTRY => {
                if package.checksum.is_none() {
                    problems.push(format!(
                        "{} {} has no checksum in Cargo.lock",
                        package.name, package.version
                    ));
                }
            }
            Some(source) => problems.push(format!(
                "{} {} comes from {source}: every package comes from the public registry or \
                 this workspace",
                package.name, package.version
            )),
        }
    }
    problems
}

/// Every property name and every enumerated or constant string value under `value`.
fn words(value: &Value, into: &mut BTreeSet<String>) {
    match value {
        Value::Object(object) => {
            if let Some(Value::Object(properties)) = object.get("properties") {
                into.extend(properties.keys().cloned());
            }
            if let Some(Value::Array(values)) = object.get("enum") {
                into.extend(values.iter().filter_map(Value::as_str).map(str::to_owned));
            }
            if let Some(Value::String(constant)) = object.get("const") {
                into.insert(constant.clone());
            }
            for child in object.values() {
                words(child, into);
            }
        }
        Value::Array(items) => {
            for item in items {
                words(item, into);
            }
        }
        _ => {}
    }
}

/// The foreign words a document names as a property or a value.
fn vocabulary_problems(document: &Value) -> Vec<String> {
    let mut found = BTreeSet::new();
    words(document, &mut found);
    FOREIGN_WORDS
        .iter()
        .filter(|word| found.contains(**word))
        .map(|word| (*word).to_owned())
        .collect()
}

#[test]
fn fire_and_its_helper_are_built_from_the_registry_and_the_workspace_only() {
    let lock = std::fs::read_to_string(repository().join("Cargo.lock")).unwrap();
    let problems = graph_problems(&lock, &["fire-cli", "fire-helper"]);
    assert!(problems.is_empty(), "{problems:#?}");
    // The graph was read: the workspace's own crates and the registry's are in it.
    assert!(packages(&lock).iter().any(|p| p.name == "fire-types"));
}

#[test]
fn a_package_named_for_a_controller_or_from_elsewhere_fails_the_graph_test() {
    let fixture = format!(
        r#"
version = 4

[[package]]
name = "fire-cli"
version = "0.1.0"
dependencies = [
 "ever-one-agent",
 "serde 1.0.0",
 "patched",
]

[[package]]
name = "ever-one-agent"
version = "0.3.0"
source = "{REGISTRY}"
checksum = "00"

[[package]]
name = "serde"
version = "1.0.0"
source = "{REGISTRY}"

[[package]]
name = "patched"
version = "0.1.0"
source = "git+https://example.invalid/patched#0000"
"#
    );
    let problems = graph_problems(&fixture, &["fire-cli"]);
    assert!(
        problems
            .iter()
            .any(|p| p.contains("ever-one-agent is named for a controller"))
    );
    assert!(
        problems
            .iter()
            .any(|p| p.contains("serde 1.0.0 has no checksum"))
    );
    assert!(
        problems
            .iter()
            .any(|p| p.contains("patched 0.1.0 comes from git+"))
    );
}

#[test]
fn no_published_document_speaks_a_controllers_vocabulary() {
    let root = repository();
    let mut documents = vec![root.join("crates/fire-server/openapi/fire-v1.json")];
    for entry in std::fs::read_dir(root.join("schemas")).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_some_and(|e| e == "json") {
            documents.push(path);
        }
    }
    assert!(documents.len() > 10, "the schemas were found");
    for path in documents {
        let document: Value =
            serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        let problems = vocabulary_problems(&document);
        assert!(
            problems.is_empty(),
            "{} names {problems:?}: Fire's contract keeps a controller's vocabulary out \
             (D-F19-29)",
            path.display()
        );
    }
}

#[test]
fn a_schema_with_a_tenant_property_fails_the_vocabulary_test_and_numa_node_passes() {
    let failing = serde_json::json!({
        "type": "object",
        "properties": { "tenant": { "type": "string" }, "numa_node": { "type": "integer" } },
        "$defs": { "Kind": { "enum": ["machine", "fleet"] } }
    });
    assert_eq!(vocabulary_problems(&failing), ["tenant", "fleet"]);
    let passing = serde_json::json!({
        "properties": { "numa_node": {}, "node_count": {}, "controller": {} }
    });
    assert_eq!(vocabulary_problems(&passing), Vec::<String>::new());
}
