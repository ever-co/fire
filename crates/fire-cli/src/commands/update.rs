// SPDX-License-Identifier: Apache-2.0
//! `fire update` (spec F17, D-F17-36 … D-F17-46): checks for a new release of Fire and says
//! what applies to it. Without a server this is a one-shot command under the lock.

use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use fire_state::{Os, ProcessEnv, Resolved, StateDir};
use fire_types::{
    Channel, Config, HelperSummary, InstallRecord, MachineProfile, OsFamily, UpdateApplies,
    UpdateStatus,
};
use fire_update::apply::{Applied, ApplyRequest};
use fire_update::check::{self, CheckRequest, Found, Running};
use fire_update::install::{self, Family};
use fire_update::release::{SystemFacts, Trusting};
use fire_update::source::{DEFAULT_BASE, FolderSource, HostSource, ReleaseSource};
use fire_update::status::{StatusInputs, status};

use crate::build_info;
use crate::cli::{ChannelArg, GlobalArgs};
use crate::exit::{CliError, ExitCode};
use crate::output::Report;

/// The flags of `fire update`.
// Each flag of the command line is one switch here.
#[allow(clippy::struct_excessive_bools)]
pub(crate) struct UpdateArgs<'a> {
    pub(crate) check: bool,
    pub(crate) channel: Option<ChannelArg>,
    pub(crate) from: Option<&'a Path>,
    pub(crate) update_keys: Option<&'a Path>,
    pub(crate) unsigned: bool,
    pub(crate) downgrade: bool,
    pub(crate) allow_layout: bool,
    pub(crate) yes: bool,
    /// The controller's token, while the attachment holds updates (spec F19, D-F19-18).
    pub(crate) controller_token_file: Option<&'a Path>,
    /// Nothing is asked on a terminal (spec F19, D-F19-14).
    pub(crate) headless: bool,
}

