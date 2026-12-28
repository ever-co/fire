// SPDX-License-Identifier: Apache-2.0
//! The targets (spec F20, D-F20-14): each parser Fire has of something that comes from outside,
//! called as a function of bytes, with the seeds it starts from.
//!
//! A target calls the crate's own public function where it has one; the one parser that is
//! private, the local API's request head, is handed over by `fire-server`'s `fuzz` feature
//! (D-F20-37). A target only has to not panic: what it answers is each crate's own tests' concern.

use std::collections::BTreeMap;
use std::path::Path;

use fire_types::Channel;
use serde_json::{Value, json};

use crate::file;

/// One target.
pub struct Target {
    /// Its name, as `--target` takes it and as its regressions folder is named.
    pub name: &'static str,
    /// What it parses, for the report.
    pub what: &'static str,
    /// The parser, as a function of bytes: it may answer anything but a panic.
    pub run: fn(&[u8]),
    /// Its seeds, given the repository's folder.
    pub seeds: fn(&Path) -> Vec<Vec<u8>>,
}

/// Every target, in a fixed order.
// One table of every target, read as one: split, the list would be read in pieces.
#[allow(clippy::too_many_lines)]
pub fn targets() -> Vec<Target> {
    vec![
        Target {
            name: "request-head",
            what: "the local API's request head (fire-server)",
            run: |bytes| fire_server::fuzz::request_head(bytes),
            seeds: |_| request_heads(),
        },
        Target {
            name: "ranking-query",
            what: "the catalogue's query string (fire-server)",
            run: |bytes| {
                let _ =
                    fire_server::documents::ranking::parse(Some(&String::from_utf8_lossy(bytes)));
            },
            seeds: |_| {
                vec![
                    b"intent=fastest&slot=text&limit=5".to_vec(),
                    b"intent=smartest&device=gpu%3A0&offset=10".to_vec(),
                ]
            },
        },
        Target {
            name: "kb-archive",
            what: "a knowledge-base bundle, before anything is unpacked (fire-kb)",
            run: |bytes| {
                let _ = fire_kb::archive::unpack(bytes, fire_kb::Limits::default());
            },
            seeds: |root| {
                file(
                    root,
                    "crates/fire-eval/fixtures/release/edge-43/kb-1-edge-43.tar.zst",
                )
            },
        },
        Target {
            name: "kb-manifest",
            what: "a knowledge-base manifest, checked as a sync checks it (fire-kb)",
            run: kb_manifest,
            seeds: |root| {
                file(
                    root,
                    "crates/fire-eval/fixtures/release/edge-43/manifest.json",
                )
            },
        },
        Target {
            name: "kb-signature",
            what: "a knowledge base's signature file (fire-kb)",
            run: |bytes| {
                let _ = fire_kb::minisign::parse_blocks(&String::from_utf8_lossy(bytes));
            },
            seeds: |root| {
                file(
                    root,
                    "crates/fire-eval/fixtures/release/edge-43/manifest.json.minisig",
                )
            },
        },
        Target {
            name: "gguf-header",
            what: "a GGUF model file's header (fire-probe)",
            run: |bytes| {
                let _ = fire_probe::models::gguf::parse(bytes);
            },
            seeds: |_| vec![gguf()],
        },
        Target {
            name: "safetensors-header",
            what: "a safetensors model file's header (fire-probe)",
            run: |bytes| {
                let _ = fire_probe::models::safetensors::parse(bytes, bytes.len() as u64);
                let _ = fire_probe::models::safetensors::parse(bytes, u64::MAX);
            },
            seeds: |_| vec![safetensors()],
        },
        Target {
            name: "smbios",
            what: "the firmware's table, as the system hands it over (fire-probe)",
            run: |bytes| {
                let _ = fire_probe::os::smbios::parse_raw(bytes);
                let _ = fire_probe::os::smbios::parse_table(bytes);
            },
            seeds: |_| vec![smbios()],
        },
        Target {
            name: "release-documents",
            what: "Fire's release pointer and manifest, as an update reads them (fire-update)",
            run: release_documents,
            seeds: |root| {
                vec![
                    from_schema(root, "release"),
                    from_schema(root, "release-pointer"),
                ]
            },
        },
        Target {
            name: "update-key",
            what: "a release key file (fire-update)",
            run: |bytes| {
                let text = String::from_utf8_lossy(bytes);
                let _ = fire_update::keys::parse_key_file("dev-fuzz.pub", &text);
                let _ = fire_update::keys::parse_pem(&text);
            },
            seeds: |root| file(root, "crates/fire-update/keys/dev-ci.pub"),
        },
        Target {
            name: "service-answers",
            what: "what the system's service tools print (fire-update)",
            run: |bytes| {
                let text = String::from_utf8_lossy(bytes);
                let _ = fire_update::service::schtasks::parse_query(&text);
                let _ = fire_update::service::systemd::parse_show(&text);
                let _ = fire_update::service::launchd::parse_print(&text);
            },
            seeds: |_| service_answers(),
        },
        Target {
            name: "helper-request",
            what: "the request the elevated helper is handed (fire-types, read by fire-helper)",
            run: |bytes| {
                let _ = serde_json::from_slice::<fire_types::HelperRequest>(bytes);
            },
            seeds: |root| vec![from_schema(root, "helper-request")],
        },
        Target {
            name: "ledger-line",
            what: "a line of the helper's ledger (fire-types)",
            run: |bytes| {
                let _ = serde_json::from_slice::<fire_types::LedgerLine>(bytes);
            },
            seeds: |root| vec![from_schema(root, "ledger-line")],
        },
        Target {
            name: "journal-record",
            what: "a line of a run's journal (fire-types)",
            run: |bytes| {
                let _ = serde_json::from_slice::<fire_types::JournalRecord>(bytes);
            },
            seeds: |root| vec![from_schema(root, "journal-record")],
        },
        Target {
            name: "attachment",
            what: "a controller's attachment request and the attachment on disk (fire-types)",
            run: |bytes| {
                let _ = serde_json::from_slice::<fire_types::AttachmentRequest>(bytes);
                let _ = serde_json::from_slice::<fire_types::Attachment>(bytes);
            },
            seeds: |root| {
                vec![
                    from_schema(root, "attachment-request"),
                    from_schema(root, "attachment"),
                ]
            },
        },
        Target {
            name: "recipe",
            what: "a recipe as the knowledge base carries it, read and validated (fire-recipe)",
            run: |bytes| {
                if let Ok(entry) = serde_json::from_slice::<fire_types::kb::RecipeEntry>(bytes) {
                    let _ = fire_recipe::read(&entry);
                }
            },
            seeds: |root| {
                let recipe: Value =
                    serde_json::from_slice(&from_schema(root, "recipe")).unwrap_or(Value::Null);
                vec![
                    serde_json::to_vec(&json!({
                        "path": "recipes/engine/fuzz.yml",
                        "recipe": recipe,
                        "safety": "S1",
                        "consent": [],
                    }))
                    .unwrap_or_default(),
                ]
            },
        },
    ]
}

