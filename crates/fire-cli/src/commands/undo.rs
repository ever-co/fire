// SPDX-License-Identifier: Apache-2.0
//! `fire undo` (spec F09, D-F09-53; spec F15, D-F15-15).
//!
//! Takes back what a setup did: the newest run that still has effects, the run that is named,
//! or every such run, newest first. An undo is a replay inside the run it undoes — its undo
//! log, last effect first, through the recipe engine's inverses — and whether a run still has
//! effects is read from that log and never from its state.
//!
//! A model file is kept unless `--models` asks for it: it is the one thing a run fetches that
//! is of use without the rest. What was kept is printed with the files that hold it, and the
//! one command that removes it.

use std::fmt::Write as _;
use std::path::Path;

use fire_agent::Site;
use fire_agent::execute;
use fire_kb::Kb;
use fire_recipe::exec::{
    Approved, Executor, History, Inverse, Models, Setup, StateRecorder, undo_order, undoable,
    unregister_unaccounted,
};
use fire_recipe::{Cancel, Limits, RollBack};
use fire_state::{Os, ProcessEnv, RunHandle, RunStore, StateDir, StateLock, layout, replay};
use fire_store::{FetchOptions, Via, files_of};
use fire_types::action::ActionPreview;
use fire_types::action::Grants;
use fire_types::{
    ActionCode, MachineId, RunId, RunState, SafetyClass, StepRef, Timestamp, UndoAction, UndoKind,
    UndoRecord,
};

use crate::build_info;
use crate::cli::{Command, GlobalArgs};
use crate::commands::plan::{self, word};
use crate::commands::setup::{self, NEEDS_THE_ROOT};
use crate::exit::{CliError, ExitCode};
use crate::output::Report;
use crate::system::Ways;

// What an undo did is `fire_types::UndoReport`: the document this command prints is the
// `result` of an undo the local API carries (spec F15, D-F15-20; spec F12, D-F12-62).
use fire_types::{
    RunUndone, UndoKept as Kept, UndoLeft as Left, UndoReport as Undone, UndoStopped as Stopped,
};

fn incomplete(code: ActionCode, message: String) -> CliError {
    CliError {
        code: ExitCode::UndoIncomplete,
        message,
        holder_pid: None,
        reason: Some(code.as_str()),
    }
}

/// `fire undo`, from its flags.
pub(crate) fn dispatch(global: &GlobalArgs, command: &Command) -> Result<Report, CliError> {
    let Command::Undo {
        run: named,
        models,
        all,
        os_standin,
        profile,
        headless: _,
    } = command
    else {
        return Err(CliError::usage("this is not `fire undo`"));
    };
    run(
        global,
        named.as_deref(),
        (*models, *all),
        os_standin.as_deref(),
        profile.as_deref(),
    )
}

