// SPDX-License-Identifier: Apache-2.0
//! `fire install` (spec F17, D-F17-31): makes a placed program an install — verifies it against
//! the release it came with, creates the state root, writes `install.json`, registers the
//! per-user service and raises the floor. What the installers run once they placed the files.

use std::fmt::Write as _;
use std::path::Path;

use fire_state::{Os, ProcessEnv, StateDir};
use fire_types::{Channel, InstallMethod, InstallScope, InstalledService};
use fire_update::install::Family;
use fire_update::register::{InstallRequest, verify_placed, write_manifest};
use fire_update::release::Trusting;
use serde::Serialize;

use crate::build_info;
use crate::cli::{ChannelArg, GlobalArgs};
use crate::commands::service::{self, Act};
use crate::commands::update::refused;
use crate::exit::{CliError, ExitCode};
use crate::output::Report;

/// The flags of `fire install`.
pub(crate) struct InstallArgs<'a> {
    pub(crate) method: InstallMethod,
    pub(crate) release: &'a Path,
    pub(crate) channel: Option<ChannelArg>,
    pub(crate) unsigned: bool,
    pub(crate) no_service: bool,
    /// Nothing is asked on a terminal (spec F19, D-F19-14).
    pub(crate) headless: bool,
    /// The attachment request a controller's installer hands over (spec F19, D-F19-20).
    pub(crate) attach_request: Option<&'a Path>,
    /// Where the controller token goes.
    pub(crate) controller_token_out: Option<&'a Path>,
}

/// What `fire install --json` prints.
#[derive(Debug, Serialize)]
struct InstallReport {
    installed: bool,
    unchanged: bool,
    manifest: String,
    method: InstallMethod,
    version: String,
    sequence: u64,
    channel: Channel,
    trust: fire_types::ReleaseTrust,
    raised_floor: bool,
    root: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    service: Option<fire_types::ServiceRegistration>,
    /// The attachment made with `--attach-request` (spec F19, D-F19-20): the answer of `fire
    /// attach`, with no token when it went to a file.
    #[serde(skip_serializing_if = "Option::is_none")]
    attached: Option<serde_json::Value>,
    /// The engines' account at system scope (spec F19, D-F19-61).
    #[serde(skip_serializing_if = "Option::is_none")]
    engine_account: Option<crate::machine::EngineAccountMade>,
}