/// `fire update [--check]`.
// The command's one order — read, decide, act under the lock, report — in one place.
#[allow(clippy::too_many_lines)]
pub(crate) fn run(global: &GlobalArgs, args: &UpdateArgs<'_>) -> Result<Report, CliError> {
    if args.from.is_none() && (args.update_keys.is_some() || args.unsigned) {
        return Err(CliError::usage(
            "--update-keys and --unsigned are only accepted with --from: they are for a release \
             in a folder of yours, and what they accept is marked development or unsigned and \
             never raises the floor (spec F17, D-F17-26)",
        ));
    }
    // A downgrade is a person's to agree to at a terminal (D-F17-43): `--headless` cannot give
    // it, so a controller cannot install an older Fire (spec F19, D-F19-18).
    if args.downgrade && args.headless {
        return Err(CliError::usage(
            "--downgrade needs a person to agree at a terminal, and --headless asks nobody: a \
             controller waits for a release with a higher sequence (spec F19, D-F19-18)",
        ));
    }
    if args.downgrade && !args.yes {
        return Err(CliError::usage(
            "--downgrade installs a release that is not newer than this one; say so with --yes \
             (spec F17, D-F17-43)",
        ));
    }
    let resolved = resolve(global)?;
    fire_state::layout::check_writable(&resolved.root)?;
    let dir = StateDir::new(&resolved.root);
    let record: InstallRecord = dir
        .read_json(&rel(fire_state::layout::files::INSTALL)?)?
        .ok_or_else(|| {
            CliError::from(fire_state::StateError::NotInitialised {
                root: resolved.root.clone(),
            })
        })?;
    // The update mode in force (spec F19, D-F19-18): while an attachment holds updates, only
    // the controller applies a release, from a folder it hands over, with its token; every
    // check of a release still holds.
    let config = crate::commands::attach::config_in_force(&dir)?;
    if let Some(attachment) = crate::commands::attach::holding_updates(&dir)?
        && args.from.is_some()
    {
        let presented = args
            .controller_token_file
            .map(crate::commands::attach::read_token_file)
            .transpose()?;
        let theirs = presented.is_some_and(|token| {
            crate::commands::attach::is_controller(&attachment, token.expose())
        });
        if !theirs {
            return Err(refused(fire_update::UpdateError::refused(
                fire_update::Reason::UpdatesManaged,
                format!(
                    "updates are applied by {} on this machine: it applies a release with \
                     `--controller-token-file`",
                    attachment.controller.name
                ),
            )));
        }
    }
    if config.updates.mode == fire_types::UpdateMode::Managed && args.from.is_none() {
        return Err(refused(fire_update::UpdateError::refused(
            fire_update::Reason::UpdatesManaged,
            "updates are applied by a controller on this machine (`updates.mode` is managed); \
             it runs `fire update --release` or `--from`",
        )));
    }
    let channel = args.channel.map_or(record.channel, Channel::from);
    let keys = check::keyring(args.update_keys).map_err(refused)?;
    let program = current_program();
    let found = install::find(&program, Family::this(), Some(&dir)).map_err(refused)?;
    let summary = found.summary();
    let running = Running {
        version: build_info::VERSION.to_owned(),
        sequence: found.manifest.as_ref().map(|manifest| manifest.sequence),
        channel: found.manifest.as_ref().map(|manifest| manifest.channel),
        target: build_info::TARGET.to_owned(),
        layout: record.layout_version,
    };
    let facts = facts(&dir);
    let request = CheckRequest {
        channel,
        trusting: Trusting {
            keys: &keys,
            allow_unsigned: args.unsigned,
        },
        running: &running,
        facts: &facts,
        mode: config.updates.mode,
        method: found.method(),
        updatable: summary.writable,
    };
    let source: Box<dyn ReleaseSource> = match args.from {
        Some(dir) => Box::new(FolderSource::new(dir)),
        None => Box::new(HostSource::new(DEFAULT_BASE)),
    };

    let lock =
        crate::writer::acquire(&resolved.root, "update", build_info::VERSION).map_err(|error| {
            CliError::from(error).when_locked(
                "the server of this state root holds it: it checks for updates by itself; to \
                 apply one from the command line, stop it first (`fire service stop`, or end \
                 `fire serve`)",
            )
        })?;
    if args.channel.is_some() {
        set_channel(&dir, &lock, channel)?;
    }
    if !args.check {
        let applied = fire_update::apply::apply(
            source.as_ref(),
            &dir,
            &lock,
            &found,
            &ApplyRequest {
                channel,
                trusting: request.trusting,
                running_version: build_info::VERSION,
                target: build_info::TARGET,
                root_layout: record.layout_version,
                facts: &facts,
                allow_layout: args.allow_layout,
                downgrade: args.downgrade,
                sequence: None,
                family: Family::this(),
                // From the command line nothing watches the new release: the preflight is the
                // whole check, and a server or the service is started again by the person.
                service: false,
                health_timeout_seconds: config.updates.health_timeout_seconds,
                // From the command line nothing goes on probation and no server serves (D-F17-58).
                ready: &[],
            },
            &fire_update::preflight::SystemRunner,
            &fire_update::swap::RealFiles,
        );
        drop(lock);
        let applied = applied.map_err(refused)?;
        let found = install::find(&program, Family::this(), Some(&dir)).map_err(refused)?;
        let document = status(
            &dir,
            &StatusInputs {
                mode: config.updates.mode,
                channel,
                checks: config.updates.check,
                version: build_info::VERSION,
                install: &found,
                helper: HelperSummary::default(),
                in_progress: None,
                next_check: None,
            },
        )
        .map_err(refused)?;
        let text = applied_text(&applied, channel, &found);
        return Ok(Report::new(&document, text));
    }
    let outcome = check::check(source.as_ref(), &dir, &lock, &request);
    drop(lock);
    let found_release = outcome.map_err(refused)?;

    let document = status(
        &dir,
        &StatusInputs {
            mode: config.updates.mode,
            channel,
            checks: config.updates.check,
            version: build_info::VERSION,
            install: &found,
            helper: HelperSummary::default(),
            in_progress: None,
            next_check: None,
        },
    )
    .map_err(refused)?;
    let text = text(&document, &found_release, args.from);
    Ok(Report::new(&document, text))
}

