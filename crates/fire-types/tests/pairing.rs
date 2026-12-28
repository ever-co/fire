// SPDX-License-Identifier: Apache-2.0
//! The pairing-readiness checks (spec F20, D-F20-20; RC-11): v1 looks after one machine, and
//! these keep pairing machines an addition rather than a rewrite.
//!
//! - PAIR-1: every document Fire stores or serves that describes something of this machine names
//!   it (`machine_id`), or is only ever held inside one that does — each exemption below says
//!   which, and why.
//! - PAIR-2: the documents named in D-F20-20 carry `machine_id`.
//! - PAIR-4: `/fire/v1/peers` is reserved: not routed, and listed under `x-fire-reserved`.
//! - PAIR-6: every id that could one day be merged across machines is `<prefix>_<ULID>`.
//! - PAIR-7: "someone else coordinates this machine" is one document, the attachment, and it
//!   keeps a field it does not know, so a coordinator of another kind is a new value.
//!
//! PAIR-3 (the registry's `location: local`) and PAIR-5 (the machine key) are F11's and F01's
//! tests.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeSet;
use std::path::Path;

use serde_json::Value;

/// Why a document with no `machine_id` of its own is not a gap.
const KB: &str = "a document of the knowledge base or of a release: it describes no machine";
const RUN: &str = "kept inside a run's folder, whose run record names the machine";
const ROOT: &str =
    "kept in the state root, whose install record (fire.json) names the machine (PAIR-5)";
const SERVED: &str =
    "an answer of one machine's local API, whose status names the machine; stored nowhere apart";
const REQUEST: &str = "a request sent to the machine, not a description of it";
const SHARED: &str =
    "shared anonymously: naming the machine would identify it (F18's privacy rules)";
const OWED: &str =
    "owed: AR-F01-F20-1 (a benchmark may belong to no run, so it must name the machine itself)";

/// The documents without a `machine_id` of their own, each with why.
const EXEMPT: &[(&str, &str)] = &[
    ("action", RUN),
    ("action-outcome", RUN),
    ("action-preview", RUN),
    ("alternatives", RUN),
    ("attachment-change", REQUEST),
    ("attachment-log-line", ROOT),
    ("attachment-request", REQUEST),
    ("bench-record", OWED),
    ("binding", RUN),
    ("bundles", KB),
    ("calibration", ROOT),
    ("catalog", SERVED),
    ("config", ROOT),
    ("container-record", ROOT),
    ("disk-plan", RUN),
    ("download-facts", RUN),
    ("endpoint-error", SERVED),
    ("env-record", ROOT),
    ("folder-ref", ROOT),
    ("found-files", ROOT),
    ("grants", ROOT),
    ("helper-request", REQUEST),
    ("install-manifest", KB),
    ("job-document", SERVED),
    ("job-record", ROOT),
    ("journal-record", RUN),
    ("key-list", SERVED),
    ("keys", ROOT),
    ("ledger-line", ROOT),
    ("load-report", ROOT),
    ("load-sample", ROOT),
    ("lock-holder", ROOT),
    ("model-card", KB),
    ("new-key", SERVED),
    ("ownership-record", ROOT),
    ("partial-record", RUN),
    ("pid-record", ROOT),
    ("process-sample", ROOT),
    ("rank-request", REQUEST),
    ("ranking", SERVED),
    ("recipe", KB),
    ("release", KB),
    ("release-pointer", KB),
    ("request-timing", ROOT),
    ("residency-view", SERVED),
    ("run-event", RUN),
    ("scan-spec", KB),
    ("service-adapter", KB),
    ("service-definition", KB),
    ("service-record", ROOT),
    ("service-registration", ROOT),
    ("service-status", SERVED),
    ("share-answer", SHARED),
    ("share-envelope", SHARED),
    ("share-preview", SHARED),
    ("share-receipt", SHARED),
    ("share-refusal", SHARED),
    ("share-row", SHARED),
    ("share-state", ROOT),
    ("sharing-status", SERVED),
    ("start-failure", ROOT),
    ("store-ref", ROOT),
    ("taken-candidates", ROOT),
    ("telemetry-event", ROOT),
    ("telemetry-minute", ROOT),
    ("telemetry-sample", ROOT),
    ("telemetry-series", SERVED),
    ("telemetry-usage", SERVED),
    ("tuned", ROOT),
    ("tuning", RUN),
    ("undo-record", RUN),
    ("undo-report", SERVED),
    ("unpack-manifest", ROOT),
    ("unresolved", RUN),
    ("untested", SERVED),
    ("update-available", KB),
    ("update-check", ROOT),
    ("update-history-line", ROOT),
    ("update-status", SERVED),
    ("update-trust", ROOT),
    ("update-watch", ROOT),
];

/// The documents D-F20-20 names, which must carry `machine_id` themselves (PAIR-2).
const MUST_NAME: &[&str] = &[
    "active",
    "attachment",
    "install-record",
    "machine-profile",
    "plan",
    "run",
];

fn has_machine_id(schema: &Value) -> bool {
    schema["properties"]
        .as_object()
        .is_some_and(|properties| properties.contains_key("machine_id"))
}

/// The documents that name no machine and are not exempted: PAIR-1's findings.
fn unexempted(schemas: &[(&str, Value)], exempt: &[(&str, &str)]) -> Vec<String> {
    schemas
        .iter()
        .filter(|(name, schema)| {
            !has_machine_id(schema) && !exempt.iter().any(|(known, _)| known == name)
        })
        .map(|(name, _)| (*name).to_owned())
        .collect()
}

