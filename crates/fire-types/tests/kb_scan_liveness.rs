// SPDX-License-Identifier: Apache-2.0
//! A scan item's `liveness` as the knowledge base's schema states it is the one Fire reads
//! (spec F02, D-F02-73; the knowledge base's `KR-S5-3`): one probe or a list of one
//! to `MAX_LIVENESS`, each probe the fields `LivenessSpec` reads and no other. Read from the
//! byte-for-byte copy of `scan.schema.json` under `tests/kb/schema-1/`.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::PathBuf;

use fire_types::inventory::{LivenessSpec, MAX_LIVENESS};
use serde_json::{Value, json};

fn scan_schema() -> Value {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tests/kb/schema-1/scan.schema.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn a_liveness_is_one_probe_or_a_list_of_as_many_as_fire_reads() {
    let schema = scan_schema();
    let shapes = schema["properties"]["liveness"]["oneOf"]
        .as_array()
        .expect("liveness is one of two shapes");
    assert_eq!(shapes.len(), 2);
    assert_eq!(shapes[0]["$ref"], json!("#/$defs/liveness_probe"));
    assert_eq!(shapes[1]["type"], json!("array"));
    assert_eq!(shapes[1]["minItems"], json!(1));
    assert_eq!(shapes[1]["maxItems"], json!(MAX_LIVENESS));
    assert_eq!(shapes[1]["items"]["$ref"], json!("#/$defs/liveness_probe"));
}

#[test]
fn a_probe_is_the_fields_fire_reads_and_no_other() {
    let schema = scan_schema();
    let probe = &schema["$defs"]["liveness_probe"];
    assert_eq!(probe["additionalProperties"], json!(false));
    let stated: BTreeSet<&str> = probe["properties"]
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    let required: BTreeSet<&str> = probe["required"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(Value::as_str)
        .collect();
    let read = serde_json::to_value(LivenessSpec {
        port: 9931,
        method: "GET".to_owned(),
        path: "/health".to_owned(),
    })
    .unwrap();
    let fire: BTreeSet<&str> = read
        .as_object()
        .unwrap()
        .keys()
        .map(String::as_str)
        .collect();
    assert_eq!(stated, fire, "the fields of a probe");
    assert_eq!(required, fire, "each of them required");
    // A port is one Fire can hold.
    assert_eq!(probe["properties"]["port"]["maximum"], json!(u16::MAX));
}
