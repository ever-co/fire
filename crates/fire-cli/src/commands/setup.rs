// SPDX-License-Identifier: Apache-2.0
//! `fire setup` (spec F09, §10.3; spec F15, D-F15-14).
//!
//! Makes a plan as `fire plan` does — or takes up a setup that was interrupted — asks for
//! approval, and carries the plan's actions out through the recipe engine's executor: the
//! states after `REVIEW`, then `active.json`, then `DONE`.
//!
//! The command holds no rule of its own. Which state carries which action, what an approval
//! grants and what `active.json` says are `fire_agent::execute`'s; the order of an effect, the
//! journal, resume and the supervisor are the executor's; what a code exits with is one
//! function of `fire-types`. What is here is the putting together, and the printing.

mod bench;
mod endpoint;
mod through;
mod tune;

use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::io::{IsTerminal, Write as _};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use fire_agent::events::{Publish, of_record};
use fire_agent::execute::{self, AFTER_REVIEW, CARRYING};
use fire_agent::files::REVIEW_FILE;
use fire_agent::reestimate::{self, PLACEMENT, REESTIMATE, Room};
use fire_agent::{Review, RunFiles, Site};
use fire_brain::Brain;
use fire_kb::{Facts, Kb, Release};
use fire_probe::ProbeOptions;
use fire_recipe::exec::{
    Approved, Executor, History, NO_RECIPE, RunEnd, Setup, Stages, StateRecorder,
};
use fire_recipe::{Cancel, FactsNow, Limits, Silent, digest};
use fire_state::{Os, ProcessEnv, RunHandle, RunStore, StateDir, StateLock, layout};
use fire_store::{FetchOptions, Via, development_source};
use fire_types::action::{Action, ActionBody, Grants};
use fire_types::kb::{ConsentFlag, TrustLevel};
use fire_types::recipe::ServiceOp;
use fire_types::service::StartFailure;
use fire_types::{
    ActionCode, Approval, ApprovedBy, Intent, JournalKind, JournalRecord, KbRef, MachineId, Plan,
    ProbeDepth, RunEvent, RunId, RunKind, RunState, RunStatus, Timestamp,
};
use serde_json::Value;

use crate::build_info;
use crate::cli::{ClassArg, GlobalArgs, RebootArg, SetupArgs};
use crate::commands::plan;
use crate::exit::{CliError, ExitCode};
use crate::output::{self, Report};

/// `active.json`, relative to the state root.
pub(crate) const ACTIVE_FILE: &str = execute::ACTIVE_FILE;

/// The reason a setup ends with when an estimate it was approved on moved out of what was
/// approved, before a large download or a start (spec F09, D-F09-162, D-F09-163): the
/// command's, never an action's.
pub(crate) const ESTIMATE_MOVED: &str = "ESTIMATE_MOVED";

/// What a command that changes the machine says when another process holds the state root
/// (spec F04, D-F04-41).
pub(crate) const NEEDS_THE_ROOT: &str = "this command changes what is set up, so it does not \
                                         wait for the lock and does not go round it: stop the \
                                         process that holds it — `fire serve`, if that is what \
                                         is running — and run it again";

/// The states a run is moved through while its list is carried out, as the run machine
/// states them.
const STAGES: Stages = Stages {
    of: execute::state_of,
    order: &AFTER_REVIEW,
    carrying: &CARRYING,
};

/// How the command speaks while it works.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Voice {
    /// Text for a person: the plan, each action as it starts and ends, the outcome.
    Text,
    /// The run's events on standard output, one JSON document per line, and no text.
    Events,
    /// Nothing until the one document `--json` asks for.
    Quiet,
}

/// The run's events as lines of JSON on standard output.
struct Lines;

impl Publish for Lines {
    fn publish(&mut self, event: &RunEvent) {
        if let Ok(document) = serde_json::to_value(event) {
            output::print_json(&document);
        }
    }
}

/// The machine as it was read when the command started, as the facts of now.
///
/// Owed: an action that reads the machine — a `probe`, a `wait` — should be handed a reading
/// made when it asks. The first path has no such action; until one is carried through this
/// command, the reading is the one the plan was checked against.
pub(crate) struct Now<'a> {
    pub(crate) site: &'a Site<'a>,
    pub(crate) plan: &'a Plan,
}

impl FactsNow for Now<'_> {
    fn read(&mut self) -> Box<dyn Facts + '_> {
        Box::new(self.site.facts_with(self.plan))
    }
}

fn failed(message: impl Into<String>) -> CliError {
    CliError {
        code: ExitCode::Failed,
        message: message.into(),
        holder_pid: None,
        reason: None,
    }
}

/// The state root a setup works in, held for the length of the command.
struct Ground<'a> {
    dir: &'a StateDir,
    lock: &'a StateLock,
    site: &'a Site<'a>,
    machine_id: MachineId,
    voice: Voice,
    /// Whether `--json` asked for the one document.
    json: bool,
    /// The key the request was named by and its digest, written into a run made now (spec
    /// F19, D-F19-15).
    keyed: Option<(String, fire_types::kb::Sha256Hex)>,
    /// The model the person named, as the lookup found it: a model id of the release.
    model: Option<&'a str>,
    /// The models the person named for the other slots (D-F09-146).
    others: &'a [(fire_types::kb::Slot, String)],
    /// The licence classes `--licence-use` switched on for this run (spec F05, D-F05-43).
    licence_use: &'a [fire_types::kb::Restriction],
}

/// What the first half of the command came to.
enum Planned {
    /// A plan to carry out: the run, and its review.
    Carry(RunId, Box<Review>),
    /// Everything there is to say was said: a plan that is not one to carry out.
    Shown(Option<Report>),
}

/// Where the artifacts come from when a folder stands in for their hosts. Refused before
/// anything is planned unless the release was trusted for development (D-F15-14).
fn folder_source(
    folder: Option<&Path>,
    development: bool,
) -> Result<Option<fire_store::DirTransport>, CliError> {
    let Some(folder) = folder else {
        return Ok(None);
    };
    let trust = if development {
        TrustLevel::Development
    } else {
        TrustLevel::BuiltIn
    };
    match development_source(folder, trust) {
        Ok(source) if folder.is_dir() => Ok(Some(source)),
        Ok(_) => Err(CliError::usage(format!(
            "--artifact-source: {} is not a folder",
            folder.display()
        ))),
        Err(_) => Err(CliError::usage(
            "--artifact-source takes artifacts from a folder, which is accepted only when the \
             synced release of the knowledge base is one trusted for development; this one is \
             not",
        )),
    }
}

/// The machine a setup plans for: a recorded profile, or this machine probed now.
fn machine(
    flags: &SetupArgs,
    root: &Path,
    machine_id: fire_types::MachineId,
) -> Result<fire_types::MachineProfile, CliError> {
    match flags.profile.as_deref() {
        Some(path) => plan::read_profile(path),
        None => probed(root, machine_id, flags.fast),
    }
}

/// This machine, probed now, as a setup reads it — and as an undo reads it again to derive a
/// run's approved list (spec F04, D-F04-132).
pub(crate) fn probed(
    root: &Path,
    machine_id: fire_types::MachineId,
    fast: bool,
) -> Result<fire_types::MachineProfile, CliError> {
    let options = ProbeOptions::new(build_info::VERSION)
            .with_depth(if fast {
                ProbeDepth::Fast
            } else {
                ProbeDepth::Full
            })
            .with_folders(Some(root.to_path_buf()), None)
            // The synced release's scan in place of the probe's bridge list: its model stores,
            // its engine installs and the libraries its variants may ask for (spec F02,
            // D-F02-73, D-F02-83). Before a release is synced, the bridge list.
            .with_scan(
                fire_kb::Kb::open(root)
                    .ok()
                    .and_then(|kb| {
                        kb.release()
                            .ok()
                            .map(|release| fire_probe::scan::beside_the_bridge(release.scan_spec()))
                    })
                    .unwrap_or_else(fire_probe::scan::builtin_fallback),
            )
            .with_machine_id(Some(machine_id))
            // A measurement says what else the machine was doing while it ran.
            .with_load(std::sync::Arc::new(fire_engines::MachineLoad));
    let mut profile = fire_probe::probe(&options)?;
    // Each install found is asked once whether it answers, on the loopback address its
    // specification names; the probe asks nothing (spec F02, D-F02-73).
    let liveness = fire_engines::liveness::ask_each(
        &mut profile.engines,
        &mut profile.unknown,
        &options.scan,
        &fire_engines::liveness::LIMITS,
    );
    // Which of the release's installs answered, for a predicate (spec F03, D-F03-51).
    fire_probe::scan::answered(&mut profile.found, &liveness.asked, liveness.answering);
    Ok(profile)
}

/// A flag nobody sets: the run of a command in a terminal is stopped by the process's interrupt
/// alone.
static NEVER: AtomicBool = AtomicBool::new(false);

/// What carries a run besides the command's flags, when it is not a person at a terminal (spec
/// F12, D-F12-85): the `Host` of `fire serve`.
#[derive(Clone, Copy)]
pub(crate) struct Carrier<'a> {
    /// The run's own cancel, read as the process's interrupt is read: the `Host` cancels the run
    /// it carries with it, and leaves the process's flag to the process.
    pub(crate) stop: &'a AtomicBool,
    /// Told of each `progress` of a download, which no journal line holds (D-F12-64): the
    /// `Host` puts it on the server's stream.
    pub(crate) told: Option<&'a (dyn Fn(&RunEvent) + Sync)>,
}

/// `fire setup`: a plan, its approval, and the plan carried out — by the server that holds the
/// state root, when one does (spec F15, D-F15-45).
pub(crate) fn run(global: &GlobalArgs, flags: &SetupArgs) -> Result<Option<Report>, CliError> {
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        Os::current(),
        &ProcessEnv,
    )?;
    if let Some(server) = crate::served::of_root(&resolved.root, "runs_write") {
        return through::run(global, flags, &resolved.root, &server);
    }
    run_carried(
        global,
        flags,
        Carrier {
            stop: &NEVER,
            told: None,
        },
    )
}