/// `fire install --method script|desktop --release <file>`.
// The six steps of D-F17-31 in their order, read in one place.
#[allow(clippy::too_many_lines)]
pub(crate) fn run(global: &GlobalArgs, args: &InstallArgs<'_>) -> Result<Report, CliError> {
    if !matches!(args.method, InstallMethod::Script | InstallMethod::Desktop) {
        return Err(CliError::usage(
            "--method is script or desktop: a package's install manifest is written by the \
             package itself",
        ));
    }
    // Where the state root is and at which scope, the flag's or the environment's; nothing is
    // made yet. A machine-wide install is an administrator's, refused before anything changes,
    // the token file included (spec F17, D-F17-70).
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(InstallScope::from),
        Os::current(),
        &ProcessEnv,
    )?;
    let scope = resolved.scope;
    let machine = crate::machine::Machine::current();
    if scope == InstallScope::System {
        machine.require_administrator("an install at system scope")?;
    }
    same_scope(&resolved.root, scope)?;
    let program = std::env::current_exe().map_err(|error| {
        CliError::usage(format!("the program's own path cannot be read: {error}"))
    })?;
    // What the machine's service would start, refused before anything changes when somebody else
    // could replace it (spec F17, D-F17-88).
    let service_program = if scope == InstallScope::System && !args.no_service {
        machine.program_for_the_machine(&program)?
    } else {
        program.clone()
    };
    // The attachment a controller's installer asks for (spec F19, D-F19-20), read, its token
    // file made and agreed to before anything is changed: a request that does not read, a token
    // file that exists or nobody agreeing leaves the machine as it was.
    let attaching = attaching(args)?;
    let keys = fire_update::keys::Keyring::compiled_in();
    let helper = helper_place();
    let request = InstallRequest {
        method: args.method,
        release: args.release,
        program: &program,
        target: build_info::TARGET,
        scope,
        trusting: Trusting {
            keys: &keys,
            allow_unsigned: args.unsigned,
        },
        helper_place: helper.as_deref(),
        family: Family::this(),
    };
    // Steps 1 and 2 change nothing; a refusal here leaves the machine as it was.
    let (release, trust) = verify_placed(&request).map_err(refused)?;

    // Step 3: the state root, created when there is none, and the channel it follows.
    if !fire_state::inspect(&resolved.root)?.initialised {
        crate::commands::state::init(global)?;
    }
    let channel = args.channel.map_or(release.channel, Channel::from);
    let dir = StateDir::new(&resolved.root);
    let lock = crate::writer::acquire(&resolved.root, "install", build_info::VERSION)?;
    // The root may have been initialised by another installer while we verified the release.
    same_scope(&resolved.root, scope)?;
    crate::commands::update::set_channel(&dir, &lock, channel)?;

    // Steps 4 and 6.
    let installed =
        write_manifest(&request, &release, trust, None, &dir, &lock).map_err(refused)?;
    // Between steps 4 and 5: attached before the service is registered, so the first server
    // the service starts is already managed (spec F19, D-F19-20).
    let attached = match attaching {
        Some((attach_request, out)) => {
            let (attachment, token) = crate::commands::attach::attach(
                &dir,
                &lock,
                &attach_request,
                fire_types::attachment::ActedBy::Admin,
            )?;
            let view = fire_types::AttachmentView::of(
                &crate::commands::attach::config(&dir)?,
                Some(&attachment),
                None,
            );
            Some(crate::commands::attach::shown(view, &token, out)?)
        }
        None => None,
    };
    // Then the engines' account, before the service whose server starts engines as it (spec
    // F19, D-F19-61) — with `--no-service` too, since a server started by hand starts engines
    // as well. One that cannot be made, or one already there that is more than an ordinary
    // account, exits 48 with the manifest kept (D-F19-73). Whether an install of this root made
    // it is kept in the install record, so that `fire uninstall` removes only that one.
    let engine_account = if scope == InstallScope::System {
        let account = machine.make_engine_account()?;
        record_engine_account(&dir, &lock, &account)?;
        Some(account)
    } else {
        None
    };
    drop(lock);

    // Step 5: the service. A failure keeps the manifest and exits 48: the install is usable from
    // a terminal and `fire service install` tries again.
    let mut service_status = None;
    if !args.no_service {
        // At system scope the system service, as the administrator account, from boot (spec
        // F17, D-F17-68); the machine's stand-in's in a test.
        let manager = machine.service_manager(&resolved.root, resolved.scope);
        match service::act_on(
            manager.as_ref(),
            global,
            &resolved,
            &service_program,
            Act::Install { no_start: false },
        ) {
            Ok(status) => {
                if let (Some(kind), Some(name)) = (status.kind, status.name.clone()) {
                    let mut manifest = installed.manifest.clone();
                    manifest.service = Some(InstalledService { kind, name });
                    fire_update::register::write_json(&installed.path, &manifest)
                        .map_err(refused)?;
                }
                service_status = Some(status);
            }
            Err(mut error) => {
                error.message = format!(
                    "Fire is installed ({}) and its service is not: {}; `fire service install` \
                     tries again",
                    installed.path.display(),
                    error.message
                );
                if error.code != ExitCode::ServiceFailed {
                    error.code = ExitCode::ServiceFailed;
                }
                return Err(error);
            }
        }
    }

    let document = InstallReport {
        installed: true,
        unchanged: installed.unchanged,
        manifest: installed.path.display().to_string(),
        method: installed.manifest.method,
        version: installed.manifest.version.clone(),
        sequence: installed.manifest.sequence,
        channel,
        trust,
        raised_floor: installed.raised_floor,
        root: resolved.root.display().to_string(),
        service: service_status,
        attached: attached.as_ref().map(|report| report.json.clone()),
        engine_account,
    };
    let mut text = format!(
        "installed fire {} ({} trust, {} on `{}`); its manifest is {}",
        document.version,
        trust.as_str(),
        document.method.as_str(),
        channel.as_str(),
        document.manifest
    );
    if trust == fire_types::ReleaseTrust::Unsigned {
        text.push_str("\nthe release is unsigned (--unsigned): it raised no floor");
    }
    if args.no_service {
        let _ = write!(
            text,
            "\nno service registered (--no-service); `fire service install` registers it"
        );
    }
    if let Some(report) = &attached {
        let _ = write!(text, "\n{}", report.text);
    }
    if let Some(account) = &document.engine_account {
        let _ = write!(
            text,
            "\n{}",
            if account.made {
                format!("engines run as {}, made for them", account.name)
            } else {
                format!("engines run as {}, which was there", account.name)
            }
        );
    }
    Ok(Report::new(&document, text))
}

