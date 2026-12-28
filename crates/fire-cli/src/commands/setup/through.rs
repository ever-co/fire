// SPDX-License-Identifier: Apache-2.0
//! `fire setup` asked of the server that holds the state root (spec F15, D-F15-45).
//!
//! Once the setup page has written, `fire serve` holds the lock until it ends. The command then
//! asks that server for what it would have done itself — a plan, its approval, the run carried
//! out, or a run carried on — and says what it would have said: the plan's text, each line of
//! the run's journal as it is written (read from the run's files, which need no lock), and the
//! exit of the run's end. The server carries the run with the ways to the machine it was started
//! with, so a flag that names one is refused here.

use std::cell::Cell;
use std::path::Path;
use std::sync::atomic::Ordering;

use fire_agent::Review;
use fire_agent::events::{Publish as _, of_record};
use fire_state::{RunStore, StateDir};
use fire_types::kb::ConsentFlag;
use fire_types::{ActionCode, Intent, JournalKind, RunId, RunRecord, RunState, StepResult};
use serde_json::json;

use super::{Lines, Voice, agreed, consents, failed, interrupted, show};
use crate::cli::{ClassArg, GlobalArgs, IntentArg, RebootArg, SetupArgs};
use crate::commands::plan;
use crate::exit::{CliError, ExitCode};
use crate::output::{self, Report};
use crate::served::{self, Served};

/// What the command says of a flag that is the server's.
const SERVER_FLAGS: &str = "the Fire server of this state root carries the setup, with the ways \
                            to the machine it was started with: leave out --profile, \
                            --artifact-source, --os-standin, --download-rate, --brain and \
                            --fast, or stop the server";

/// `fire setup`, through `server`.
pub(super) fn run(
    global: &GlobalArgs,
    flags: &SetupArgs,
    root: &Path,
    server: &Served,
) -> Result<Option<Report>, CliError> {
    if flags.profile.is_some()
        || flags.artifact_source.is_some()
        || flags.os_standin.is_some()
        || flags.download_rate.is_some()
        || flags.brain.is_some()
        || flags.fast
    {
        return Err(CliError::usage(SERVER_FLAGS));
    }
    let voice = if flags.events.is_some() {
        Voice::Events
    } else if global.json {
        Voice::Quiet
    } else {
        Voice::Text
    };
    let dir = StateDir::new(root);
    let runs = RunStore::new(&dir);
    let carried = match flags.resume.as_deref() {
        Some(named) => Some(named_run(&runs, named)?),
        None if flags.new => None,
        None => interrupted(&runs)?,
    };
    let (run_id, total) = if let Some(run_id) = carried {
        if voice == Voice::Text {
            output::print_out(&format!(
                "Carrying on runs/{run_id} through the Fire server on port {}.\n",
                server.port()
            ));
        }
        server.post(&format!("/fire/v1/runs/{run_id}/resume"), None, false)?;
        let review: Review = document(server, &format!("/fire/v1/runs/{run_id}/review"))?;
        (run_id, review.actions.len())
    } else {
        match planned_and_approved(flags, &runs, server, voice)? {
            Approved::Carry(run_id, total) => (run_id, total),
            Approved::Shown(report) => return Ok(Some(report)),
        }
    };
    let record = follow(server, &runs, run_id, (voice, total))?;
    let journal = runs.open(run_id)?.read_journal()?.0;
    let report = ended(&record, &journal)?;
    if voice == Voice::Events && !global.json {
        return Ok(None);
    }
    Ok(Some(report))
}

/// What came of the plan: a run to follow, with how many actions it carries out, or a review
/// that is not one to carry out, shown.
enum Approved {
    Carry(RunId, usize),
    Shown(Report),
}