/// [`run`], for a run carried `by` the `Host` of `fire serve`.
// The command's one story, from its flags to the run's end.
#[allow(clippy::too_many_lines)]
pub(crate) fn run_carried(
    global: &GlobalArgs,
    flags: &SetupArgs,
    by: Carrier<'_>,
) -> Result<Option<Report>, CliError> {
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        Os::current(),
        &ProcessEnv,
    )?;
    let install = layout::check_writable(&resolved.root)?;
    // A model named by its hub repository is looked up, and a candidate of the tier taken,
    // before the release is opened (spec F15, D-F15-61).
    let (named, others) = crate::commands::untested::named_models(
        &resolved.root,
        &flags.model,
        &plan::slots_asked(&flags.slots)?,
    )?;
    let kb = Kb::open(&resolved.root)?;
    let release = kb
        .release()
        .map_err(|error| plan::not_synced(error, build_info::channel()))?;
    // Held to the release before anything is written (spec F05, D-F05-43).
    let licence_use = plan::licence_use_of(release, &flags.licence_use, true)?;
    let development = kb
        .current()
        .is_some_and(|current| current.trust == TrustLevel::Development);
    let source = folder_source(flags.artifact_source.as_deref(), development)?;
    let ways = crate::system::Ways::open(flags.os_standin.as_deref(), development)?;
    usage_before_planning(flags, development)?;
    let profile = machine(flags, &resolved.root, install.machine_id)?;
    let voice = if flags.events.is_some() {
        Voice::Events
    } else if global.json {
        Voice::Quiet
    } else {
        Voice::Text
    };
    // A profile of another machine is planned for and never carried out. A release trusted
    // for development is the one exception: there the profile is the test's machine.
    let plan_only = flags.profile.is_some() && !development;

    let dir = StateDir::new(&resolved.root);
    let lock = crate::writer::acquire(&resolved.root, "setup", build_info::VERSION)
        .map_err(|error| CliError::from(error).when_locked(NEEDS_THE_ROOT))?;
    // The run carried on is found first: it is resolved again at the grant it was planned
    // at, which its approval recorded (spec F09, D-F09-75, D-F09-76).
    // A request named by its key is the run made with it, when there is one (D-F19-15).
    let keyed = flags
        .idempotency_key
        .as_deref()
        .map(|key| keyed_request(key, flags))
        .transpose()?;
    let carried = match &keyed {
        Some((key, digest)) => match keyed_run(&dir, key, digest)? {
            Keyed::Carry(run_id) => Some(run_id),
            Keyed::Ended(report) => return Ok(Some(*report)),
            Keyed::New => None,
        },
        None => carried_on(&dir, flags, plan_only)?,
    };
    // The policy in force (spec F19, D-F19-4, D-F19-11): under `risky_steps: auto` a plan made
    // now is made at the policy's grant and approved by it, unless the flags make the approval
    // the person's.
    let (policy, attachment) = plan::run_policy(&dir);
    let by_policy = (flags.max_class.is_none() && !flags.yes && flags.consent.is_empty())
        .then(|| {
            (
                policy.clone(),
                fire_agent::policy::origin_of(attachment.as_ref()),
            )
        })
        .filter(|(policy, _)| fire_agent::policy::policy_grant(policy).is_some());
    let planned_at = match (&by_policy, carried) {
        (Some((policy, _)), None) => {
            fire_agent::policy::policy_grant(policy).unwrap_or(fire_types::SafetyClass::S2)
        }
        _ => planned_at(&dir, carried, flags)?,
    };
    // What is found on this machine (spec F05, D-F05-46): the digest of each found file of a
    // model pin's size is read now, under the lock, and a pin a found file is offered by the
    // plan in place of its download. A plan of another machine's profile reads nothing here.
    let found = if plan_only {
        Vec::new()
    } else {
        crate::found::candidates(&profile.model_stores)
    };
    let system_scope = resolved.scope == fire_types::InstallScope::System;
    crate::found::read(&dir, &lock, &found, release, voice == Voice::Text);
    let remembered = crate::found::lookup(&dir, &found, system_scope);
    // A run carried on keeps to what was approved (D-F05-46): its list is resolved
    // again on what its own review recorded of each found file, not on what is remembered now,
    // so a file this run has just read does not change the list it checks against the digest.
    let reviewed = carried
        .and_then(|run_id| RunStore::new(&dir).open(run_id).ok())
        .and_then(|handle| stored_review(&dir, &handle).ok());
    let as_reviewed = reviewed.as_ref().map(crate::found::as_reviewed);
    let lookup: fire_agent::real::FoundLookup<'_> = match &as_reviewed {
        Some(as_reviewed) => as_reviewed,
        None => &remembered,
    };
    let site = Site::new(release, &profile)
        .finding(lookup)
        .calibrated(plan::calibration(&dir))
        .granting(planned_at, crate::system::helper_for_planning(development))
        .on_device(pinned_device(&dir, carried, flags)?.as_deref())
        .map_err(|refused| plan::device_refused(&refused))?;
    let ground = Ground {
        dir: &dir,
        lock: &lock,
        site: &site,
        machine_id: install.machine_id,
        voice,
        json: global.json,
        keyed,
        model: named.as_deref(),
        others: &others,
        licence_use: &licence_use,
    };
    let (run_id, review) = match planned(&ground, flags, plan_only, carried)? {
        Planned::Carry(run_id, review) => (run_id, review),
        Planned::Shown(report) => return Ok(report),
    };

    let handle = RunStore::new(&dir).open(run_id)?;
    let plan = handle
        .plan()?
        .ok_or_else(|| failed(format!("runs/{run_id} holds no plan")))?;
    let approved_list = listed(&site, release, &review, &plan)?;
    // What a policy may not approve: a system change nobody has verified (spec F19, D-F19-78),
    // read from the signed release the plan was made with (D-F19-83).
    let unverified = fire_agent::policy::unverified_as_planned(
        release,
        plan.kb_release,
        approved_list.iter().map(|action| {
            (
                action.n(),
                &action.step().recipe,
                action.step().variant.as_deref(),
            )
        }),
    )
    .map_err(|refused| {
        CliError::before_effect(
            refused.code,
            format!("nothing was done: {}", refused.detail),
        )
    })?;
    let grants = approved(
        &dir,
        &handle,
        &lock,
        (&plan, &approved_list),
        flags,
        (voice, by_policy.as_ref(), &unverified),
    )?;
    let brain = plan::open_brain(&dir, flags.brain)?;
    let media = crate::live::media().map_err(CliError::usage)?;
    let transport;
    let via = if let Some(source) = &source {
        source.via()
    } else {
        transport = fire_store::https(
            &format!("fire/{}", build_info::VERSION),
            &FetchOptions::default().limits,
        );
        Via::network(&transport)
    }
    .with_media(media.as_ref());
    // Each pass carries the list as the journal makes it, retried values included; every
    // pass but the last follows a failure, so the passes are bounded by the list (D-F09-67).
    for _ in 0..=approved_list.len() * 3 {
        // The choices of the review, with each placement the run took to fit what was free
        // (spec F09, D-F09-164): what the list is resolved from and what `BENCH` states.
        let placed = reestimate::placed(&handle.read_journal()?.0);
        let review_now = reestimate::with_placements(&review, &placed);
        let (actions, switched) = current(
            &site,
            (&review, &review_now, &placed),
            (&plan, &approved_list),
            &handle,
        )?;
        let job = Job {
            dir: &dir,
            lock: &lock,
            release,
            trust: if development {
                TrustLevel::Development
            } else {
                TrustLevel::BuiltIn
            },
            site: &site,
            review: &review_now,
            stored: &review,
            brain: brain.as_ref(),
            machine: &profile,
            found: &found,
            system_scope,
            rate: flags.download_rate,
            handle: &handle,
            plan: &plan,
            approved: &approved_list,
            actions: &actions,
            switched: &switched,
            grants: &grants,
            voice,
            ways: &ways,
            reboot: reboot_of(flags, &policy, &grants),
            carrier: by,
        };
        if carry(&job, via)? == Carried::Done {
            break;
        }
    }
    if voice == Voice::Events && !global.json {
        return Ok(None);
    }
    Ok(Some(Report::new(
        &handle.load()?,
        format!(
            "\nDone: runs/{run_id}. `{}` names what is set up; `fire undo` takes it back.",
            execute::ACTIVE_FILE
        ),
    )))
}

/// What is refused as usage before anything is planned: `--download-rate` for a release not
/// trusted for development, as a folder in place of the hosts is (D-F15-26); and `--reboot now`
/// without `--max-class S4` — a run carried on is checked once its approval is read (spec F15,
/// D-F15-28).
fn usage_before_planning(flags: &SetupArgs, development: bool) -> Result<(), CliError> {
    if flags.download_rate.is_some() && !development {
        return Err(CliError::usage(
            "--download-rate holds downloads slow, which is accepted only when the synced \
             release of the knowledge base is one trusted for development; this one is not",
        ));
    }
    if flags.reboot == Some(RebootArg::Now)
        && flags.resume.is_none()
        && flags.max_class != Some(ClassArg::S4)
    {
        return Err(CliError::usage(
            "--reboot now asks for a restart, which needs `--max-class S4`",
        ));
    }
    Ok(())
}

/// The class a plan is made at (spec F09, D-F09-75, D-F09-76): the one its approval recorded,
/// for a run that is carried on — so that it resolves to the list it was approved as — and the
/// one `--max-class` gives, or S2, for a plan made now.
fn planned_at(
    dir: &StateDir,
    carried: Option<RunId>,
    flags: &SetupArgs,
) -> Result<fire_types::SafetyClass, CliError> {
    Ok(match carried {
        Some(run_id) => {
            let handle = RunStore::new(dir).open(run_id)?;
            match handle.plan()?.and_then(|plan| plan.approval) {
                Some(approval) => approval.granted(),
                // A run not approved yet — one a key names — is resolved at the grant it was
                // planned at, which its record keeps (D-F09-113).
                None => fire_agent::Constraints::from_object(&handle.load()?.constraints)
                    .max_class
                    .unwrap_or(fire_types::SafetyClass::S2),
            }
        }
        None => plan::granted(flags.max_class.map(Into::into)),
    })
}

/// The device a plan is pinned to (spec F09, D-F09-110): the one the run recorded, for a run
/// that is carried on — so that it resolves to the list it was approved as — and the one
/// `--device` names, or none, for a plan made now.
fn pinned_device(
    dir: &StateDir,
    carried: Option<RunId>,
    flags: &SetupArgs,
) -> Result<Option<String>, CliError> {
    Ok(match carried {
        Some(run_id) => {
            let run = RunStore::new(dir).open(run_id)?.load()?;
            fire_agent::Constraints::from_object(&run.constraints).device
        }
        None => flags.device.clone(),
    })
}

/// The run to carry out: a setup that was interrupted, or a plan made now as `fire plan`
/// makes one. A plan that leaves a slot undecided, or one for a profile of another machine,
/// is shown and nothing is asked: there is nothing to approve.
fn planned(
    ground: &Ground<'_>,
    flags: &SetupArgs,
    plan_only: bool,
    taken: Option<RunId>,
) -> Result<Planned, CliError> {
    let voice = ground.voice;
    let runs = RunStore::new(ground.dir);
    if let Some(run_id) = taken {
        let handle = runs.open(run_id)?;
        let review = stored_review(ground.dir, &handle)?;
        if voice == Voice::Text {
            let how = if handle.load()?.state == RunState::WaitingReboot {
                "a setup that waits for the computer to restart"
            } else {
                "a setup that was interrupted"
            };
            output::print_out(&format!("Carrying on runs/{run_id}, {how}.\n"));
        }
        return Ok(Planned::Carry(run_id, Box::new(review)));
    }
    let Some(intent) = flags.intent else {
        return Err(CliError::usage(
            "--intent says what the plan is for, and no interrupted setup is waiting to be \
             carried on: give one of fastest, faster, balanced, smarter, smartest",
        ));
    };
    let brain = plan::open_brain(ground.dir, flags.brain)?;
    let listener: Option<Box<dyn Publish + '_>> =
        (voice == Voice::Events).then(|| Box::new(Lines) as Box<dyn Publish>);
    let made = plan::make(
        ground.dir,
        ground.lock,
        ground.machine_id,
        ground.site,
        brain.as_ref(),
        Intent::from(intent),
        (
            (ground.model, ground.others),
            flags.workload.as_deref(),
            &plan::slots_asked(&flags.slots)?,
            (flags.untested, ground.licence_use),
        ),
        (
            listener,
            ground
                .keyed
                .as_ref()
                .map(|(key, digest)| (key.as_str(), digest)),
        ),
    )?;
    let outcome = plan::exit_for(made.review.outcome, made.review.refused_pick.is_some());
    if outcome == ExitCode::Ok && !plan_only {
        if voice == Voice::Text {
            let text = plan::pinned(
                plan::plan_text(&made.review, &made.run_folder),
                ground.site.device(),
            );
            output::print_out(text.trim_end_matches(plan::NOTHING_DONE));
        }
        return Ok(Planned::Carry(made.run_id, Box::new(made.review)));
    }
    if voice == Voice::Events && !ground.json {
        return if outcome == ExitCode::Ok {
            Ok(Planned::Shown(None))
        } else {
            Err(CliError {
                code: outcome,
                message: format!(
                    "the plan in {} is not one to carry out; `fire plan` shows why",
                    made.run_folder
                ),
                holder_pid: None,
                reason: None,
            })
        };
    }
    let mut text = plan::pinned(
        plan::plan_text(&made.review, &made.run_folder),
        ground.site.device(),
    );
    if plan_only {
        text.push_str(
            "\n\nNothing was carried out: the plan is for a recorded machine profile, and a \
             profile of another machine is never set up.",
        );
    }
    Ok(Planned::Shown(Some(
        Report::new(&made.document, text).with_code(outcome),
    )))
}

