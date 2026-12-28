// SPDX-License-Identifier: Apache-2.0
//! `fire status` (spec F15, D-F15-17), in one-shot mode: what is set up on this machine, read
//! from the state root.
//!
//! It reads and never writes, and takes no lock. So it says what the files say and no more:
//! which instances are registered, which of them `active.json` names, and for each whether a
//! process is recorded for it by the Fire process that holds the state root now — which is
//! the only process that can own a running engine. Whether such an instance is ready, or was
//! started again too often, is known to its owner alone; a server that is asked will say it.

use std::fmt::Write as _;
use std::path::Path;

use fire_state::{LockStatus, Os, ProcessEnv, RelPath, RunStore, StateDir, StateError, StateLock};
use fire_types::confine::Confinement;
use fire_types::endpoint::ActiveConfig;
use fire_types::service::{PidRecord, ServiceRecord};
use fire_types::{KbRef, RunId, ServiceId};
use serde::Serialize;

use crate::cli::GlobalArgs;
use crate::commands::setup;
use crate::exit::{CliError, ExitCode};
use crate::output::Report;
use serde_json::{Value, json};

/// Where the instances are, relative to the state root (spec F10, §3.2).
const SERVICES: &str = "services";

/// The document `fire status --json` prints.
#[derive(Debug, Serialize)]
struct Status {
    root: String,
    /// Who holds the state root: only that process can own a running engine.
    lock: Lock,
    /// What is configured: `active.json`. Absent: nothing is set up.
    #[serde(skip_serializing_if = "Option::is_none")]
    active: Option<ActiveConfig>,
    /// Every registered instance, in the order of their ids.
    instances: Vec<Instance>,
    /// A setup that was interrupted and that `fire setup` would carry on.
    #[serde(skip_serializing_if = "Option::is_none")]
    interrupted_run: Option<RunId>,
    /// What the server that holds the state root says, when one does and it answered.
    #[serde(skip_serializing_if = "Option::is_none")]
    server: Option<Server>,
}

/// What a running server said of the engines it owns (spec F15, D-F15-25).
#[derive(Debug, Serialize)]
struct Server {
    /// Where it listens, on the loopback address.
    port: u16,
    /// What state the machine's setup is in, as the server says (`Status.state`): `setting_up`
    /// or `tuning` while it carries a run (spec F12, D-F12-90). Absent: it said no word.
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<String>,
    /// Every model that is set up, as its endpoint serves it: `serving`, or why not.
    models: Vec<Value>,
    /// The residency manager's view, as served: each slot's residency and state, and the
    /// ledger's devices (spec F15, D-F15-50). Absent: the server does not serve it.
    #[serde(skip_serializing_if = "Option::is_none")]
    residency: Option<Value>,
}

impl Server {
    /// What the server on `port` said in its status.
    fn said(port: u16, status: &Value) -> Self {
        Self {
            port,
            state: status["state"].as_str().map(str::to_owned),
            models: status["endpoint"]["models"]
                .as_array()
                .cloned()
                .unwrap_or_default(),
            residency: None,
        }
    }
}

#[derive(Debug, Serialize)]
struct Lock {
    state: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    holder_pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    purpose: Option<String>,
}

/// One registered instance.
#[derive(Debug, Serialize)]
struct Instance {
    service_id: ServiceId,
    slot: String,
    definition: KbRef,
    engine: KbRef,
    model: KbRef,
    /// The run that registered it, and the release it was registered under.
    run_id: RunId,
    kb_release: u64,
    /// Whether `active.json` names it.
    configured: bool,
    /// Whether the process that holds the state root has a process recorded for it.
    running: bool,
    /// Its state, as the server that owns it says. Absent: no server was asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    state: Option<String>,
    /// The engine's own process and loopback port, when it is running. For the person who
    /// runs the machine: it is never the contract of the model endpoint.
    #[serde(skip_serializing_if = "Option::is_none")]
    pid: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    port: Option<u16>,
    /// How its running process is confined, as the Fire that started it recorded what it
    /// applied (spec F10, D-F10-70). Absent: it is not running, or the record says nothing.
    #[serde(skip_serializing_if = "Option::is_none")]
    confinement: Option<Confinement>,
    /// The account its running process runs as, when that is not Fire's own, as the Fire that
    /// started it recorded (spec F19, D-F19-71). Absent: Fire's own account, or not running.
    #[serde(skip_serializing_if = "Option::is_none")]
    account: Option<String>,
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&std::fs::read(path).ok()?).ok()
}