/// The run request the server is asked for: `fire plan`'s flags, as the local API takes them.
fn run_request(flags: &SetupArgs, intent: IntentArg) -> Result<serde_json::Value, CliError> {
    let mut asked = json!({ "kind": "setup", "intent": Intent::from(intent) });
    if let Some(workload) = &flags.workload {
        asked["workload"] = json!(workload);
    }
    // `--model`, by slot: the text slot's as `model`, the others' as `models` (D-F09-146).
    let (text, others) = crate::commands::untested::models_asked(
        &flags.model,
        &crate::commands::plan::slots_asked(&flags.slots)?,
    )?;
    if let Some(model) = &text {
        asked["model"] = json!(model);
    }
    if !others.is_empty() {
        asked["models"] = others
            .iter()
            .map(|(slot, model)| (slot.as_str().to_owned(), json!(model)))
            .collect::<serde_json::Map<String, serde_json::Value>>()
            .into();
    }
    if let Some(class) = flags.max_class {
        asked["max_class"] = json!(fire_types::SafetyClass::from(class));
    }
    if let Some(device) = &flags.device {
        asked["device"] = json!(device);
    }
    // `--slots`, checked here as the command checks it, and asked of the server as the
    // command line names them (D-F09-121).
    if !flags.slots.is_empty() {
        asked["slots"] = json!(crate::commands::plan::slots_asked(&flags.slots)?);
    }
    // The untested ones listed, and the licence classes switched on for this run (spec F09,
    // D-F09-142; F05, D-F05-43): the server holds them to its release as the command would.
    if flags.untested {
        asked["untested"] = json!(true);
    }
    if !flags.licence_use.is_empty() {
        asked["licence_use"] = json!(
            flags
                .licence_use
                .iter()
                .map(|word| word.trim())
                .collect::<Vec<_>>()
        );
    }
    Ok(asked)
}

/// A run planned by the server as `fire plan` plans one, its review shown, and its approval
/// asked for as the command asks it and sent.
fn planned_and_approved(
    flags: &SetupArgs,
    runs: &RunStore<'_>,
    server: &Served,
    voice: Voice,
) -> Result<Approved, CliError> {
    let Some(intent) = flags.intent else {
        return Err(CliError::usage(
            "--intent says what the plan is for, and no interrupted setup is waiting to be \
             carried on: give one of fastest, faster, balanced, smarter, smartest",
        ));
    };
    if flags.reboot == Some(RebootArg::Now) && flags.max_class != Some(ClassArg::S4) {
        return Err(CliError::usage(
            "--reboot now asks for a restart, which needs `--max-class S4`",
        ));
    }
    let asked = run_request(flags, intent)?;
    let (_, made) = server.post("/fire/v1/runs", Some(&asked), true)?;
    let run_id: RunId = serde_json::from_value(made["run_id"].clone())
        .map_err(|_| failed("the server answered a plan with no run"))?;
    // The planning is followed until the server would plan again.
    while !settled(server)? {
        std::thread::sleep(served::FOLLOW);
    }
    let record = runs.open(run_id)?.load()?;
    match record.state {
        RunState::Review => {}
        RunState::Plan => {
            return Err(CliError {
                code: ExitCode::PlanIncomplete,
                message: format!(
                    "runs/{run_id} waits for the answer to a question, which the setup page \
                     asks: `fire open`"
                ),
                holder_pid: None,
                reason: None,
            });
        }
        RunState::PausedBrain => {
            return Err(CliError {
                code: ExitCode::BrainUnavailable,
                message: format!(
                    "runs/{run_id} waits for its brain, which could not be reached; the setup \
                     page carries it on: `fire open`"
                ),
                holder_pid: None,
                reason: None,
            });
        }
        state => {
            return Err(failed(format!(
                "runs/{run_id} ended {} before its review",
                plan::word(&state)
            )));
        }
    }
    let path = format!("/fire/v1/runs/{run_id}/review");
    let shown = server.get(&path)?;
    let review: Review = serde_json::from_value(shown.clone()).map_err(|error| {
        failed(format!(
            "the review of runs/{run_id} cannot be read: {error}"
        ))
    })?;
    let folder = format!("runs/{run_id}");
    let text = plan::plan_text(&review, &folder);
    let outcome = plan::exit_for(review.outcome, review.refused_pick.is_some());
    if outcome != ExitCode::Ok {
        return Ok(Approved::Shown(
            Report::new(&shown, text).with_code(outcome),
        ));
    }
    if voice == Voice::Text {
        output::print_out(text.trim_end_matches(plan::NOTHING_DONE));
    }
    approve(flags, server, (run_id, &review), voice)?;
    Ok(Approved::Carry(run_id, review.actions.len()))
}

