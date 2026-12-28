// SPDX-License-Identifier: Apache-2.0
//! `fire engines verify` against a temporary state root (spec F15, D-F15-55, A-F15-30).
//!
//! The root's instances are written by the test as a run would have left them: an unpacked
//! engine and a Python environment's interpreter, each folder with its manifest.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;
use std::process::{Command, Output, Stdio};

use fire_kb::verify::sha256_hex;
use serde_json::{Value, json};

fn fire(root: &Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_fire"))
        .env_remove("FIRE_STATE_DIR")
        .env_remove("FIRE_SCOPE")
        .stdin(Stdio::null())
        .args(args)
        .arg("--state-dir")
        .arg(root)
        .output()
        .unwrap()
}

fn code(output: &Output) -> i32 {
    output.status.code().expect("the process exited by itself")
}

fn document(output: &Output) -> Value {
    serde_json::from_str(String::from_utf8_lossy(&output.stdout).trim_end())
        .expect("one JSON document")
}

const ENGINE: &str = "svc_01JD3W5N8Q0000000000000001";
const ENVIRONMENT: &str = "svc_01JD3W5N8Q0000000000000002";

/// Writes `files` under `folder` with the manifest an unpack or a build writes of them;
/// `program` the one marked as a program.
fn folder(root: &Path, folder: &str, files: &[(&str, &[u8])], program: &str) {
    let mut listed = Vec::new();
    for (path, bytes) in files {
        let file = root.join(folder).join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, bytes).unwrap();
        listed.push(json!({
            "path": path, "bytes": bytes.len(), "sha256": sha256_hex(bytes),
            "executable": *path == program
        }));
    }
    let manifest = json!({
        "artifact": "artifact.example", "artifact_sha256": sha256_hex(b"made from"),
        "files": listed
    });
    std::fs::write(
        root.join(folder).join(".fire-manifest.json"),
        serde_json::to_vec(&manifest).unwrap(),
    )
    .unwrap();
}

/// Writes an instance's record, as `register` would have, running `bin`.
fn instance(root: &Path, id: &str, bin: &str) {
    let record = json!({
        "schema_version": 1, "service_id": id, "run_id": "run_01JD3W5N8Q0000000000000009",
        "kb_release": 7, "registered": "2026-11-17T10:00:00.000Z",
        "definition": "example-server", "engine": "engine.example", "slot": "text",
        "model": "model.example", "artifact": "example.model",
        "exec": { "bin": bin, "args": [{ "late": "{port}" }] },
        "ready": [{ "http": { "method": "GET", "path": "/ready" }, "expect": { "status": 200 },
                    "timeout_s": 5 }],
        "stop": { "signal": "term", "grace_s": 2 },
        "restart": { "policy": "never" },
        "serve": { "context": 4096, "sequences": 1 },
        "api": { "adapter": "passthrough", "routes": ["chat"], "auth": "none" }
    });
    let folder = root.join("services").join(id);
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(
        folder.join("service.json"),
        serde_json::to_vec(&record).unwrap(),
    )
    .unwrap();
}

/// Spec F15, A-F15-30: every file of each engine's manifest is checked; what differs is listed
/// and exits 23; an unknown instance is 44; no state root is 3.
#[test]
fn every_file_of_each_engine_is_checked_and_what_differs_is_listed() {
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    assert_eq!(code(&fire(root, &["state", "init"])), 0);
    // Nothing registered: nothing differs.
    let none = fire(root, &["engines", "verify", "--json"]);
    assert_eq!(code(&none), 0);
    assert_eq!(document(&none)["engines"], json!([]));

    folder(
        root,
        "engines/example/b1",
        &[
            ("bin/server.exe", b"a program"),
            ("lib/data.bin", &[7; 300]),
        ],
        "bin/server.exe",
    );
    folder(
        root,
        "envs/example",
        &[
            ("Scripts/python.exe", b"an interpreter"),
            ("lib/site.txt", b"a module"),
            (".fire-env.json", b"{}"),
        ],
        "Scripts/python.exe",
    );
    instance(root, ENGINE, "engines/example/b1/bin/server.exe");
    instance(root, ENVIRONMENT, "envs/example/Scripts/python.exe");
    // A file a step wrote beside what was unpacked is no difference.
    std::fs::write(root.join("engines/example/b1/config.json"), b"{}").unwrap();

    let same = fire(root, &["engines", "verify", "--json"]);
    assert_eq!(code(&same), 0);
    let engines = document(&same)["engines"].clone();
    assert_eq!(engines.as_array().unwrap().len(), 2);
    assert_eq!(engines[0]["service_id"], json!(ENGINE));
    assert_eq!(engines[0]["folder"], json!("engines/example/b1"));
    assert_eq!(engines[0]["files"], json!(2));
    assert_eq!(engines[0]["bytes"], json!(309));
    assert_eq!(engines[1]["files"], json!(3));
    for engine in engines.as_array().unwrap() {
        assert_eq!(engine["differs"], json!([]));
        assert_eq!(engine["checked"], json!(true));
    }

    // One byte of a file that is not the program changed: its digest differs.
    let site = root.join("envs/example/lib/site.txt");
    std::fs::write(&site, b"a modulE").unwrap();
    let changed = fire(root, &["engines", "verify", "--json"]);
    assert_eq!(code(&changed), 23);
    let said = document(&changed);
    assert_eq!(said["reason"], json!("MANIFEST_MISMATCH"));
    assert_eq!(said["engines"][0]["differs"], json!([]));
    assert_eq!(
        said["engines"][1]["differs"],
        json!([{ "file": "lib/site.txt", "why": "digest" }])
    );
    // And as text: one line per instance, one per file that differs.
    let text = fire(root, &["engines", "verify", ENVIRONMENT]);
    assert_eq!(code(&text), 23);
    let text = String::from_utf8_lossy(&text.stdout).into_owned();
    assert!(
        text.contains(&format!("{ENVIRONMENT} example-server: 3 files")),
        "{text}"
    );
    assert!(text.contains("1 differ"), "{text}");
    assert!(text.contains("  lib/site.txt: digest"), "{text}");

    // A file removed is missing.
    std::fs::remove_file(root.join("engines/example/b1/lib/data.bin")).unwrap();
    let removed = fire(root, &["engines", "verify", ENGINE, "--json"]);
    assert_eq!(code(&removed), 23);
    assert_eq!(
        document(&removed)["engines"][0]["differs"],
        json!([{ "file": "lib/data.bin", "why": "missing" }])
    );

    // An instance nobody registered is not found; a root that does not exist is 3.
    let unknown = fire(
        root,
        &["engines", "verify", "svc_01JD3W5N8Q0000000000000003"],
    );
    assert_eq!(code(&unknown), 44);
    let nowhere = fire(&root.join("no-such-root"), &["engines", "verify"]);
    assert_eq!(code(&nowhere), 3);
}
