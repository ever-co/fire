// SPDX-License-Identifier: Apache-2.0
//! An instance's folder and what is kept in it (spec F10, §3.2 and D-F10-26).
//!
//! `services/<service_id>/` holds `service.json`, written at `register` and rewritten only by
//! a tuning that keeps a configuration of the instance (D-F10-61); `pid.json` while a process
//! runs; `logs/`; the folders the environment points at; and the secret's file where a
//! definition asks for one. `unregister` removes it whole.

use std::path::PathBuf;

use fire_state::{RelPath, Scrub, StateDir, StateError, StateLock};
use fire_types::ServiceId;
use fire_types::recipe::NameEnding;
use fire_types::service::{ContainerRecord, KeyFile, PidRecord, ServiceRecord};

/// The folder of the state root that holds one folder per instance.
const SERVICES: &str = "services";

fn inside(id: ServiceId, name: &str) -> RelPath {
    // An id is a prefix, an underscore and a ULID: always a valid path component.
    RelPath::new(&format!("{SERVICES}/{id}/{name}"))
        .unwrap_or_else(|_| unreachable!("an id is a valid path component"))
}

/// `services/<service_id>`.
pub(crate) fn folder(id: ServiceId) -> RelPath {
    RelPath::new(&format!("{SERVICES}/{id}"))
        .unwrap_or_else(|_| unreachable!("an id is a valid path component"))
}

/// `services/<service_id>/service.json`.
pub(crate) fn service_json(id: ServiceId) -> RelPath {
    inside(id, "service.json")
}

/// `services/<service_id>/pid.json`.
pub(crate) fn pid_json(id: ServiceId) -> RelPath {
    inside(id, "pid.json")
}

/// `services/<service_id>/logs/engine.log`: what the engine wrote.
pub(crate) fn engine_log(id: ServiceId) -> RelPath {
    inside(id, "logs/engine.log")
}

/// `services/<service_id>/logs/supervisor.log`: what Fire did to the instance, and why.
pub(crate) fn supervisor_log(id: ServiceId) -> RelPath {
    inside(id, "logs/supervisor.log")
}

/// What the name of the secret's file begins with, whatever it ends in.
const KEY_FILE: &str = "upstream.key";

/// `services/<service_id>/upstream.key`: the per-start secret, where a definition asks for
/// it as a file. One that states the file's form says how the name ends: `upstream.key.yaml`
/// (spec F10, D-F10-142).
pub(crate) fn key_file(id: ServiceId, form: Option<&KeyFile>) -> RelPath {
    let ending = form.map_or("", |form| form.name_ends.as_str());
    inside(id, &format!("{KEY_FILE}{ending}"))
}

/// The name, inside an instance's folder, of the folder its program may write.
pub(crate) const STATE: &str = "state";

/// `services/<service_id>/state`: the folder of the instance's own that its program may write,
/// kept across restarts and removed with the instance (spec F10, D-F10-122).
pub(crate) fn state_dir(id: ServiceId) -> RelPath {
    inside(id, STATE)
}

/// Every instance that has a record on disk, sorted by id. A folder whose name is not an id,
/// or whose record cannot be read, is left alone and not listed.
pub(crate) fn registered(dir: &StateDir) -> Vec<ServiceRecord> {
    let services = dir.root().join(SERVICES);
    let Ok(entries) = std::fs::read_dir(services) else {
        return Vec::new();
    };
    let mut ids: Vec<ServiceId> = entries
        .flatten()
        .filter_map(|entry| entry.file_name().to_str()?.parse().ok())
        .collect();
    ids.sort();
    ids.into_iter()
        .filter_map(|id| {
            let record: ServiceRecord = dir.read_json(&service_json(id)).ok()??;
            // A record that names another instance than its folder is not this instance's.
            (record.service_id == id).then_some(record)
        })
        .collect()
}

/// Writes `service.json`: at `register`, and again when a tuning keeps a configuration. The
/// folder and its `logs/` are made with it.
pub(crate) fn write_service(
    dir: &StateDir,
    lock: &StateLock,
    record: &ServiceRecord,
) -> Result<(), StateError> {
    let id = record.service_id;
    dir.ensure_dir(lock, &inside(id, "logs"))?;
    dir.write_json(lock, &service_json(id), record, Scrub::Secrets)
}

/// The `pid.json` of an instance. `None`: there is none, or it cannot be read.
pub(crate) fn read_pid(dir: &StateDir, id: ServiceId) -> Option<PidRecord> {
    dir.read_json(&pid_json(id)).ok()?
}

/// Writes `pid.json`, after the process exists: its id is not known before.
pub(crate) fn write_pid(
    dir: &StateDir,
    lock: &StateLock,
    id: ServiceId,
    record: &PidRecord,
) -> Result<(), StateError> {
    dir.write_json(lock, &pid_json(id), record, Scrub::Secrets)
}

/// Removes what exists only while a process runs: `pid.json` and the secret's file, whatever
/// its name ends in. The lock is asked for because this changes the state root.
pub(crate) fn clear_running(dir: &StateDir, _lock: &StateLock, id: ServiceId) {
    let _ = std::fs::remove_file(dir.path(&pid_json(id)));
    let Ok(entries) = std::fs::read_dir(dir.path(&folder(id))) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let ending = name.strip_prefix(KEY_FILE);
        if ending.is_some_and(|ending| ending.is_empty() || ending.parse::<NameEnding>().is_ok()) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// `services/<service_id>/container.json`: a container instance's record, in place of
/// `pid.json` (spec F10, D-F10-103).
pub(crate) fn container_json(id: ServiceId) -> RelPath {
    inside(id, "container.json")
}

/// Writes `container.json`, once the runtime says the container started.
pub(crate) fn write_container(
    dir: &StateDir,
    lock: &StateLock,
    id: ServiceId,
    record: &ContainerRecord,
) -> Result<(), StateError> {
    dir.write_json(lock, &container_json(id), record, Scrub::Secrets)
}

/// Removes what exists only while a container runs: `container.json` and the secret's file.
pub(crate) fn clear_container(dir: &StateDir, lock: &StateLock, id: ServiceId) {
    let _ = std::fs::remove_file(dir.path(&container_json(id)));
    clear_running(dir, lock, id);
}

/// Removes the instance's folder whole; one that is not there is removed already. A file the
/// engine that just ended, or another process, still holds open is waited for a moment on
/// Windows (`remove_folder`).
pub(crate) fn remove(dir: &StateDir, _lock: &StateLock, id: ServiceId) -> std::io::Result<()> {
    let folder: PathBuf = dir.path(&folder(id));
    fire_state::atomic::remove_folder(&folder)
}
