// SPDX-License-Identifier: Apache-2.0
//! `fire auth login`, `fire auth logout` and `fire auth status` (spec F08, D-F08-2 and Q-F08-2).
//!
//! Signing in buys the free hosted brain and nothing else. The device code these commands show is
//! printed to the terminal and to nowhere else: not to a file, not to the journal, not into an
//! error message.
//!
//! Where Fire signs in comes from three environment variables (D-F08-19): `FIRE_AUTH_PROVIDER`
//! (`ever-id`, the default, or `rauthy`), `FIRE_AUTH_ISSUER` and `FIRE_AUTH_CLIENT_ID`. None of
//! them is a secret: Fire is a public client.
//!
//! The calls go out through this binary's one transport, Fire's HTTPS client (spec F07,
//! D-F07-28).

use std::fmt::Write as _;
use std::io::Write as _;

use fire_auth::device::DeviceFlow;
use fire_auth::{
    AuthConfig, AuthError, BROWSER_DEADLINE, CLIENT_ID_ENV, Loopback, PROVIDER_ENV, Provider,
    Session,
};
use fire_brain::block_on;
use fire_state::{FileSecretStore, Os, ProcessEnv, RelPath, StateDir, layout};
use fire_types::Config;
use serde::Serialize;

use crate::build_info;
use crate::cli::GlobalArgs;
use crate::exit::{CliError, ExitCode};
use crate::output::Report;
use crate::transport::NetTransport;

/// The document `fire auth login --json` prints: whose account, where, and no token or code.
#[derive(Debug, Serialize)]
struct LoginReport {
    signed_in: bool,
    provider: String,
    issuer: String,
    client_id: String,
    /// The provider's opaque identifier for the account, which the session keeps.
    subject: String,
    /// The account's e-mail address, shown here once and kept nowhere.
    #[serde(skip_serializing_if = "Option::is_none")]
    email: Option<String>,
    /// `device` or `browser`.
    flow: &'static str,
}

/// The document `fire auth logout --json` prints.
#[derive(Debug, Serialize)]
struct LogoutReport {
    signed_out: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    revocation_failed: Option<String>,
}

/// `fire auth status`: what this machine's session is, with no part of any token in it.
pub(crate) fn status(global: &GlobalArgs) -> Result<Report, CliError> {
    let session = Session::new(auth_config()?);
    let resolved = resolve(global)?;
    let dir = StateDir::new(&resolved);
    if fire_state::inspect(&resolved)?.initialised {
        let config: Config = dir
            .read_json(&RelPath::new(layout::files::CONFIG)?)?
            .unwrap_or_default();
        let mut secrets = FileSecretStore::open(&dir)?;
        session.restore(&mut secrets, &config);
    }
    let status = session.status();
    let mut text = String::new();
    let _ = writeln!(text, "issuer:     {}", status.issuer);
    let provider = session.config().provider();
    let _ = writeln!(text, "provider:   {} ({provider})", provider.name());
    match &status.client_id {
        Some(client) => {
            let _ = writeln!(text, "client:     {client}");
        }
        None => {
            let _ = writeln!(
                text,
                "client:     none registered for Fire at this issuer (set {CLIENT_ID_ENV}, or \
                 {PROVIDER_ENV}={})",
                Provider::Rauthy
            );
        }
    }
    let _ = writeln!(
        text,
        "signed in:  {}",
        if status.signed_in { "yes" } else { "no" }
    );
    if let Some(subject) = &status.subject {
        let _ = writeln!(text, "account:    {subject}");
    }
    if let Some(scope) = &status.scope {
        let _ = writeln!(text, "scope:      {scope}");
    }
    if let Some(expires) = &status.expires_at {
        let _ = writeln!(text, "expires:    {expires}");
    }
    if let Some(store) = &status.store {
        let _ = writeln!(text, "token kept: in the {store} store");
    }
    if let Some(elsewhere) = &status.other_session {
        let _ = writeln!(
            text,
            "elsewhere:  a session made at {elsewhere} is kept and not used here; sign in again, \
             or switch back"
        );
    }
    let _ = write!(
        text,
        "device key: {}",
        if status.device_key { "yes" } else { "no" }
    );
    Ok(Report::new(&status, text))
}

