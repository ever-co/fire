// SPDX-License-Identifier: Apache-2.0
//! `fire stop` (F16's `AR-F15-F16-3`): asks the server of the state root to end in order,
//! through the local API (`POST /fire/v1/shutdown`, F12's `AR-F12-F16-1`), and waits for it to
//! end. The same way on every system, without a signal.
//!
//! The server is asked on the port of the `fire serve` that holds the root, or — one that has
//! not written holds no lock — on the port the root's settings name (spec F17, D-F17-84).

use std::time::{Duration, Instant};

use fire_state::{LockStatus, Os, ProcessEnv, StateLock};
use serde::Serialize;

use crate::cli::GlobalArgs;
use crate::exit::{CliError, ExitCode};
use crate::output::Report;

/// How long `fire stop` waits for the server to end: its engines are stopped in order first.
const WAIT: Duration = Duration::from_secs(60);

/// What `fire stop --json` prints.
#[derive(Debug, Serialize)]
struct Stopped {
    stopped: bool,
    pid: Option<u32>,
}

/// `fire stop`.
pub(crate) fn run(global: &GlobalArgs) -> Result<Report, CliError> {
    let root = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        Os::current(),
        &ProcessEnv,
    )?
    .root;
    let pid = match StateLock::status(&root) {
        Ok(LockStatus::Held(Some(holder))) if holder.purpose == "serve" => Some(holder.pid),
        _ => None,
    };
    let port = crate::served::asked_port(&root);
    let served = crate::served::listens(port)
        .then(|| crate::served::at_port(&root, port, "shutdown"))
        .flatten();
    let Some(served) = served else {
        return Err(CliError {
            code: ExitCode::ServerUnreachable,
            message: "no Fire server of this state root answers, or none that can be asked to \
                      end"
            .to_owned(),
            holder_pid: pid,
            reason: Some("SERVER_NOT_ANSWERING"),
        });
    };
    let (status, _) = served.post("/fire/v1/shutdown", None, false)?;
    if status != 202 {
        return Err(CliError {
            code: ExitCode::Failed,
            message: format!("the server answered {status} to being asked to end"),
            holder_pid: pid,
            reason: None,
        });
    }
    let deadline = Instant::now() + WAIT;
    // Until it neither holds the root nor answers: a server that held no lock lets go of
    // nothing, and has ended when its port is closed.
    while crate::served::serves(&root, port) {
        if Instant::now() >= deadline {
            return Err(CliError {
                code: ExitCode::Failed,
                message: format!(
                    "the server was asked to end and still runs after {} seconds",
                    WAIT.as_secs()
                ),
                holder_pid: pid,
                reason: None,
            });
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    let text = pid.map_or_else(
        || "the server has ended".to_owned(),
        |pid| format!("the server (process {pid}) has ended"),
    );
    Ok(Report::new(&Stopped { stopped: true, pid }, text))
}