/// Every instance the state root holds a record of, with the process recorded for it.
fn registered(root: &Path) -> Vec<(ServiceRecord, Option<PidRecord>)> {
    let Ok(folders) = std::fs::read_dir(root.join(SERVICES)) else {
        return Vec::new();
    };
    let mut found: Vec<(ServiceRecord, Option<PidRecord>)> = folders
        .filter_map(Result::ok)
        .filter_map(|folder| {
            let folder = folder.path();
            let record: ServiceRecord = read(&folder.join("service.json"))?;
            Some((record, read(&folder.join("pid.json"))))
        })
        .collect();
    found.sort_by_key(|(record, _)| record.service_id);
    found
}

/// `fire status`.
pub(crate) fn run(global: &GlobalArgs) -> Result<Report, CliError> {
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        Os::current(),
        &ProcessEnv,
    )?;
    let root = resolved.root;
    if !fire_state::inspect(&root)?.initialised {
        return Err(StateError::NotInitialised { root }.into());
    }
    let dir = StateDir::new(&root);
    let mut listening = None;
    let (lock, holder) = match StateLock::status(&root)? {
        LockStatus::Free => (
            Lock {
                state: "free",
                holder_pid: None,
                purpose: None,
            },
            None,
        ),
        LockStatus::Held(holder) => (
            {
                listening = holder.as_ref().and_then(|holder| holder.listening);
                Lock {
                    state: "held",
                    holder_pid: holder.as_ref().map(|holder| holder.pid),
                    purpose: holder.as_ref().map(|holder| holder.purpose.clone()),
                }
            },
            holder.map(|holder| holder.pid),
        ),
        LockStatus::Stale(holder) => (
            Lock {
                state: "stale",
                holder_pid: Some(holder.pid),
                purpose: Some(holder.purpose),
            },
            None,
        ),
    };
    let active: Option<ActiveConfig> = dir.read_json(&RelPath::new(setup::ACTIVE_FILE)?)?;
    let instances: Vec<Instance> = registered(&root)
        .into_iter()
        .map(|(record, process)| {
            // A process record left by a Fire that has ended is no running engine: an engine
            // is contained by the process that started it, and ends with it.
            let process = process.filter(|process| Some(process.fire_pid) == holder);
            Instance {
                service_id: record.service_id,
                configured: active.as_ref().is_some_and(|active| {
                    active
                        .slots
                        .iter()
                        .any(|slot| slot.service_id == record.service_id)
                }),
                slot: record.spec.slot,
                definition: record.spec.definition,
                engine: record.spec.engine,
                model: record.spec.model,
                run_id: record.run_id,
                kb_release: record.kb_release,
                running: process.is_some(),
                state: None,
                pid: process.as_ref().map(|process| process.pid),
                port: process.as_ref().map(|process| process.port),
                account: process.as_ref().and_then(|process| process.account.clone()),
                confinement: process.and_then(|process| process.confinement),
            }
        })
        .collect();
    let mut status = Status {
        root: root.display().to_string(),
        lock,
        active,
        instances,
        interrupted_run: setup::interrupted(&RunStore::new(&dir))?,
        server: None,
    };
    let mut exit = ExitCode::Ok;
    if let Some(port) = listening {
        // The server owns the engines and knows what the files cannot say. A server that
        // does not answer is said to be so, and the files' reading stands. The port is asked to
        // prove it is this root's server before it is sent the token (spec F15, D-F15-46): one
        // that cannot is sent nothing more, as if it did not answer.
        if let Some((said, services, residency)) = server_reading(port, &dir)? {
            for instance in &mut status.instances {
                instance.state = services["services"].as_array().and_then(|all| {
                    all.iter()
                        .find(|found| found["service_id"] == json!(instance.service_id))
                        .and_then(|found| found["state"].as_str().map(str::to_owned))
                });
            }
            let mut server = Server::said(port, &said);
            server.residency = residency;
            exit = exit_of(&server.models, &services);
            status.server = Some(server);
        }
    }
    let text = text_of(&status);
    Ok(Report::new(&status, text).with_code(exit))
}