/// Whether this machine is signed in, as `fire auth status` says it (spec F12, D-F12-83).
pub(crate) fn signed_in(global: &GlobalArgs) -> Result<bool, CliError> {
    let session = Session::new(auth_config()?);
    let resolved = resolve(global)?;
    let dir = StateDir::new(&resolved);
    let config: Config = dir
        .read_json(&RelPath::new(layout::files::CONFIG)?)?
        .unwrap_or_default();
    let mut secrets = FileSecretStore::open(&dir)?;
    session.restore(&mut secrets, &config);
    Ok(session.status().signed_in)
}

/// `fire auth login`: the device grant by default, the browser flow with `--browser`. The code
/// and the address to type it at go to the terminal, on standard error, and nowhere else.
pub(crate) fn login(global: &GlobalArgs, browser: bool) -> Result<Report, CliError> {
    login_with(global, browser, &mut |flow| {
        let mut terminal = std::io::stderr().lock();
        let _ = writeln!(
            terminal,
            "To sign in, open {} and enter the code {}",
            flow.verification_uri, flow.user_code
        );
        if let Some(complete) = &flow.verification_uri_complete {
            let _ = writeln!(terminal, "(or open {complete}, with the code filled in)");
        }
        let _ = writeln!(terminal, "Waiting for the sign-in to finish...");
    })
}

/// The sign-in, with the device code handed to `show`: the terminal's for the command, the
/// operation's progress for `fire serve` (spec F12, `POST /fire/v1/auth/device`).
///
/// A provider with no client for Fire at this issuer stops here first, saying how to go on
/// (D-F08-19). Then: the issuer's metadata, the flow, the account from `userinfo` (D-F08-21), and
/// the session kept — the refresh token in the secret store, the subject in the settings.
pub(crate) fn login_with(
    global: &GlobalArgs,
    browser: bool,
    show: &mut dyn FnMut(&DeviceFlow),
) -> Result<Report, CliError> {
    let config = auth_config()?;
    let client = config.client().map_err(|error| failed(&error))?;
    let transport = NetTransport::for_fire();
    let metadata =
        block_on(config.issuer().metadata(&transport)).map_err(|error| failed(&error))?;
    let mut tokens = if browser {
        let loopback = Loopback::bind().map_err(|error| failed(&error))?;
        let mut open = |address: &str| {
            let mut terminal = std::io::stderr().lock();
            if fire_auth::open_browser(address).is_ok() {
                let _ = writeln!(
                    terminal,
                    "Your browser was opened to sign in. If it did not open, go to:\n{address}"
                );
            } else {
                let _ = writeln!(terminal, "Open this address to sign in:\n{address}");
            }
        };
        block_on(fire_auth::flow::browser(
            &metadata,
            &client,
            &transport,
            loopback,
            &mut open,
            BROWSER_DEADLINE,
        ))
    } else {
        block_on(fire_auth::flow::device(
            &metadata,
            &client,
            &transport,
            show,
            &std::thread::sleep,
        ))
    }
    .map_err(|error| failed(&error))?;
    let account = block_on(fire_auth::flow::account(
        &metadata,
        &transport,
        &tokens.access(),
    ))
    .map_err(|error| failed(&error))?;
    tokens.subject = Some(account.subject.clone());

    let resolved = resolve(global)?;
    if !fire_state::inspect(&resolved)?.initialised {
        crate::commands::state::init(global)?;
    }
    layout::check_writable(&resolved)?;
    let lock = crate::writer::acquire(&resolved, "auth login", build_info::VERSION)?;
    let dir = StateDir::new(&resolved);
    let path = RelPath::new(layout::files::CONFIG)?;
    let mut settings: Config = dir.read_json(&path)?.unwrap_or_default();
    let mut secrets = FileSecretStore::open_for_write(&dir, &lock)?;
    let session = Session::new(config.clone());
    session
        .remember(&tokens, &mut secrets, &mut settings)
        .map_err(|error| failed(&error))?;
    dir.write_json(&lock, &path, &settings, fire_state::Scrub::Secrets)?;

    let provider = config.provider();
    let report = LoginReport {
        signed_in: true,
        provider: provider.as_str().to_owned(),
        issuer: config.issuer().url().to_owned(),
        client_id: client.id().to_owned(),
        subject: account.subject,
        email: account.email,
        flow: if browser { "browser" } else { "device" },
    };
    let who = report.email.as_deref().map_or_else(
        || format!("account {}", report.subject),
        |email| format!("{email} (account {})", report.subject),
    );
    let text = format!(
        "signed in to {} at {} as {who}; the session is kept on this machine",
        provider.name(),
        report.issuer
    );
    Ok(Report::new(&report, text))
}

