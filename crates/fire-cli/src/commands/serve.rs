// SPDX-License-Identifier: Apache-2.0
//! `fire serve` — the local API on the loopback address (spec F12, D-F12-25).
//!
//! The command works out the state root and the port, binds the loopback address, hands the
//! listener to `fire-server` with what this build is, prints one line saying where the server
//! listens and what its model endpoint serves, and serves until the process is stopped.
//! Everything that protects the API — the loopback address, the token on every request, the
//! checks, the limits — is the server's, and none of it has a flag here.
//!
//! What the command adds of its own is the one thing the server crate must not be able to do:
//! it owns the engines (D-F12-39, in [`engines`]). When `active.json` names a slot, the
//! command takes the state root's lock with the purpose `serve`, starts what is configured,
//! and keeps both until the process ends. When nothing is configured — a normal state — it
//! takes no lock and starts nothing: `fire plan` in another terminal can still take the lock,
//! and the server serves what it wrote (D-F12-42).

mod engines;
mod host;
mod slot;
mod telemetry;

use std::io::Write as _;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use fire_router::{Backends, Router};
use fire_server::{
    ApiError, BuildInfo, DataPlane, ErrorClass, Limits, Reason, RequestLog, RequestSummary, Server,
    ServerConfig,
};
use fire_state::{Os, ProcessEnv, RelPath, StateDir, StateError, layout};
use fire_types::endpoint::ActiveConfig;
use fire_types::{Config, InstallScope};
use serde::Serialize;

use self::engines::SlotReport;
pub(crate) use self::host::Development;
use self::host::ServeHost;
use self::slot::EngineSlot;

use crate::build_info;
use crate::cli::GlobalArgs;
use crate::exit::{CliError, ExitCode};
use crate::output::{self, Report};

/// The document `fire serve --json` prints once it listens.
///
/// It says where the token file is and never what it holds.
#[derive(Debug, Serialize)]
struct ServeReport {
    listening: bool,
    address: &'static str,
    port: u16,
    base_url: String,
    pid: u32,
    root: String,
    /// Whether the control plane can change anything: `false`, the setup page writes through it.
    read_only: bool,
    /// Where the model endpoint is. It is there whether or not a model is set up, and says
    /// which of the two in each answer.
    endpoint: String,
    /// Every slot `active.json` names, with whether its engine is serving. Empty: nothing is
    /// set up.
    engines: Vec<SlotReport>,
}

/// What the first line says of the model endpoint (D-F12-43, amended by D-F12-120): the
/// models it serves now, the models a request loads when it first asks for them, and each model
/// it does not serve with why. `budgeted`: the configuration gives the ledger a budget, without
/// which nothing is loaded on demand (spec F11, D-F11-52).
fn endpoint_words(endpoint: &str, slots: &[SlotReport], budgeted: bool) -> String {
    if slots.is_empty() {
        return format!(
            "the model endpoint at {endpoint} has no model set up and says so to every request"
        );
    }
    let on_demand = |slot: &&SlotReport| slot.reason.as_deref() == Some(engines::ON_DEMAND);
    let serving: Vec<&str> = slots
        .iter()
        .filter(|slot| slot.reason.is_none())
        .map(|slot| slot.model.as_str())
        .collect();
    let loaded_when_asked: Vec<&str> = slots
        .iter()
        .filter(|slot| budgeted && on_demand(slot))
        .map(|slot| slot.model.as_str())
        .collect();
    let mut parts = Vec::new();
    if !serving.is_empty() {
        parts.push(format!("serves {}", listed(&serving)));
    }
    if !loaded_when_asked.is_empty() {
        parts.push(format!(
            "loads {} when a request first asks for {}",
            listed(&loaded_when_asked),
            if loaded_when_asked.len() == 1 {
                "it"
            } else {
                "each"
            }
        ));
    }
    for slot in slots {
        match slot.reason.as_deref() {
            None => {}
            Some(engines::ON_DEMAND) if budgeted => {}
            Some(engines::ON_DEMAND) => parts.push(format!(
                "does not serve {} ({}: the configuration gives no memory budget to load it in)",
                slot.model,
                engines::ON_DEMAND
            )),
            Some(reason) => parts.push(format!("does not serve {} ({reason})", slot.model)),
        }
    }
    format!("the model endpoint at {endpoint} {}", parts.join("; "))
}

