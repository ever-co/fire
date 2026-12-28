// SPDX-License-Identifier: Apache-2.0
//! `fire` — Ever Fire's command line (spec F15).
//!
//! This file parses the arguments, runs one command, and turns its result into output and an
//! exit code. The commands hold no logic of their own: they call `fire-state` in M0, and the
//! local API from M2.

mod build_info;
mod cli;
mod commands;
mod engine_account;
mod exit;
mod found;
mod knowledge;
mod live;
mod machine;
mod machine_key;
mod opener;
mod output;
mod served;
mod system;
mod transport;
mod writer;

use clap::Parser;
use clap::error::ErrorKind;

use crate::cli::{AuthCommand, BrainCommand, Cli, Command, KbCommand, StateCommand};
use crate::exit::{CliError, ExitCode};
use crate::output::Report;

fn main() -> std::process::ExitCode {
    // A probe's reader asked of this executable as a child: answered before anything else, and
    // then this process ends (spec F02, D-F02-57). Otherwise every probe this process makes
    // reads Vulkan and Level Zero in such a child.
    if let Some(code) = fire_probe::isolate::answer_if_asked() {
        return std::process::ExitCode::from(code);
    }
    fire_probe::isolate::enable();
    std::process::ExitCode::from(run().number())
}

fn run() -> ExitCode {
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => return parse_failure(&error),
    };
    let as_json = cli.global.json;
    // In a test over the machine's stand-in, the engines' account is the stand-in's too (spec
    // F19, D-F19-64).
    let machine = machine::Machine::current();
    #[cfg(debug_assertions)]
    if cli.require_test_machine && matches!(machine, machine::Machine::Real) {
        output::print_error(
            as_json,
            &CliError::usage("--require-test-machine needs a nonempty FIRE_TEST_MACHINE"),
        );
        return ExitCode::Usage;
    }
    machine.account_for_this_process();
    match dispatch(&cli) {
        Ok(Some(report)) => {
            output::print_report(as_json, &report);
            report.code
        }
        Ok(None) => ExitCode::Ok,
        Err(error) => {
            output::print_error(as_json, &error);
            error.code
        }
    }
}