/// A sign-in error as the command's error, with its exit code.
fn failed(error: &AuthError) -> CliError {
    CliError {
        code: exit_code(error),
        message: error.to_string(),
        holder_pid: None,
        reason: None,
    }
}

/// `fire auth logout`: revokes what can be revoked and removes everything either way.
pub(crate) fn logout(global: &GlobalArgs) -> Result<Report, CliError> {
    let session = Session::new(auth_config()?);
    let resolved = resolve(global)?;
    if !fire_state::inspect(&resolved)?.initialised {
        let report = LogoutReport {
            signed_out: true,
            revocation_failed: None,
        };
        return Ok(Report::new(
            &report,
            "this machine was not signed in; nothing to do".to_owned(),
        ));
    }
    layout::check_writable(&resolved)?;
    let lock = crate::writer::acquire(&resolved, "auth logout", build_info::VERSION)?;
    let dir = StateDir::new(&resolved);
    let path = RelPath::new(layout::files::CONFIG)?;
    let mut config: Config = dir.read_json(&path)?.unwrap_or_default();
    let mut secrets = FileSecretStore::open_for_write(&dir, &lock)?;

    // The refresh token is revoked at the issuer when it answers; with no metadata there is
    // nothing to revoke against, and the removal happens all the same, which is the way round
    // that leaves nothing behind (spec F08, D-F08-9).
    let transport = NetTransport::for_fire();
    let metadata = fire_auth::read_auth(&config)
        .is_some()
        .then(|| block_on(session.issuer().metadata(&transport)).ok())
        .flatten();
    let failure = block_on(fire_auth::sign_out(
        &session,
        metadata.as_ref(),
        &transport,
        &mut secrets,
        &mut config,
    ))
    .map_err(|error| failed(&error))?;
    dir.write_json(&lock, &path, &config, fire_state::Scrub::Secrets)?;

    let report = LogoutReport {
        signed_out: true,
        revocation_failed: failure.map(|error| error.to_string()),
    };
    let text = match &report.revocation_failed {
        Some(reason) => format!(
            "signed out; the token was removed from this machine, \
             but it could not be revoked at the service ({reason})"
        ),
        None => {
            "signed out; the token and the device key were removed from this machine".to_owned()
        }
    };
    Ok(Report::new(&report, text))
}

/// Where Fire signs in and as whom: the provider `FIRE_AUTH_PROVIDER` picks — Ever ID unless it
/// says `rauthy` — at its issuer and with its client, either of which the environment may replace
/// (spec F08, D-F08-19). A wrong value is a usage error, whichever `fire auth` command reads it.
fn auth_config() -> Result<AuthConfig, CliError> {
    AuthConfig::from_env(|name| std::env::var(name).ok()).map_err(|error| CliError {
        code: ExitCode::Usage,
        message: error.to_string(),
        holder_pid: None,
        reason: None,
    })
}

fn resolve(global: &GlobalArgs) -> Result<std::path::PathBuf, CliError> {
    Ok(crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        Os::current(),
        &ProcessEnv,
    )?
    .root)
}

fn exit_code(error: &AuthError) -> ExitCode {
    match error.code() {
        "brain_auth" => ExitCode::BrainAuth,
        "auth_pending" => ExitCode::BrainTimeout,
        "auth_failed" => ExitCode::AuthFailed,
        "usage" => ExitCode::Usage,
        _ => ExitCode::BrainUnavailable,
    }
}