fn request_heads() -> Vec<Vec<u8>> {
    vec![
        b"GET /fire/v1/status HTTP/1.1\r\nHost: 127.0.0.1:3473\r\nAuthorization: Bearer \
          fire_adm_00\r\n\r\n"
            .to_vec(),
        b"POST /fire/v1/runs HTTP/1.1\r\nHost: 127.0.0.1:3473\r\nContent-Type: application/json\r\n\
          Content-Length: 17\r\nOrigin: http://127.0.0.1:3473\r\n\r\n{\"kind\":\"setup\"}"
            .to_vec(),
        b"GET /fire/v1/events HTTP/1.1\r\nHost: localhost:3473\r\nUpgrade: websocket\r\n\
          Connection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\
          Sec-WebSocket-Version: 13\r\n\r\n"
            .to_vec(),
        b"POST /v1/chat/completions HTTP/1.1\r\nHost: 127.0.0.1:3473\r\nTransfer-Encoding: \
          chunked\r\n\r\n5\r\nhello\r\n0\r\n\r\n"
            .to_vec(),
    ]
}

fn kb_manifest(bytes: &[u8]) {
    let keys = fire_kb::TrustedKeys::compiled_in(Channel::Edge);
    let _ = fire_kb::verify(fire_kb::Request {
        manifest_bytes: bytes,
        signature_text: None,
        keys: &keys,
        channel: Channel::Edge,
        now: 1_794_571_200,
        floor: Some(1),
        fire_version: "0.1.0",
        content: fire_kb::Content::Files(BTreeMap::new()),
        limits: fire_kb::Limits::default(),
    });
}