/// What a key names (spec F19, D-F19-15).
enum Keyed {
    /// The run made with it, to carry on: interrupted, waiting, or still at its review.
    Carry(RunId),
    /// The run made with it has ended: its record, with its outcome's code.
    Ended(Box<Report>),
    /// No run holds it: a new one is made with it.
    New,
}

/// The key and the digest of the request the flags make, as `POST /fire/v1/runs` computes it
/// for its body (D-F19-15, D-F12-61): so that one key used once through the API and once here is
/// one run.
fn keyed_request(
    key: &str,
    flags: &SetupArgs,
) -> Result<(String, fire_types::kb::Sha256Hex), CliError> {
    let shaped = (16..=64).contains(&key.len())
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    if !shaped {
        return Err(CliError::usage(
            "--idempotency-key is 16 to 64 characters of A-Z, a-z, 0-9, `_` and `-`",
        ));
    }
    let Some(intent) = flags.intent else {
        return Err(CliError::usage(
            "--idempotency-key names a request, which needs --intent",
        ));
    };
    let mut body = serde_json::json!({ "kind": "setup", "intent": Intent::from(intent) });
    if let Some(workload) = &flags.workload {
        body["workload"] = Value::from(workload.as_str());
    }
    let (text, others) =
        crate::commands::untested::models_asked(&flags.model, &plan::slots_asked(&flags.slots)?)?;
    if let Some(model) = &text {
        body["model"] = Value::from(model.as_str());
    }
    if !others.is_empty() {
        body["models"] = others
            .iter()
            .map(|(slot, model)| (slot.as_str().to_owned(), Value::from(model.as_str())))
            .collect::<serde_json::Map<String, Value>>()
            .into();
    }
    if let Some(class) = flags.max_class {
        body["max_class"] =
            serde_json::to_value(fire_types::SafetyClass::from(class)).unwrap_or(Value::Null);
    }
    if let Some(device) = &flags.device {
        body["device"] = Value::from(device.as_str());
    }
    if !flags.slots.is_empty() {
        body["slots"] =
            serde_json::to_value(plan::slots_asked(&flags.slots)?).unwrap_or(Value::Null);
    }
    if flags.untested {
        body["untested"] = Value::Bool(true);
    }
    if !flags.licence_use.is_empty() {
        body["licence_use"] = flags
            .licence_use
            .iter()
            .map(|word| Value::from(word.trim()))
            .collect();
    }
    let request: fire_server::writers::RunRequest = serde_json::from_value(body)
        .map_err(|error| CliError::usage(format!("the request does not read: {error}")))?;
    let digest = fire_server::writers::digest_of(&request)
        .map_err(|_| failed("the request's digest could not be computed"))?;
    Ok((key.to_owned(), digest))
}

/// The run a key names (D-F19-15): the same request is that run, carried on or — once it has
/// ended — printed with its outcome's code; another request with the key is 47
/// `IDEMPOTENCY_KEY_REUSED`.
fn keyed_run(
    dir: &StateDir,
    key: &str,
    digest: &fire_types::kb::Sha256Hex,
) -> Result<Keyed, CliError> {
    let runs = RunStore::new(dir);
    let mut ids = runs.list()?;
    ids.reverse();
    for id in ids {
        let run = runs.open(id)?.load()?;
        if run.idempotency_key.as_deref() != Some(key) {
            continue;
        }
        if run.request_sha256.as_ref() != Some(digest) {
            return Err(CliError {
                code: ExitCode::Conflict,
                message: format!(
                    "this idempotency key was used for another request, by runs/{id}: a new \
                     request takes a new key"
                ),
                holder_pid: None,
                reason: Some("IDEMPOTENCY_KEY_REUSED"),
            });
        }
        // A run the checkpoint sent back to its review has ended for its key: the same request
        // is answered as it was, and its journal is left as it is (spec F09, D-F09-162).
        let journal = runs.open(id)?.read_journal()?.0;
        if reestimate::sent_back(&journal) {
            let said = journal
                .iter()
                .rev()
                .find(|line| {
                    line.kind == JournalKind::Note
                        && line.outputs.get("code").and_then(Value::as_str) == Some(REESTIMATE)
                })
                .and_then(|line| line.message.clone())
                .unwrap_or_else(|| "an estimate the plan was approved on moved".to_owned());
            return Err(CliError {
                code: ExitCode::ApprovalNeeded,
                message: format!(
                    "runs/{id} was made with this key and went back to its review: {said}. Nothing more \
                     was done: `fire setup --new` plans again"
                ),
                holder_pid: None,
                reason: Some(ESTIMATE_MOVED),
            });
        }
        let code = match run.state {
            RunState::Done => ExitCode::Ok,
            RunState::Failed => ExitCode::StepFailed,
            RunState::Cancelled => ExitCode::Cancelled,
            _ => return Ok(Keyed::Carry(id)),
        };
        let text = format!(
            "runs/{id} was made with this key and has ended ({}); nothing more was done.",
            serde_json::to_value(run.state)
                .ok()
                .and_then(|state| state.as_str().map(str::to_owned))
                .unwrap_or_default()
        );
        return Ok(Keyed::Ended(Box::new(
            Report::new(&run, text).with_code(code),
        )));
    }
    Ok(Keyed::New)
}

/// The run this command carries on (spec F09, D-F09-60, D-F09-78): exactly the one `--resume`
/// names, which must be interrupted or waiting — anything else is a usage error that says what
/// it found — or else the newest interrupted one, unless `--new` or a profile of another
/// machine asks for a plan.
fn carried_on(
    dir: &StateDir,
    flags: &SetupArgs,
    plan_only: bool,
) -> Result<Option<RunId>, CliError> {
    let runs = RunStore::new(dir);
    let Some(named) = flags.resume.as_deref() else {
        return if flags.new || plan_only {
            Ok(None)
        } else {
            interrupted(&runs)
        };
    };
    let text = named.strip_prefix("runs/").unwrap_or(named);
    let Some(run_id) = text
        .parse::<RunId>()
        .ok()
        .filter(|id| runs.list().is_ok_and(|ids| ids.contains(id)))
    else {
        return Err(CliError::usage(format!(
            "--resume: `{named}` is no run of this state root"
        )));
    };
    if carriable(&runs, run_id)? {
        Ok(Some(run_id))
    } else {
        Err(CliError::usage(format!(
            "--resume: runs/{run_id} is not a setup that was interrupted or that waits for a \
             restart: it is finished, was undone, went back to its review, or was never \
             approved"
        )))
    }
}

/// The newest setup that was approved and is neither finished, cancelled nor undone: the one
/// to carry on (spec F09, D-F09-52). A plan nobody approved is not a setup that was
/// interrupted. A run an undo was replayed in is over — what it made is no longer all there,
/// so its journal is no account of the machine — and that is read from the one line only an
/// undo writes, the move to `ROLLING_BACK`: an action that failed takes its own partial
/// effect back inside the run, and that is no undo of the run.
/// The setup that waits for a restart the controller makes (`hook: service`), on a boot other
/// than the one it waited on, with the consents its approval gave: what `fire serve` carries on
/// at its start (spec F19, D-F19-16, `AR-F12-F19-4`). `None`: there is none, the machine has not
/// restarted since, or the boot cannot be read.
pub(crate) fn restarted_for_service(
    root: &std::path::Path,
    standin: Option<&std::path::Path>,
) -> Option<(RunId, Vec<ConsentFlag>)> {
    let dir = StateDir::new(root);
    let runs = RunStore::new(&dir);
    let run_id = interrupted(&runs).ok().flatten()?;
    let handle = runs.open(run_id).ok()?;
    if handle.load().ok()?.state != RunState::WaitingReboot {
        return None;
    }
    let journal = handle.read_journal().ok()?.0;
    let waited = journal.iter().rev().find(|line| {
        line.kind == JournalKind::Result && line.outputs.get("waiting") == Some(&Value::Bool(true))
    })?;
    if waited.outputs.get("hook").and_then(Value::as_str)
        != Some(fire_types::ResumeHook::Service.as_str())
    {
        return None;
    }
    let boot = waited.outputs.get("boot").and_then(Value::as_str)?;
    let development = Kb::open(root)
        .ok()?
        .current()
        .is_some_and(|current| current.trust == TrustLevel::Development);
    let ways = crate::system::Ways::open(standin, development).ok()?;
    let now = ways.waiting()?.boot().ok()?;
    if fire_types::facts::same_boot(boot, &now) {
        return None;
    }
    let consent = handle.plan().ok()??.approval?.consent;
    Some((run_id, consent))
}

pub(crate) fn interrupted(runs: &RunStore<'_>) -> Result<Option<RunId>, CliError> {
    let mut ids = runs.list()?;
    ids.reverse();
    for id in ids {
        let handle = runs.open(id)?;
        let run = handle.load()?;
        if run.kind != RunKind::Setup || handle.plan()?.is_none_or(|plan| plan.approval.is_none()) {
            continue;
        }
        return carriable(runs, id).map(|carried| carried.then_some(id));
    }
    Ok(None)
}

/// Whether a run is a setup that may be carried on: approved, and neither finished, cancelled,
/// undone nor sent back to its review.
fn carriable(runs: &RunStore<'_>, id: RunId) -> Result<bool, CliError> {
    {
        let handle = runs.open(id)?;
        let run = handle.load()?;
        if run.kind != RunKind::Setup || handle.plan()?.is_none_or(|plan| plan.approval.is_none()) {
            return Ok(false);
        }
        let undone = handle.read_journal()?.0.iter().any(|line| {
            line.transition
                .as_ref()
                .is_some_and(|moved| moved.to == RunState::RollingBack)
        });
        // A run that went back to its review after a failure asks for a person, and is
        // not carried on as it stands (D-F09-67).
        let reviewed_again = handle.read_journal()?.0.iter().any(|line| {
            line.transition.as_ref().is_some_and(|moved| {
                moved.to == RunState::Review
                    && matches!(
                        moved.from,
                        RunState::Execute
                            | RunState::Bench
                            | RunState::Tune
                            | RunState::Verify
                            | RunState::Publish
                    )
            })
        });
        // Nor is one the checkpoint sent back to its review, which may not have left it
        // (spec F09, D-F09-162).
        let reviewed_again = reviewed_again || reestimate::sent_back(&handle.read_journal()?.0);
        let over =
            undone || reviewed_again || matches!(run.state, RunState::Done | RunState::Cancelled);
        Ok(!over)
    }
}

/// The review a run wrote into its folder.
pub(crate) fn stored_review(dir: &StateDir, handle: &RunHandle<'_>) -> Result<Review, CliError> {
    dir.read_json(&handle.rel().join(REVIEW_FILE)?)?
        .ok_or_else(|| failed(format!("runs/{} holds no review", handle.run_id())))
}

/// The plan's action list, resolved again now, when it is the list the plan recorded
/// (D-F09-52). Anything else stops the run before its first effect.
fn listed(
    site: &Site<'_>,
    release: &Release,
    review: &Review,
    plan: &Plan,
) -> Result<Vec<Action>, CliError> {
    let run_id = plan.run_id;
    let again = "`fire setup --new` plans again";
    if review.kb_release != release.release() {
        return Err(CliError::before_effect(
            ActionCode::ActionsChanged,
            format!(
                "nothing was done: runs/{run_id} was planned on release {} of the knowledge \
                 base, and release {} is in use now; {again}",
                review.kb_release,
                release.release()
            ),
        ));
    }
    let actions = execute::actions(site, review).map_err(|refused| {
        CliError::before_effect(
            refused.code,
            format!("nothing was done: {}", refused.detail),
        )
    })?;
    if actions.is_empty() {
        return Err(CliError {
            code: ExitCode::PlanIncomplete,
            message: format!("nothing was done: {}", plan::no_actions(review)),
            holder_pid: None,
            reason: None,
        });
    }
    if plan.actions_sha256.as_ref() != Some(&digest(&actions)) {
        return Err(CliError::before_effect(
            ActionCode::ActionsChanged,
            format!(
                "nothing was done: the actions this machine and this release give now are not \
                 the ones the plan of runs/{run_id} recorded; {again}"
            ),
        ));
    }
    Ok(actions)
}

