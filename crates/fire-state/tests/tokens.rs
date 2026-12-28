// SPDX-License-Identifier: Apache-2.0
//! Every kind of credential Fire holds or passes, written through every writer of `fire-state`,
//! is found in none of the files under the root (spec F01, D-F01-53, A-F01-31).
//!
//! Each credential is made here at run time from its prefix and a generated body, so that no
//! file of the repository holds one.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::Path;

use fire_state::attachment;
use fire_state::redact::FIRE_TOKEN_PREFIXES;
use fire_state::{
    OwnershipManifest, RecordFile, Redactor, RedactorConfig, RelPath, RunStore, Scrub, StateDir,
    StateLock,
};
use fire_types::attachment::{
    ActedBy, Attachment, AttachmentLogLine, AttachmentOp, Controller, ControllerPolicy, Labels,
};
use fire_types::{
    Approval, AttachmentId, Intent, JournalKind, JournalRecord, MachineId, OwnedKind,
    OwnershipChange, OwnershipRecord, PathKind, Plan, PlanId, RunKind, RunRecord, RunState,
    SafetyClass, Timestamp, UndoAction, UndoRecord,
};
use serde_json::{Value, json};

/// A body of `len` characters drawn from `alphabet`, different for each `seed`.
fn body(seed: u64, len: usize, alphabet: &[u8]) -> String {
    let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    (0..len)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            char::from(alphabet[usize::try_from(state % alphabet.len() as u64).unwrap()])
        })
        .collect()
}

/// One credential of each kind, with the part that must not be written even without its
/// prefix.
struct Credential {
    kind: &'static str,
    text: String,
    body: String,
}

fn credentials() -> Vec<Credential> {
    const HEX: &[u8] = b"0123456789abcdef";
    const KEY: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789";
    let kinds = ["admin", "launch", "session", "data-plane key", "controller"];
    let mut all: Vec<Credential> = FIRE_TOKEN_PREFIXES
        .iter()
        .zip(kinds)
        .zip(1_u64..)
        .map(|((prefix, kind), seed)| {
            let body = body(seed, 64, HEX);
            Credential {
                kind,
                text: format!("{prefix}{body}"),
                body,
            }
        })
        .collect();
    for (kind, prefix, seed) in [("provider key", "sk-", 11), ("hub token", "hf_", 12)] {
        let body = body(seed, 40, KEY);
        all.push(Credential {
            kind,
            text: format!("{prefix}{body}"),
            body,
        });
    }
    assert_eq!(all.len(), 7);
    all
}

/// A line a person or a program might write, holding every credential as free text.
fn line(credentials: &[Credential]) -> String {
    let mut text = String::from("pasted while asking for help:");
    for credential in credentials {
        text.push(' ');
        text.push_str(&credential.text);
        text.push(';');
    }
    text
}

/// Every file under `dir`, as text.
fn files(dir: &Path, out: &mut Vec<(String, String)>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            files(&path, out);
        } else {
            let text = String::from_utf8_lossy(&std::fs::read(&path).unwrap()).into_owned();
            out.push((path.display().to_string(), text));
        }
    }
}

fn attachment_with(note: &str) -> Attachment {
    let now = Timestamp::now();
    Attachment {
        schema_version: 1,
        attachment_id: AttachmentId::generate(),
        machine_id: MachineId::generate(),
        controller: Controller {
            name: note.to_owned(),
        },
        labels: Labels::from([("note".to_owned(), note.to_owned())]),
        policy: ControllerPolicy::default(),
        telemetry_to_controller: false,
        listen_extra: None,
        controller_token_sha256: "cd".repeat(32).parse().unwrap(),
        attached_at: now,
        changed_at: now,
        changed_by: ActedBy::Admin,
        revision: 1,
        extra: BTreeMap::from([("note".to_owned(), Value::String(note.to_owned()))]),
    }
}