fn text(document: &UpdateStatus, found: &Found, from: Option<&Path>) -> String {
    let mut text = String::new();
    let running = &document.running;
    match found {
        Found::UpToDate => {
            let _ = write!(
                text,
                "fire {} is the newest release on `{}`",
                running.version,
                document.channel.as_str()
            );
        }
        Found::NotNewer { version } => {
            let _ = write!(
                text,
                "the newest release on `{}` is {version}, not newer than fire {}; the next one \
                 above it will be offered",
                document.channel.as_str(),
                running.version
            );
        }
        Found::Available { available, .. } => {
            let _ = writeln!(
                text,
                "fire {} is available on `{}` ({} trust; running {})",
                available.version,
                document.channel.as_str(),
                available.trust.as_str(),
                running.version
            );
            let what = match available.applies {
                UpdateApplies::Ask | UpdateApplies::Auto => {
                    let mut command = "fire update".to_owned();
                    if let Some(dir) = from {
                        let _ = write!(command, " --from {}", dir.display());
                    }
                    format!("`{command}` applies it")
                }
                UpdateApplies::Notice => format!(
                    "this install does not update itself ({}): run the installer again, or update \
                     it the way it was installed",
                    available
                        .reason
                        .as_deref()
                        .unwrap_or("INSTALL_NOT_UPDATABLE")
                ),
                UpdateApplies::Refused => format!(
                    "it cannot be applied here: {}",
                    available.reason.as_deref().unwrap_or("refused")
                ),
            };
            let _ = write!(text, "{what}");
        }
    }
    text
}

fn applied_text(applied: &Applied, channel: Channel, found: &install::Found) -> String {
    match applied {
        Applied::UpToDate => format!(
            "fire {} is the newest release on `{}`; nothing was changed",
            build_info::VERSION,
            channel.as_str()
        ),
        Applied::Committed { from, to } => {
            let mut text = format!(
                "updated fire {from} to {to}; the previous release is kept until the next update"
            );
            if found.manifest.as_ref().is_some_and(|m| m.service.is_some()) {
                text.push_str("\nstart the service again to run it: fire service restart");
            } else {
                text.push_str(
                    "\na server started before runs the old release until it is started again",
                );
            }
            text
        }
        Applied::Probation(watch) => format!(
            "updated fire {} to {}; it is watched until {}",
            watch.from, watch.to, watch.deadline
        ),
    }
}

/// Rewrites `fire.json` with the channel followed, keeping what it does not know (D-F17-43).
pub(crate) fn set_channel(
    dir: &StateDir,
    lock: &fire_state::StateLock,
    channel: Channel,
) -> Result<(), CliError> {
    let rel = rel(fire_state::layout::files::INSTALL)?;
    let Some(mut record) = dir.read_json::<InstallRecord>(&rel)? else {
        return Ok(());
    };
    if record.channel != channel {
        record.channel = channel;
        dir.write_json(lock, &rel, &record, fire_state::Scrub::Secrets)?;
    }
    Ok(())
}

/// What `fire update preflight` prints (D-F17-39).
#[derive(Debug, serde::Serialize)]
struct PreflightReport {
    version: &'static str,
    commit: &'static str,
    target: &'static str,
    /// The state root read at its layout, its settings and the install manifest read, a
    /// listener started and answered.
    ready: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    why: Option<String>,
}

/// `fire update preflight --state-dir <root> --expect <version> <commit> <target>`: what a
/// staged release is run with before anything is replaced (D-F17-39). It changes nothing.
pub(crate) fn preflight(global: &GlobalArgs, expect: &[String]) -> Report {
    let mut why = preflight_checks(global).err();
    if why.is_none()
        && (expect.first().map(String::as_str) != Some(build_info::VERSION)
            || expect.get(2).map(String::as_str) != Some(build_info::TARGET))
    {
        why = Some(format!(
            "this program is {} for {}, not what the release lists",
            build_info::VERSION,
            build_info::TARGET
        ));
    }
    let document = PreflightReport {
        version: build_info::VERSION,
        commit: build_info::COMMIT,
        target: build_info::TARGET,
        ready: why.is_none(),
        why,
    };
    let text = serde_json::to_string(&document).unwrap_or_default();
    let ready = document.ready;
    let report = Report::new(&document, text);
    if ready {
        report
    } else {
        report.with_code(ExitCode::Failed)
    }
}

