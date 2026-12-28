// SPDX-License-Identifier: Apache-2.0
//! `fire share` (spec F18, D-F18-16, `AR-F15-42`): the switch, the exact next payload, the
//! sender and the receipts of one state root.
//!
//! The documents are `fire_telemetry::share::document`'s, the ones the local API serves, so the
//! command and the server cannot disagree about a root (A-F18-17). `on`, `off`, `send` and
//! `receipts --clear` write and take the single-writer lock like every writer; while `fire serve`
//! holds it, `on`, `off` and `send` are asked of that server when it serves `sharing`.

use std::fmt::Write as _;
use std::path::PathBuf;
use std::time::Duration;

use fire_kb::Kb;
use fire_net::loopback::{self, LoopbackLimits, LoopbackMethod, LoopbackRequest};
use fire_net::{HttpClient, NetError, Timeouts};
use fire_state::{Os, ProcessEnv, StateDir, StateError, layout};
use fire_telemetry::share::document::{self, Context, WHAT};
use fire_telemetry::share::send::{self, Answer};
use fire_telemetry::share::{ReleaseFacts, ShareTransport, receipts};
use fire_types::Timestamp;
use fire_types::telemetry::{DecidedBy, SendFailure, SharingStatus};

use crate::build_info;
use crate::cli::{GlobalArgs, ShareCommand};
use crate::exit::{CliError, ExitCode};
use crate::output::Report;

/// The most of an ingest's answer that is read.
const ANSWER_MAX: u64 = 64 * 1024;

/// What a writer says when another process holds the state root and serves no `sharing`.
const BEFORE_OR_AFTER: &str = "the switch is set and rows are sent by the server that holds \
                               the state root, or by this command before it starts or after it \
                               stops";

/// How rows leave: HTTPS through Fire's one client, or — for a local ingest named by a build that
/// is not a release build (D-F18-15) — plain HTTP to a loopback port.
pub(crate) struct NetTransport {
    client: HttpClient,
}

impl NetTransport {
    pub(crate) fn new() -> Self {
        Self {
            // Fire's name and nothing else of the machine (D-F18-15).
            client: HttpClient::with_timeouts(
                "ever-fire",
                Timeouts {
                    connect: Duration::from_secs(15),
                    total: Duration::from_secs(60),
                },
            ),
        }
    }
}

impl ShareTransport for NetTransport {
    fn post(&self, url: &str, body: &str) -> Result<Answer, SendFailure> {
        if let Some(rest) = url.strip_prefix("http://127.0.0.1:") {
            let (port, path) = rest
                .split_once('/')
                .ok_or(SendFailure::ConnectionNotSecured)?;
            let port: u16 = port
                .parse()
                .map_err(|_| SendFailure::ConnectionNotSecured)?;
            let path = format!("/{path}");
            let answer = loopback::ask(
                port,
                &LoopbackRequest {
                    method: LoopbackMethod::Post,
                    path: &path,
                    bearer: None,
                    content_type: Some("application/json"),
                    accept: Some("application/json"),
                    body: body.as_bytes(),
                },
                &LoopbackLimits {
                    connect: Duration::from_secs(5),
                    total: Duration::from_secs(60),
                    body_bytes: usize::try_from(ANSWER_MAX).unwrap_or(usize::MAX),
                },
            )
            .map_err(|_| SendFailure::Offline)?;
            return Ok(Answer {
                status: answer.status,
                body: answer.body,
                retry_after_s: None,
            });
        }
        if !url.starts_with("https://") {
            return Err(SendFailure::ConnectionNotSecured);
        }
        let posted = self
            .client
            .post_json(url, body.as_bytes(), ANSWER_MAX)
            .map_err(|error| match error {
                NetError::Timeout { .. } => SendFailure::Timeout,
                NetError::Tls { .. } | NetError::NotHttps(_) => SendFailure::ConnectionNotSecured,
                NetError::Status { .. } | NetError::TooLarge { .. } => SendFailure::HttpStatus,
                NetError::Unreachable { .. } => SendFailure::Offline,
            })?;
        Ok(Answer {
            status: posted.status,
            body: posted.body,
            retry_after_s: posted.retry_after_s,
        })
    }
}

/// The reason a send failure is reported with.
pub(crate) const fn reason(failure: SendFailure) -> &'static str {
    match failure {
        SendFailure::Offline => "OFFLINE",
        SendFailure::Timeout => "TIMEOUT",
        SendFailure::HttpStatus => "HTTP_STATUS",
        SendFailure::ConnectionNotSecured => "CONNECTION_NOT_SECURED",
        SendFailure::IngestRateLimited => "INGEST_RATE_LIMITED",
        SendFailure::IngestUnavailable => "INGEST_UNAVAILABLE",
        SendFailure::IngestNotOpen => "INGEST_NOT_OPEN",
    }
}