/// Runs the chosen command. `None` means the command printed its own output.
// One arm per command: the table of commands is read in one place.
#[allow(clippy::too_many_lines)]
fn dispatch(cli: &Cli) -> Result<Option<Report>, CliError> {
    if cli.version {
        // `--version` is always the plain line; `fire version --json` is the document.
        output::print_out(&build_info::version_line());
        return Ok(None);
    }
    let global = &cli.global;
    match &cli.command {
        None => Err(CliError::usage(
            "no command given; run `fire --help` for the list",
        )),
        Some(Command::Version) => Ok(Some(commands::version::run())),
        Some(Command::Probe {
            fast,
            full,
            out,
            save,
            gpu_allocation,
            yes,
        }) => {
            let _ = fast;
            let allocation = commands::probe::consent(*gpu_allocation, *yes)?;
            commands::probe::run(global, *full, out.as_deref(), *save, allocation).map(Some)
        }
        Some(Command::Kb { command }) => match command.clone().unwrap_or(KbCommand::Status) {
            KbCommand::Sync {
                channel,
                kb_source,
                kb_keys,
                candidates,
            } => commands::kb::sync(
                global,
                channel,
                (kb_source.as_deref(), kb_keys.as_deref()),
                candidates.map(Into::into),
            )
            .map(Some),
            KbCommand::Status => commands::kb::status(global).map(Some),
            KbCommand::Class { profile, full } => {
                commands::kb::class(global, profile.as_deref(), full).map(Some)
            }
            KbCommand::Search { query, budget } => {
                commands::kb::search(global, &query, budget).map(Some)
            }
            KbCommand::Show { id } => commands::kb::show(global, &id).map(Some),
            KbCommand::Verify { kb_keys } => {
                commands::kb::verify(global, kb_keys.as_deref()).map(Some)
            }
        },
        Some(Command::State { command }) => match command.unwrap_or(StateCommand::Show) {
            StateCommand::Show => commands::state::show(global).map(Some),
            StateCommand::Init => commands::state::init(global).map(Some),
            StateCommand::Hold { seconds } => commands::state::hold(global, seconds).map(|()| None),
        },
        Some(Command::Brain { command }) => match command {
            None
            | Some(BrainCommand::List {
                kb_source: None, ..
            }) => commands::brain::list(global, None).map(Some),
            Some(BrainCommand::List { kb_source }) => {
                commands::brain::list(global, kb_source.as_ref()).map(Some)
            }
            Some(BrainCommand::Test {
                brain,
                show_sent,
                answer,
            }) => commands::brain::test(global, *brain, *show_sent, answer.as_deref()).map(Some),
            Some(BrainCommand::Set(args)) => commands::brain::set(global, args).map(Some),
        },
        Some(Command::Plan {
            intent,
            model,
            brain,
            profile,
            fast,
            max_class,
            workload,
            device,
            slots,
            untested,
            licence_use,
        }) => commands::plan::slots_asked(slots)
            .and_then(|slots| {
                commands::plan::run(
                    global,
                    *intent,
                    model,
                    *brain,
                    profile.as_deref(),
                    *fast,
                    max_class.map(Into::into),
                    (workload.as_deref(), device.as_deref(), &slots),
                    (*untested, licence_use.as_slice()),
                )
            })
            .map(Some),
        Some(Command::Setup(args)) => commands::setup::run(global, args),
        Some(Command::Keys { command }) => commands::keys::run(global, command).map(Some),
        Some(Command::Share { command }) => {
            commands::share::run(global, command.as_ref()).map(Some)
        }
        Some(Command::Models {
            command,
            untested,
            search,
            limit,
        }) => match command {
            Some(command) => commands::models::run(global, command).map(Some),
            None if *untested => {
                commands::models::untested(global, search.as_deref(), *limit).map(Some)
            }
            None => Err(CliError::usage(
                "`fire models` takes `load <model>`, `unload <model>`, or `--untested` to list \
                 the model candidates nobody here has run",
            )),
        },
        Some(Command::Engines { command }) => commands::engines::run(global, command).map(Some),
        Some(Command::Status) => commands::status::run(global).map(Some),
        Some(Command::Attach(args)) => commands::attach::run(global, args).map(Some),
        Some(Command::Attachment { command }) => {
            commands::attach::show(global, command.as_ref()).map(Some)
        }
        Some(Command::Detach {
            controller_token_file,
            ..
        }) => commands::attach::detach_command(global, controller_token_file.as_deref()).map(Some),
        Some(undo @ Command::Undo { .. }) => commands::undo::dispatch(global, undo).map(Some),
        Some(Command::Auth { command }) => match command.unwrap_or(AuthCommand::Status) {
            AuthCommand::Status => commands::auth::status(global).map(Some),
            AuthCommand::Login { browser } => commands::auth::login(global, browser).map(Some),
            AuthCommand::Logout => commands::auth::logout(global).map(Some),
        },
        Some(serve @ Command::Serve { .. }) => serve_from(global, serve).map(|()| None),
        Some(Command::Open { no_browser, port }) => {
            commands::open::run(global, *no_browser, *port).map(Some)
        }
        Some(Command::Update {
            internal: Some(cli::UpdateInternal::Preflight { expect }),
            ..
        }) => Ok(Some(commands::update::preflight(global, expect))),
        Some(Command::Update {
            internal: Some(cli::UpdateInternal::Watch { sequence }),
            ..
        }) => commands::update_served::watch(global, *sequence).map(Some),
        Some(Command::Update {
            internal: None,
            check,
            channel,
            from,
            update_keys,
            unsigned,
            downgrade,
            allow_layout,
            yes,
            controller_token_file,
            headless,
        }) => commands::update::run(
            global,
            &commands::update::UpdateArgs {
                check: *check,
                channel: *channel,
                from: from.as_deref(),
                update_keys: update_keys.as_deref(),
                unsigned: *unsigned,
                downgrade: *downgrade,
                allow_layout: *allow_layout,
                yes: *yes,
                controller_token_file: controller_token_file.as_deref(),
                headless: *headless,
            },
        )
        .map(Some),
        Some(Command::Install {
            method,
            release,
            channel,
            unsigned,
            no_service,
            headless,
            attach_request,
            controller_token_out,
        }) => commands::install::run(
            global,
            &commands::install::InstallArgs {
                method: (*method).into(),
                release,
                channel: *channel,
                unsigned: *unsigned,
                no_service: *no_service,
                headless: *headless,
                attach_request: attach_request.as_deref(),
                controller_token_out: controller_token_out.as_deref(),
            },
        )
        .map(Some),
        Some(Command::Uninstall {
            purge,
            purge_models,
            remove_program,
            yes,
            // Nothing of an uninstall asks on a terminal: `--purge` takes `--yes` (D-F19-14).
            headless: _,
        }) => commands::uninstall::run(
            global,
            &commands::uninstall::UninstallArgs {
                purge: *purge,
                purge_models: *purge_models,
                remove_program: *remove_program,
                yes: *yes,
            },
        )
        .map(Some),
        Some(Command::Stop) => commands::stop::run(global).map(Some),
        Some(Command::Service { command }) => {
            commands::service::run(global, command.into()).map(Some)
        }
    }
}

/// `fire serve`, from its flags.
fn serve_from(global: &cli::GlobalArgs, command: &Command) -> Result<(), CliError> {
    let Command::Serve {
        port,
        log_requests,
        open,
        kb_source,
        kb_keys,
        artifact_source,
        os_standin,
        profile,
        download_rate,
        telemetry_replay,
        update_source,
        update_keys,
        service,
    } = command
    else {
        return Err(CliError::usage("this is not `fire serve`"));
    };
    if *service {
        return commands::serve::run_as_service(global, *port, *log_requests);
    }
    commands::serve::run(
        global,
        *port,
        *log_requests,
        *open,
        commands::serve::Development {
            kb_source: kb_source.clone(),
            kb_keys: kb_keys.clone(),
            artifact_source: artifact_source.clone(),
            os_standin: os_standin.clone(),
            profile: profile.clone(),
            download_rate: *download_rate,
            telemetry_replay: telemetry_replay.clone(),
            update_source: update_source.clone(),
            update_keys: update_keys.clone(),
        },
        None,
    )
}

/// The parser refused the command line, or was asked for help.
fn parse_failure(error: &clap::Error) -> ExitCode {
    if matches!(error.kind(), ErrorKind::DisplayHelp) {
        let _ = error.print();
        return ExitCode::Ok;
    }
    if std::env::args().any(|arg| arg == "--json") {
        // The first line of the parser's message, without its `error: ` prefix.
        let rendered = error.to_string();
        let message = rendered.lines().next().unwrap_or("invalid command line");
        let message = message.strip_prefix("error: ").unwrap_or(message);
        output::print_error(true, &CliError::usage(message));
    } else {
        let _ = error.print();
    }
    ExitCode::Usage
}