/// The consent flags given on the command line, read. One that is no flag, or that the plan
/// does not need, is a usage error (D-F15-14).
fn consents(given: &[String], needed: &[ConsentFlag]) -> Result<Vec<ConsentFlag>, CliError> {
    let wanted = if needed.is_empty() {
        "this plan needs none".to_owned()
    } else {
        format!(
            "this plan needs: {}",
            needed
                .iter()
                .map(|flag| flag.as_str())
                .collect::<Vec<_>>()
                .join(", ")
        )
    };
    let mut flags = Vec::new();
    for text in given {
        let Ok(flag) = serde_json::from_value::<ConsentFlag>(Value::from(text.as_str())) else {
            return Err(CliError::usage(format!(
                "--consent: `{text}` is not a consent; {wanted}"
            )));
        };
        if !needed.contains(&flag) {
            return Err(CliError::usage(format!(
                "--consent: the plan does not need `{text}`; {wanted}"
            )));
        }
        if !flags.contains(&flag) {
            flags.push(flag);
        }
    }
    Ok(flags)
}

/// Asks a person at a terminal whether the plan is carried out. Nobody there: no.
fn agreed() -> bool {
    let stdin = std::io::stdin();
    let mut stderr = std::io::stderr();
    if !stdin.is_terminal() || !stderr.is_terminal() {
        return false;
    }
    let _ = write!(
        stderr,
        "\nFire comes without any warranty: you carry this plan out at your own risk.\n\
         Carry this plan out? [y/N] "
    );
    let _ = stderr.flush();
    let mut answer = String::new();
    stdin.read_line(&mut answer).is_ok() && matches!(answer.trim(), "y" | "Y" | "yes")
}

/// What was agreed for the plan (spec F09, D-F09-51): the approval — the one the plan holds,
/// `--yes`, or a yes at the terminal — and the consents given. The approval is written into
/// the plan once, and only when everything the list needs was given: a setup that is refused
/// here has written nothing but its plan.
// The approval's one story: the plan's own, `--yes`, the policy, a yes at the terminal.
#[allow(clippy::too_many_lines)]
fn approved(
    dir: &StateDir,
    handle: &RunHandle<'_>,
    lock: &StateLock,
    (plan, actions): (&Plan, &[Action]),
    flags: &SetupArgs,
    (voice, by_policy, unverified): (
        Voice,
        Option<&(
            fire_types::EffectivePolicy,
            fire_agent::policy::PolicyOrigin,
        )>,
        &[fire_agent::policy::Unverified],
    ),
) -> Result<Grants, CliError> {
    let run_id = handle.run_id();
    let mut needed = execute::consent_needed(actions);
    // What an alternate the review listed needs is agreed with the plan: a switch to it asks
    // nobody again (spec F04, D-F04-133).
    for flag in plan
        .alternates
        .iter()
        .flat_map(|alternate| &alternate.actions)
        .flat_map(|action| &action.consent)
    {
        if !needed.contains(flag) {
            needed.push(*flag);
        }
    }
    let mut given = consents(&flags.consent, &needed)?;
    let asked: Option<fire_types::SafetyClass> = flags.max_class.map(Into::into);
    let by_user = |given: &[ConsentFlag]| Approval {
        by: ApprovedBy::User,
        at: Timestamp::now(),
        max_class: asked.filter(|class| *class > fire_types::SafetyClass::S2),
        consent: given.to_vec(),
        policy: None,
    };
    // The approval: the plan's own; `--yes`; the policy in force, when it says `auto` and no
    // flag made the approval the person's (spec F19, D-F19-11) — with no click, but only what a
    // review would have shown; a yes at the terminal, which `--headless` never asks for.
    let approval = match &plan.approval {
        Some(approval) => approval.clone(),
        None if flags.yes => by_user(&given),
        None if by_policy.is_some() => {
            let (policy, origin) = by_policy.ok_or_else(|| failed("no policy"))?;
            let classes: Vec<(u32, fire_types::SafetyClass)> = actions
                .iter()
                .map(|action| (action.n(), action.safety()))
                .collect();
            fire_agent::policy::approve_by_policy(
                fire_agent::policy::Numbered::Actions,
                &classes,
                &needed,
                unverified,
                policy,
                *origin,
                Timestamp::now(),
            )
            .map_err(|refused| {
                CliError::before_effect(
                    refused.code,
                    format!(
                        "nothing was done: the policy in force approves only what it grants, \
                         and {}. `fire setup --yes` with the consents, or a change of the \
                         policy, approves it",
                        refused.detail
                    ),
                )
            })?
        }
        None if voice == Voice::Text && !flags.headless && agreed() => by_user(&given),
        None => {
            return Err(CliError::before_effect(
                ActionCode::ConsentMissing,
                format!(
                    "nothing was done: the plan in runs/{run_id} is not approved. `fire setup \
                     --yes` makes the plan again and carries it out without asking"
                ),
            ));
        }
    };
    // What the approval granted, with what is given now: a person can grant more, and a
    // resume hook, which gives nothing, has what was granted (spec F09, D-F09-76).
    for flag in &approval.consent {
        if !given.contains(flag) {
            given.push(*flag);
        }
    }
    let granted = asked.map_or(approval.granted(), |asked| asked.max(approval.granted()));
    let grants = execute::grants(actions, Some(&approval), &given, granted).map_err(|refused| {
        let how = needed
            .iter()
            .filter(|flag| !given.contains(flag))
            .map(|flag| format!("--consent {}", flag.as_str()))
            .collect::<Vec<_>>()
            .join(" ");
        let how = if how.is_empty() {
            String::new()
        } else {
            format!(": give it with `{how}`")
        };
        CliError::before_effect(
            refused.code,
            format!("nothing was done: {}{how}", refused.detail),
        )
    })?;
    if let Some(flag) = needed.iter().find(|flag| !given.contains(flag)) {
        return Err(CliError::before_effect(
            ActionCode::ConsentMissing,
            format!(
                "nothing was done: a variant the plan may switch to needs the consent `{}`, which \
                 was not given: give it with `--consent {}`",
                flag.as_str(),
                flag.as_str()
            ),
        ));
    }
    // A restart is asked for only where one was granted (spec F15, D-F15-28).
    if flags.reboot == Some(RebootArg::Now) && grants.max_class < fire_types::SafetyClass::S4 {
        return Err(CliError::usage(
            "--reboot now asks for a restart, which needs `--max-class S4`",
        ));
    }
    if plan.approval.is_none() {
        // With the line that tells whoever follows the run (spec F09, D-F09-111), and the
        // event it stands for on standard output when the events are asked for.
        let (mut files, _) = RunFiles::open(dir, lock, run_id).map_err(plan::agent_error)?;
        if voice == Voice::Events {
            files = files.publishing(Box::new(Lines));
        }
        files.approve(&approval).map_err(plan::agent_error)?;
    }
    Ok(grants)
}

/// What a restart the run needs is asked for with (spec F19, D-F19-14, D-F19-16, D-F19-17):
/// `--reboot` when given; else, under a policy whose restarts are the controller's, `delegate`;
/// under one whose restarts are Fire's and a grant of S4, `now`; else, with `--headless`,
/// `later` — nothing is asked on a terminal.
fn reboot_of(
    flags: &SetupArgs,
    policy: &fire_types::EffectivePolicy,
    grants: &Grants,
) -> Option<RebootArg> {
    if flags.reboot.is_some() {
        return flags.reboot;
    }
    if policy.reboot.value == fire_types::RebootPolicy::Delegate {
        return Some(RebootArg::Delegate);
    }
    if policy.reboot.value == fire_types::RebootPolicy::Immediate
        && grants.max_class >= fire_types::SafetyClass::S4
    {
        return Some(RebootArg::Now);
    }
    flags.headless.then_some(RebootArg::Later)
}

/// Everything one carrying-out works with.
struct Job<'a> {
    dir: &'a StateDir,
    lock: &'a StateLock,
    release: &'a Release,
    /// How the release was trusted when it was accepted: what a benchmark's record states
    /// (spec F18, `AR-F06-41`).
    trust: TrustLevel,
    site: &'a Site<'a>,
    /// The review's choices as the run carries them: with the placements it took (spec F09,
    /// D-F09-164).
    review: &'a Review,
    /// The files found on this machine, which an action adopts from (D-F05-46).
    found: &'a [fire_store::Candidate],
    /// Whether the state root is the system's, where a found file is copied (D-F05-45).
    system_scope: bool,
    /// The review as it was written and approved: the band a person was shown (D-F09-160).
    stored: &'a Review,
    brain: &'a dyn Brain,
    /// The machine, as it was read when the command started.
    machine: &'a fire_types::MachineProfile,
    /// The most a download may bring per second, when one was asked for.
    rate: Option<u64>,
    handle: &'a RunHandle<'a>,
    plan: &'a Plan,
    /// The list the plan's digest names.
    approved: &'a [Action],
    /// The list carried out now: the approved one, with the values declared retries gave and
    /// the variants the run switched to.
    actions: &'a [Action],
    /// The switches to another variant the run made, in order (spec F04, D-F04-133).
    switched: &'a [execute::Switched],
    grants: &'a Grants,
    voice: Voice,
    /// The ways to the machine: the helper and the hooks, the stand-in, or none.
    ways: &'a crate::system::Ways,
    /// What `--reboot` asked for.
    reboot: Option<RebootArg>,
    /// What carries the run besides the command's flags (D-F12-85).
    carrier: Carrier<'a>,
}

/// Hands each event to the carrier that wants it (D-F12-64).
struct Told<'a>(Option<&'a (dyn Fn(&RunEvent) + Sync)>);

impl Publish for Told<'_> {
    fn publish(&mut self, event: &RunEvent) {
        if let Some(tell) = self.0 {
            tell(event);
        }
    }
}

/// How one pass of the executor over the list ended, for the command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Carried {
    /// The run ended: done, or with the error the command returns.
    Done,
    /// A failure was followed by what its recipe declares; the list is carried on.
    Again,
}

/// The status the local API shows for a run in a state after its review.
const fn status_of(state: RunState) -> RunStatus {
    match state {
        RunState::WaitingReboot => RunStatus::WaitingReboot,
        RunState::Done => RunStatus::Succeeded,
        RunState::Failed => RunStatus::Failed,
        RunState::Cancelled => RunStatus::Cancelled,
        _ => RunStatus::InProgress,
    }
}

/// Writes the `run` event of a run that just ended (spec F18, D-F18-5, `AR-F09-40`). A failure to
/// write it is not the run's: it is left out.
fn run_ended(job: &Job<'_>, run: &fire_types::RunRecord) {
    let data = serde_json::json!({
        "run_id": run.run_id,
        "kind": run.kind,
        "status": run.status,
        "intent": run.intent,
        "kb": { "channel": job.release.manifest().channel, "release": job.release.release() },
    });
    if let serde_json::Value::Object(data) = data {
        let _ = fire_telemetry::events::note(
            job.dir,
            job.lock,
            fire_types::telemetry::TelemetryEventKind::Run,
            data,
        );
    }
}