fn unavailable(failure: SendFailure) -> CliError {
    let message = match failure {
        SendFailure::IngestNotOpen => {
            "sharing is not open yet: this build knows no ingest to send to, and the rows stay \
             queued on this machine"
                .to_owned()
        }
        other => format!(
            "the stats ingest could not take the rows now ({}); they stay queued and are sent \
             later",
            reason(other)
        ),
    };
    CliError {
        code: ExitCode::SharingUnavailable,
        message,
        holder_pid: None,
        reason: Some(reason(failure)),
    }
}

/// The state root, which has to be there.
fn root(global: &GlobalArgs) -> Result<PathBuf, CliError> {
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

/// Where rows go on this build (D-F18-15).
pub(crate) fn endpoint(configured: Option<&str>) -> Result<String, SendFailure> {
    send::endpoint(
        build_info::channel(),
        build_info::PROFILE == "release",
        configured,
    )
}

/// Writes the `benchmark` event of a record `fire setup` just wrote (spec F18, D-F18-5): its
/// figures, and whether it is queued to share or why not. A failure to write it is not the
/// benchmark's: it is left out.
pub(crate) fn benchmark_event(
    dir: &StateDir,
    lock: &fire_state::StateLock,
    release: &fire_kb::Release,
    record: &fire_types::bench::BenchRecord,
) {
    let share = document::judged(dir, release, record, Timestamp::now());
    let _ = fire_telemetry::events::note(
        dir,
        lock,
        fire_types::telemetry::TelemetryEventKind::Benchmark,
        document::benchmark_event(record, share),
    );
}

/// The sharing status of the state root at `root`: what `fire share status --json` prints and
/// `GET /fire/v1/sharing` answers.
pub(crate) fn status_of(root: &std::path::Path) -> Result<SharingStatus, CliError> {
    let dir = StateDir::new(root);
    let release = Kb::open(root)
        .ok()
        .and_then(|kb| kb.release().ok().cloned());
    let sharing = document::sharing(&dir)?;
    Ok(document::status(&Context {
        dir: &dir,
        endpoint: endpoint(sharing.endpoint.as_deref()),
        sharing,
        facts: release
            .as_deref()
            .map(|release| release as &dyn ReleaseFacts),
        now: Timestamp::now(),
    })?)
}

/// `fire share [status|on|off|preview|send|receipts]`: one arm per command, each a few calls of
/// the documents' functions.
#[allow(clippy::too_many_lines)]
pub(crate) fn run(global: &GlobalArgs, command: Option<&ShareCommand>) -> Result<Report, CliError> {
    let root = root(global)?;
    let dir = StateDir::new(&root);
    let kb = Kb::open(&root).ok();
    let release = kb.as_ref().and_then(|kb| kb.release().ok()).cloned();
    let context = || -> Result<Context<'_>, CliError> {
        let sharing = document::sharing(&dir)?;
        Ok(Context {
            dir: &dir,
            endpoint: endpoint(sharing.endpoint.as_deref()),
            sharing,
            facts: release
                .as_deref()
                .map(|release| release as &dyn ReleaseFacts),
            now: Timestamp::now(),
        })
    };
    let locked = || -> Result<crate::writer::Writer, CliError> {
        layout::check_writable(&root)?;
        crate::writer::acquire(&root, "share", build_info::VERSION)
            .map_err(|error| CliError::from(error).when_locked(BEFORE_OR_AFTER))
    };
    let ask =
        |refused: CliError| crate::served::instead_of(&root, &refused, "sharing").ok_or(refused);
    match command.unwrap_or(&ShareCommand::Status) {
        ShareCommand::Status => {
            let status = document::status(&context()?)?;
            let mut text = format!(
                "Sharing is {}{}.\n{}\n",
                if status.results { "on" } else { "off" },
                if status.shown_at.is_none() {
                    " by default, and nothing is sent until you choose: `fire share on` or \
                     `fire share off`"
                } else {
                    ""
                },
                status.what
            );
            let _ = write!(text, "Rows queued: {}.", status.queued);
            if status.endpoint.is_none() {
                text.push_str(" Sharing is not open yet: no ingest is named for this build.");
            }
            Ok(Report::new(&status, text))
        }
        ShareCommand::On | ShareCommand::Off => {
            let results = matches!(command, Some(ShareCommand::On));
            // While the attachment states the switch, it is the controller's (spec F19,
            // D-F19-19).
            if let Some(attachment) = crate::commands::attach::holding_sharing(&dir)? {
                return Err(crate::commands::attach::setting_managed(
                    "sharing",
                    &attachment,
                ));
            }
            let set = match locked() {
                Ok(lock) => {
                    document::set(&dir, &lock, results, DecidedBy::Cli, Timestamp::now())?;
                    document::status(&context()?)?
                }
                Err(refused) => {
                    let (_, status) = ask(refused)?.post(
                        "/fire/v1/sharing",
                        Some(&serde_json::json!({ "results": results })),
                        false,
                    )?;
                    serde_json::from_value(status).map_err(|error| CliError {
                        code: ExitCode::Failed,
                        message: format!("the server's answer could not be read: {error}"),
                        holder_pid: None,
                        reason: None,
                    })?
                }
            };
            let text = format!(
                "{WHAT}\nSharing is now {}.",
                if set.results { "on" } else { "off" }
            );
            Ok(Report::new(&set, text))
        }
        ShareCommand::Preview => {
            let preview = document::preview(&context()?)?;
            let text = preview_text(&preview);
            Ok(Report::new(&preview, text))
        }
        ShareCommand::Send => {
            let context = context()?;
            if !context.sharing.results {
                return Err(approval(
                    "SHARING_OFF",
                    "sharing is off: `fire share on` turns it on",
                ));
            }
            if context.sharing.shown_at.is_none() {
                return Err(approval(
                    "SHARING_NOT_SHOWN",
                    "nothing is sent before you have chosen: `fire share on` or `fire share off`",
                ));
            }
            let endpoint = context.endpoint.clone().map_err(unavailable)?;
            match locked() {
                Ok(lock) => {
                    let queue = document::queue(&context)?;
                    let preview = send::preview(&queue);
                    let sent = send::send(
                        &dir,
                        &lock,
                        &NetTransport::new(),
                        &endpoint,
                        &preview,
                        &send::recorded_at(&queue),
                        context.now,
                    )?;
                    if let Some(failure) = sent.failure {
                        return Err(unavailable(failure));
                    }
                    let text = sent_text(&sent);
                    Ok(Report::new(&sent.receipts, text))
                }
                Err(refused) => {
                    let (_, answered) = ask(refused)?.post("/fire/v1/sharing/send", None, false)?;
                    Ok(Report::new(
                        &answered,
                        "The server that holds the state root sends the rows now; `fire share \
                         receipts` shows what it sent."
                            .to_owned(),
                    ))
                }
            }
        }
        ShareCommand::Receipts { clear } => {
            if *clear {
                let lock = locked()?;
                receipts::clear(&dir, &lock)?;
                return Ok(Report::new(
                    &serde_json::json!({ "cleared": true }),
                    "The receipts are deleted. What was sent stays sent; nothing is sent again."
                        .to_owned(),
                ));
            }
            let kept = receipts::receipts(&dir, 100)?;
            let mut text = String::new();
            for receipt in &kept {
                let _ = writeln!(
                    text,
                    "{}  {}  {} rows  status {}  sha256 {}",
                    receipt.receipt_id,
                    receipt.at,
                    receipt.records.len(),
                    receipt.status,
                    receipt.body_sha256
                );
            }
            if kept.is_empty() {
                text.push_str("Nothing has been sent from this machine.");
            }
            Ok(Report::new(&kept, text.trim_end().to_owned()))
        }
    }
}