fn release_documents(bytes: &[u8]) {
    let keys = fire_update::keys::Keyring::of(Vec::new(), true);
    let trusting = fire_update::release::Trusting {
        keys: &keys,
        allow_unsigned: true,
    };
    let _ = fire_update::release::read_pointer(bytes, Channel::Edge);
    let _ = fire_update::release::read_release(bytes, None, Channel::Edge, trusting);
}

/// A GGUF header: version 3, no tensors, an architecture, a context length and a list.
fn gguf() -> Vec<u8> {
    let mut out = b"GGUF".to_vec();
    out.extend(3_u32.to_le_bytes());
    out.extend(0_u64.to_le_bytes());
    out.extend(3_u64.to_le_bytes());
    let key = |out: &mut Vec<u8>, name: &str| {
        out.extend((name.len() as u64).to_le_bytes());
        out.extend(name.as_bytes());
    };
    key(&mut out, "general.architecture");
    out.extend(8_u32.to_le_bytes());
    out.extend(5_u64.to_le_bytes());
    out.extend(b"llama");
    key(&mut out, "llama.context_length");
    out.extend(4_u32.to_le_bytes());
    out.extend(4096_u32.to_le_bytes());
    key(&mut out, "tokenizer.ggml.scores");
    out.extend(9_u32.to_le_bytes());
    out.extend(6_u32.to_le_bytes());
    out.extend(2_u64.to_le_bytes());
    out.extend(0.5_f32.to_le_bytes());
    out.extend(1.5_f32.to_le_bytes());
    out
}

/// A safetensors header: its length, the JSON, and the data it describes.
fn safetensors() -> Vec<u8> {
    let header = br#"{"__metadata__":{"format":"pt"},"w":{"dtype":"F16","shape":[2,2],"data_offsets":[0,8]}}"#;
    let mut out = (header.len() as u64).to_le_bytes().to_vec();
    out.extend_from_slice(header);
    out.extend([0_u8; 8]);
    out
}

/// The firmware table as Windows hands it over: a header, then a BIOS and a memory device
/// structure, each with its strings.
fn smbios() -> Vec<u8> {
    let mut table = Vec::new();
    // Type 0, BIOS: vendor and version strings.
    table.extend([0_u8, 0x18, 0x00, 0x00, 1, 2, 0x00, 0xf0, 3, 0x0f]);
    table.extend([0_u8; 14]);
    table.extend(b"Vendor\0Version 1.0\0Date\0\0");
    // Type 17, memory device: size, speed, type DDR5.
    let mut device = vec![17_u8, 0x28, 0x01, 0x00];
    device.extend([0_u8; 0x28 - 4]);
    device[0x0c] = 0x00;
    device[0x0d] = 0x40;
    device[0x12] = 0x22;
    device[0x15] = 0x80;
    device[0x16] = 0x16;
    table.extend(device);
    table.extend(b"DIMM 0\0\0");
    // Type 127, the end.
    table.extend([127_u8, 4, 0xff, 0xfe, 0, 0]);
    let mut raw = vec![0_u8, 3, 5, 0];
    raw.extend(u32::try_from(table.len()).unwrap_or(u32::MAX).to_le_bytes());
    raw.extend(table);
    raw
}