/// Carries the plan out: the executor over the run's files, then `active.json`, then `DONE`.
/// Every line of the journal is shown as it is written, and `run.json` follows every move.
fn carry(job: &Job<'_>, via: Via<'_>) -> Result<Carried, CliError> {
    let run_id = job.handle.run_id();
    let total = job.actions.len();
    let record = RefCell::new(job.handle.load()?);
    let trouble: RefCell<Option<String>> = RefCell::new(None);
    let open = Cell::new(false);
    // The run's own model endpoint: open from the benchmark state to the end of the run.
    let endpoint = endpoint::Endpoint::new(
        job.dir.root(),
        job.release,
        (job.plan, execute::device_budgets(job.review)),
        job.actions,
        job.handle,
    )?;
    let from_bench =
        |state: RunState| matches!(state, RunState::Bench | RunState::Tune | RunState::Verify);
    // A run that is carried on in one of those states has no endpoint yet: it opens here.
    if from_bench(record.borrow().state) {
        endpoint.open();
    }
    // The last line the run wrote: the `seq` a `progress` event carries (spec F09, D-F09-112).
    let last_seq = Cell::new(0_u64);
    let observer = |line: &JournalRecord| {
        last_seq.set(line.seq);
        match job.voice {
            Voice::Events => {
                if let Some(event) = of_record(line) {
                    Lines.publish(&event);
                }
            }
            Voice::Text => show(line, total, &open),
            Voice::Quiet => {}
        }
        if let Some(moved) = &line.transition {
            if from_bench(moved.to) {
                endpoint.open();
            }
            let mut run = record.borrow_mut();
            run.state = moved.to;
            run.status = status_of(moved.to);
            run.updated = line.at;
            run.started.get_or_insert(line.at);
            let ended_now = run.finished.is_none() && run.status != RunStatus::InProgress;
            run.finished = (run.status != RunStatus::InProgress).then_some(line.at);
            if let Err(error) = job.handle.save(job.lock, &run) {
                trouble.borrow_mut().get_or_insert(error.to_string());
            }
            if ended_now {
                run_ended(job, &run);
            }
        }
    };
    let history = History::read(job.handle)?;
    let state = record.borrow().state;
    let mut recorder = StateRecorder::open(job.dir, job.lock, job.handle, state)?
        .staged(STAGES)
        .observed(Box::new(observer));
    // Before a large download or a start, what was approved is estimated again with what is
    // known now (spec F09, D-F09-162).
    if let Some(moved) = checkpoint(job, &history.journal, &mut recorder)? {
        drop(recorder);
        endpoint.close();
        return Err(moved);
    }
    // How far a download is, for whoever follows the run's events (D-F09-112).
    // Printed as a line, or handed to the carrier that puts it on the server's stream.
    let mut lines = Lines;
    let mut told = Told(job.carrier.told);
    let publisher: Option<&mut dyn Publish> = if job.voice == Voice::Events {
        Some(&mut lines)
    } else if job.carrier.told.is_some() {
        Some(&mut told)
    } else {
        None
    };
    let mut paced;
    let mut silent = Silent;
    let progress: &mut dyn fire_recipe::Progress = if let Some(publisher) = publisher {
        paced = fire_agent::events::Paced::new(run_id, &last_seq, publisher);
        &mut paced
    } else {
        &mut silent
    };
    let end = executed(job, via, &endpoint, &history, &mut recorder, progress)?;
    endpoint.close();
    let ended = match end {
        RunEnd::Failed { n, code } => match follow(job, n, code, &mut recorder) {
            Ok(Carried::Again) => Ok(Carried::Again),
            Ok(Carried::Done) => ending(job, end, &mut recorder).map(|()| Carried::Done),
            Err(error) => Err(error),
        },
        end => ending(job, end, &mut recorder).map(|()| Carried::Done),
    };
    drop(recorder);
    // The orderly stop is over: a console that is closing may end the program now.
    fire_engines::interrupt::finished();
    if open.replace(false) {
        output::print_out("");
    }
    match (ended, trouble.into_inner()) {
        (Ok(_), Some(reason)) => Err(failed(format!(
            "runs/{run_id}/run.json could not be written: {reason}"
        ))),
        (ended, _) => ended,
    }
}

/// The list a pass carries: the approved one, with the values declared retries gave as the
/// run's journal records them — when it is the approved list with those values changed and
/// nothing else (D-F09-67) — and with the alternate each switch to another variant put in the
/// place of its recipe's actions, when each is the one the review listed (spec F04, D-F04-133).
/// The switches are given back too: a pass takes back what the variant switched from left.
fn current(
    site: &Site<'_>,
    (stored, now, placed): (
        &Review,
        &Review,
        &std::collections::BTreeMap<String, fire_types::RankedCandidate>,
    ),
    (plan, approved): (&Plan, &[Action]),
    handle: &RunHandle<'_>,
) -> Result<(Vec<Action>, Vec<execute::Switched>), CliError> {
    let journal = handle.read_journal()?.0;
    let retried = execute::retried(&journal);
    let switched = execute::switched(&journal);
    let refused = |refused: execute::Refused| {
        CliError::before_effect(
            refused.code,
            format!("nothing was done: {}", refused.detail),
        )
    };
    let list = if retried.is_empty() && placed.is_empty() {
        approved.to_vec()
    } else {
        // The actions of a slot placed again may differ too, and nothing else (D-F09-164).
        placed_numbers(site, now, &retried, placed)
            .and_then(|numbers| {
                let amended = execute::actions_with(site, now, &retried)?;
                execute::amended_with(approved, &amended, &retried, &numbers).map(|_| amended)
            })
            .map_err(refused)?
    };
    if switched.is_empty() {
        return Ok((list, switched));
    }
    // An alternate is the one the review listed, resolved as the review resolved it.
    let list = execute::with_switches(site, stored, plan, list, &switched).map_err(refused)?;
    Ok((list, switched))
}

/// The numbers of the actions of every slot the run placed again (spec F09, D-F09-164).
fn placed_numbers(
    site: &Site<'_>,
    review: &Review,
    retried: &fire_agent::Retried,
    placed: &std::collections::BTreeMap<String, fire_types::RankedCandidate>,
) -> Result<Vec<u32>, execute::Refused> {
    Ok(execute::slot_actions(site, review, retried)?
        .into_iter()
        .filter(|(slot, _)| placed.contains_key(slot))
        .flat_map(|(_, numbers)| numbers)
        .collect())
}

/// Whether an action is one the checkpoint is made before (spec F09, D-F09-162): a start of an
/// instance, or a download that needs the consent `large_download`.
fn guarded(action: &Action) -> bool {
    matches!(
        action.body(),
        ActionBody::Service {
            op: ServiceOp::Start | ServiceOp::Restart,
            ..
        }
    ) || action.consent().contains(&ConsentFlag::LargeDownload)
}

/// Whether the action `n` has ended well and is not open again, as the executor folds its
/// lines (spec F04, D-F04-23, D-F04-67).
fn done(journal: &[JournalRecord], n: u32) -> bool {
    let mut done = false;
    for line in journal {
        if line.outputs.get("action").and_then(Value::as_u64) != Some(u64::from(n)) {
            continue;
        }
        match (line.kind, line.result) {
            (
                JournalKind::Result,
                Some(fire_types::StepResult::Ok | fire_types::StepResult::Skipped),
            ) => done = true,
            (JournalKind::Step | JournalKind::Result, _) => done = false,
            (JournalKind::Note, _) if line.outputs.get("reopened") == Some(&Value::Bool(true)) => {
                done = false;
            }
            _ => {}
        }
    }
    done
}

/// The re-estimate checkpoint (spec F09, D-F09-162): before a pass carries a large download or
/// a start that has not ended well, every slot that still has one is ranked again with what is
/// known now and held to the band its review showed. Within it the pass goes on, with a note
/// when a figure moved; out of it the run goes back to `REVIEW` before the action, and the
/// answer is the error the command ends with.
fn checkpoint(
    job: &Job<'_>,
    journal: &[JournalRecord],
    recorder: &mut StateRecorder<'_>,
) -> Result<Option<CliError>, CliError> {
    // A run that has measured makes no checkpoint: what moved since is its own measurement,
    // which it publishes rather than being sent back for it.
    let measured = journal.iter().any(|line| {
        line.transition
            .as_ref()
            .is_some_and(|moved| moved.to == RunState::Bench)
    });
    if measured {
        return Ok(None);
    }
    let retried = execute::retried(journal);
    let Ok(slots) = execute::slot_actions(job.site, job.review, &retried) else {
        return Ok(None);
    };
    let pending: Vec<&String> = slots
        .iter()
        .filter(|(_, numbers)| {
            job.actions.iter().any(|action| {
                numbers.contains(&action.n()) && guarded(action) && !done(journal, action.n())
            })
        })
        .map(|(slot, _)| slot)
        .collect();
    if pending.is_empty() {
        return Ok(None);
    }
    // The calibration as it is on disk now, not as the command read it when it started.
    let planner = job.site.recalibrated(plan::calibration(job.dir));
    let constraints = fire_agent::Constraints::from_object(&job.handle.load()?.constraints);
    let choices = reestimate::choices_of(job.stored);
    let made = reestimate::Planned {
        intent: job.stored.intent,
        choices: &choices,
        residency: &job.plan.residency,
        constraints: &constraints,
    };
    for slot in pending {
        let Some(found) = reestimate::reestimate(&planner, job.site, &made, slot, None) else {
            continue;
        };
        if found.within() {
            if found.changed() {
                let figure = found
                    .figure_sentence()
                    .map_or_else(String::new, |figure| format!(": {figure}"));
                recorder.noted(
                    found.outputs(REESTIMATE),
                    &format!(
                        "the estimate for the {slot} slot moved and stays within what was \
                         approved{figure}"
                    ),
                )?;
            }
            continue;
        }
        let sentence = found.sentence();
        recorder.noted(
            found.outputs(REESTIMATE),
            &format!(
                "the estimate for the {slot} slot moved out of what was approved: {sentence}. \
                 Nothing more is done: the plan goes back to review"
            ),
        )?;
        if recorder.state() != RunState::Review {
            recorder.back_to(RunState::Review)?;
        }
        return Ok(Some(CliError {
            code: ExitCode::ApprovalNeeded,
            message: format!(
                "the estimate for the {slot} slot moved out of what was approved: {sentence}, \
                 with what is known of this machine now. Nothing more was done: `fire setup \
                 --new` plans again with it; `fire undo` takes back what the run made (runs/{})",
                job.handle.run_id()
            ),
            holder_pid: None,
            reason: Some(ESTIMATE_MOVED),
        }));
    }
    Ok(None)
}

/// What a start that failed said of itself: the `start` member of the action's last `result`
/// line (spec F10, D-F10-91).
fn start_failure(journal: &[JournalRecord], n: u32) -> Option<StartFailure> {
    let line = journal.iter().rev().find(|line| {
        line.kind == JournalKind::Result
            && line.outputs.get("action").and_then(Value::as_u64) == Some(u64::from(n))
    })?;
    serde_json::from_value(line.outputs.get("start")?.clone()).ok()
}

/// Where a re-estimate holds the model, as a person reads it: "the model fits with 22 of 32
/// layers on nvidia-0, at about 7.50 tokens a second".
fn fits(found: &reestimate::Reestimate, device: &str) -> String {
    let Some(after) = &found.after else {
        return if found.kept_out.is_empty() {
            "the model does not fit".to_owned()
        } else {
            format!("the model does not fit ({})", found.kept_out.join(", "))
        };
    };
    let mut text = "the model fits".to_owned();
    if let (Some(on), Some(layers)) = (after.layers_on_device, after.layers)
        && device != fire_types::RAM_DEVICE
    {
        let _ = write!(text, " with {on} of {layers} layers on {device}");
    }
    if let Some(context) = after.context {
        let _ = write!(text, ", with a context of {context} tokens");
    }
    if let Some(now) = found.now_text() {
        let _ = write!(text, ", at about {now}");
    }
    text
}

/// The room a refused start leaves on `device`. What has to stay available beside the claim is
/// none of it (spec F10, D-F10-141).
fn room_left(device: &str, available: u64, failure: &StartFailure) -> Room {
    Room {
        device: device.to_owned(),
        available_bytes: available.saturating_sub(failure.kept_bytes.unwrap_or(0)),
    }
}

/// Why a start was refused for memory, and what to free where the claim states a floor.
fn refused_for_memory(
    device: &str,
    claimed: u64,
    available: u64,
    failure: &StartFailure,
) -> String {
    let figures = failure.what_to_free().unwrap_or_else(|| {
        format!(
            "the plan holds {} on {device} and {} is free there now",
            reestimate::bytes(claimed),
            reestimate::bytes(available)
        )
    });
    format!("the start was refused for memory: {figures}")
}