/// The words the endpoint says a model is not serving with that are not a start that failed
/// (spec F12, D-F12-40): waiting, stopped, or not asked to start.
const NOT_A_FAILED_START: [&str; 6] = [
    "STARTING",
    "RESTARTING",
    "NOT_RUNNING",
    "DEGRADED",
    "NOT_REGISTERED",
    "ON_DEMAND",
];

/// What `fire status` exits with for what a server said (D-F15-17): 52 when an instance was
/// stopped after restarting too often, 50 when one failed to start; the document is printed
/// either way.
fn exit_of(models: &[Value], services: &Value) -> ExitCode {
    let degraded = services["services"]
        .as_array()
        .is_some_and(|all| all.iter().any(|found| found["state"] == "degraded"))
        || models.iter().any(|model| model["reason"] == "DEGRADED");
    let failed = models.iter().any(|model| {
        model["reason"]
            .as_str()
            .is_some_and(|reason| !NOT_A_FAILED_START.contains(&reason))
    });
    if degraded {
        ExitCode::EngineDegraded
    } else if failed {
        ExitCode::EngineStartFailed
    } else {
        ExitCode::Ok
    }
}

/// What a server says of its status, its services and — where its status names `residency`
/// (spec F12, D-F12-104) — its ledger.
type Reading = (Value, Value, Option<Value>);

/// What the server on `port` says of its status and its services, once it has proven that it
/// is this root's server (spec F15, D-F15-46), and its residency view where it serves one
/// (D-F15-50). `None`: it did not prove itself and was sent nothing more, or it did not answer
/// with the two documents.
fn server_reading(port: u16, dir: &StateDir) -> Result<Option<Reading>, CliError> {
    let token = fire_state::token::read(dir)?;
    if !crate::commands::open::proven(port, token.expose()) {
        return Ok(None);
    }
    let Some((status, services)) = ask(port, "/fire/v1/status", token.expose()).zip(ask(
        port,
        "/fire/v1/services",
        token.expose(),
    )) else {
        return Ok(None);
    };
    let residency = status["api_features"]
        .as_array()
        .is_some_and(|names| names.iter().any(|name| name == "residency"))
        .then(|| ask(port, "/fire/v1/residency", token.expose()))
        .flatten();
    Ok(Some((status, services, residency)))
}

/// One read of the server on the loopback address, with the admin token. `None`: it did not
/// answer, or not with a document. The token is in the request and in nothing else.
fn ask(port: u16, path: &str, token: &str) -> Option<Value> {
    // A `GET`: asked once more when it arrived too late (D-F15-60).
    let answer = crate::served::once_more_if_late(
        true,
        |answer: &fire_net::loopback::LoopbackResponse| answer.status,
        || {
            fire_net::loopback::ask(
                port,
                &fire_net::loopback::LoopbackRequest {
                    method: fire_net::loopback::LoopbackMethod::Get,
                    path,
                    bearer: Some(token),
                    content_type: None,
                    accept: Some("application/json"),
                    body: &[],
                },
                &fire_net::loopback::LoopbackLimits {
                    connect: std::time::Duration::from_secs(2),
                    total: std::time::Duration::from_secs(10),
                    body_bytes: 1 << 20,
                },
            )
        },
    )
    .ok()?;
    (answer.status == 200)
        .then(|| serde_json::from_slice(&answer.body).ok())
        .flatten()
}

/// What a model's line says of whether it is served (spec F12, D-F12-120): a model loaded on
/// demand that nobody has asked for yet is not loaded, and a request loads it — which is said so,
/// not as a model that is not served. `budgeted`: whether the ledger has a budget to load it in,
/// `None` when the server does not say.
fn serving_words(model: &Value, budgeted: Option<bool>) -> String {
    if model["serving"] == true {
        return "serving".to_owned();
    }
    match model["reason"].as_str() {
        Some(reason @ "ON_DEMAND") if budgeted == Some(true) => {
            format!("not loaded: the first request for it loads it ({reason})")
        }
        reason => format!("not serving: {}", reason.unwrap_or("not said")),
    }
}