fn service_answers() -> Vec<Vec<u8>> {
    vec![
        b"Folder: \\\r\nHostName: x\r\nTaskName: \\Ever Fire\r\nStatus: Ready\r\n\
          Last Run Result: 0\r\nTask To Run: \"C:\\Program Files\\fire-launch.exe\"\r\n"
            .to_vec(),
        b"LoadState=loaded\nActiveState=active\nSubState=running\nMainPID=4242\n\
          ExecMainStatus=0\nUnitFileState=enabled\n"
            .to_vec(),
        b"gui/501/co.ever.fire = {\n\tstate = running\n\tpid = 4242\n\tlast exit code = 0\n}\n"
            .to_vec(),
    ]
}

/// A document of a schema of `schemas/`: every required field, with a value of its type; the
/// first choice of a `oneOf`, the first word of an `enum`. A seed near enough to valid that the
/// mutations reach the checks behind the parse.
pub fn from_schema(root: &Path, name: &str) -> Vec<u8> {
    let text =
        std::fs::read(root.join("schemas").join(format!("{name}.schema.json"))).unwrap_or_default();
    let schema: Value = serde_json::from_slice(&text).unwrap_or(Value::Null);
    let value = instance(&schema, &schema, 0);
    serde_json::to_vec_pretty(&value).unwrap_or_default()
}

fn resolve<'a>(root: &'a Value, schema: &'a Value) -> &'a Value {
    let Some(reference) = schema["$ref"].as_str() else {
        return schema;
    };
    let mut at = root;
    for part in reference.trim_start_matches("#/").split('/') {
        at = &at[part];
    }
    at
}

fn instance(root: &Value, schema: &Value, depth: usize) -> Value {
    let schema = resolve(root, schema);
    if depth > 8 {
        return Value::Null;
    }
    if let Some(constant) = schema.get("const") {
        return constant.clone();
    }
    if let Some(first) = schema["enum"].as_array().and_then(|words| words.first()) {
        return first.clone();
    }
    for key in ["oneOf", "anyOf", "allOf"] {
        if let Some(first) = schema[key].as_array().and_then(|choices| {
            choices
                .iter()
                .find(|choice| resolve(root, choice)["type"] != "null")
        }) {
            return instance(root, first, depth + 1);
        }
    }
    let kind = match &schema["type"] {
        Value::Array(kinds) => kinds
            .iter()
            .find(|kind| *kind != "null")
            .cloned()
            .unwrap_or(Value::Null),
        other => other.clone(),
    };
    match kind.as_str() {
        Some("object") => {
            let mut object = serde_json::Map::new();
            let required: Vec<&str> = schema["required"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            if let Some(properties) = schema["properties"].as_object() {
                for (name, property) in properties {
                    if required.contains(&name.as_str()) {
                        object.insert(name.clone(), instance(root, property, depth + 1));
                    }
                }
            }
            Value::Object(object)
        }
        Some("array") => {
            let items = &schema["items"];
            if items.is_null() || schema["minItems"].as_u64().unwrap_or(0) == 0 {
                json!([])
            } else {
                json!([instance(root, items, depth + 1)])
            }
        }
        Some("string") => match schema["format"].as_str() {
            Some("date-time") => json!("2026-11-18T10:00:00.000Z"),
            _ => json!(schema["pattern"].as_str().map_or("x", |_| "x")),
        },
        Some("integer") => json!(schema["minimum"].as_u64().unwrap_or(1)),
        Some("number") => json!(1.5),
        Some("boolean") => json!(true),
        _ => Value::Null,
    }
}