/// The run's answer to a start refused for memory (spec F09, D-F09-164): the slot ranked again
/// on what the refusal said was free. Within the band, that placement is taken: the actions it
/// changes are taken back and opened again, and the next pass carries the list with it. Out of
/// it, the figures are written down and the recipe's alternatives follow. `None`: the failure
/// is followed as any other.
// The answer's one story: the figures, the re-estimate, the placement taken or written down.
#[allow(clippy::too_many_lines)]
fn placement(
    job: &Job<'_>,
    action: &Action,
    recorder: &mut StateRecorder<'_>,
) -> Result<Option<Carried>, CliError> {
    let ActionBody::Service {
        op: ServiceOp::Start | ServiceOp::Restart,
        slot,
        ..
    } = action.body()
    else {
        return Ok(None);
    };
    let journal = job.handle.read_journal()?.0;
    if reestimate::placements_of(&journal, slot) >= fire_recipe::Limits::default().retries_per_step
    {
        return Ok(None);
    }
    let Some(failure) = start_failure(&journal, action.n()) else {
        return Ok(None);
    };
    let (Some(claimed), Some(available)) = (failure.claimed_bytes, failure.available_bytes) else {
        return Ok(None);
    };
    let device = failure
        .device
        .clone()
        .unwrap_or_else(|| fire_types::RAM_DEVICE.to_owned());
    let room = room_left(&device, available, &failure);
    let free = room.available_bytes;
    let planner = job.site.recalibrated(plan::calibration(job.dir));
    let constraints = fire_agent::Constraints::from_object(&job.handle.load()?.constraints);
    let choices = reestimate::choices_of(job.stored);
    let made = reestimate::Planned {
        intent: job.stored.intent,
        choices: &choices,
        residency: &job.plan.residency,
        constraints: &constraints,
    };
    let Some(found) = reestimate::reestimate(&planner, job.site, &made, slot, Some(&room)) else {
        return Ok(None);
    };
    let mut outputs = found.outputs(PLACEMENT);
    let mut put = |name: &str, value: Value| {
        outputs.insert(name.to_owned(), value);
    };
    put("action", Value::from(action.n()));
    put("device", Value::from(device.as_str()));
    put("claimed_bytes", Value::from(claimed));
    put("available_bytes", Value::from(available));
    for (name, bytes) in [
        ("kept_bytes", failure.kept_bytes),
        ("short_bytes", failure.short_bytes),
    ] {
        if let Some(bytes) = bytes {
            put(name, Value::from(bytes));
        }
    }
    let refused = refused_for_memory(&device, claimed, available, &failure);
    // What the re-estimate holds where the start was refused: a placement that does not fit
    // what was free there is no answer, whatever the band says (never start what does not fit).
    let held_there: Option<u64> = found.after.as_ref().map(|after| {
        after
            .claim
            .iter()
            .filter(|held| {
                if device == fire_types::RAM_DEVICE {
                    held.pool != fire_types::kb::MemoryPool::Vram
                } else {
                    held.device == device
                }
            })
            .map(|held| held.bytes)
            .sum()
    });
    let fits_room = held_there.is_some_and(|bytes| bytes <= free);
    let taken = found.now.as_ref().filter(|_| found.within() && fits_room);
    let made = taken.map(|taken| {
        let mut placed = reestimate::placed(&journal);
        placed.insert(slot.clone(), taken.clone());
        let review = reestimate::with_placements(job.stored, &placed);
        let retried = execute::retried(&journal);
        placed_numbers(job.site, &review, &retried, &placed).and_then(|numbers| {
            let amended = execute::actions_with(job.site, &review, &retried)?;
            execute::amended_with(job.approved, &amended, &retried, &numbers).map(|_| amended)
        })
    });
    match (taken, made) {
        (Some(taken), Some(Ok(amended))) => {
            // A finished action the placement makes another action is taken back and opened
            // again, the latest first; then the note the next pass reads the placement from.
            let history = History::read(job.handle)?;
            for before in job.actions.iter().rev() {
                let Some(after) = amended.iter().find(|after| after.n() == before.n()) else {
                    continue;
                };
                let differs = fire_recipe::canonical(std::slice::from_ref(before))
                    != fire_recipe::canonical(std::slice::from_ref(after));
                if differs && done(&history.journal, before.n()) {
                    fire_recipe::exec::reopen(job.dir, job.lock, &history, before, recorder)
                        .map_err(failed)?;
                }
            }
            outputs.insert(
                "taken".to_owned(),
                serde_json::to_value(taken).unwrap_or_default(),
            );
            outputs.insert(
                "actions_sha256".to_owned(),
                Value::from(fire_recipe::digest(&amended).as_str()),
            );
            let band = found
                .shown_text()
                .map_or_else(String::new, |shown| format!(" (the {shown} approved)"));
            recorder.noted(
                outputs,
                &format!(
                    "{refused}. On what is free {}, within what was approved{band}: it is \
                     started that way",
                    fits(&found, &device)
                ),
            )?;
            Ok(Some(Carried::Again))
        }
        (_, made) => {
            let why = match made {
                Some(Err(refused)) => {
                    outputs.insert("within".to_owned(), Value::Bool(false));
                    outputs.insert("refused".to_owned(), Value::from(refused.code.as_str()));
                    format!(
                        "but the list it makes is not the approved one ({})",
                        refused.detail
                    )
                }
                _ if found.after.is_none() => "so nothing of it can be started".to_owned(),
                _ if !fits_room => {
                    outputs.insert("within".to_owned(), Value::Bool(false));
                    format!(
                        "but it would still hold more than is free on {device}, so it was not \
                         started"
                    )
                }
                _ => format!(
                    "which is not what was approved ({}), so it was not started that way",
                    found.sentence()
                ),
            };
            recorder.noted(
                outputs,
                &format!(
                    "{refused}. On what is free now {}, {why}",
                    fits(&found, &device)
                ),
            )?;
            Ok(None)
        }
    }
}

/// What follows the failure of action `n` (spec F04, D-F04-29; spec F09, D-F09-67): the
/// recipe's declared alternatives for the step, narrowed to what holds on this machine; the
/// default, or the brain's choice out of them; and that alternative carried out. It is
/// written down before anything is done about it: which alternative, who chose it, and for a
/// retry that changes a parameter the value before and after and the digest of the list it
/// makes.
fn follow(
    job: &Job<'_>,
    n: u32,
    code: ActionCode,
    recorder: &mut StateRecorder<'_>,
) -> Result<Carried, CliError> {
    use fire_types::recipe::AltDo;
    let Some(action) = job.actions.iter().find(|action| action.n() == n) else {
        return Ok(Carried::Done);
    };
    // A start refused for memory is answered with what is free first (spec F09, D-F09-164).
    if code == ActionCode::MemoryNotAvailable
        && let Some(carried) = placement(job, action, recorder)?
    {
        return Ok(carried);
    }
    let journal = job.handle.read_journal()?.0;
    let retried = execute::retried(&journal);
    let attempts = execute::retries_of(&journal, n);
    let after = execute::after_failure(job.site, job.review, &retried, action, attempts);
    let decision = after.as_ref().map_or(
        execute::Decision {
            alt: None,
            by: execute::DecidedBy::Default,
            refused: None,
        },
        |after| execute::choose(job.brain, job.site, &after.alternatives),
    );
    let what = decision.alt.as_ref().map(|alternative| alternative.action);
    let outputs = decided(n, code, &decision);
    let named = decision.alt.as_ref().map_or_else(
        || "stop".to_owned(),
        |alternative| format!("`{}`", alternative.alt),
    );
    let by = plan::word(&decision.by);
    match what {
        None | Some(AltDo::Abort) => {
            recorder.noted(
                outputs,
                &format!("after the failure: {named}, chosen by {by}"),
            )?;
            Ok(Carried::Done)
        }
        Some(AltDo::Skip) => {
            recorder.noted(
                outputs,
                &format!("after the failure: skip {named}, chosen by {by}"),
            )?;
            let alternative = decision.alt.as_ref().map(|found| found.alt.as_str());
            fire_recipe::exec::skip(action, alternative.unwrap_or_default(), recorder)
                .map_err(failed)?;
            Ok(Carried::Again)
        }
        Some(AltDo::Retry) => {
            let change = after.as_ref().and_then(|after| {
                let alternative = decision.alt.as_ref()?;
                let change = after
                    .changes
                    .iter()
                    .find(|change| change.alt == alternative.alt)?;
                Some((after.recipe.clone(), change.clone()))
            });
            let Some((recipe, change)) = change else {
                // Run again as it is: the failed action is open, and nothing else changes.
                recorder.noted(
                    outputs,
                    &format!("after the failure: retry {named} as it is, chosen by {by}"),
                )?;
                return Ok(Carried::Again);
            };
            let message = format!(
                "after the failure: retry {named}, chosen by {by}: `{}` from {} to {}",
                change.param,
                shown(&change.before),
                shown(&change.after)
            );
            retried_with(
                job,
                (&retried, recipe, &change),
                outputs,
                &message,
                recorder,
            )?;
            Ok(Carried::Again)
        }
        Some(AltDo::SwitchVariant) => {
            let alt = decision.alt.as_ref().map_or("", |found| found.alt.as_str());
            switch_to(job, (action, code), alt, (&named, &by), outputs, recorder)
        }
        Some(AltDo::AmendPlan) => back_to_review(
            job,
            (n, code),
            (&named, &by),
            outputs,
            recorder,
            "the recipe's alternative asks for the plan to be looked at again",
        ),
    }
}

/// The failed action's recipe goes on with the variant the alternative `alt` names, when the
/// review listed it (spec F04, D-F04-133): the switch is written into the alternative's note,
/// which every later pass reads. Otherwise the run goes back to its review, with why.
fn switch_to(
    job: &Job<'_>,
    (action, code): (&Action, ActionCode),
    alt: &str,
    (named, by): (&str, &str),
    mut outputs: fire_types::Object,
    recorder: &mut StateRecorder<'_>,
) -> Result<Carried, CliError> {
    let switched = match switch(job, action, alt) {
        Ok(switched) => switched,
        Err(why) => {
            return back_to_review(
                job,
                (action.n(), code),
                (named, by),
                outputs,
                recorder,
                &why,
            );
        }
    };
    let mut put = |name: &str, value: Value| {
        outputs.insert(name.to_owned(), value);
    };
    put("recipe", Value::from(switched.recipe.as_str()));
    put("step", Value::from(switched.step.clone()));
    put("from", Value::from(switched.from.clone()));
    put(execute::SWITCHED_TO, Value::from(switched.to.clone()));
    put("first", Value::from(switched.first));
    recorder.noted(
        outputs,
        &format!(
            "after the failure: {named}, chosen by {by}: {} goes on with its variant {} as the \
             review listed it",
            switched.recipe, switched.to
        ),
    )?;
    Ok(Carried::Again)
}

/// A run whose failed step is followed by something only a person may decide goes back to its
/// review, with the reason, and is not carried on (spec F04, D-F04-29, D-F04-133).
fn back_to_review(
    job: &Job<'_>,
    (n, code): (u32, ActionCode),
    (named, by): (&str, &str),
    outputs: fire_types::Object,
    recorder: &mut StateRecorder<'_>,
    why: &str,
) -> Result<Carried, CliError> {
    recorder.noted(
        outputs,
        &format!("after the failure: {named}, chosen by {by}: the plan goes back to review: {why}"),
    )?;
    recorder.back_to(RunState::Review)?;
    Err(CliError::while_carried(
        code,
        format!(
            "action {n} failed ({}), and after it the recipe's alternative {named} needs the plan \
             to be looked at again ({why}): the run is back at REVIEW and is not carried on. \
             `fire setup --new` makes a plan; `fire undo` takes back what the run made (runs/{})",
            code.as_str(),
            job.handle.run_id()
        ),
    ))
}