/// `a`, `a and b`, `a, b and c`.
fn listed(models: &[&str]) -> String {
    match models {
        [] => String::new(),
        [one] => (*one).to_owned(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// How often a service whose root another process holds looks again (spec F17, D-F17-34).
const SERVICE_WAIT: Duration = Duration::from_secs(10);

/// `fire serve --service` (spec F17, D-F17-34): the same server, with no prompt, its first line
/// and its last in `logs/serve.log` under the state root, and a lock held by another process
/// waited for instead of an exit, so a `fire serve` started by hand and the service never fight.
/// A failure no restart can mend — no state root (3), a newer or corrupt one (5), no access
/// (6) — is logged and the process exits 0, so no service manager restarts it in a loop.
pub(crate) fn run_as_service(
    global: &GlobalArgs,
    port: Option<u16>,
    log_requests: bool,
) -> Result<(), CliError> {
    let root = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(InstallScope::from),
        Os::current(),
        &ProcessEnv,
    )?
    .root;
    let log = |line: &str| {
        let _ = fire_update::service::log::append(&root, line);
    };
    let mut said = false;
    while let Ok(fire_state::LockStatus::Held(holder)) = fire_state::StateLock::status(&root) {
        if !said {
            let pid = holder.map_or_else(
                || "another process".to_owned(),
                |h| format!("process {}", h.pid),
            );
            log(&format!(
                "{} the state root is held by {pid}; the service waits for it, looking every {}                  seconds",
                fire_types::Timestamp::now(),
                SERVICE_WAIT.as_secs()
            ));
            said = true;
        }
        std::thread::sleep(SERVICE_WAIT);
    }
    match run(
        global,
        port,
        log_requests,
        false,
        Development::default(),
        Some(&root),
    ) {
        Ok(()) => Ok(()),
        Err(error) => {
            let document = serde_json::json!({ "error": {
                "code": error.code.name(),
                "exit_code": error.code.number(),
                "message": error.message,
                "reason": error.reason,
            }});
            log(&document.to_string());
            if fire_update::service::log::UNMENDABLE.contains(&error.code.number()) {
                // Said in the log, which `fire service status` reads; the manager sees a clean
                // exit and does not start it again.
                Ok(())
            } else {
                Err(error)
            }
        }
    }
}

/// What the server of `fire serve` is: its root, its port, this build, its limits, its log.
fn server_config(root: &std::path::Path, port: u16, log_requests: bool) -> ServerConfig {
    ServerConfig {
        root: root.to_path_buf(),
        port,
        build: BuildInfo {
            version: build_info::VERSION.to_owned(),
            commit: build_info::COMMIT.to_owned(),
            target: build_info::TARGET.to_owned(),
            profile: build_info::PROFILE.to_owned(),
            channel: build_info::channel(),
        },
        limits: Limits::default(),
        log: log_requests.then(request_log),
    }
}

/// `fire serve`: binds the loopback address, says so, and serves until the process is stopped.
/// `service_log`: the root of a service, whose log gets the first line too.
pub(crate) fn run(
    global: &GlobalArgs,
    port: Option<u16>,
    log_requests: bool,
    open: bool,
    development: Development,
    service_log: Option<&std::path::Path>,
) -> Result<(), CliError> {
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(InstallScope::from),
        Os::current(),
        &ProcessEnv,
    )?;
    let root = resolved.root;
    if !fire_state::inspect(&root)?.initialised {
        // `--open` is the first run: the person asked for the setup page, and the root is what
        // the page needs, so it is made as `fire state init` makes it (spec F12, D-F12-55).
        if !open {
            return Err(StateError::NotInitialised { root }.into());
        }
        crate::commands::state::init(global)?;
    }
    trusted_for(&root, &development)?;
    // Recorded card readings, read before anything is served: a folder that holds none is the
    // person's mistake, said now (spec F18, D-F18-48).
    let replay = development
        .telemetry_replay
        .as_deref()
        .map(fire_probe::cards::Replay::open)
        .transpose()
        .map_err(|error| {
            CliError::usage(format!(
                "--telemetry-replay: the folder cannot be read: {error}"
            ))
        })?;

    // The settings' address is read so that it can be refused: only its port is ever used, and
    // a `--port` does not excuse a settings file that asks for a network address.
    let settings: Config = StateDir::new(&root)
        .read_json(&RelPath::new(layout::files::CONFIG)?)?
        .unwrap_or_default();
    let settings_port = fire_server::port_from_settings(&settings.listen)?;
    let port = port.unwrap_or(settings_port);
    let active: Option<ActiveConfig> =
        StateDir::new(&root).read_json(&RelPath::new(layout::files::ACTIVE)?)?;

    let listener = listen(port)?;

    // From here on an interrupt, a termination signal and a closing console set a flag
    // instead of ending the process: the engines are stopped in order below (D-F12-50).
    let asked = fire_engines::interrupt::watch().map_err(|_| ApiError::failed())?;

    // The engines, when something is configured: the lock is taken there, with the port this
    // server listens on — `fire status` asks it there — so that a root another command holds is
    // refused with that command's own error, and is this process's from then on. Nothing
    // configured: no lock until the page first writes, and an endpoint that says so.
    let bound = listener.local_addr().map_or(port, |address| address.port());
    let engines = EngineSlot::start(&root, bound, active.as_ref(), asked)?;
    let slots: Vec<SlotReport> = engines.slots();
    let budgeted = active
        .as_ref()
        .is_some_and(|active| !active.devices.is_empty());

    let server = Server::bind_on(listener, server_config(&root, port, log_requests))?;
    // What this run keeps of itself: samples, the endpoint's requests per minute, the events
    // (spec F18, D-F18-2 … D-F18-5).
    let kept = Arc::new(telemetry::LiveTelemetry::new());
    // The jobs of this root are kept under it (spec F11, D-F11-47); a run's own endpoint
    // keeps none.
    let router = Arc::new(
        Router::new(
            active,
            Arc::clone(&engines) as Arc<dyn Backends>,
            fire_router::Limits::default(),
        )
        .with_jobs(&root)
        // Each request's timing, counted into its model's minute (spec F18, `AR-F11-40`).
        .with_sink(kept.sink()),
    );
    engines.attach(Arc::clone(&router));
    let server = server.with_data_plane(DataPlane {
        router,
        // A key of a run's own is a run's; `fire serve` has no run.
        run_key: None,
        engines: Arc::clone(&engines) as Arc<dyn fire_server::Engines>,
    });
    // The command that owns the run, which the page's writes are handed to (spec F12, D-F12-57).
    let host = Arc::new(ServeHost::new(
        &root,
        server.port(),
        server.events(),
        development,
        Arc::clone(&engines),
    ));
    let server = server.with_host(Arc::clone(&host) as Arc<dyn fire_server::Host>);
    let (server, sampling) = telemetry::start(server, &root, &kept, &engines, replay);

    let base_url = format!("http://127.0.0.1:{}/fire/v1", server.port());
    let endpoint = format!("http://127.0.0.1:{}/v1", server.port());
    let document = ServeReport {
        listening: true,
        address: "127.0.0.1",
        port: server.port(),
        base_url: base_url.clone(),
        pid: std::process::id(),
        root: root.display().to_string(),
        read_only: false,
        endpoint: endpoint.clone(),
        engines: slots,
    };
    let line = format!(
        "listening on {base_url} (process {}); the setup page writes through it; every request \
         needs the token in {}; {}",
        document.pid,
        root.join(layout::files::ADMIN_TOKEN).display(),
        endpoint_words(&endpoint, &document.engines, budgeted)
    );
    // Printed once the socket is bound and every configured start has ended one way or the
    // other, so that whoever started the command can act on it — and flushed with it, so that
    // a pipe or a file has the line while the server runs, not when it ends
    // (`the_ready_line_arrives_through_a_pipe_while_serve_runs`). Every line after it goes to
    // standard error, which is not buffered.
    let report = Report::new(&document, line);
    if let Some(root) = service_log {
        let _ = fire_update::service::log::append(root, &report.json.to_string());
    }
    output::print_report(global.json, &report);
    // A run that waits for a restart the controller made is carried on now, after the ready line
    // (spec F19, D-F19-16): Fire's service is what starts this server at boot.
    host.carry_waiting_on();

    let outcome = serve_until_asked(
        server,
        (&engines, &host),
        asked,
        open.then_some(global.json),
    );
    sampling.stop();
    outcome?;
    Ok(())
}

/// What `fire serve --open --json` prints after its first document when no browser could be
/// started (spec F12, D-F12-76): the address, once.
#[derive(Debug, Serialize)]
struct NotOpened {
    opened: bool,
    address: String,
    expires_in_s: u64,
}

/// Opens the page of `serving` in the browser with a launch token this process mints itself
/// (D-F12-54, D-F12-76). When no browser can be started the address is printed, once: the one
/// line of the output that holds a token.
fn open_the_page(serving: &fire_server::ServerHandle, json: bool) {
    let Ok(launch) = serving.launch_token() else {
        let mut stderr = std::io::stderr().lock();
        let _ = writeln!(
            stderr,
            "fire: no launch token could be made; run `fire open`"
        );
        return;
    };
    let address = crate::opener::address(serving.port(), &launch.launch_token);
    if crate::opener::this_process().open(&address) {
        return;
    }
    if json {
        output::print_report(
            true,
            &Report::new(
                &NotOpened {
                    opened: false,
                    address,
                    expires_in_s: launch.expires_in_s,
                },
                String::new(),
            ),
        );
    } else {
        output::print_out(&crate::opener::by_hand(&address));
    }
}

/// The development flags of D-F12-59, refused as usage before the server binds unless the synced
/// release is trusted for development — or, on a root with no release yet, unless `--kb-keys` is
/// given beside them, so that the release the page syncs is the development one they need.
fn trusted_for(root: &std::path::Path, development: &Development) -> Result<(), CliError> {
    if development.kb_keys.is_some() && development.kb_source.is_none() {
        return Err(CliError::usage(
            "--kb-keys is only accepted with --kb-source: it trusts one local bundle for \
             development (spec F03, D-F03-13)",
        ));
    }
    let asks = development.artifact_source.is_some()
        || development.os_standin.is_some()
        || development.profile.is_some()
        || development.download_rate.is_some()
        || development.telemetry_replay.is_some();
    if !asks {
        return Ok(());
    }
    let kb = fire_kb::Kb::open(root)?;
    let trusted = match kb.current() {
        Some(current) => current.trust == fire_types::kb::TrustLevel::Development,
        None => development.kb_keys.is_some(),
    };
    if trusted {
        Ok(())
    } else {
        Err(CliError::usage(
            "--artifact-source, --os-standin, --profile, --download-rate and --telemetry-replay \
             are accepted only when the synced release of the knowledge base is one trusted for \
             development, or — before any release is synced — beside --kb-keys",
        ))
    }
}

/// Binds the loopback address at `port`, exclusively (spec F10, D-F10-13): no second socket
/// can be bound beside it and take its connections. It is bound before anything else is
/// done, so that a port another program holds is refused before any engine is started.
fn listen(port: u16) -> Result<std::net::TcpListener, ApiError> {
    fire_engines::net::loopback_listener(port).map_err(|error| {
        ApiError::refused(match error.kind() {
            std::io::ErrorKind::AddrInUse => Reason::AddressInUse,
            _ => Reason::BindFailed,
        })
    })
}

/// Serves until the process is asked to end, and then ends in order (D-F12-50): a run the
/// server carries is cancelled by the same request to end and is waited for (D-F12-84); no new
/// connection is accepted and every stream is ended; every engine is asked to stop, given its
/// grace and ended for certain, by the thread that started it; and the process exits by itself.
fn serve_until_asked(
    server: Server,
    (engines, host): (&EngineSlot, &ServeHost),
    asked: &std::sync::atomic::AtomicBool,
    open: Option<bool>,
) -> Result<(), ApiError> {
    let serving = server.spawn().map_err(|_| ApiError::failed())?;
    if let Some(json) = open {
        open_the_page(&serving, json);
    }
    while !asked.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(50));
    }
    // The run in hand reads the same flag as its cancel: it ends `CANCELLED`, after its
    // supervisor stopped what it started, and the slot starts nothing again meanwhile.
    host.until_carried();
    serving.stop();
    engines.stop();
    fire_engines::interrupt::finished();
    Ok(())
}