/// A document at each level, one with free-text fields, a record file and the ownership manifest.
fn write_documents(dir: &StateDir, lock: &StateLock, note: &str) {
    let document = json!({ "note": note, "nested": [{ "note": note }] });
    dir.write_json(
        lock,
        &RelPath::new("secrets-level.json").unwrap(),
        &document,
        Scrub::Secrets,
    )
    .unwrap();
    dir.write_json(
        lock,
        &RelPath::new("identity-level.json").unwrap(),
        &document,
        Scrub::SecretsAndIdentity,
    )
    .unwrap();
    dir.write_json_fields(
        lock,
        &RelPath::new("fields.json").unwrap(),
        &document,
        &["note"],
    )
    .unwrap();
    RecordFile::new(dir, RelPath::new("records/notes.jsonl").unwrap())
        .append(lock, &document)
        .unwrap();
    let mut owned = OwnershipRecord::new(None, OwnedKind::File, note, OwnershipChange::Created);
    owned
        .detail
        .insert("note".to_owned(), Value::String(note.to_owned()));
    OwnershipManifest::new(dir).append(lock, &owned).unwrap();
}

/// A run created and saved, its plan replaced twice and approved, its journal and undo log.
fn write_run(dir: &StateDir, lock: &StateLock, note: &str) {
    let mut run = RunRecord::new(MachineId::generate(), RunKind::Setup, RunState::Welcome);
    run.constraints
        .insert("note".to_owned(), Value::String(note.to_owned()));
    let handle = RunStore::new(dir).create(lock, &run).unwrap();
    run.brain = Some(json!({ "answer": note }).as_object().unwrap().clone());
    handle.save(lock, &run).unwrap();
    let plan: Plan = serde_json::from_value(json!({
        "plan_id": PlanId::generate(),
        "run_id": run.run_id,
        "machine_id": run.machine_id,
        "kb_release": 1,
        "profile_hash": note,
        "intent": Intent::Balanced,
    }))
    .unwrap();
    handle.replace_plan(lock, &plan).unwrap();
    handle.replace_plan(lock, &plan).unwrap();
    let approval: Approval =
        serde_json::from_value(json!({ "by": "user", "at": "2026-11-18T10:00:00.000Z" })).unwrap();
    handle.approve_plan(lock, &approval).unwrap();
    let mut entry = JournalRecord::new(run.run_id, RunState::Execute, JournalKind::Note);
    entry.message = Some(note.to_owned());
    entry
        .outputs
        .insert("note".to_owned(), Value::String(note.to_owned()));
    handle.journal(lock).unwrap().append(entry).unwrap();
    handle
        .undo_log(lock)
        .unwrap()
        .append(UndoRecord {
            seq: 0,
            at: Timestamp::now(),
            run_id: run.run_id,
            journal_seq: 1,
            step: None,
            safety: SafetyClass::S1,
            action: UndoAction::RemovePath {
                path: note.to_owned(),
                kind: PathKind::File,
            },
            before: None,
        })
        .unwrap();
}

/// The attachment and its log.
fn write_attachment(dir: &StateDir, lock: &StateLock, note: &str) {
    let attached = attachment_with(note);
    attachment::write(dir, lock, &attached).unwrap();
    let mut logged = AttachmentLogLine::of(
        &attached,
        AttachmentOp::Attach,
        ActedBy::Admin,
        Timestamp::now(),
    );
    logged
        .extra
        .insert("note".to_owned(), Value::String(note.to_owned()));
    attachment::append(dir, lock, &logged).unwrap();
}

#[test]
fn no_credential_of_any_kind_reaches_a_file_through_any_writer() {
    let credentials = credentials();
    let note = line(&credentials);
    let root = tempfile::tempdir().unwrap();
    let dir = StateDir::with_redactor(
        root.path(),
        Redactor::new(RedactorConfig {
            home: Some("/home/sam".to_owned()),
            host: Some("sams-laptop".to_owned()),
            ..RedactorConfig::default()
        }),
    );
    let lock = StateLock::acquire(root.path(), "test", "0").unwrap();
    write_documents(&dir, &lock, &note);
    write_run(&dir, &lock, &note);
    write_attachment(&dir, &lock, &note);
    drop(lock);

    let mut written = Vec::new();
    files(root.path(), &mut written);
    // Every writer above left a file, and each still holds the rest of the line.
    let holding_the_line = written
        .iter()
        .filter(|(_, text)| text.contains("pasted while asking for help:"))
        .count();
    assert!(
        holding_the_line >= 12,
        "{holding_the_line} files hold the line"
    );
    for (path, text) in &written {
        for credential in &credentials {
            assert!(
                !text.contains(&credential.body),
                "{path} holds the {} credential",
                credential.kind
            );
        }
    }
}