fn preflight_checks(global: &GlobalArgs) -> Result<(), String> {
    let resolved = resolve(global).map_err(|error| error.message)?;
    let inspection = fire_state::inspect(&resolved.root).map_err(|error| error.to_string())?;
    if !inspection.initialised {
        return Err("there is no state root".to_owned());
    }
    let dir = StateDir::new(&resolved.root);
    let config = rel(fire_state::layout::files::CONFIG).map_err(|error| error.message)?;
    dir.read_json::<Config>(&config)
        .map_err(|error| error.to_string())?;
    install::find(&current_program(), Family::this(), Some(&dir))
        .map_err(|error| error.to_string())?;
    answers_itself().map_err(|error| format!("no listener could answer itself: {error}"))
}

/// Starts a listener on a free loopback port and asks it once.
fn answers_itself() -> std::io::Result<()> {
    use std::io::{Read as _, Write as _};
    let listener = std::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, 0))?;
    let address = listener.local_addr()?;
    let server = std::thread::spawn(move || -> std::io::Result<()> {
        let (mut stream, _) = listener.accept()?;
        let mut buffer = [0_u8; 1024];
        let _ = stream.read(&mut buffer)?;
        stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok")
    });
    let mut client =
        std::net::TcpStream::connect_timeout(&address, std::time::Duration::from_secs(5))?;
    client.set_read_timeout(Some(std::time::Duration::from_secs(5)))?;
    client.write_all(b"GET /fire/v1/status HTTP/1.1\r\nhost: 127.0.0.1\r\n\r\n")?;
    let mut answer = String::new();
    client.read_to_string(&mut answer)?;
    server
        .join()
        .map_err(|_| std::io::Error::other("the listener's thread ended"))??;
    if answer.starts_with("HTTP/1.1 200") {
        Ok(())
    } else {
        Err(std::io::Error::other("the answer was not a success"))
    }
}

/// The program running, as the system names it.
fn current_program() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

/// What a release's `minimum_os` is held to: the saved machine profile's facts, when there is
/// one. Without it every fact is unknown and passes.
pub(crate) fn facts(dir: &StateDir) -> SystemFacts {
    let os = match build_info::TARGET {
        target if target.contains("windows") => "windows",
        target if target.contains("apple") => "macos",
        _ => "linux",
    };
    let mut facts = SystemFacts {
        os: os.to_owned(),
        ..SystemFacts::default()
    };
    let Ok(rel) = fire_state::RelPath::new("machine/profile.json") else {
        return facts;
    };
    if let Ok(Some(profile)) = dir.read_json::<MachineProfile>(&rel) {
        let os_facts = &profile.os;
        match os_facts.family {
            OsFamily::Windows => facts.windows.clone_from(&os_facts.build),
            OsFamily::Macos => facts.macos.clone_from(&os_facts.version),
            OsFamily::Linux => facts.glibc.clone_from(&os_facts.libc_version),
            OsFamily::Other => {}
        }
    }
    facts
}

fn rel(path: &str) -> Result<fire_state::RelPath, CliError> {
    Ok(fire_state::RelPath::new(path)?)
}

fn resolve(global: &GlobalArgs) -> Result<Resolved, CliError> {
    let scope = global.scope.map(fire_types::InstallScope::from);
    Ok(crate::machine::resolve(
        global.state_dir.as_deref(),
        scope,
        Os::current(),
        &ProcessEnv,
    )?)
}

/// A refusal of `fire-update`, as the command line reports it (spec F17, D-F17-48).
pub(crate) fn refused(error: fire_update::UpdateError) -> CliError {
    use fire_update::{Class, UpdateError};
    match error {
        UpdateError::Refused { reason, message } => {
            let code = match reason.class() {
                Class::Integrity => ExitCode::ReleaseIntegrity,
                Class::Unavailable => ExitCode::ReleaseUnavailable,
                Class::Artifact => ExitCode::ArtifactIntegrity,
                Class::Platform => ExitCode::UnsupportedPlatform,
                Class::NotWritable => ExitCode::ElevationNeeded,
                Class::Conflict => ExitCode::Conflict,
                Class::Service => ExitCode::ServiceFailed,
                Class::RolledBack => ExitCode::UpdateRolledBack,
                Class::Failed => ExitCode::Failed,
            };
            CliError {
                code,
                message,
                holder_pid: None,
                reason: Some(reason.as_str()),
            }
        }
        UpdateError::State(state) => CliError::from(state),
    }
}