/// What `fire share preview` prints for a person: each envelope as the exact string, then what
/// will not be sent and why.
fn preview_text(preview: &fire_types::telemetry::SharePreview) -> String {
    let mut text = String::new();
    for envelope in &preview.envelopes {
        let _ = writeln!(
            text,
            "Would send to the ingest, for release {} {} ({} rows, sha256 {}):
{}",
            envelope.kb.channel.as_str(),
            envelope.kb.release,
            envelope.records.len(),
            envelope.body_sha256,
            envelope.body
        );
        for dropped in &envelope.dropped_flags {
            let _ = writeln!(text, "  left out, not declared by the release: {dropped}");
        }
    }
    if preview.envelopes.is_empty() {
        text.push_str(
            "Nothing would be sent.
",
        );
    }
    for not in &preview.not_shared {
        let code = serde_json::to_value(not.code).unwrap_or_default();
        let _ = writeln!(
            text,
            "not shared: {} ({})",
            not.record_id,
            code.as_str().unwrap_or_default()
        );
    }
    text.trim_end().to_owned()
}

/// The sentence `fire share send` ends with.
fn sent_text(sent: &send::Sent) -> String {
    let accepted: usize = sent
        .receipts
        .iter()
        .filter_map(|receipt| receipt.answer.as_ref())
        .map(|answer| answer.accepted.len())
        .sum();
    format!(
        "Sent {} envelope{}: {accepted} row{} accepted. The receipts are in `fire share          receipts`.",
        sent.receipts.len(),
        if sent.receipts.len() == 1 { "" } else { "s" },
        if accepted == 1 { "" } else { "s" },
    )
}

fn approval(reason: &'static str, message: &str) -> CliError {
    CliError {
        code: ExitCode::ApprovalNeeded,
        message: message.to_owned(),
        holder_pid: None,
        reason: Some(reason),
    }
}