/// The ledger's lines (D-F15-50): one per instance, then one per device.
fn residency_lines(text: &mut String, residency: &Value) {
    let _ = writeln!(
        text,
        "residency:   {}",
        residency["idle_unload_s"].as_u64().map_or_else(
            || "an idle model is not unloaded".to_owned(),
            |idle| format!("a model loaded on demand is unloaded after {idle} s idle")
        )
    );
    for instance in residency["instances"].as_array().into_iter().flatten() {
        let _ = writeln!(
            text,
            "  {}",
            crate::commands::models::instance_line(instance)
        );
    }
    let devices = residency["devices"].as_array().cloned().unwrap_or_default();
    if devices.is_empty() {
        let _ = writeln!(
            text,
            "  no budget: the configuration was published before models were loaded on demand"
        );
    }
    for device in &devices {
        let _ = writeln!(text, "  {}", crate::commands::models::device_line(device));
    }
}

/// The lines of one instance: what it is, whether it runs, and how it is confined.
fn instance_lines(text: &mut String, instance: &Instance) {
    let running = match (instance.pid, instance.port) {
        (Some(pid), Some(port)) if instance.running => {
            format!("running at 127.0.0.1:{port} (process {pid})")
        }
        _ => "not running".to_owned(),
    };
    let running = instance
        .state
        .as_ref()
        .map_or(running.clone(), |state| format!("{state}, {running}"));
    let _ = writeln!(
        text,
        "  {}  {}  {}  {running}{}",
        instance.service_id,
        instance.slot,
        instance.definition,
        if instance.configured {
            ""
        } else {
            "  (not the one that is set up)"
        }
    );
    if instance.running {
        // A fact the running Fire wrote down, never a guess: an older record says nothing.
        let _ = writeln!(
            text,
            "    confined:  {}",
            instance
                .confinement
                .as_ref()
                .map_or_else(|| "not recorded".to_owned(), Confinement::line)
        );
        let _ = writeln!(
            text,
            "    runs as:   {}",
            instance.account.as_deref().unwrap_or("Fire's own account")
        );
    }
}