fn schemas() -> Vec<(&'static str, Value)> {
    fire_types::schema::all()
        .into_iter()
        .map(|(name, schema)| (name, serde_json::to_value(schema).unwrap()))
        .collect()
}

#[test]
fn pair_1_every_document_names_its_machine_or_is_held_by_one_that_does() {
    let schemas = schemas();
    assert_eq!(unexempted(&schemas, EXEMPT), Vec::<String>::new());
    // No exemption is stale: each names a document that exists and still has no machine id.
    let names: BTreeSet<&str> = schemas.iter().map(|(name, _)| *name).collect();
    for (name, why) in EXEMPT {
        assert!(
            names.contains(name),
            "{name} is exempted and is not a document"
        );
        let schema = &schemas.iter().find(|(n, _)| n == name).unwrap().1;
        assert!(
            !has_machine_id(schema),
            "{name} names its machine now: drop it ({why})"
        );
    }
}

#[test]
fn pair_1_fails_on_a_document_that_describes_the_machine_without_naming_it() {
    // A-F20-17: a made-up document of this machine's, with no `machine_id` and no exemption.
    let reading = serde_json::json!({
        "type": "object",
        "properties": { "device": { "type": "string" }, "watts": { "type": "number" } }
    });
    let named = serde_json::json!({
        "type": "object",
        "properties": { "machine_id": { "type": "string" } }
    });
    let found = unexempted(&[("gpu-reading", reading), ("named", named)], EXEMPT);
    assert_eq!(found, ["gpu-reading"]);
}

#[test]
fn pair_2_the_documents_that_must_name_the_machine_do() {
    let schemas = schemas();
    for name in MUST_NAME {
        let (_, schema) = schemas
            .iter()
            .find(|(n, _)| n == name)
            .unwrap_or_else(|| panic!("{name} is not a document"));
        assert!(has_machine_id(schema), "{name} does not name its machine");
    }
    // The status the local API serves names the machine (F12), so what it serves beside it is
    // told by its machine.
    let document = openapi();
    let status = &document["components"]["schemas"]["Status"];
    assert!(has_machine_id(status), "the served status names no machine");
}

#[test]
fn pair_2_fails_on_a_named_document_without_its_machine() {
    let without = serde_json::json!({ "type": "object", "properties": { "run_id": {} } });
    assert!(!has_machine_id(&without));
}

fn openapi() -> Value {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../fire-server/openapi/fire-v1.json");
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

#[test]
fn pair_4_the_peers_route_is_reserved_and_not_served() {
    let document = openapi();
    let paths = document["paths"].as_object().unwrap();
    assert!(
        !paths.keys().any(|path| path.starts_with("/fire/v1/peers")),
        "/fire/v1/peers is routed"
    );
    let reserved: Vec<&str> = document["x-fire-reserved"]
        .as_array()
        .map(|list| list.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    assert!(
        reserved.contains(&"/fire/v1/peers"),
        "the OpenAPI document does not reserve /fire/v1/peers (AR-F12-F20-1)"
    );
}

#[test]
fn pair_6_ids_that_could_be_merged_are_prefixed_ulids() {
    let made = [
        fire_types::MachineId::generate().to_string(),
        fire_types::RunId::generate().to_string(),
        fire_types::PlanId::generate().to_string(),
        fire_types::ServiceId::generate().to_string(),
        fire_types::BenchmarkId::generate().to_string(),
        fire_types::OperationId::generate().to_string(),
        fire_types::JobId::generate().to_string(),
        fire_types::AttachmentId::generate().to_string(),
    ];
    for id in made {
        let (prefix, rest) = id.rsplit_once('_').unwrap();
        assert!(!prefix.is_empty(), "{id}");
        assert_eq!(rest.len(), 26, "{id}: not a ULID");
        assert!(
            rest.bytes()
                .all(|b| b.is_ascii_digit() || b.is_ascii_uppercase()),
            "{id}"
        );
    }
    // A counter is not an id.
    assert!("run_1".parse::<fire_types::RunId>().is_err());
}

#[test]
fn pair_7_the_attachment_keeps_a_field_it_does_not_know() {
    let schema = fire_types::schema::all()
        .into_iter()
        .find(|(name, _)| *name == "attachment")
        .map(|(_, schema)| serde_json::to_value(schema).unwrap())
        .unwrap();
    // One document says who coordinates the machine, and it is open to more.
    assert_ne!(schema["additionalProperties"], Value::Bool(false));
    // An attachment as a later Fire might write it, with a kind of coordinator this one does
    // not know: it is read, and written back with the field kept.
    let example = serde_json::json!({
        "attachment_id": fire_types::AttachmentId::generate().to_string(),
        "machine_id": fire_types::MachineId::generate().to_string(),
        "controller": { "name": "a controller" },
        "controller_token_sha256": "ab".repeat(32),
        "attached_at": "2026-11-18T10:00:00.000Z",
        "changed_at": "2026-11-18T10:00:00.000Z",
        "changed_by": "admin",
        "revision": 1,
        "coordinator_kind": "cluster",
    });
    let read: fire_types::Attachment = serde_json::from_value(example).unwrap();
    let written = serde_json::to_value(&read).unwrap();
    assert_eq!(written["coordinator_kind"], "cluster");
}