/// The approval of a review, asked for as the command asks it — every consent the review lists
/// given with `--consent`, and `--yes` or a yes at the terminal — and sent with the plan's digest.
fn approve(
    flags: &SetupArgs,
    server: &Served,
    (run_id, review): (RunId, &Review),
    voice: Voice,
) -> Result<(), CliError> {
    let needed: Vec<ConsentFlag> = review
        .consents
        .as_ref()
        .map(|needs| needs.iter().map(|need| need.flag).collect())
        .unwrap_or_default();
    let given = consents(&flags.consent, &needed)?;
    if let Some(flag) = needed.iter().find(|flag| !given.contains(flag)) {
        return Err(CliError::before_effect(
            ActionCode::ConsentMissing,
            format!(
                "nothing was done: the plan needs the consent `{}`, which was not given: give it \
                 with `--consent {}`",
                flag.as_str(),
                flag.as_str()
            ),
        ));
    }
    if !(flags.yes || (voice == Voice::Text && agreed())) {
        return Err(CliError::before_effect(
            ActionCode::ConsentMissing,
            format!(
                "nothing was done: the plan in runs/{run_id} is not approved. `fire setup --yes` \
                 makes the plan again and carries it out without asking"
            ),
        ));
    }
    let plan_document = server.get(&format!("/fire/v1/runs/{run_id}/plan"))?;
    let approval = json!({
        "actions_sha256": plan_document["actions_sha256"],
        "consent": given.iter().map(|flag| flag.as_str()).collect::<Vec<_>>(),
        "reboot": match flags.reboot {
            Some(RebootArg::Now) => "now",
            Some(RebootArg::Delegate) => "delegate",
            Some(RebootArg::Ask | RebootArg::Later) | None => "later",
        },
    });
    server.post(
        &format!("/fire/v1/runs/{run_id}/approval"),
        Some(&approval),
        false,
    )?;
    Ok(())
}

/// The run `--resume` names, by its id or its folder.
fn named_run(runs: &RunStore<'_>, named: &str) -> Result<RunId, CliError> {
    named
        .strip_prefix("runs/")
        .unwrap_or(named)
        .parse::<RunId>()
        .ok()
        .filter(|id| runs.list().is_ok_and(|ids| ids.contains(id)))
        .ok_or_else(|| CliError::usage(format!("--resume: `{named}` is no run of this state root")))
}

/// A document of the server, read as its type.
fn document<T: serde::de::DeserializeOwned>(server: &Served, path: &str) -> Result<T, CliError> {
    serde_json::from_value(server.get(path)?).map_err(|error| {
        failed(format!(
            "the server's answer to {path} cannot be read: {error}"
        ))
    })
}

/// Whether the server would plan again: nothing is planned or carried now (spec F12, D-F12-65).
fn settled(server: &Served) -> Result<bool, CliError> {
    Ok(server.get("/fire/v1/status")?["setup"]["offers"]
        .as_array()
        .is_some_and(|offers| offers.iter().any(|offer| offer == "plan")))
}

/// Follows the run the server carries until it is carried no more, saying each line of its
/// journal as the command says its own. An interrupt of the command is the run's cancel.
fn follow(
    server: &Served,
    runs: &RunStore<'_>,
    run_id: RunId,
    (voice, total): (Voice, usize),
) -> Result<RunRecord, CliError> {
    let asked = fire_engines::interrupt::watch().map_err(|error| {
        failed(format!(
            "the command cannot watch for an interrupt: {error}"
        ))
    })?;
    let handle = runs.open(run_id)?;
    let mut last = handle.read_journal()?.0.last().map_or(0, |line| line.seq);
    let open = Cell::new(false);
    let mut cancelled = false;
    loop {
        let over = settled(server)?;
        for line in handle.read_journal()?.0 {
            if line.seq <= last {
                continue;
            }
            last = line.seq;
            match voice {
                Voice::Events => {
                    if let Some(event) = of_record(&line) {
                        Lines.publish(&event);
                    }
                }
                Voice::Text => show(&line, total, &open),
                Voice::Quiet => {}
            }
        }
        if over {
            break;
        }
        if !cancelled && asked.load(Ordering::SeqCst) {
            cancelled = true;
            server.post(&format!("/fire/v1/runs/{run_id}/cancel"), None, false)?;
        }
        std::thread::sleep(served::FOLLOW);
    }
    fire_engines::interrupt::finished();
    if open.replace(false) {
        output::print_out("");
    }
    Ok(handle.load()?)
}