fn text_of(status: &Status) -> String {
    let mut text = String::new();
    let _ = writeln!(text, "state root:  {}", status.root);
    let _ = writeln!(
        text,
        "lock:        {}",
        match (&status.lock.holder_pid, status.lock.state) {
            (Some(pid), "held") => format!(
                "held by process {pid} ({})",
                status
                    .lock
                    .purpose
                    .as_deref()
                    .unwrap_or("no purpose stated")
            ),
            (Some(pid), "stale") => format!("free; process {pid} held it last and has ended"),
            (_, state) => state.to_owned(),
        }
    );
    match &status.active {
        Some(active) if !active.slots.is_empty() => {
            for slot in &active.slots {
                let _ = writeln!(
                    text,
                    "set up:      {} — {} on {}, instance {}, by runs/{}",
                    slot.slot, slot.model, slot.engine, slot.service_id, active.run_id
                );
            }
        }
        _ => {
            let _ = writeln!(
                text,
                "set up:      nothing: `fire setup` sets this machine up"
            );
        }
    }
    if status.instances.is_empty() {
        let _ = writeln!(text, "instances:   none is registered");
    } else {
        let _ = writeln!(text, "instances:");
    }
    for instance in &status.instances {
        instance_lines(&mut text, instance);
    }
    if let Some(server) = &status.server {
        let _ = writeln!(
            text,
            "server:      the local API at 127.0.0.1:{}{}",
            server.port,
            server
                .state
                .as_ref()
                .map(|state| format!(", {}", state.replace('_', " ")))
                .unwrap_or_default()
        );
        // Whether the ledger has a budget to load a model on demand in; unknown from a server
        // that serves no view of it.
        let budgeted = server.residency.as_ref().map(|residency| {
            residency["devices"]
                .as_array()
                .is_some_and(|devices| !devices.is_empty())
        });
        for model in &server.models {
            let _ = writeln!(
                text,
                "  {}  {}  {}",
                model["slot"].as_str().unwrap_or_default(),
                model["model"].as_str().unwrap_or_default(),
                serving_words(model, budgeted)
            );
        }
        if let Some(residency) = &server.residency {
            residency_lines(&mut text, residency);
        }
    }
    if let Some(run) = &status.interrupted_run {
        let _ = writeln!(
            text,
            "interrupted: runs/{run} is a setup that was not finished: `fire setup` carries it on"
        );
    }
    text.trim_end().to_owned()
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use serde_json::json;

    use super::{Instance, exit_of, instance_lines, serving_words};
    use crate::exit::ExitCode;

    /// F19's A-F19-33 (D-F19-71): a running instance says the account it runs as — the engines'
    /// account as its record names it, in the document and the text, or Fire's own account when
    /// the record names none; one that does not run says nothing of an account.
    #[test]
    fn a_running_instance_says_the_account_it_runs_as() {
        let instance = |account: Option<&str>, running: bool| Instance {
            service_id: fire_types::ServiceId::generate(),
            slot: "text".to_owned(),
            definition: "service.example".into(),
            engine: "engine.example".into(),
            model: "model.example".into(),
            run_id: fire_types::RunId::generate(),
            kb_release: 1,
            configured: true,
            running,
            state: None,
            pid: running.then_some(4242),
            port: running.then_some(41000),
            confinement: None,
            account: account.map(str::to_owned),
        };
        let lines = |instance: &Instance| {
            let mut text = String::new();
            instance_lines(&mut text, instance);
            text
        };
        let engines = instance(Some("ever-fire"), true);
        assert!(
            lines(&engines).contains("    runs as:   ever-fire"),
            "{}",
            lines(&engines)
        );
        assert_eq!(
            serde_json::to_value(&engines).unwrap()["account"],
            "ever-fire"
        );
        let own = instance(None, true);
        assert!(
            lines(&own).contains("    runs as:   Fire's own account"),
            "{}",
            lines(&own)
        );
        assert!(serde_json::to_value(&own).unwrap().get("account").is_none());
        assert!(!lines(&instance(None, false)).contains("runs as"));
    }

    #[test]
    fn a_model_loaded_on_demand_is_said_to_be_loaded_by_its_first_request() {
        let model = |serving: bool, reason: Option<&str>| json!({ "slot": "stt", "model": "model.example", "serving": serving, "reason": reason });
        assert_eq!(serving_words(&model(true, None), Some(true)), "serving");
        assert_eq!(
            serving_words(&model(false, Some("ON_DEMAND")), Some(true)),
            "not loaded: the first request for it loads it (ON_DEMAND)"
        );
        // Without a budget nothing is loaded on demand; a server that says nothing of its
        // ledger is not guessed at.
        for budgeted in [Some(false), None] {
            assert_eq!(
                serving_words(&model(false, Some("ON_DEMAND")), budgeted),
                "not serving: ON_DEMAND"
            );
        }
        assert_eq!(
            serving_words(&model(false, Some("EXITED_BEFORE_READY")), Some(true)),
            "not serving: EXITED_BEFORE_READY"
        );
    }

    #[test]
    fn a_degraded_instance_exits_52_and_a_failed_start_50() {
        let none = json!({ "services": [] });
        let model = |serving: bool, reason: Option<&str>| json!({ "slot": "text", "model": "model.example", "serving": serving, "reason": reason });
        assert_eq!(exit_of(&[model(true, None)], &none), ExitCode::Ok);
        for waiting in [
            "STARTING",
            "RESTARTING",
            "NOT_RUNNING",
            "ON_DEMAND",
            "NOT_REGISTERED",
        ] {
            assert_eq!(exit_of(&[model(false, Some(waiting))], &none), ExitCode::Ok);
        }
        assert_eq!(
            exit_of(&[model(false, Some("EXITED_BEFORE_READY"))], &none),
            ExitCode::EngineStartFailed
        );
        assert_eq!(
            exit_of(&[model(false, Some("DEGRADED"))], &none),
            ExitCode::EngineDegraded
        );
        let degraded = json!({ "services": [{ "service_id": "svc_x", "state": "degraded" }] });
        assert_eq!(
            exit_of(&[model(true, None)], &degraded),
            ExitCode::EngineDegraded
        );
    }
}