/// `fire undo [<run>] [--models] [--all] [--os-standin <dir>] [--profile <file>]`.
fn run(
    global: &GlobalArgs,
    run: Option<&str>,
    (models, all): (bool, bool),
    os_standin: Option<&Path>,
    profile: Option<&Path>,
) -> Result<Report, CliError> {
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        Os::current(),
        &ProcessEnv,
    )?;
    let install = layout::check_writable(&resolved.root)?;
    let dir = StateDir::new(&resolved.root);
    // The same ways to the machine as `fire setup` (spec F15, D-F15-29): an elevated record is
    // undone through the helper, and a waiting run's hook is cleared.
    let development = Kb::open(&resolved.root)?
        .current()
        .is_some_and(|current| current.trust == fire_types::kb::TrustLevel::Development);
    let ways = Ways::open(os_standin, development)?;
    // A profile of another machine stands in for this one only for a release trusted for
    // development, as for `fire setup` (spec F15, D-F15-32).
    if profile.is_some() && !development {
        return Err(CliError::usage(
            "--profile reads a run's actions again for a recorded machine, which is accepted \
             only when the synced release of the knowledge base is one trusted for development; \
             this one is not",
        ));
    }
    let machine = Machine {
        id: install.machine_id,
        profile,
        development,
    };
    let lock = match crate::writer::acquire(&resolved.root, "undo", build_info::VERSION) {
        Ok(lock) => lock,
        Err(error) => {
            let refused = CliError::from(error).when_locked(NEEDS_THE_ROOT);
            // While `fire serve` holds the root, it undoes the runs (spec F15, D-F15-45), with
            // the ways to the machine it was started with.
            let server =
                crate::served::instead_of(&resolved.root, &refused, "undo").ok_or(refused)?;
            if os_standin.is_some() || profile.is_some() {
                return Err(CliError::usage(SERVER_FLAGS));
            }
            return through(&server, &dir, run, (models, all));
        }
    };
    let runs = RunStore::new(&dir);

    let models = if models { Models::Remove } else { Models::Keep };
    let wanted = chosen(&dir, run, models, all)?;

    // An interrupt is looked for between two runs: one run's undo is replayed whole, so
    // that no run is left half undone by being asked to end (spec F09, D-F09-65).
    let asked = fire_engines::interrupt::watch().map_err(|error| CliError {
        code: ExitCode::Failed,
        message: format!("the command cannot watch for an interrupt: {error}"),
        holder_pid: None,
        reason: None,
    })?;
    let mut document = Undone {
        reason: None,
        runs: Vec::new(),
    };
    let mut text = String::new();
    for id in wanted {
        if asked.load(std::sync::atomic::Ordering::SeqCst) {
            fire_engines::interrupt::finished();
            return Err(CliError::while_carried(
                ActionCode::Cancelled,
                format!(
                    "the undo was stopped before runs/{id}; {} undone before it. `fire undo` \
                     goes on from there",
                    match document.runs.len() {
                        1 => "1 run was".to_owned(),
                        count => format!("{count} runs were"),
                    }
                ),
            ));
        }
        let handle = runs.open(id)?;
        // Runs are undone newest first: a later run may rest on what this one made.
        undo_order(&dir, id).map_err(|refused| {
            incomplete(
                refused.code,
                format!("runs/{id} was not undone: {}", refused.detail),
            )
        })?;
        let (one, records) = undo_one(&dir, &lock, &handle, models, (&ways, &machine))?;
        describe(&mut text, &one, &records);
        document.runs.push(one);
    }
    if document.runs.is_empty() {
        text.push_str("Nothing to undo: no run has an effect that is still there.");
    }
    fire_engines::interrupt::finished();
    // A record that could not be applied, or one left that the plan did not say would be, is
    // an undo that is not whole, and a script sees it in the exit code and in `reason`; a record
    // the person approved as irreversible is reported and is no failure (D-F15-40).
    document.reason = incomplete_reason(&document.runs);
    let code = if document.reason.is_some() {
        ExitCode::UndoIncomplete
    } else {
        ExitCode::Ok
    };
    Ok(Report::new(&document, text.trim_end().to_owned()).with_code(code))
}

/// What a command that asks the server says of a flag that is the server's (D-F15-45).
const SERVER_FLAGS: &str = "the Fire server of this state root undoes the runs, with the ways to \
                            the machine it was started with: leave out --os-standin and \
                            --profile, or stop the server";

/// The runs `fire undo` undoes (D-F15-15): the one named, or those with something to undo,
/// newest first — all of them, or the newest. Read without the lock.
fn chosen(
    dir: &StateDir,
    run: Option<&str>,
    models: Models,
    all: bool,
) -> Result<Vec<RunId>, CliError> {
    if let Some(text) = run {
        let known = RunStore::new(dir).list()?;
        let named = text
            .trim_start_matches("runs/")
            .parse::<RunId>()
            .ok()
            .filter(|id| known.contains(id));
        let Some(id) = named else {
            return Err(CliError::usage(format!(
                "`{text}` is not a run of this state root"
            )));
        };
        return Ok(vec![id]);
    }
    let mut found =
        undoable(dir, models).map_err(|refused| incomplete(refused.code, refused.detail))?;
    if !all {
        found.truncate(1);
    }
    Ok(found)
}