/// The switch of the failed action's recipe to the variant the alternative `alt` names (spec
/// F04, D-F04-133): only to one the review listed, from a plan whose alternates are the ones it
/// recorded, and only while that alternate resolves to the actions the review listed. `Err`:
/// why not, for a person — the run then goes back to its review.
fn switch(job: &Job<'_>, failed: &Action, alt: &str) -> Result<execute::Switched, String> {
    let plan = job.plan;
    let step = failed.step();
    let k = plan
        .alternates
        .iter()
        .position(|alternate| {
            alternate.recipe == step.recipe
                && step.id.as_deref() == Some(alternate.step.as_str())
                && alternate.alt == alt
        })
        .ok_or(
            "the review did not list what it switches to, and nothing is switched to that a \
             person was not shown",
        )?;
    if plan.alternates_sha256.as_ref() != Some(&fire_recipe::alternates_digest(&plan.alternates)) {
        return Err("the plan's alternates are not the ones it recorded".to_owned());
    }
    let alternate = &plan.alternates[k];
    let first = execute::switch_first(job.approved, &plan.alternates, k);
    execute::alternate_actions(job.site, job.review, alternate, first)
        .map_err(|refused| refused.detail)?;
    Ok(execute::Switched {
        recipe: alternate.recipe.clone(),
        step: alternate.step.clone(),
        alt: alternate.alt.clone(),
        from: step.variant.clone().unwrap_or_default(),
        to: alternate.variant.clone(),
        first,
    })
}

/// The note of what followed a failure: which action, why it failed, who chose what.
fn decided(n: u32, code: ActionCode, decision: &execute::Decision) -> fire_types::Object {
    let what = decision.alt.as_ref().map(|alternative| alternative.action);
    let mut outputs = fire_types::Object::new();
    let mut put = |name: &str, value: Value| {
        outputs.insert(name.to_owned(), value);
    };
    put("code", Value::from(execute::ALTERNATIVE));
    put("action", Value::from(n));
    put("failed", Value::from(code.as_str()));
    put("by", serde_json::to_value(decision.by).unwrap_or_default());
    if let Some(alternative) = &decision.alt {
        put("alt", Value::from(alternative.alt.clone()));
    }
    put(
        "do",
        what.map_or(Value::from("abort"), |what| {
            serde_json::to_value(what).unwrap_or_default()
        }),
    );
    if let Some(refused) = &decision.refused {
        put("brain_refused", Value::from(refused.clone()));
    }
    outputs
}

/// A declared retry that changes a parameter: the list it makes is checked against the
/// approved one, the finished actions it changes are taken back and opened again, and the
/// note the next pass reads the value from is written last.
fn retried_with(
    job: &Job<'_>,
    change: (&fire_agent::Retried, KbRef, &fire_agent::ports::RetryChange),
    mut outputs: fire_types::Object,
    message: &str,
    recorder: &mut StateRecorder<'_>,
) -> Result<(), CliError> {
    let (retried, recipe, change) = change;
    let mut put = |name: &str, value: Value| {
        outputs.insert(name.to_owned(), value);
    };
    let mut next = retried.clone();
    next.entry(recipe.clone())
        .or_default()
        .insert(change.param.clone(), change.after.clone());
    let amended = execute::actions_with(job.site, job.review, &next)
        .and_then(|amended| execute::amended(job.approved, &amended, &next).map(|_| amended))
        .map_err(|refused| CliError::while_carried(refused.code, refused.detail))?;
    // A finished action the change makes another action is taken back and opened
    // again, the latest first; then the note that the next pass reads the value from.
    let history = History::read(job.handle)?;
    let finished = |n: u32| {
        history.journal.iter().rev().find_map(|line| {
            (line.outputs.get("action").and_then(Value::as_u64) == Some(u64::from(n))
                && line.kind == JournalKind::Result)
                .then_some(line.result == Some(fire_types::StepResult::Ok))
        }) == Some(true)
    };
    for (before, after) in job.actions.iter().zip(&amended).rev() {
        let differs = fire_recipe::canonical(std::slice::from_ref(before))
            != fire_recipe::canonical(std::slice::from_ref(after));
        if differs && finished(before.n()) {
            fire_recipe::exec::reopen(job.dir, job.lock, &history, before, recorder)
                .map_err(failed)?;
        }
    }
    put("recipe", Value::from(recipe.as_str()));
    put("param", Value::from(change.param.clone()));
    put(
        "before",
        serde_json::to_value(&change.before).unwrap_or_default(),
    );
    put(
        "after",
        serde_json::to_value(&change.after).unwrap_or_default(),
    );
    put(
        "actions_sha256",
        Value::from(fire_recipe::digest(&amended).as_str()),
    );
    recorder.noted(outputs, message)?;
    Ok(())
}

/// A parameter's value, as a person reads it.
fn shown(value: &fire_types::action::ParamValue) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.get("value").cloned())
        .map_or_else(|| "a value".to_owned(), |value| value.to_string())
}

/// The executor's one call over the run's files, stopped by an interrupt as by a cancel.
// The executor's one story: its ways to the machine, the switches taken back, the call.
#[allow(clippy::too_many_lines)]
fn executed(
    job: &Job<'_>,
    via: Via<'_>,
    endpoint: &endpoint::Endpoint<'_>,
    history: &History,
    recorder: &mut StateRecorder<'_>,
    progress: &mut dyn fire_recipe::Progress,
) -> Result<RunEnd, CliError> {
    let run_id = job.handle.run_id();
    let work = bench::Benchmark { job, endpoint };
    let restarts = restarts_of(job);
    // An interrupt, a termination signal and a closing console are one thing to a run: a
    // cancel. The system's handler is F10's and sets a flag — there is no second handler —
    // and a thread of this command reads that flag and sets the run's.
    let asked = fire_engines::interrupt::watch().map_err(|error| {
        failed(format!(
            "the command cannot watch for an interrupt: {error}"
        ))
    })?;
    let cancel = Cancel::new();
    let over = AtomicBool::new(false);
    // Each recipe's values, by its id, which the helper resolves an elevated action from
    // again (spec F09, D-F09-77).
    let bindings = execute::bindings(job.site, job.review, &execute::retried(&history.journal));
    Ok(std::thread::scope(|scope| {
        scope.spawn(|| {
            while !over.load(Ordering::SeqCst) {
                if asked.load(Ordering::SeqCst) || job.carrier.stop.load(Ordering::SeqCst) {
                    cancel.set();
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
        });
        let mut now = Now {
            site: job.site,
            plan: job.plan,
        };
        let mut executor = Executor::new(
            Setup {
                dir: job.dir,
                lock: job.lock,
                release: job.release,
                run: run_id,
                via,
                // The free space of the state root's volume, read now: a file that
                // cannot fit is refused before a byte of it is asked for.
                fetch: FetchOptions {
                    free_bytes: fire_probe::free_space(job.dir.root()),
                    rate: job.rate,
                    ..FetchOptions::default()
                },
                limits: Limits::default(),
            },
            &mut now,
        )
        .with_endpoint(endpoint)
        .with_states(STAGES, &work)
        .with_found(job.found, job.system_scope);
        if let Some(through) = job.ways.elevation() {
            executor = executor.with_elevation(through, job.release.release(), &bindings);
        }
        if let Some(restarts) = &restarts {
            executor = executor.with_waiting(restarts);
        }
        if let Some(personal) = job.ways.personal() {
            executor = executor.with_personal(personal);
        }
        if let Some(containers) = job.ways.containers() {
            executor = executor.with_containers(containers);
        }
        // What is free, as the development stand-in says it (spec F10, D-F10-140).
        if let Some(memory) = job.ways.memory() {
            executor = executor.with_memory(memory);
        }
        // The supervisor is the executor's, for the length of this call: when it returns,
        // every instance the run started is stopped (spec F09, D-F09-54).
        // The list a pass carries is the approved one, whose digest the plan records and
        // `listed` compared, or that list with the values declared retries gave, which
        // `current` compared with it (D-F09-67). Its own digest is what the executor checks.
        let carried = fire_recipe::digest(job.actions);
        // A switch to another variant takes back first what the variant it switched from
        // finished, newest first, its own way back included; a pass after that finds nothing
        // left to take back (spec F04, D-F04-133).
        let mut taken_back = None;
        for switched in job.switched {
            let approved = Approved {
                actions: job.approved,
                digest: job.plan.actions_sha256.as_ref(),
                grants: job.grants,
            };
            let from = (&switched.recipe, switched.from.as_str());
            if let Err(why) = executor.switch_back(&approved, from, history, recorder, &cancel) {
                over.store(true, Ordering::SeqCst);
                return RunEnd::Stopped {
                    reason: format!(
                        "what the variant {} of {} made could not be taken back: {why}",
                        switched.from, switched.recipe
                    ),
                };
            }
            taken_back = Some(History::read(job.handle));
        }
        let history = match &taken_back {
            None => history,
            Some(Ok(read)) => read,
            Some(Err(error)) => {
                over.store(true, Ordering::SeqCst);
                return RunEnd::Stopped {
                    reason: error.to_string(),
                };
            }
        };
        let end = executor.run(
            &Approved {
                actions: job.actions,
                digest: Some(&carried),
                grants: job.grants,
            },
            history,
            recorder,
            &cancel,
            progress,
        );
        over.store(true, Ordering::SeqCst);
        end
    }))
}

/// What follows the executor's call: `active.json` and `DONE` when every action is done, and
/// otherwise the state the run ends in and what the command exits with (spec F15, D-F15-13).
fn ending(job: &Job<'_>, end: RunEnd, recorder: &mut StateRecorder<'_>) -> Result<(), CliError> {
    let (run_id, total) = (job.handle.run_id(), job.actions.len());
    let still = format!(
        "What the run finished is still there: `fire setup` carries it on, `fire undo` takes \
         it back (runs/{run_id})"
    );
    match end {
        RunEnd::Done => publish(job, recorder),
        RunEnd::Failed { n, code } => {
            recorder.transition(RunState::Failed)?;
            // A start refused for memory says what was claimed, what was free and what would
            // fit (spec F09, D-F09-164), and what to do.
            let placed = (code == ActionCode::MemoryNotAvailable)
                .then(|| placement_said(job, n))
                .flatten();
            if let Some(said) = placed {
                return Err(CliError::while_carried(
                    code,
                    format!(
                        "action {n} of {total} failed ({}): {said}. Free memory there and run \
                         `fire setup` again: it carries the run on and tries the start again; \
                         `fire setup --new` plans again (runs/{run_id})",
                        code.as_str()
                    ),
                ));
            }
            Err(CliError::while_carried(
                code,
                format!(
                    "action {n} of {total} failed ({}): {}. {still}",
                    code.as_str(),
                    code.sentence().trim_end_matches('.')
                ),
            ))
        }
        RunEnd::Cancelled { .. } => {
            recorder.transition(RunState::Cancelled)?;
            Err(CliError::while_carried(
                ActionCode::Cancelled,
                format!(
                    "the run was stopped, and every engine it had started was stopped first. \
                     What it finished is still there: `fire undo` takes it back, and a new \
                     `fire setup` finds it in place (runs/{run_id})"
                ),
            ))
        }
        RunEnd::Refused { code, detail, .. } => Err(CliError::before_effect(
            code,
            format!("nothing was done: {detail}"),
        )),
        RunEnd::Stopped { reason } => Err(failed(format!(
            "the run's own files could not be written, and it stopped where it stood: {reason}"
        ))),
        RunEnd::WaitingRestart { n } => {
            recorder.transition(RunState::WaitingReboot)?;
            let restarting = restart_asked(job, n);
            let then = match &restarting {
                Some(Ok(())) => "The computer restarts after the system's notice".to_owned(),
                Some(Err(why)) => format!("The restart was not made ({why}). Restart it"),
                None if job.reboot == Some(RebootArg::Delegate) => {
                    "The controller restarts it in its own window, and Fire's service carries the \
                     run on at the next start"
                        .to_owned()
                }
                None => "Restart it".to_owned(),
            };
            Err(CliError {
                code: ExitCode::RebootNeeded,
                message: format!(
                    "action {n} of {total} waits for the computer to restart. {then}; the setup \
                     carries on by itself where it could arrange that, or with `fire setup \
                     --resume {run_id}` (runs/{run_id})"
                ),
                holder_pid: None,
                reason: None,
            })
        }
    }
}

/// What the run's last answer to a refusal for memory of action `n` said (spec F09, D-F09-164).
fn placement_said(job: &Job<'_>, n: u32) -> Option<String> {
    let journal = job.handle.read_journal().ok()?.0;
    journal
        .iter()
        .rev()
        .find(|line| {
            line.kind == JournalKind::Note
                && line.outputs.get("code").and_then(Value::as_str) == Some(PLACEMENT)
                && line.outputs.get("action").and_then(Value::as_u64) == Some(u64::from(n))
        })
        .and_then(|line| line.message.clone())
}

/// The machine's side of a wait, with who restarts it (spec F19, D-F19-16). `None`: this run
/// has no way to wait.
fn restarts_of<'a>(job: &Job<'a>) -> Option<fire_recipe::Restarts<'a>> {
    job.ways.waiting().map(|waiting| fire_recipe::Restarts {
        waiting,
        by: restart_by(job.reboot),
    })
}

