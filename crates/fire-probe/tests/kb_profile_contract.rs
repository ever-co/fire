// SPDX-License-Identifier: Apache-2.0
//! A profile the probe writes is one the knowledge base's schema accepts (spec F05; F03, D-F03-51):
//! the probe's whole document, its `found` lists included, and every recorded profile, validated
//! against `machine-profile.schema.json` as the knowledge base wrote it — the byte-for-byte copy
//! under `fire-types/tests/kb/schema-1/`.
//!
//! That schema is the facts a predicate may name, not the file the probe writes (its own
//! description): what it validates is the profile as a predicate reads it — Fire's adapter to the
//! rules (`fire_kb::profile_facts`), the roots the schema names, an unread fact absent rather than
//! `null`, and no per-fact `sources`. Every fact under those roots is checked, each list of
//! `found` included.
//!
//! The validator is the one the knowledge base's own tools use, and it is a dependency of this
//! crate's tests only (spec F02, A-F02-1): nothing Fire ships links it.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::{Path, PathBuf};

use fire_probe::{ProbeOptions, probe};
use fire_types::inventory::{
    EngineScanSpec, LibraryFile, LibraryPath, LibraryScanSpec, StoreLayout, StoreScanSpec,
};
use fire_types::profile::OsFamily;
use fire_types::{KbRef, ScanSpec, ScanSpecSource};
use serde_json::Value;

/// The knowledge base's schema of a machine profile, compiled. Its references into the other
/// files of the copy (`common.schema.json`) are resolved from the copy itself, each file under
/// its own `$id`: nothing is fetched.
fn kb_schema() -> jsonschema::Validator {
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../fire-types/tests/kb/schema-1");
    let mut registry = jsonschema::Registry::new();
    let mut profile = None;
    for entry in std::fs::read_dir(&folder).unwrap() {
        let path = entry.unwrap().path();
        if !path.to_string_lossy().ends_with(".schema.json") {
            continue;
        }
        let schema: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let id = schema["$id"]
            .as_str()
            .expect("each file states its $id")
            .to_owned();
        if path.ends_with("machine-profile.schema.json") {
            profile = Some(schema.clone());
        }
        registry = registry.add(id.as_str(), schema).unwrap();
    }
    let registry = registry.prepare().unwrap();
    jsonschema::options()
        .with_draft(jsonschema::Draft::Draft202012)
        .with_registry(&registry)
        .build(&profile.expect("the copy holds machine-profile.schema.json"))
        .expect("the knowledge base's schema compiles")
}

/// A profile as a predicate reads it (the schema's own description and `$comment`): through
/// Fire's adapter of the profile to the rules, `fire_kb::profile_facts`; only the roots the
/// schema names; a fact the probe could not read, `null` in the profile, absent; and the probe's
/// per-fact `sources`, which are no predicate's input, left out.
fn predicate_view(validator_roots: &[String], profile: &Value) -> Value {
    fn prune(value: &mut Value) {
        match value {
            Value::Object(fields) => {
                fields.retain(|name, field| !field.is_null() && name != "sources");
                fields.values_mut().for_each(prune);
            }
            Value::Array(items) => items.iter_mut().for_each(prune),
            _ => {}
        }
    }
    let parsed: fire_types::MachineProfile = serde_json::from_value(profile.clone()).unwrap();
    let mut view = fire_kb::profile_facts(&parsed).document().clone();
    if let Value::Object(fields) = &mut view {
        fields.retain(|name, _| validator_roots.contains(name));
    }
    prune(&mut view);
    view
}

fn roots() -> Vec<String> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../fire-types/tests/kb/schema-1/machine-profile.schema.json");
    let schema: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    schema["properties"]
        .as_object()
        .unwrap()
        .keys()
        .cloned()
        .collect()
}

/// Every place a predicate's view breaks the schema, with where it is.
fn refused(validator: &jsonschema::Validator, view: &Value) -> Vec<String> {
    validator
        .iter_errors(view)
        .map(|error| format!("{}: {error}", error.instance_path()))
        .collect()
}

fn this_os() -> OsFamily {
    if cfg!(windows) {
        OsFamily::Windows
    } else if cfg!(target_os = "macos") {
        OsFamily::Macos
    } else {
        OsFamily::Linux
    }
}