/// `fire undo` asked of the server that holds the root (spec F15, D-F15-45): the runs are chosen
/// as the command chooses them, each undone by the server as an operation that is followed to
/// its end, and the document, the text and the exit are the command's own.
fn through(
    server: &crate::served::Served,
    dir: &StateDir,
    run: Option<&str>,
    (models, all): (bool, bool),
) -> Result<Report, CliError> {
    let wanted = chosen(
        dir,
        run,
        if models { Models::Remove } else { Models::Keep },
        all,
    )?;
    let runs = RunStore::new(dir);
    let mut document = Undone {
        reason: None,
        runs: Vec::new(),
    };
    let mut text = String::new();
    for id in wanted {
        let (_, started) = server.post(
            &format!("/fire/v1/runs/{id}/undo"),
            Some(&serde_json::json!({ "models": models })),
            false,
        )?;
        let ended = crate::served::followed(server, &started)?;
        if ended["state"] != "succeeded" {
            return Err(crate::served::failed_with(&ended));
        }
        let report: Undone =
            serde_json::from_value(ended["result"].clone()).map_err(|error| CliError {
                code: ExitCode::Failed,
                message: format!("the server's undo report could not be read: {error}"),
                holder_pid: None,
                reason: None,
            })?;
        let records = runs.open(id)?.read_undo()?.0;
        for one in report.runs {
            describe(&mut text, &one, &records);
            document.runs.push(one);
        }
    }
    if document.runs.is_empty() {
        text.push_str("Nothing to undo: no run has an effect that is still there.");
    }
    document.reason = incomplete_reason(&document.runs);
    let code = if document.reason.is_some() {
        ExitCode::UndoIncomplete
    } else {
        ExitCode::Ok
    };
    Ok(Report::new(&document, text.trim_end().to_owned()).with_code(code))
}

/// Why an undo is not whole, read from what it did to each run: a record that could not be
/// applied first, then a record left that the approved plan did not show as irreversible.
fn incomplete_reason(runs: &[RunUndone]) -> Option<ActionCode> {
    if runs.iter().any(|run| run.failed.is_some()) {
        Some(ActionCode::UndoFailed)
    } else if runs.iter().any(|run| !run.left.is_empty()) {
        Some(ActionCode::UndoIrreversible)
    } else {
        None
    }
}

/// The steps whose actions the approved plan showed as irreversible before approval: the
/// review's action list and the alternates' lists the approval covers (spec F15, D-F15-40).
/// A run whose review or plan cannot be read, or lists no actions, approved none.
fn approved_irreversible(dir: &StateDir, handle: &RunHandle<'_>) -> Vec<StepRef> {
    let listed: Vec<ActionPreview> = setup::stored_review(dir, handle)
        .map(|review| review.actions)
        .unwrap_or_default();
    let alternates: Vec<ActionPreview> = handle
        .plan()
        .ok()
        .flatten()
        .filter(|plan| plan.approval.is_some())
        .map(|plan| {
            plan.alternates
                .into_iter()
                .flat_map(|alternate| alternate.actions)
                .collect()
        })
        .unwrap_or_default();
    listed
        .into_iter()
        .chain(alternates)
        .filter(|preview| preview.undo == UndoKind::Irreversible)
        .map(|preview| preview.step)
        .collect()
}

/// The irreversible records an undo left that the approved plan did not show as irreversible:
/// a record whose step is not one of `approved`, or that names no step (spec F15, D-F15-40).
fn left_unapproved(
    records: &[UndoRecord],
    irreversible: &[u64],
    approved: &[StepRef],
) -> Vec<Left> {
    irreversible
        .iter()
        .filter_map(|seq| records.iter().find(|record| record.seq == *seq))
        .filter(|record| {
            record
                .step
                .as_ref()
                .is_none_or(|step| !approved.contains(step))
        })
        .map(|record| Left {
            undo_ref: record.seq,
            step: record.step.clone(),
            reason: match &record.action {
                UndoAction::Irreversible { reason } => reason.clone(),
                _ => "the record cannot be applied".to_owned(),
            },
        })
        .collect()
}

