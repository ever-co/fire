// SPDX-License-Identifier: Apache-2.0
//! `fire open` (spec F15, D-F15-43; spec F12, D-F12-54, D-F12-75): the setup page of the server
//! of this state root, opened with a session of its own.
//!
//! The admin token is presented to one port only after the program on it has proven that it
//! holds this root's token (D-F12-75): a squatter on the port is sent nothing but a challenge.

use std::time::Duration;

use fire_net::loopback::{self, LoopbackLimits, LoopbackMethod, LoopbackRequest};
use fire_server::{LaunchToken, identity};
use fire_state::{LockStatus, Os, ProcessEnv, RelPath, StateDir, StateError, StateLock, layout};
use fire_types::Config;
use serde::Serialize;

use crate::cli::GlobalArgs;
use crate::exit::{CliError, ExitCode};
use crate::opener::{self, Opener};
use crate::output::Report;

/// How long the server is given to answer each of the two requests.
const LIMITS: LoopbackLimits = LoopbackLimits {
    connect: Duration::from_secs(2),
    total: Duration::from_secs(10),
    body_bytes: 64 * 1024,
};

/// What `fire open --json` prints.
#[derive(Debug, Serialize)]
struct OpenReport {
    /// Whether the system's opener took the address. Absent with `--no-browser`.
    #[serde(skip_serializing_if = "Option::is_none")]
    opened: Option<bool>,
    /// The address, with the launch token in its fragment: present only where the person asked
    /// for it (`--no-browser`) or no opener could take it.
    #[serde(skip_serializing_if = "Option::is_none")]
    address: Option<String>,
    /// The control plane of the server.
    base_url: String,
    /// The server the address opens a session on: its `Status.server_id` (spec F12,
    /// `AR-F12-F16-2`; `AR-F15-F16-1`). Absent from a server older than M7.
    #[serde(skip_serializing_if = "Option::is_none")]
    server_id: Option<fire_types::ServerId>,
    /// For how many seconds the address opens a session.
    expires_in_s: u64,
}

/// `fire open [--no-browser] [--port <n>]`.
pub(crate) fn run(
    global: &GlobalArgs,
    no_browser: bool,
    port: Option<u16>,
) -> Result<Report, CliError> {
    run_with(global, no_browser, port, opener::this_process().as_ref())
}

fn run_with(
    global: &GlobalArgs,
    no_browser: bool,
    named: Option<u16>,
    opener: &dyn Opener,
) -> Result<Report, CliError> {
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
    // A port named on the command line is proven like any other before it is sent anything
    // (spec F12, D-F12-95).
    let port = match named {
        Some(port) => port,
        None => port_of(&root)?,
    };
    let admin = fire_state::token::read(&StateDir::new(&root))?;
    let launch = launch_token(port, admin.expose())?;
    drop(admin);

    let address = opener::address(port, &launch.launch_token);
    let base_url = format!("http://127.0.0.1:{port}/fire/v1");
    if no_browser {
        let text = address.clone();
        let document = OpenReport {
            opened: None,
            address: Some(address),
            base_url,
            server_id: launch.server_id,
            expires_in_s: launch.expires_in_s,
        };
        return Ok(Report::new(&document, text));
    }
    if opener.open(&address) {
        let text = format!(
            "Opened the setup page of the Fire server on port {port} in your browser. Its address \
             works once; `fire open` makes a new one."
        );
        let document = OpenReport {
            opened: Some(true),
            address: None,
            base_url,
            server_id: launch.server_id,
            expires_in_s: launch.expires_in_s,
        };
        return Ok(Report::new(&document, text));
    }
    let text = opener::by_hand(&address);
    let document = OpenReport {
        opened: Some(false),
        address: Some(address),
        base_url,
        server_id: launch.server_id,
        expires_in_s: launch.expires_in_s,
    };
    Ok(Report::new(&document, text))
}

/// The port of the server of this root: the one the lock's holder names, else the settings'
/// (D-F15-43). A server nobody has written to holds no lock.
fn port_of(root: &std::path::Path) -> Result<u16, CliError> {
    if let LockStatus::Held(Some(holder)) = StateLock::status(root)?
        && let Some(port) = holder.listening
    {
        return Ok(port);
    }
    let settings: Config = StateDir::new(root)
        .read_json(&RelPath::new(layout::files::CONFIG)?)?
        .unwrap_or_default();
    Ok(fire_server::port_from_settings(&settings.listen)?)
}

/// Whether the program on `port` answers as the server of the root whose admin token is
/// `admin` (spec F12, D-F12-75): asked with a challenge, and sent nothing else. `Err(())`: nothing
/// answered on the port, or not with HTTP.
fn proof_of(port: u16, admin: &str) -> Result<bool, ()> {
    let challenge = identity::challenge().map_err(|_| ())?;
    // A `GET`: asked once more when it arrived too late (spec F15, D-F15-60).
    let (status, proof) = crate::served::once_more_if_late(
        true,
        |(status, _): &(u16, Option<String>)| *status,
        || {
            loopback::ask_for_header(
                port,
                "/health",
                (identity::CHALLENGE_HEADER, &challenge),
                identity::PROOF_HEADER,
                &LIMITS,
            )
        },
    )
    .map_err(|_| ())?;
    Ok(status == 200
        && proof.is_some_and(|proof| identity::verify(admin, port, &challenge, &proof)))
}

/// Whether the program on `port` proved that it is the server of the root whose admin token is
/// `admin` (D-F12-75). Before anything holds the token, every command that sends it asks this:
/// `fire open`, `fire status` (spec F15, D-F15-46) and a command that asks the server instead of
/// being refused (D-F15-45).
pub(crate) fn proven(port: u16, admin: &str) -> bool {
    proof_of(port, admin) == Ok(true)
}

/// A launch token from the server on `port`, once it has proven that it is this root's.
fn launch_token(port: u16, admin: &str) -> Result<LaunchToken, CliError> {
    match proof_of(port, admin) {
        Ok(true) => {}
        Ok(false) => return Err(unreachable(port, true)),
        Err(()) => return Err(unreachable(port, false)),
    }
    let answer = loopback::ask(
        port,
        &LoopbackRequest {
            method: LoopbackMethod::Post,
            path: "/fire/v1/launch-tokens",
            bearer: Some(admin),
            content_type: None,
            accept: Some("application/json"),
            body: &[],
        },
        &LIMITS,
    )
    .map_err(|_| unreachable(port, false))?;
    if answer.status != 201 {
        // It proved itself and then refused the token it proved it holds: not a server of this
        // root as far as this command can tell.
        return Err(unreachable(port, true));
    }
    serde_json::from_slice(&answer.body).map_err(|_| unreachable(port, true))
}

/// Exit 40 (D-F15-44).
fn unreachable(port: u16, answered: bool) -> CliError {
    if answered {
        CliError {
            code: ExitCode::ServerUnreachable,
            message: format!(
                "the program on 127.0.0.1:{port} could not prove that it is the Fire server of \
                 this state root, so it was not sent the admin token: stop it, then start Fire \
                 with `fire serve --open`"
            ),
            holder_pid: None,
            reason: Some("NOT_THIS_ROOTS_SERVER"),
        }
    } else {
        CliError {
            code: ExitCode::ServerUnreachable,
            message: format!(
                "no Fire server answers on 127.0.0.1:{port}: start one with `fire serve --open`"
            ),
            holder_pid: None,
            reason: Some("SERVER_NOT_ANSWERING"),
        }
    }
}