/// One line per request on standard error.
///
/// A summary has no field that could hold a header, a path as it was sent or a query — the
/// server builds it from its own words only — so a line cannot hold a token (spec F12, D-F12-13).
fn request_log() -> RequestLog {
    Box::new(|summary: &RequestSummary| {
        let mut stderr = std::io::stderr().lock();
        let _ = writeln!(stderr, "fire: {summary}");
    })
}

/// The exit code for one of the server's error classes.
///
/// The classes a request is refused with (41 to 45, and 47) are answers to a client and are
/// never what starting the server fails with; they have no exit code in this binary until a
/// command of it is that client (spec F15, M2; spec F12, D-F12-70).
const fn exit_code(class: ErrorClass) -> ExitCode {
    match class {
        ErrorClass::ApprovalNeeded => ExitCode::ApprovalNeeded,
        ErrorClass::Usage => ExitCode::Usage,
        ErrorClass::StateNotInitialised => ExitCode::StateNotInitialised,
        ErrorClass::StateLocked => ExitCode::StateLocked,
        ErrorClass::StateUnsupported => ExitCode::StateUnsupported,
        ErrorClass::PermissionDenied => ExitCode::PermissionDenied,
        ErrorClass::UnsupportedPlatform => ExitCode::UnsupportedPlatform,
        ErrorClass::KbNotSynced => ExitCode::KbNotSynced,
        ErrorClass::KbIntegrity => ExitCode::KbIntegrity,
        ErrorClass::KbUnavailable => ExitCode::KbUnavailable,
        ErrorClass::ListenFailed => ExitCode::ListenFailed,
        ErrorClass::Failed
        | ErrorClass::Unauthorised
        | ErrorClass::Forbidden
        | ErrorClass::BadRequest
        | ErrorClass::NotFound
        | ErrorClass::Overloaded => ExitCode::Failed,
        ErrorClass::Conflict => ExitCode::Conflict,
    }
}