/// What the command says, and exits with, for where the run stopped (spec F15, D-F15-13).
fn ended(record: &RunRecord, journal: &[fire_types::JournalRecord]) -> Result<Report, CliError> {
    let run_id = record.run_id;
    let still = format!(
        "What the run finished is still there: `fire setup` carries it on, `fire undo` takes it \
         back (runs/{run_id})"
    );
    match record.state {
        RunState::Done => Ok(Report::new(
            record,
            format!(
                "\nDone: runs/{run_id}. `{}` names what is set up; `fire undo` takes it back.",
                fire_agent::execute::ACTIVE_FILE
            ),
        )),
        RunState::WaitingReboot => Err(CliError {
            code: ExitCode::RebootNeeded,
            message: format!(
                "runs/{run_id} waits for the computer to restart. Restart it; the setup carries \
                 on by itself where it could arrange that, or with `fire setup --resume {run_id}`"
            ),
            holder_pid: None,
            reason: None,
        }),
        RunState::Cancelled => Err(CliError::while_carried(
            ActionCode::Cancelled,
            format!(
                "the run was stopped, and every engine it had started was stopped first. What it \
                 finished is still there: `fire undo` takes it back, and a new `fire setup` finds \
                 it in place (runs/{run_id})"
            ),
        )),
        // Sent back by the checkpoint (spec F09, D-F09-162): what the command says when it
        // carries the run itself.
        RunState::Review if fire_agent::reestimate::sent_back(journal) => Err(CliError {
            code: ExitCode::ApprovalNeeded,
            message: format!(
                "{}. `fire setup --new` plans again with it; `fire undo` takes back what the run \
                 made (runs/{run_id})",
                said(journal, fire_agent::reestimate::REESTIMATE)
                    .unwrap_or_else(|| "an estimate the plan was approved on moved".to_owned())
            ),
            holder_pid: None,
            reason: Some(super::ESTIMATE_MOVED),
        }),
        RunState::Failed => Err(match last_failure(journal) {
            // A start refused for memory says what was found (spec F09, D-F09-164).
            Some(ActionCode::MemoryNotAvailable)
                if said(journal, fire_agent::reestimate::PLACEMENT).is_some() =>
            {
                CliError::while_carried(
                    ActionCode::MemoryNotAvailable,
                    format!(
                        "an action failed (MEMORY_NOT_AVAILABLE): {}. Free memory there and run \
                         `fire setup` again: it carries the run on and tries the start again; \
                         `fire setup --new` plans again (runs/{run_id})",
                        said(journal, fire_agent::reestimate::PLACEMENT).unwrap_or_default()
                    ),
                )
            }
            Some(code) => CliError::while_carried(
                code,
                format!(
                    "an action failed ({}): {}. {still}",
                    code.as_str(),
                    code.sentence().trim_end_matches('.')
                ),
            ),
            None => CliError {
                code: ExitCode::StepFailed,
                message: format!("an action failed. {still}"),
                holder_pid: None,
                reason: None,
            },
        }),
        state => Err(failed(format!(
            "runs/{run_id} stopped {} rather than at its end; `fire open` shows it",
            plan::word(&state)
        ))),
    }
}

/// The sentence of the last note of `code` in a journal, when there is one.
fn said(lines: &[fire_types::JournalRecord], code: &str) -> Option<String> {
    lines
        .iter()
        .rev()
        .find(|line| {
            line.kind == JournalKind::Note
                && line.outputs.get("code").and_then(serde_json::Value::as_str) == Some(code)
        })
        .and_then(|line| line.message.clone())
}

/// The code of the last action of a journal that failed, as the journal holds it.
fn last_failure(lines: &[fire_types::JournalRecord]) -> Option<ActionCode> {
    lines
        .iter()
        .rev()
        .filter(|line| {
            line.kind == JournalKind::Result
                && matches!(
                    line.result,
                    Some(StepResult::Failed | StepResult::Cancelled)
                )
        })
        .find_map(|line| {
            line.outputs
                .get("code")
                .and_then(|code| serde_json::from_value::<ActionCode>(code.clone()).ok())
        })
}