/// Undoes one run (spec F09, D-F09-53): the instances no record accounts for first, then the
/// run is set to `ROLLING_BACK`, its undo log is replayed, and its state is put back.
fn undo_one(
    dir: &StateDir,
    lock: &StateLock,
    handle: &RunHandle<'_>,
    models: Models,
    (reach, machine): (&Ways, &Machine<'_>),
) -> Result<(RunUndone, Vec<UndoRecord>), CliError> {
    let run_id = handle.run_id();
    let records = handle.read_undo()?.0;
    let unregistered = unregister_unaccounted(dir, lock, run_id, &records).map_err(|reason| {
        incomplete(
            ActionCode::UndoFailed,
            format!("runs/{run_id} was not undone: {reason}"),
        )
    })?;

    let mut run = handle.load()?;
    // An undo that was itself interrupted left the run rolling back: the state to put back
    // is the one that undo found.
    let was = if run.state == RunState::RollingBack {
        handle
            .read_journal()?
            .0
            .iter()
            .rev()
            .filter_map(|line| line.transition.as_ref())
            .find(|moved| moved.to == RunState::RollingBack)
            .map_or(RunState::Failed, |moved| moved.from)
    } else {
        run.state
    };
    let mut move_to = |to: RunState, from: RunState| -> Result<(), CliError> {
        // The recorder is opened for this one line and closed again: the replay writes the
        // journal through a handle of its own.
        StateRecorder::open(dir, lock, handle, from)?.transition(to)?;
        run.state = to;
        run.updated = Timestamp::now();
        handle.save(lock, &run)?;
        Ok(())
    };
    move_to(RunState::RollingBack, was)?;
    let mut inverse = Inverse::new(dir, lock, models);
    if let Some(through) = reach.elevation() {
        inverse = inverse.with_elevation(through);
    }
    if let Some(waiting) = reach.waiting() {
        inverse = inverse.with_waiting(waiting);
    }
    if let Some(personal) = reach.personal() {
        inverse = inverse.with_personal(personal);
    }
    if let Some(containers) = reach.containers() {
        inverse = inverse.with_containers(containers);
    }
    let steps = RollbackSteps {
        dir,
        lock,
        handle,
        reach,
        machine,
    };
    inverse = inverse.with_rollback(&steps);
    let report = replay(handle, lock, RunState::RollingBack, &mut inverse);
    move_to(was, RunState::RollingBack)?;
    let report = report?;

    let kept = report
        .kept
        .iter()
        .map(|seq| {
            let artifact = records
                .iter()
                .find(|record| record.seq == *seq)
                .and_then(|record| match &record.action {
                    UndoAction::RemoveArtifact { artifact } => Some(artifact.clone()),
                    _ => None,
                });
            Kept {
                undo_ref: *seq,
                files: artifact
                    .as_ref()
                    .map(|artifact| files_of(dir, artifact))
                    .unwrap_or_default(),
                artifact,
            }
        })
        .collect();
    let left = left_unapproved(
        &records,
        &report.irreversible,
        &approved_irreversible(dir, handle),
    );
    Ok((
        RunUndone {
            run_id,
            undone: report.undone,
            already_undone: report.already_undone,
            kept,
            irreversible: report.irreversible,
            left,
            unregistered,
            failed: report.failed.map(|failure| Stopped {
                undo_ref: failure.seq,
                reason: failure.reason,
            }),
        },
        records,
    ))
}

/// The machine an undo derives a run's approved list for: this one probed now, or a recorded
/// profile for a release trusted for development (spec F15, D-F15-32).
struct Machine<'a> {
    id: MachineId,
    profile: Option<&'a Path>,
    development: bool,
}

/// A variant's own `rollback` steps, carried out when the replay reaches their record (spec F04,
/// D-F04-132): the run's approved list derived again as `fire setup` derives it — the release
/// the run was planned on, the machine, the calibration, the grant the approval recorded — and
/// compared with the digest its plan recorded; then the executor carries that variant's actions
/// of phase `rollback` out over the run's own files, through the same ways to the machine.
struct RollbackSteps<'a> {
    dir: &'a StateDir,
    lock: &'a StateLock,
    handle: &'a RunHandle<'a>,
    reach: &'a Ways,
    machine: &'a Machine<'a>,
}