impl From<ApiError> for CliError {
    fn from(error: ApiError) -> Self {
        Self {
            code: exit_code(error.class()),
            message: error.message().to_owned(),
            holder_pid: error.holder_pid(),
            reason: error.reason(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_class_the_server_and_the_command_line_both_name_has_one_number() {
        for class in ErrorClass::ALL {
            let exit = exit_code(class);
            if exit == ExitCode::Failed {
                continue;
            }
            assert_eq!(exit.number(), class.number(), "{}", class.name());
            assert_eq!(exit.name(), class.name());
        }
        assert_eq!(ExitCode::ListenFailed.number(), 46);
        assert_eq!(ExitCode::ListenFailed.name(), "listen_failed");
    }

    #[test]
    fn the_first_line_says_what_the_endpoint_serves_and_what_it_does_not() {
        let endpoint = "http://127.0.0.1:1/v1";
        for budgeted in [true, false] {
            assert_eq!(
                endpoint_words(endpoint, &[], budgeted),
                "the model endpoint at http://127.0.0.1:1/v1 has no model set up and says so to \
                 every request"
            );
        }
        let slot = |model: &str, reason: Option<&str>| SlotReport {
            slot: "text".to_owned(),
            model: model.to_owned(),
            service_id: fire_types::ServiceId::generate(),
            resident: reason != Some(engines::ON_DEMAND),
            serving: reason.is_none(),
            reason: reason.map(str::to_owned),
            untested: None,
        };
        assert_eq!(
            endpoint_words(
                endpoint,
                &[
                    slot("model.one", None),
                    slot("model.two", Some("EXITED_BEFORE_READY"))
                ],
                true
            ),
            "the model endpoint at http://127.0.0.1:1/v1 serves model.one; does not serve \
             model.two (EXITED_BEFORE_READY)"
        );
    }

    /// D-F12-120 (finding E of M6's path test): a model loaded on demand is served — a request
    /// loads it — and the line says so rather than that it is not served.
    #[test]
    fn the_first_line_says_a_model_loaded_on_demand_is_loaded_when_asked() {
        let endpoint = "http://127.0.0.1:1/v1";
        let slot = |model: &str, reason: Option<&str>| SlotReport {
            slot: "text".to_owned(),
            model: model.to_owned(),
            service_id: fire_types::ServiceId::generate(),
            resident: reason != Some(engines::ON_DEMAND),
            serving: reason.is_none(),
            reason: reason.map(str::to_owned),
            untested: None,
        };
        // The path test's four slots, in the configuration's order.
        let four = [
            slot("model.embed", Some(engines::ON_DEMAND)),
            slot("model.stt", Some(engines::ON_DEMAND)),
            slot("model.tts", Some(engines::ON_DEMAND)),
            slot("model.text", None),
        ];
        assert_eq!(
            endpoint_words(endpoint, &four, true),
            "the model endpoint at http://127.0.0.1:1/v1 serves model.text; loads model.embed, \
             model.stt and model.tts when a request first asks for each"
        );
        // One on demand, and a start that failed beside it.
        assert_eq!(
            endpoint_words(
                endpoint,
                &[
                    slot("model.text", Some("EXITED_BEFORE_READY")),
                    slot("model.stt", Some(engines::ON_DEMAND)),
                    slot("model.gone", Some("NOT_REGISTERED")),
                ],
                true
            ),
            "the model endpoint at http://127.0.0.1:1/v1 loads model.stt when a request first \
             asks for it; does not serve model.text (EXITED_BEFORE_READY); does not serve \
             model.gone (NOT_REGISTERED)"
        );
        // A configuration with no budget loads nothing on demand (spec F11, D-F11-52): there
        // the model is not served, and the line says why.
        assert_eq!(
            endpoint_words(
                endpoint,
                &[
                    slot("model.text", None),
                    slot("model.stt", Some(engines::ON_DEMAND))
                ],
                false
            ),
            "the model endpoint at http://127.0.0.1:1/v1 serves model.text; does not serve \
             model.stt (ON_DEMAND: the configuration gives no memory budget to load it in)"
        );
        assert_eq!(listed(&["a", "b"]), "a and b");
    }

    #[test]
    fn a_refusal_to_listen_keeps_its_reason() {
        let error = CliError::from(fire_server::port_from_settings("0.0.0.0:3473").unwrap_err());
        assert_eq!(error.code, ExitCode::ListenFailed);
        assert_eq!(error.reason, Some("NOT_LOOPBACK"));
        assert!(error.message.contains("loopback"));
    }
}
