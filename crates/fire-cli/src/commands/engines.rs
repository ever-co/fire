// SPDX-License-Identifier: Apache-2.0
//! `fire engines verify [<service_id>]` (spec F15, D-F15-55, D-F15-56): every file of an
//! engine's manifest, by its SHA-256 — the whole check a start does not make.
//!
//! It reads files only: no lock, no server, nothing changed. The manifest is found above the
//! program as a start finds it, and the files are compared by `fire-engines`, the same reading
//! a start makes of them, made whole.

use std::fmt::Write as _;

use fire_engines::{Difference, Mismatch, manifest_above, verify_folder};
use fire_state::{Os, ProcessEnv, StateDir, StateError};
use fire_types::service::ServiceRecord;
use serde_json::{Value, json};

use crate::cli::{EnginesCommand, GlobalArgs};
use crate::exit::{CliError, ExitCode};
use crate::output::Report;

/// The folder of the state root that holds one folder per instance.
const SERVICES: &str = "services";

/// The state root, which has to be there.
fn root(global: &GlobalArgs) -> Result<std::path::PathBuf, CliError> {
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        Os::current(),
        &ProcessEnv,
    )?;
    if !fire_state::inspect(&resolved.root)?.initialised {
        return Err(StateError::NotInitialised {
            root: resolved.root,
        }
        .into());
    }
    Ok(resolved.root)
}

/// Every instance that has a record, sorted by id. A folder whose record cannot be read is
/// not an instance this command can say anything of.
fn registered(dir: &StateDir) -> Vec<ServiceRecord> {
    let Ok(entries) = std::fs::read_dir(dir.root().join(SERVICES)) else {
        return Vec::new();
    };
    let mut records: Vec<ServiceRecord> = entries
        .flatten()
        .filter_map(|entry| {
            let name = entry.file_name().into_string().ok()?;
            let path = fire_state::RelPath::new(&format!("{SERVICES}/{name}/service.json")).ok()?;
            let record: ServiceRecord = dir.read_json(&path).ok()??;
            (record.service_id.to_string() == name).then_some(record)
        })
        .collect();
    records.sort_by_key(|record| record.service_id);
    records
}

/// One difference, as the document says it.
fn difference(found: &Difference) -> Value {
    let mut said = json!({ "file": found.file });
    let why = match &found.why {
        None => "unreadable",
        Some(Mismatch::Missing) => "missing",
        Some(Mismatch::NotAFile) => "not_a_file",
        Some(Mismatch::Digest) => "digest",
        Some(Mismatch::NotALink) => "not_a_link",
        Some(Mismatch::LinkTarget) => "link_target",
        Some(Mismatch::Size { expected, found }) => {
            said["expected_bytes"] = json!(expected);
            said["found_bytes"] = json!(found);
            "size"
        }
    };
    said["why"] = json!(why);
    said
}

/// One instance, checked: its document, and how many files differ.
fn checked(dir: &StateDir, record: &ServiceRecord) -> (Value, usize) {
    let spec = &record.spec;
    let mut entry = json!({
        "service_id": record.service_id,
        "definition": spec.definition,
    });
    // A container's image is compared with its pin by its runtime at every start (spec F10,
    // D-F10-103), which this command does not ask.
    if spec.exec.container.is_some() {
        entry["kind"] = json!("container");
        entry["checked"] = json!(false);
        entry["differs"] = json!([]);
        return (entry, 0);
    }
    entry["kind"] = json!("program");
    entry["checked"] = json!(true);
    let Some((folder, _, manifest)) = manifest_above(dir, &spec.exec.bin) else {
        let folder = spec
            .exec
            .bin
            .rsplit_once('/')
            .map_or("", |(folder, _)| folder);
        entry["folder"] = json!(folder);
        entry["files"] = json!(0);
        entry["bytes"] = json!(0);
        entry["differs"] = json!([{ "file": fire_engines::MANIFEST, "why": "missing" }]);
        return (entry, 1);
    };
    let whole = verify_folder(dir, &folder, &manifest);
    entry["folder"] = json!(folder.as_str());
    entry["files"] = json!(whole.files);
    entry["bytes"] = json!(whole.bytes);
    entry["differs"] = whole.differs.iter().map(difference).collect();
    (entry, whole.differs.len())
}

/// The line a person reads of one instance, and one line per file that differs.
fn lines(entry: &Value, text: &mut String) {
    let id = entry["service_id"].as_str().unwrap_or_default();
    let definition = entry["definition"].as_str().unwrap_or_default();
    if entry["checked"] == json!(false) {
        let _ = writeln!(
            text,
            "{id} {definition}: a container, whose image its runtime compares with its pin at \
             every start"
        );
        return;
    }
    let differs = entry["differs"].as_array().map_or(0, Vec::len);
    let _ = writeln!(
        text,
        "{id} {definition}: {} files, {} read, {}",
        entry["files"],
        super::plan::gib(entry["bytes"].as_u64().unwrap_or(0)),
        if differs == 0 {
            "same".to_owned()
        } else {
            format!("{differs} differ")
        }
    );
    for found in entry["differs"].as_array().into_iter().flatten() {
        let file = found["file"].as_str().unwrap_or_default();
        let why = found["why"].as_str().unwrap_or_default();
        match (found.get("expected_bytes"), found.get("found_bytes")) {
            (Some(expected), Some(seen)) => {
                let _ = writeln!(text, "  {file}: {why} ({seen} bytes, not {expected})");
            }
            _ => {
                let _ = writeln!(text, "  {file}: {why}");
            }
        }
    }
}

/// `fire engines <command>`.
pub(crate) fn run(global: &GlobalArgs, command: &EnginesCommand) -> Result<Report, CliError> {
    match command {
        EnginesCommand::Verify { service_id } => verify(global, service_id.as_deref()),
    }
}

/// `fire engines verify [<service_id>]`.
fn verify(global: &GlobalArgs, service: Option<&str>) -> Result<Report, CliError> {
    let root = root(global)?;
    let dir = StateDir::new(&root);
    let mut records = registered(&dir);
    if let Some(wanted) = service {
        records.retain(|record| record.service_id.to_string() == wanted);
        if records.is_empty() {
            return Err(CliError {
                code: ExitCode::NotFound,
                message: format!("no instance `{wanted}` is registered on this state root"),
                holder_pid: None,
                reason: Some("NOT_FOUND"),
            });
        }
    }
    let mut engines = Vec::with_capacity(records.len());
    let mut differ = 0;
    let mut text = String::new();
    for record in &records {
        let (entry, differs) = checked(&dir, record);
        lines(&entry, &mut text);
        differ += differs;
        engines.push(entry);
    }
    if records.is_empty() {
        text.push_str("no engine is registered on this state root\n");
    }
    let mut document = json!({ "engines": engines });
    let mut code = ExitCode::Ok;
    if differ > 0 {
        document["reason"] = json!("MANIFEST_MISMATCH");
        code = ExitCode::ArtifactIntegrity;
    }
    Ok(Report::new(&document, text.trim_end().to_owned()).with_code(code))
}