fn place(path: &Path) -> LibraryPath {
    LibraryPath {
        os: this_os(),
        path: path.to_string_lossy().replace('\\', "/"),
    }
}

/// The probe, run here over a scan specification of the release's kind that names a store and
/// an install it finds in temporary folders, one install it does not find and one library that
/// is not on the machine: every `found` list is written, and the whole document is what the
/// knowledge base's schema accepts.
#[test]
fn the_probes_whole_profile_with_its_found_lists_is_one_the_knowledge_base_accepts() {
    let folder = tempfile::tempdir().unwrap();
    let store = folder.path().join("models");
    std::fs::create_dir_all(&store).unwrap();
    std::fs::write(store.join("example.gguf"), b"GGUF").unwrap();
    let install = folder.path().join("Example");
    std::fs::create_dir_all(&install).unwrap();
    std::fs::write(install.join("example-server"), b"").unwrap();

    let mut models = StoreScanSpec::new("scan.example-models", StoreLayout::FlatFiles, &[]);
    models.per_system = vec![place(&store)];
    let mut engine = EngineScanSpec::new("scan.example", &[]);
    engine.per_system = vec![place(&install)];
    let mut absent = EngineScanSpec::new("scan.absent", &[]);
    absent.per_system = vec![place(&folder.path().join("Absent"))];
    let scan = ScanSpec {
        stores: vec![models],
        engines: vec![engine, absent],
        source: ScanSpecSource::Kb,
        ..ScanSpec::default()
    };
    let missing = LibraryScanSpec {
        id: KbRef::from("scan.example-library"),
        library: vec![LibraryFile {
            os: this_os(),
            file: "libfire-kb-contract-absent.so.1".to_owned(),
        }],
        paths: Vec::new(),
    };
    let mut profile = probe(
        &ProbeOptions::new(env!("CARGO_PKG_VERSION"))
            .with_scan(scan)
            .with_libraries(vec![missing]),
    )
    .unwrap();
    // The caller asks each install found whether it answers (F02, D-F02-73); here the one found
    // was asked, and answered.
    let example = KbRef::from("scan.example");
    fire_probe::scan::answered(
        &mut profile.found,
        std::slice::from_ref(&example),
        vec![example.clone()],
    );

    let found = profile
        .found
        .as_ref()
        .expect("the release's scan found something");
    assert_eq!(found.installs, Some(vec![example.clone()]));
    assert_eq!(found.stores, Some(vec![KbRef::from("scan.example-models")]));
    assert_eq!(found.answering, Some(vec![example]));
    assert_eq!(
        found.libraries_missing,
        Some(vec![KbRef::from("scan.example-library")])
    );

    let validator = kb_schema();
    let view = predicate_view(&roots(), &serde_json::to_value(&profile).unwrap());
    assert_eq!(
        view["found"]["installs"],
        serde_json::json!(["scan.example"])
    );
    let wrong = refused(&validator, &view);
    assert!(
        wrong.is_empty(),
        "the knowledge base's schema refuses the probe's profile:\n  {}",
        wrong.join("\n  ")
    );

    // The lists are checked, not passed over: one that is not a list of ids is refused.
    let mut broken = view;
    broken["found"]["installs"] = serde_json::json!("scan.example");
    assert!(
        refused(&validator, &broken)
            .iter()
            .any(|problem| problem.starts_with("/found/installs")),
        "a found list of the wrong shape is refused"
    );
}

/// Every profile recorded from a probe and kept under `tests/profiles/` is one the knowledge
/// base's schema accepts.
#[test]
fn every_recorded_profile_is_one_the_knowledge_base_accepts() {
    let validator = kb_schema();
    let folder = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/profiles");
    let mut checked = 0;
    let mut wrong = Vec::new();
    for entry in std::fs::read_dir(&folder).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|kind| kind != "json") {
            continue;
        }
        let document: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        wrong.extend(
            refused(&validator, &predicate_view(&roots(), &document))
                .into_iter()
                .map(|problem| format!("{name} {problem}")),
        );
        checked += 1;
    }
    assert!(checked >= 4, "the recorded profiles are read");
    assert!(
        wrong.is_empty(),
        "the knowledge base's schema refuses a recorded profile:\n  {}",
        wrong.join("\n  ")
    );
}