impl RollBack for RollbackSteps<'_> {
    fn roll_back(&self, record: &UndoRecord) -> Result<(), String> {
        let said = |error: CliError| error.message;
        let kb = Kb::open(self.dir.root()).map_err(|error| error.to_string())?;
        let release = kb.release().map_err(|error| error.to_string())?;
        let review = setup::stored_review(self.dir, self.handle).map_err(said)?;
        if review.kb_release != release.release() {
            return Err(format!(
                "the approved list changed: the run was planned on release {} of the knowledge \
                 base, and release {} is in use now",
                review.kb_release,
                release.release()
            ));
        }
        let plan = self
            .handle
            .plan()
            .map_err(|error| error.to_string())?
            .ok_or("the run holds no plan")?;
        let approval = plan
            .approval
            .clone()
            .ok_or("the run's plan was never approved")?;
        let profile = match self.machine.profile {
            Some(path) => plan::read_profile(path),
            None => setup::probed(self.dir.root(), self.machine.id, false),
        }
        .map_err(said)?;
        let site = pinned_to(
            self.handle,
            Site::new(release, &profile)
                .calibrated(plan::calibration(self.dir))
                .granting(
                    approval.granted(),
                    crate::system::helper_for_planning(self.machine.development),
                ),
        )?;
        let actions = execute::actions(&site, &review).map_err(|refused| {
            format!(
                "the approved list changed: it is not made again here ({}: {})",
                refused.code.as_str(),
                refused.detail
            )
        })?;
        // The values each recipe's parameters had in the approved list, which the helper makes
        // an elevated rollback step again from (spec F09, D-F09-77).
        let bindings = execute::bindings(&site, &review, &fire_agent::Retried::new());
        let grants = Grants {
            consent: approval.consent.clone(),
            max_class: approval.granted().max(SafetyClass::S2),
            approval: Some(approval),
        };
        let transport = fire_store::https(
            &format!("fire/{}", build_info::VERSION),
            &FetchOptions::default().limits,
        );
        let mut now = setup::Now {
            site: &site,
            plan: &plan,
        };
        let mut executor = Executor::new(
            Setup {
                dir: self.dir,
                lock: self.lock,
                release,
                run: self.handle.run_id(),
                via: Via::network(&transport),
                fetch: FetchOptions {
                    free_bytes: fire_probe::free_space(self.dir.root()),
                    ..FetchOptions::default()
                },
                limits: Limits::default(),
            },
            &mut now,
        );
        if let Some(through) = self.reach.elevation() {
            executor = executor.with_elevation(through, release.release(), &bindings);
        }
        if let Some(waiting) = self.reach.waiting() {
            executor = executor.with_waiting(waiting);
        }
        if let Some(personal) = self.reach.personal() {
            executor = executor.with_personal(personal);
        }
        if let Some(containers) = self.reach.containers() {
            executor = executor.with_containers(containers);
        }
        let history = History::read(self.handle).map_err(|error| error.to_string())?;
        let mut recorder =
            StateRecorder::open(self.dir, self.lock, self.handle, RunState::RollingBack)
                .map_err(|error| error.to_string())?;
        executor.roll_back(
            &Approved {
                actions: &actions,
                digest: plan.actions_sha256.as_ref(),
                grants: &grants,
            },
            record,
            &history,
            &mut recorder,
            &Cancel::new(),
        )
    }
}

/// The site on the device the run was pinned to, when it was (spec F09, D-F09-110): its list
/// is derived again on it.
fn pinned_to<'s>(handle: &RunHandle<'_>, site: Site<'s>) -> Result<Site<'s>, String> {
    let run = handle.load().map_err(|error| error.to_string())?;
    let device = fire_agent::Constraints::from_object(&run.constraints).device;
    site.on_device(device.as_deref()).map_err(|refused| {
        format!(
            "the approved list changed: the run was planned on {}, and {refused}",
            device.as_deref().unwrap_or_default()
        )
    })
}

/// What one undo record takes back, in a few words. Every path is relative to the state root.
fn taken_back(record: &UndoRecord) -> String {
    match &record.action {
        UndoAction::Rollback { recipe, variant } => {
            format!("carried out the rollback steps of {recipe} (variant {variant})")
        }
        UndoAction::RemovePath { path, .. } => format!("removed {path}"),
        UndoAction::RestoreFile { path } => {
            let was_there = record
                .before
                .as_ref()
                .and_then(|before| before.existed)
                .unwrap_or(false);
            if was_there {
                format!("put back {path} as it was")
            } else {
                format!("removed {path}")
            }
        }
        UndoAction::RemoveArtifact { artifact } => {
            format!("removed the stored file of {artifact}")
        }
        UndoAction::RemoveModelFolder { artifact, .. } => {
            format!("removed the folder laid out of the build {artifact}; its stored files stay")
        }
        UndoAction::Service { operation, service } => {
            format!("service {service}: {}", word(operation))
        }
        other => serde_json::to_value(other)
            .ok()
            .and_then(|value| {
                value
                    .get("kind")
                    .and_then(|kind| kind.as_str().map(str::to_owned))
            })
            .unwrap_or_else(|| "an effect".to_owned()),
    }
}