/// The request of `--attach-request`, read and checked, with its token file made and the
/// person's agreement asked — before the install changes anything (spec F19, D-F19-20). With
/// `--headless` giving the file is the agreement, and the token must go to a file; in a terminal
/// without it the summary is shown and asked as `fire attach` asks.
fn attaching(
    args: &InstallArgs<'_>,
) -> Result<
    Option<(
        fire_types::AttachmentRequest,
        Option<crate::commands::attach::TokenFile>,
    )>,
    CliError,
> {
    let Some(file) = args.attach_request else {
        return Ok(None);
    };
    if args.headless && args.controller_token_out.is_none() {
        return Err(CliError::usage(
            "--attach-request with --headless needs --controller-token-out: a controller token \
             is never printed to a log. Nothing was installed",
        ));
    }
    let request = crate::commands::attach::request_from_file(file)?;
    request
        .check()
        .map_err(|problem| crate::commands::attach::refused(&problem))?;
    let out = args
        .controller_token_out
        .map(crate::commands::attach::TokenFile::create)
        .transpose()?;
    if !args.headless
        && !crate::commands::attach::Asker::Terminal.agrees(
            &crate::commands::attach::summary(&request),
            &request.controller.name,
        )
    {
        return Err(CliError::usage(
            "nothing was installed: nobody agreed to attach this machine. With --headless, \
             giving the request is the agreement of whoever runs the installer",
        ));
    }
    Ok(Some((request, out)))
}

/// Refuses a root whose install record says another scope than the one asked, before anything
/// changes (spec F19, D-F19-87): the server goes by the record, so what the command says it
/// installs and what runs may never differ. A record that cannot be read is an error; a root not
/// made yet is made with the scope asked.
pub(crate) fn same_scope(root: &Path, scope: InstallScope) -> Result<(), CliError> {
    let Some(record) = fire_state::inspect(root)?.install else {
        return Ok(());
    };
    if record.scope == scope {
        return Ok(());
    }
    Err(CliError::usage(format!(
        "{} was made for {} scope, and this asks for {} scope. Nothing was changed: run it with \
         `--scope {}`, or name another state root with `--state-dir`",
        root.display(),
        record.scope.as_str(),
        scope.as_str(),
        record.scope.as_str()
    )))
}

/// Writes into the install record whether an install of this root made the engines' account
/// (spec F19, D-F19-73). One an earlier install made, found again now, stays made.
pub(crate) fn record_engine_account(
    dir: &StateDir,
    lock: &fire_state::StateLock,
    account: &crate::machine::EngineAccountMade,
) -> Result<(), CliError> {
    let rel = fire_state::RelPath::new(fire_state::layout::files::INSTALL)?;
    let Some(mut record) = dir.read_json::<fire_types::InstallRecord>(&rel)? else {
        return Ok(());
    };
    let made_before = record
        .engine_account
        .as_ref()
        .is_some_and(|before| before.made && before.name == account.name);
    record.engine_account = Some(fire_types::EngineAccountRecord {
        name: account.name.to_owned(),
        made: account.made || made_before,
    });
    dir.write_json(lock, &rel, &record, fire_state::Scrub::Secrets)?;
    Ok(())
}

/// Where the helper was placed (D-F17-13): the system's place on Linux and macOS, beside
/// `fire.exe` on Windows.
fn helper_place() -> Option<std::path::PathBuf> {
    fire_helper::placed::system_place()
        .or_else(|| {
            std::env::current_exe()
                .ok()
                .map(|program| program.with_file_name(fire_helper::placed::PROGRAM))
        })
        .filter(|path| path.is_file())
}