/// Who restarts the machine a run waits on, as the run's `--reboot` says (spec F19, D-F19-16,
/// `AR-F09-F19-2`): written beside the wait.
const fn restart_by(reboot: Option<RebootArg>) -> fire_types::RestartBy {
    match reboot {
        Some(RebootArg::Now) => fire_types::RestartBy::Fire,
        Some(RebootArg::Delegate) => fire_types::RestartBy::Controller,
        Some(RebootArg::Ask | RebootArg::Later) | None => fire_types::RestartBy::Person,
    }
}

/// The restart `--reboot` asked for, when it did and S4 was granted (spec F04, D-F04-112;
/// spec F15, D-F15-28): `now`, or `ask` answered yes at a terminal. Only a `reboot` step of the
/// plan is restarted for; after the built-in wait the person restarts. `None`: none was asked.
fn restart_asked(job: &Job<'_>, n: u32) -> Option<Result<(), String>> {
    let wanted = match job.reboot {
        Some(RebootArg::Now) => true,
        Some(RebootArg::Ask) | None if job.voice == Voice::Text => restart_agreed(),
        _ => false,
    };
    if !wanted || job.grants.max_class < fire_types::SafetyClass::S4 {
        return None;
    }
    let action = job.actions.iter().find(|action| action.n() == n)?;
    let through = job.ways.elevation()?;
    let bindings = execute::bindings(job.site, job.review, &fire_agent::Retried::new());
    let recipe_values = bindings
        .get(&action.step().recipe)
        .map_or(&[][..], Vec::as_slice);
    let history = match History::read(job.handle) {
        Ok(history) => history,
        Err(error) => return Some(Err(error.to_string())),
    };
    Some(fire_recipe::exec::restart(
        job.dir,
        job.lock,
        job.handle.run_id(),
        &history,
        action,
        job.release.release(),
        recipe_values,
        through,
    ))
}

/// Asks a person at a terminal whether to restart now. Nobody there: no.
fn restart_agreed() -> bool {
    let stdin = std::io::stdin();
    let mut stderr = std::io::stderr();
    if !stdin.is_terminal() || !stderr.is_terminal() {
        return false;
    }
    let _ = write!(stderr, "\nRestart the computer now? [y/N] ");
    let _ = stderr.flush();
    let mut answer = String::new();
    stdin.read_line(&mut answer).is_ok() && matches!(answer.trim(), "y" | "Y" | "yes")
}

/// `PUBLISH`, then `DONE` (spec F09, D-F09-55): `active.json` is written as an effect of the
/// run, with what was there before kept for its undo, and it says what each engine was
/// **started with** — read from what the instance was registered as.
fn publish(job: &Job<'_>, recorder: &mut StateRecorder<'_>) -> Result<(), CliError> {
    recorder.transition(RunState::Publish)?;
    let journal = job.handle.read_journal()?.0;
    // An instance a tuning kept another configuration of is published as its record holds it
    // now: the list resolved again with the knobs it was left with (spec F06, D-F06-41).
    let kept = kept_specs(job, &journal);
    let mut instances = execute::instances(job.actions, &journal);
    for instance in &mut instances {
        if let Some(spec) = kept.get(&instance.service_id) {
            instance.spec = spec;
        }
    }
    let active = execute::active_config(
        job.plan,
        Timestamp::now(),
        &instances,
        &execute::tuned(&journal),
        execute::device_budgets(job.review),
    );
    let mut bytes =
        serde_json::to_vec_pretty(&active).map_err(|error| failed(error.to_string()))?;
    bytes.push(b'\n');
    recorder
        .publish(&execute::publish_step(), execute::ACTIVE_FILE, &bytes)
        .map_err(|reason| {
            failed(format!(
                "`{}` could not be written: {reason}",
                execute::ACTIVE_FILE
            ))
        })?;
    recorder.transition(RunState::Done)?;
    Ok(())
}

/// The specification each instance's record holds after a tuning that ended for it: the list
/// resolved again with the parameters its `tuning_end` note names, as a declared retry resolves
/// it. An instance no tuning ended for, or one whose note names no parameters, is not named.
fn kept_specs(
    job: &Job<'_>,
    journal: &[JournalRecord],
) -> std::collections::BTreeMap<fire_types::ServiceId, fire_types::service::ServiceSpec> {
    let retried = execute::retried(journal);
    let registered = execute::instances(job.actions, journal);
    let mut kept = std::collections::BTreeMap::new();
    for line in journal.iter().filter(|line| {
        line.kind == JournalKind::Note
            && line.outputs.get("code").and_then(Value::as_str) == Some(execute::TUNING_END)
    }) {
        let said = |name: &str| line.outputs.get(name);
        let service = said("service_id")
            .and_then(Value::as_str)
            .and_then(|id| id.parse::<fire_types::ServiceId>().ok());
        let recipe = said("recipe").and_then(Value::as_str).map(KbRef::from);
        let params: Option<std::collections::BTreeMap<String, fire_types::action::ParamValue>> =
            said("params").and_then(|params| serde_json::from_value(params.clone()).ok());
        let (Some(service), Some(recipe), Some(params)) = (service, recipe, params) else {
            continue;
        };
        let Some(slot) = registered
            .iter()
            .find(|instance| instance.service_id == service)
            .map(|instance| instance.spec.slot.clone())
        else {
            continue;
        };
        if let Ok(spec) =
            execute::configured(job.site, job.review, &retried, &slot, &recipe, &params)
        {
            kept.insert(service, spec);
        }
    }
    kept
}

/// One line of the journal, for a person: a state as a heading, an action as one line that is
/// begun when the action starts and ended when it ends.
fn show(line: &JournalRecord, total: usize, open: &Cell<bool>) {
    let mut out = std::io::stdout().lock();
    let said = |name: &str| line.outputs.get(name);
    if open.get() && line.kind != JournalKind::Result {
        open.set(false);
        let _ = writeln!(out);
    }
    match line.kind {
        JournalKind::Transition => {
            if let Some(moved) = &line.transition {
                let _ = writeln!(out, "{}", plan::word(&moved.to));
            }
        }
        JournalKind::Note
            if matches!(
                said("code").and_then(Value::as_str),
                Some(
                    execute::ALTERNATIVE
                        | "reopened"
                        | "benchmark"
                        | "bench_record"
                        | "bench_not_run"
                        | execute::CALIBRATION
                        | execute::TUNING
                        | execute::TUNING_TRIAL
                        | execute::TUNING_END
                        | execute::TUNING_NOT_RUN
                        | REESTIMATE
                        | PLACEMENT
                )
            ) =>
        {
            if let Some(message) = &line.message {
                let _ = writeln!(out, "         {message}");
            }
        }
        JournalKind::Note if said("code").and_then(Value::as_str) == Some(NO_RECIPE) => {
            let _ = writeln!(
                out,
                "         nothing to do: no action of the plan runs in this state"
            );
        }
        JournalKind::Step => {
            if let Some(step) = &line.step {
                let what = step.id.as_deref().map_or_else(
                    || step.recipe.to_string(),
                    |id| format!("{} · {id}", step.recipe),
                );
                let place = said("action")
                    .and_then(Value::as_u64)
                    .map_or_else(|| "       ".to_owned(), |n| format!("  {n:>2}/{total}"));
                let _ = write!(out, "{place}  {:<10}  {what}  ", plan::word(&step.kind));
                open.set(true);
            }
        }
        JournalKind::Result => {
            let result = line
                .result
                .map_or_else(String::new, |result| plan::word(&result));
            let code = said("code")
                .and_then(Value::as_str)
                .map_or_else(String::new, |code| format!(" {code}"));
            let took = line.duration_ms.map_or_else(String::new, |ms| {
                format!("  ({}.{} s)", ms / 1000, (ms % 1000) / 100)
            });
            if !open.replace(false) {
                let _ = write!(out, "         ");
            }
            let _ = writeln!(out, "{result}{code}{took}");
        }
        JournalKind::Undo => {
            if let Some(record) = line.undo_ref {
                let _ = writeln!(out, "         taken back: undo record {record}");
            }
        }
        _ => {}
    }
    let _ = out.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Spec F10 A-F10-59 (D-F10-141), spec F09 D-F09-164.
    #[test]
    fn a_refusal_below_a_floor_keeps_the_floor_out_of_the_room_and_says_what_to_free() {
        const GB: u64 = 1_000_000_000;
        let (claimed, available) = (20 * GB, 24 * GB);
        let mut failure: StartFailure = serde_json::from_value(serde_json::json!({
            "code": "MEMORY_NOT_AVAILABLE",
            "claimed_bytes": claimed, "available_bytes": available,
            "kept_bytes": 8 * GB, "short_bytes": 4 * GB, "held_bytes": 0,
        }))
        .unwrap();
        assert_eq!(
            room_left("ram", available, &failure).available_bytes,
            16 * GB
        );
        let said = refused_for_memory("ram", claimed, available, &failure);
        for part in [
            "the start was refused for memory",
            "8.0 GB has to stay available beside it",
            "until 4.0 GB more is available",
        ] {
            assert!(said.contains(part), "{part}: {said}");
        }

        // A claim without a floor: all of what is free is room, and the sentence is as it was.
        failure.kept_bytes = None;
        failure.short_bytes = None;
        failure.held_bytes = None;
        assert_eq!(
            room_left("ram", available, &failure).available_bytes,
            available
        );
        let said = refused_for_memory("ram", claimed, available, &failure);
        assert!(said.contains("on ram and"), "{said}");
        assert!(said.contains("is free there now"), "{said}");
    }

    #[test]
    fn a_consent_is_one_the_plan_needs_or_it_is_refused_as_usage() {
        let needed = [ConsentFlag::LargeDownload];
        let given = |flags: &[&str]| {
            consents(
                &flags
                    .iter()
                    .map(|flag| (*flag).to_owned())
                    .collect::<Vec<_>>(),
                &needed,
            )
        };
        assert_eq!(given(&[]).unwrap(), []);
        assert_eq!(
            given(&["large_download", "large_download"]).unwrap(),
            [ConsentFlag::LargeDownload]
        );
        // No consent at all, and one this plan does not need: both name what it does need.
        for refused in ["everything", "licence"] {
            let error = given(&[refused]).unwrap_err();
            assert_eq!(error.code, ExitCode::Usage);
            assert!(
                error.message.contains("large_download"),
                "{}",
                error.message
            );
        }
        assert!(
            consents(&["licence".to_owned()], &[])
                .unwrap_err()
                .message
                .contains("needs none")
        );
    }

    #[test]
    fn a_final_state_is_an_outcome_and_every_other_is_in_progress() {
        assert_eq!(status_of(RunState::Done), RunStatus::Succeeded);
        assert_eq!(status_of(RunState::Failed), RunStatus::Failed);
        assert_eq!(status_of(RunState::Cancelled), RunStatus::Cancelled);
        for state in AFTER_REVIEW {
            if state != RunState::Done {
                assert_eq!(status_of(state), RunStatus::InProgress);
            }
        }
    }
}