/// What an undo did to one run, for a person.
fn describe(text: &mut String, one: &RunUndone, records: &[UndoRecord]) {
    let record = |seq: u64| records.iter().find(|record| record.seq == seq);
    let _ = writeln!(
        text,
        "Undid runs/{}: {} taken back.",
        one.run_id,
        match one.undone.len() {
            1 => "1 effect".to_owned(),
            count => format!("{count} effects"),
        }
    );
    for id in &one.unregistered {
        let _ = writeln!(text, "  service {id}: unregistered (no record named it)");
    }
    for seq in &one.undone {
        if let Some(record) = record(*seq) {
            let _ = writeln!(text, "  {}", taken_back(record));
        }
    }
    for kept in &one.kept {
        let what = kept.artifact.as_ref().map_or_else(
            || format!("undo record {}", kept.undo_ref),
            |artifact| format!("the model file {artifact}"),
        );
        let _ = writeln!(text, "  kept {what}, in:");
        for file in &kept.files {
            let _ = writeln!(text, "    {file}");
        }
    }
    if !one.kept.is_empty() {
        let _ = writeln!(text, "  `fire undo {} --models` removes it.", one.run_id);
    }
    for seq in &one.irreversible {
        if one.left.iter().any(|left| left.undo_ref == *seq) {
            continue;
        }
        let what = record(*seq)
            .and_then(|record| record.step.as_ref())
            .map_or_else(String::new, |step| format!(" ({})", step.recipe));
        let _ = writeln!(
            text,
            "  cannot be undone: undo record {seq}{what}, left in place as the plan said before \
             it was approved"
        );
    }
    for left in &one.left {
        let what = left
            .step
            .as_ref()
            .map_or_else(String::new, |step| format!(" of {}", step.recipe));
        let _ = writeln!(
            text,
            "  not taken back: undo record {}{what} ({}). The plan did not say this would be \
             left, and it is still on the machine",
            left.undo_ref, left.reason
        );
    }
    if let Some(stopped) = &one.failed {
        let _ = writeln!(
            text,
            "  stopped at undo record {}: {}. Nothing before it was tried.",
            stopped.undo_ref, stopped.reason
        );
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;
    use serde_json::json;

    fn step(recipe: &str, n: u32) -> StepRef {
        serde_json::from_value(json!({
            "recipe": recipe, "variant": "any", "n": n, "kind": "installer", "phase": "steps"
        }))
        .unwrap()
    }

    fn irreversible(seq: u64, step: Option<StepRef>) -> UndoRecord {
        let mut record: UndoRecord = serde_json::from_value(json!({
            "seq": seq,
            "at": "2026-11-16T10:00:00.000Z",
            "run_id": "run_01JD3W5N8Q0000000000000002",
            "journal_seq": seq * 2,
            "safety": "S3",
            "action": { "op": "irreversible", "reason": "an installer with no way back" }
        }))
        .unwrap();
        record.step = step;
        record
    }

    fn run(left: Vec<Left>, failed: bool) -> RunUndone {
        RunUndone {
            run_id: "run_01JD3W5N8Q0000000000000002".parse().unwrap(),
            undone: Vec::new(),
            already_undone: Vec::new(),
            kept: Vec::new(),
            irreversible: Vec::new(),
            left,
            unregistered: Vec::new(),
            failed: failed.then(|| Stopped {
                undo_ref: 1,
                reason: "no".to_owned(),
            }),
        }
    }

    /// D-F15-40: a record the plan showed as irreversible is not left; one whose step the plan
    /// did not show so, and one that names no step, are.
    #[test]
    fn only_what_the_plan_did_not_show_as_irreversible_is_left() {
        let approved = step("runtime.example/install", 2);
        let other = step("runtime.example/install", 3);
        let records = [
            irreversible(1, Some(approved.clone())),
            irreversible(2, Some(other.clone())),
            irreversible(3, None),
        ];
        let left = left_unapproved(&records, &[3, 2, 1], std::slice::from_ref(&approved));
        assert_eq!(
            left.iter().map(|left| left.undo_ref).collect::<Vec<_>>(),
            [3, 2]
        );
        assert_eq!(left[1].step.as_ref(), Some(&other));
        assert_eq!(left[1].reason, "an installer with no way back");
        // Approved, every one of them: nothing is left.
        assert_eq!(
            left_unapproved(&records[..1], &[1], &[approved]),
            Vec::<Left>::new()
        );
        // A plan that showed none approved none.
        assert_eq!(left_unapproved(&records, &[1], &[]).len(), 1);
    }

    /// D-F15-40: a record that could not be applied says more than one left; one left is a
    /// reason; one approved as irreversible is none.
    #[test]
    fn the_reason_of_an_undo_that_is_not_whole() {
        let one = Left {
            undo_ref: 4,
            step: None,
            reason: "x".to_owned(),
        };
        assert_eq!(incomplete_reason(&[run(Vec::new(), false)]), None);
        assert_eq!(
            incomplete_reason(&[run(vec![one.clone()], false)]),
            Some(ActionCode::UndoIrreversible)
        );
        assert_eq!(
            incomplete_reason(&[run(Vec::new(), false), run(vec![one], true)]),
            Some(ActionCode::UndoFailed)
        );
    }
}
