// SPDX-License-Identifier: Apache-2.0
//! `fire plan` (spec F09, D-F09-32; spec F15 M2).
//!
//! Works out what Fire would set up on this machine and prints it. It runs one unattended run of
//! the state machine to `REVIEW` and stops there, because in this milestone a run can go no
//! further: nothing is downloaded, installed or started, and the only thing that appears on disk
//! is the run's own folder with its three files.
//!
//! The command holds no logic. It reads the release the knowledge-base client verified, probes
//! the machine, opens the chosen brain without starting anything, and prints what the run came
//! to. Every number in the output is the estimator's or the catalog's, and where one is missing
//! the output says which and why instead of printing a zero.

use std::fmt::Write as _;
use std::path::Path;

use fire_agent::events::Publish;
use fire_agent::{
    Attendance, Card, Constraints, KeptOut, Knowledge, Limits, NoUser, Outcome, Ranked, Request,
    Review, ReviewOutcome, Run, RunFiles, Site, SlotReview, World,
};
use fire_brain::brain::BrainKind;
use fire_brain::selection::BrainSelection;
use fire_brain::{Brain, BrainCall, BrainError, BrainFuture, BrainInfo, OpenContext};
use fire_kb::{Kb, KbError, TrustedKeys};
use fire_probe::ProbeOptions;
use fire_state::{Os, ProcessEnv, RelPath, StateDir, StateLock, layout};
use fire_types::action::ActionPreview;
use fire_types::kb::Slot;
use fire_types::{
    Channel, Config, Intent, KbRef, MachineId, MachineProfile, MemoryPlan, ProbeDepth, RunId,
    RunKind, SpeedEstimate,
};
use serde::Serialize;

use crate::build_info;
use crate::cli::{BrainKindArg, GlobalArgs, IntentArg};
use crate::exit::{CliError, ExitCode};
use crate::output::Report;

/// How many candidates of each list the text shows before it says how many more there are.
/// `--json` always lists them all.
const SHOWN: usize = 5;

/// A brain that could not be opened. It answers every call with the reason, so the run records
/// that it was unreachable and goes on with the knowledge base's defaults: a brain that cannot
/// be used never stops a plan from being made.
struct Unopened {
    kind: BrainKind,
    reason: String,
}

impl Brain for Unopened {
    fn info(&self) -> BrainInfo {
        let mut info = BrainInfo::none();
        info.kind = self.kind;
        info
    }

    fn decide(&self, _call: BrainCall) -> BrainFuture<'_> {
        Box::pin(std::future::ready(Err(BrainError::unavailable(
            self.reason.clone(),
        ))))
    }
}

/// `fire plan --intent <intent>`: the plan for this machine, and nothing else.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run(
    global: &GlobalArgs,
    intent: IntentArg,
    models: &[String],
    brain: Option<BrainKindArg>,
    profile_path: Option<&Path>,
    fast: bool,
    max_class: Option<fire_types::SafetyClass>,
    (workload, device, slots): (Option<&str>, Option<&str>, &[Slot]),
    (untested, licence_use): (bool, &[String]),
) -> Result<Report, CliError> {
    let resolved = crate::machine::resolve(
        global.state_dir.as_deref(),
        global.scope.map(Into::into),
        Os::current(),
        &ProcessEnv,
    )?;
    // Both checks come before anything is written: a machine with no state root exits 3, and one
    // with no synced release exits 20, and neither leaves a file behind.
    let install = layout::check_writable(&resolved.root)?;
    // A model named by its hub repository is looked up, and a candidate of the tier taken,
    // before the release is opened for the plan, so that the plan's release carries it (spec
    // F15, D-F15-61).
    // The other slots' models are looked up then too, each held to its slot (D-F09-146).
    let (named, others) = crate::commands::untested::named_models(&resolved.root, models, slots)?;
    let model = named.as_deref();
    let kb = Kb::open(&resolved.root)?;
    let release = kb
        .release()
        .map_err(|error| not_synced(error, build_info::channel()))?;
    // The classes `--licence-use` switches on are held to the release before anything is
    // written (spec F05, D-F05-43).
    let licence_use = licence_use_of(release, licence_use, true)?;

    let profile = match profile_path {
        Some(path) => read_profile(path)?,
        // The full probe by default: a speed estimate for a processor rests on its measured
        // memory bandwidth, which only the quick measurements give. They write one temporary file
        // into the state root's own scratch folder and remove it again.
        None => fire_probe::probe(
            &ProbeOptions::new(build_info::VERSION)
                .with_depth(if fast {
                    ProbeDepth::Fast
                } else {
                    ProbeDepth::Full
                })
                .with_folders(Some(resolved.root.clone()), None)
                // The release's scan in place of the probe's bridge list: its model stores, its
                // engine installs and the libraries its variants may ask for (spec F02,
                // D-F02-73, D-F02-83).
                .with_scan(fire_probe::scan::beside_the_bridge(release.scan_spec()))
                .with_machine_id(Some(install.machine_id))
                // A measurement says what else the machine was doing while it ran.
                .with_load(std::sync::Arc::new(fire_engines::MachineLoad)),
        )?,
    };

    let dir = StateDir::new(&resolved.root);
    let brain = open_brain(&dir, brain)?;
    let development = kb
        .current()
        .is_some_and(|current| current.trust == fire_types::kb::TrustLevel::Development);
    // A pin a found file is remembered as is offered in place of its download; the plan reads
    // no file to say so (spec F05, D-F05-46).
    let found = crate::found::candidates(&profile.model_stores);
    let lookup = crate::found::lookup(
        &dir,
        &found,
        resolved.scope == fire_types::InstallScope::System,
    );
    // A device the machine does not have, or that the knowledge base does not count, is
    // refused before a run exists for it (spec F09, D-F09-110).
    let site = Site::new(release, &profile)
        .finding(&lookup)
        .calibrated(calibration(&dir))
        .granting(
            granted(max_class),
            crate::system::helper_for_planning(development),
        )
        .on_device(device)
        .map_err(|refused| device_refused(&refused))?;
    let lock = crate::writer::acquire(&resolved.root, "plan", build_info::VERSION)?;
    let made = make(
        &dir,
        &lock,
        install.machine_id,
        &site,
        brain.as_ref(),
        Intent::from(intent),
        ((model, &others), workload, slots, (untested, &licence_use)),
        (None, None),
    )?;
    let text = pinned(plan_text(&made.review, &made.run_folder), site.device());
    // An incomplete plan is printed in full, and is not a success: a script must not take a
    // plan with nothing chosen for a plan.
    Ok(Report::new(&made.document, text).with_code(exit_for(
        made.review.outcome,
        made.review.refused_pick.is_some(),
    )))
}

/// The licence classes `--licence-use` switches on for one run (spec F05, D-F05-43): each word a
/// class of the release whose step is `off-by-default`, by the release's own word, once. A word
/// that is no such class is a usage error that names the ones that are; none named is none.
///
/// `echo` says whether the refusal may quote the word: the command line quotes what the person
/// typed, the local API never quotes a value of the body (spec F12, `BODY_INVALID`).
pub(crate) fn licence_use_of(
    release: &fire_kb::Release,
    words: &[String],
    echo: bool,
) -> Result<Vec<fire_types::kb::Restriction>, CliError> {
    use fire_types::kb::{LicenceUi, LicencesPolicy, Restriction};
    if words.is_empty() {
        return Ok(Vec::new());
    }
    let off: Vec<Restriction> = release
        .policy()
        .licences
        .as_ref()
        .and_then(|policy| LicencesPolicy::from_open(policy).ok())
        .map(|policy| {
            policy
                .classes
                .iter()
                .filter(|class| class.ui == LicenceUi::OffByDefault)
                .filter_map(|class| {
                    serde_json::from_value::<Restriction>(serde_json::Value::String(
                        class.id.as_str().to_owned(),
                    ))
                    .ok()
                })
                .filter(|restriction| *restriction != Restriction::Unknown)
                .collect()
        })
        .unwrap_or_default();
    let mut on: Vec<Restriction> = Vec::new();
    for word in words {
        let word = word.trim();
        let Some(restriction) = off.iter().find(|class| class.as_str() == word) else {
            let names: Vec<&str> = off.iter().map(|class| class.as_str()).collect();
            let which = if echo {
                format!("`{word}` is")
            } else {
                "a word of it is".to_owned()
            };
            return Err(CliError::usage(format!(
                "--licence-use: {which} not a licence class of release {} that is off by \
                 default; {}",
                release.release(),
                if names.is_empty() {
                    "it has none".to_owned()
                } else {
                    format!("those are {}", names.join(", "))
                }
            )));
        };
        if !on.contains(restriction) {
            on.push(*restriction);
        }
    }
    Ok(on)
}

/// The slots `--slots` named, as the run plans them (spec F09, D-F09-94; F15's `AR-F15-M6-3`):
/// the knowledge base's words, in the order given, each once; none named is `[text]`, which is
/// what every run planned before. A word the vocabulary does not hold, or one named twice, is
/// a usage error that names it.
pub(crate) fn slots_asked(words: &[String]) -> Result<Vec<Slot>, CliError> {
    if words.is_empty() {
        return Ok(vec![Slot::Text]);
    }
    let mut slots: Vec<Slot> = Vec::new();
    for word in words {
        let word = word.trim();
        let slot: Slot = serde_json::from_value(serde_json::Value::String(word.to_owned()))
            .map_err(|_| {
                CliError::usage(format!(
                    "--slots: `{word}` is not a slot; the slots are text, embeddings, rerank, \
                     stt, tts, image, video and realtime"
                ))
            })?;
        if slots.contains(&slot) {
            return Err(CliError::usage(format!(
                "--slots: `{word}` is named twice; name each slot once"
            )));
        }
        slots.push(slot);
    }
    Ok(slots)
}

/// A device `--device` named that cannot be planned on, as the usage error it is (spec F09,
/// D-F09-110): the machine does not have it, or the knowledge base counts it as no device a
/// model runs on. The sentence names the devices the machine has.
pub(crate) fn device_refused(refused: &fire_kb::DeviceRefused) -> CliError {
    CliError::usage(format!("--device: {refused}"))
}

/// The plan's text, with the device it was pinned to said first when `--device` pinned it
/// (spec F09, D-F09-110).
pub(crate) fn pinned(text: String, device: Option<&str>) -> String {
    match device {
        Some(device) => format!(
            "device:         {device}, as --device asked (not the knowledge base's best one)\n{text}"
        ),
        None => text,
    }
}

/// The class a plan is made at: the one given, or S2 (spec F15, D-F15-28).
pub(crate) fn granted(max_class: Option<fire_types::SafetyClass>) -> fire_types::SafetyClass {
    max_class.unwrap_or(fire_types::SafetyClass::S2)
}

/// A plan that was made: the run that made it, and its review as the run wrote it.
#[derive(Debug)]
pub(crate) struct Made {
    /// The run.
    pub(crate) run_id: RunId,
    /// Its folder, relative to the state root.
    pub(crate) run_folder: String,
    /// The review, exactly as `review.json` holds it.
    pub(crate) document: serde_json::Value,
    /// The same review, read.
    pub(crate) review: Review,
}

/// The policy in force for a run started now, and the attachment it came from (spec F19,
/// D-F19-4): the person's settings, with the attachment's parts where it states them.
pub(crate) fn run_policy(
    dir: &StateDir,
) -> (fire_types::EffectivePolicy, Option<fire_types::Attachment>) {
    let config = crate::commands::attach::config(dir).unwrap_or_default();
    let attachment = crate::commands::attach::current(dir).ok().flatten();
    (
        fire_types::effective_policy(&config, attachment.as_ref()),
        attachment,
    )
}

/// Makes a plan: one unattended run of the state machine to `REVIEW`, under the held lock.
/// `listener` is told of every event of that run, when somebody is listening; `keyed` is the key
/// and the request digest a run named by its key keeps (spec F19, D-F19-15).
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
pub(crate) fn make<'a>(
    dir: &'a StateDir,
    lock: &'a StateLock,
    machine_id: MachineId,
    site: &Site<'_>,
    brain: &dyn Brain,
    intent: Intent,
    ((model, others), workload, slots, (untested, licence_use)): (
        (Option<&str>, &[(Slot, String)]),
        Option<&str>,
        &[Slot],
        (bool, &[fire_types::kb::Restriction]),
    ),
    (listener, keyed): (
        Option<Box<dyn Publish + 'a>>,
        Option<(&str, &fire_types::kb::Sha256Hex)>,
    ),
) -> Result<Made, CliError> {
    let planned = begin(
        dir,
        lock,
        machine_id,
        site,
        brain,
        Asked {
            intent,
            model,
            others,
            workload,
            slots,
            untested,
            licence_use,
            attendance: Attendance::Unattended,
            keyed,
        },
        listener,
    )?;
    match planned.stop {
        Stop::Review(made) => Ok(*made),
        Stop::Question { .. } | Stop::Paused { .. } | Stop::Ended(_) => Err(failed(
            "the run stopped before it had a plan to show, which an unattended run should never \
             do"
            .to_owned(),
        )),
    }
}

/// What a plan is asked for, besides the machine and the brain.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Asked<'s> {
    /// The intent.
    pub(crate) intent: Intent,
    /// The model the person named for the text slot, picked at the review (D-F09-18).
    pub(crate) model: Option<&'s str>,
    /// The models the person named for the other slots, each picked at the review as the text
    /// slot's is (D-F09-146). Empty: none.
    pub(crate) others: &'s [(Slot, String)],
    /// The workload the person named (D-F09-81).
    pub(crate) workload: Option<&'s str>,
    /// The slots to plan, in order, each once (D-F09-94). `[text]` unless the person named
    /// others.
    pub(crate) slots: &'s [Slot],
    /// Whether the person asked to see the models nobody has run that they took (spec F09,
    /// D-F09-142).
    pub(crate) untested: bool,
    /// The licence classes that are off by default the person switched on for this run (spec
    /// F05, D-F05-43), held to the release by [`licence_use_of`]. Empty: none.
    pub(crate) licence_use: &'s [fire_types::kb::Restriction],
    /// Whether a person is there to answer a question and to wait for a brain: `fire plan` and
    /// `fire setup` are not; a run the page starts is (spec F09, D-F09-113).
    pub(crate) attendance: Attendance,
    /// The key and the request's digest of a run the local API was asked for, written into its
    /// record with what it is asked for (spec F12, D-F12-61). `None` for a command's run.
    pub(crate) keyed: Option<(&'s str, &'s fire_types::kb::Sha256Hex)>,
}

/// A model the catalog does not hold, and another slot's model that is not of its slot, are
/// refused before a run exists for them (spec F09, D-F09-142, D-F09-146).
fn refuse_unknown_models(site: &Site<'_>, asked: &Asked<'_>) -> Result<(), CliError> {
    // A model the catalog does not hold is refused before a run exists for it: one a person
    // took of the tier is held by the site's catalogue of those (spec F09, D-F09-142).
    if let Some(model) = asked.model
        && site.catalog().entry(model).is_none()
        && site.untested().entry(model).is_none()
        && !site
            .catalog()
            .entries
            .iter()
            .any(|entry| entry.artifact(model).is_some())
    {
        return Err(CliError::usage(format!(
            "`{model}` is not a model of release {} of the knowledge base; `fire plan --json` \
             lists the candidates for this machine",
            Knowledge::release(site)
        )));
    }
    // And each other slot's, which is a model of that slot (D-F09-146).
    for (slot, model) in asked.others {
        let entry = site.catalog().entry(model).or_else(|| {
            site.catalog()
                .entries
                .iter()
                .find(|entry| entry.artifact(model).is_some())
        });
        if entry.is_none_or(|entry| entry.model.slot != *slot) {
            return Err(CliError::usage(format!(
                "`{model}` is not a model of release {} of the knowledge base for the {} slot",
                Knowledge::release(site),
                slot.as_str()
            )));
        }
    }
    Ok(())
}

/// Where a run stopped (spec F09, D-F09-113): at its review, or at what it waits for.
// The server's `Host` calls this (spec F12, D-F12-57; F09, D-F09-113).
#[allow(dead_code)]
#[derive(Debug)]
pub(crate) enum Stop {
    /// The plan and its review are written.
    Review(Box<Made>),
    /// An attended run waits for the answer to this card (`POST …/answers`, then carried on).
    Question {
        /// The slot it was asked for.
        slot: String,
        /// The card, as the run's journal holds it.
        card: Card,
    },
    /// An attended run waits for its brain, in `PAUSED_BRAIN` (`POST …/resume`).
    Paused {
        /// The brain error's code, as the run's journal holds it.
        cause: String,
    },
    /// The run had already ended: it was cancelled, or it failed.
    Ended(fire_types::RunState),
}

/// A run that was planned, or carried on, as far as it goes.
// The server's `Host` calls this (spec F12, D-F12-57; F09, D-F09-113).
#[allow(dead_code)]
#[derive(Debug)]
pub(crate) struct Planned {
    /// The run.
    pub(crate) run_id: RunId,
    /// Where it stopped.
    pub(crate) stop: Stop,
}

/// Plans a new run as far as it goes without a person (spec F09, D-F09-32, D-F09-113): to its
/// review, or — for an attended run, the page's — to a question card or a brain it waits for.
/// What the run is asked for is written into `run.json` before its first stage, with the class
/// it is planned at when that is above S2, so that a run carried on later is planned on the same
/// terms. `listener` is told of every event of the run, when somebody is listening.
pub(crate) fn begin<'a>(
    dir: &'a StateDir,
    lock: &'a StateLock,
    machine_id: MachineId,
    site: &Site<'_>,
    brain: &dyn Brain,
    asked: Asked<'_>,
    listener: Option<Box<dyn Publish + 'a>>,
) -> Result<Planned, CliError> {
    // A workload the release does not define is refused before a run exists for it (D-F15-31).
    if let Some(workload) = asked.workload {
        let defined = site.workloads();
        if !defined.iter().any(|found| found == workload) {
            return Err(CliError::usage(if defined.is_empty() {
                format!(
                    "release {} of the knowledge base defines no workloads, so `--workload \
                     {workload}` cannot be planned for; leave it out",
                    Knowledge::release(site)
                )
            } else {
                format!(
                    "`{workload}` is not a workload of release {} of the knowledge base; it \
                     defines {}",
                    Knowledge::release(site),
                    defined.join(", ")
                )
            }));
        }
    }
    refuse_unknown_models(site, &asked)?;
    let granted = site.granted();
    // The policy the run is started under, kept for its whole life (spec F19, D-F19-4); the
    // licences a controller's policy lists feed the ranking as a person's would (D-F19-13).
    let (policy, attachment) = run_policy(dir);
    // And the classes the person switched on for this run (spec F05, D-F05-43): they add to the
    // policy's and never take away, and are kept in the run's constraints, so in its record.
    let mut enabled = if policy.licences.managed() {
        policy.licences.value.restrictions.clone()
    } else {
        Vec::new()
    };
    for restriction in asked.licence_use {
        if !enabled.contains(restriction) {
            enabled.push(*restriction);
        }
    }
    let licence = fire_types::LicenceConstraints { enabled };
    let request = Request {
        machine: site.machine(),
        intent: asked.intent,
        // The slots the person named, `text` when they named none (D-F09-94).
        slots: if asked.slots.is_empty() {
            vec![Slot::Text]
        } else {
            asked.slots.to_vec()
        },
        constraints: Constraints {
            workload: asked.workload.map(str::to_owned),
            // The device the site was pinned to, kept with the run so that a run carried on,
            // and an undo that derives its list again, plan on it too (D-F09-110).
            device: site.device().map(str::to_owned),
            model: asked.model.map(str::to_owned),
            models: asked
                .others
                .iter()
                .map(|(slot, model)| (slot.as_str().to_owned(), model.clone()))
                .collect(),
            max_class: (granted > fire_types::SafetyClass::S2).then_some(granted),
            licence,
            untested: asked.untested,
            ..Constraints::default()
        },
        attendance: asked.attendance,
        limits: Limits::new(),
        thinking_budget: 0,
    };

    let mut files = RunFiles::begin(dir, lock, machine_id, RunKind::Setup).map_err(agent_error)?;
    // What the run is asked for is in its record from the start (D-F09-113).
    files
        .update(|run| {
            run.intent = Some(request.intent);
            run.slots = request
                .slots
                .iter()
                .map(|slot| slot.as_str().to_owned())
                .collect();
            run.constraints = request.constraints.to_object();
            if let Some((key, digest)) = asked.keyed {
                run.idempotency_key = Some(key.to_owned());
                run.request_sha256 = Some(digest.clone());
            }
            run.policy = fire_types::RunPolicy {
                risky_steps: policy.risky_steps.value,
                reboot: policy.reboot.value,
                attachment_id: attachment.as_ref().map(|a| a.attachment_id),
                revision: attachment.as_ref().map(|a| a.revision),
                licences: policy
                    .licences
                    .managed()
                    .then(|| policy.licences.value.clone()),
            };
        })
        .map_err(agent_error)?;
    if let Some(listener) = listener {
        files = files.publishing(listener);
    }
    let run_id = files.run_id();
    let mut run = Run::begin(files);
    let stop = advanced(&mut run, site, brain, &request)?;
    Ok(Planned { run_id, stop })
}

/// Carries on a run that stopped before its review: one whose question was answered, or whose
/// brain it waited for may be asked again (spec F09, D-F09-113; F12's `AR-F09-24`). The run is
/// planned as it was asked — its record's intent, slots and constraints — on `site`, which the
/// caller builds from those constraints with [`site_of`], for a person who is there.
// The server's `Host` calls this (spec F12, D-F12-57; F09, D-F09-113).
#[allow(dead_code)]
pub(crate) fn carry_on<'a>(
    dir: &'a StateDir,
    lock: &'a StateLock,
    site: &Site<'_>,
    brain: &dyn Brain,
    run_id: RunId,
    listener: Option<Box<dyn Publish + 'a>>,
) -> Result<Planned, CliError> {
    let (mut files, records) = RunFiles::open(dir, lock, run_id).map_err(agent_error)?;
    let request = asked_of(files.run(), site)?;
    if let Some(listener) = listener {
        files = files.publishing(listener);
    }
    let mut run = Run::reopen(files, &records).map_err(agent_error)?;
    let stop = advanced(&mut run, site, brain, &request)?;
    Ok(Planned { run_id, stop })
}

/// What a run that exists was asked for, from its record: its intent, slots and constraints,
/// for a person who is there (D-F09-113).
fn asked_of(record: &fire_types::RunRecord, site: &Site<'_>) -> Result<Request, CliError> {
    let run_id = record.run_id;
    let Some(intent) = record.intent else {
        return Err(failed(format!(
            "runs/{run_id} does not say what it was asked for, so it cannot be carried on; plan \
             again"
        )));
    };
    let slots = record
        .slots
        .iter()
        .map(|slot| serde_json::from_value::<Slot>(serde_json::Value::from(slot.as_str())))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|_| {
            failed(format!(
                "runs/{run_id} names a slot this build does not plan"
            ))
        })?;
    Ok(Request {
        machine: site.machine(),
        intent,
        slots,
        constraints: Constraints::from_object(&record.constraints),
        attendance: Attendance::Attended,
        limits: Limits::new(),
        thinking_budget: 0,
    })
}

/// Picks a model for one slot of a run in its review (spec F09, D-F09-18; F12, D-F12-81): the
/// `fire plan --model` of a run that exists, planned on what its record says it was asked for.
/// A pick that passes replaces the plan; one that fails leaves it, and the review says why.
pub(crate) fn pick(
    dir: &StateDir,
    lock: &StateLock,
    site: &Site<'_>,
    brain: &dyn Brain,
    run_id: RunId,
    (slot, model): (Slot, &str),
) -> Result<(), CliError> {
    let (files, records) = RunFiles::open(dir, lock, run_id).map_err(agent_error)?;
    let request = asked_of(files.run(), site)?;
    let mut run = Run::reopen(files, &records).map_err(agent_error)?;
    let mut user = NoUser;
    let mut world = World {
        brain,
        knowledge: site,
        planner: site,
        user: &mut user,
    };
    run.pick(&mut world, &request, slot, &KbRef::from(model))
        .map_err(agent_error)?;
    Ok(())
}

/// The constraints a run keeps, read without the lock: what [`site_of`] plans it on.
// The server's `Host` calls this (spec F12, D-F12-57; F09, D-F09-113).
#[allow(dead_code)]
pub(crate) fn constraints_of(dir: &StateDir, run_id: RunId) -> Result<Constraints, CliError> {
    let run = fire_state::RunStore::new(dir).open(run_id)?.load()?;
    Ok(Constraints::from_object(&run.constraints))
}

/// The site a run is planned on, from the constraints it keeps (D-F09-113): the class it is
/// planned at and the device it is pinned to, as when it was begun.
// The server's `Host` calls this (spec F12, D-F12-57; F09, D-F09-113).
#[allow(dead_code)]
pub(crate) fn site_of<'r>(
    release: &'r fire_kb::Release,
    profile: &'r MachineProfile,
    dir: &StateDir,
    constraints: &Constraints,
    development: bool,
) -> Result<Site<'r>, CliError> {
    Site::new(release, profile)
        .calibrated(calibration(dir))
        .granting(
            granted(constraints.max_class),
            crate::system::helper_for_planning(development),
        )
        .on_device(constraints.device.as_deref())
        .map_err(|refused| device_refused(&refused))
}

/// Why an answer was not taken (spec F09, D-F09-113).
// The server's `Host` calls this (spec F12, D-F12-57; F09, D-F09-113).
#[allow(dead_code)]
#[derive(Debug)]
pub(crate) enum Unanswered {
    /// The run waits on no card, on another card, or the card does not offer that option: the
    /// sender's copy of the run is not the run as it stands (F12: `409 conflict` /
    /// `RUN_NOT_IN_STATE`). The sentence says which.
    NotInState(String),
    /// The run could not be read or written.
    Failed(CliError),
}

/// Answers the question card a run waits on, with the checks of D-F09-20, and writes the
/// answer (spec F09, D-F09-113; F12's `AR-F09-24`). Quick: nothing is asked of a brain here.
/// The run is then carried on with [`carry_on`], which takes as long as the brain does.
// The server's `Host` calls this (spec F12, D-F12-57; F09, D-F09-113).
#[allow(dead_code)]
pub(crate) fn answer(
    dir: &StateDir,
    lock: &StateLock,
    run_id: RunId,
    question: &str,
    option: &str,
) -> Result<(), Unanswered> {
    let failed = |error: fire_agent::AgentError| Unanswered::Failed(agent_error(error));
    let (files, records) = RunFiles::open(dir, lock, run_id).map_err(failed)?;
    // A run that is past its planning waits on no question, and its journal holds lines the
    // planner does not read.
    if files.run().state != fire_types::RunState::Plan {
        return Err(Unanswered::NotInState(
            fire_agent::AgentError::NothingAsked.to_string(),
        ));
    }
    // Read before the run is opened again, so that a run that waits on nothing has nothing
    // written into it.
    let progress = fire_agent::Progress::fold(&records).map_err(failed)?;
    if progress.pending.is_none() || progress.stage != fire_agent::Stage::Plan {
        return Err(Unanswered::NotInState(
            fire_agent::AgentError::NothingAsked.to_string(),
        ));
    }
    if let Some((_, card)) = &progress.pending {
        if card.name() != question {
            return Err(Unanswered::NotInState(
                fire_agent::AgentError::OtherQuestion {
                    asked: card.name().to_owned(),
                }
                .to_string(),
            ));
        }
        if !card.offers(option) {
            return Err(Unanswered::NotInState(
                fire_agent::AgentError::NotAnOption.to_string(),
            ));
        }
    }
    let mut run = Run::reopen(files, &records).map_err(failed)?;
    run.answer(question, option).map_err(failed)
}

/// What a run waits on before its review, read without the lock (spec F09, D-F09-113): the
/// question card an attended run stopped at, or the brain it is paused for. `None`: it waits
/// on neither.
// The server's `Host` calls this (spec F12, D-F12-57; F09, D-F09-113).
#[allow(dead_code)]
pub(crate) fn waiting(dir: &StateDir, run_id: RunId) -> Result<Option<Stop>, CliError> {
    let handle = fire_state::RunStore::new(dir).open(run_id)?;
    // Only a run that is planning waits on either; its journal holds no line of execution.
    if !matches!(
        handle.load()?.state,
        fire_types::RunState::Plan | fire_types::RunState::PausedBrain
    ) {
        return Ok(None);
    }
    let (records, _) = handle.read_journal()?;
    let progress = fire_agent::Progress::fold(&records).map_err(agent_error)?;
    Ok(match progress.stage {
        fire_agent::Stage::Plan => progress
            .pending
            .map(|(slot, card)| Stop::Question { slot, card }),
        fire_agent::Stage::PausedBrain => Some(Stop::Paused {
            cause: records
                .iter()
                .rev()
                .filter(|record| record.kind == fire_types::JournalKind::Note)
                .find_map(
                    |record| match fire_agent::Event::from_outputs(&record.outputs) {
                        Ok(fire_agent::Event::BrainPaused { cause, .. }) => Some(cause),
                        _ => None,
                    },
                )
                .unwrap_or_default(),
        }),
        _ => None,
    })
}

/// Takes a run as far as it goes; a run that arrives at its review in this call then has the
/// model it was asked for picked (D-F09-18).
fn advanced(
    run: &mut Run<'_>,
    site: &Site<'_>,
    brain: &dyn Brain,
    request: &Request,
) -> Result<Stop, CliError> {
    let arriving = run.stage() != fire_agent::Stage::Review;
    let mut user = NoUser;
    let mut world = World {
        brain,
        knowledge: site,
        planner: site,
        user: &mut user,
    };
    let mut outcome = run.advance(&mut world, request).map_err(agent_error)?;
    if let (Outcome::Review(_), Some(model), true) =
        (&outcome, request.constraints.model.as_deref(), arriving)
    {
        outcome = run
            .pick(&mut world, request, Slot::Text, &KbRef::from(model))
            .map_err(agent_error)?;
    }
    // And each other slot's model the person named, in the order of the slots (D-F09-146).
    if arriving {
        for slot in &request.slots {
            let Some(model) = request.constraints.models.get(slot.as_str()) else {
                continue;
            };
            if !matches!(outcome, Outcome::Review(_)) {
                break;
            }
            outcome = run
                .pick(&mut world, request, *slot, &KbRef::from(model.as_str()))
                .map_err(agent_error)?;
        }
    }
    let run_folder = format!("runs/{}", run.run_id());
    Ok(match outcome {
        Outcome::Review(review) => {
            drop(review);
            // What is printed is the review as the run wrote it into its folder: the JSON
            // form is that document on one line, as every command prints JSON, and the text is
            // made from it. A view that reads the run's folder therefore shows the document
            // this command showed, and not a second rendering of the plan. It is the document
            // the run handed over, not the file read back: a number parsed out of text can
            // change in its last digit.
            let unreadable = |reason: String| {
                failed(format!(
                    "the review of {run_folder} cannot be shown: {reason}"
                ))
            };
            let document = run
                .review_document()
                .cloned()
                .ok_or_else(|| unreadable("the run wrote none".to_owned()))?;
            let review: Review = serde_json::from_value(document.clone())
                .map_err(|error| unreadable(error.to_string()))?;
            Stop::Review(Box::new(Made {
                run_id: run.run_id(),
                run_folder,
                document,
                review,
            }))
        }
        Outcome::Waiting(card) => Stop::Question {
            slot: run
                .waiting_on()
                .map(|(slot, _)| slot.to_owned())
                .unwrap_or_default(),
            card,
        },
        Outcome::Paused { cause, .. } => Stop::Paused { cause },
        Outcome::Ended(stage) => Stop::Ended(stage.run_state()),
    })
}

/// A failure of the command that is no refusal of a check: exit 1.
fn failed(message: String) -> CliError {
    CliError {
        code: ExitCode::Failed,
        message,
        holder_pid: None,
        reason: None,
    }
}

/// What the command exits with for a review.
///
/// Neither outcome below is a success, by one reasoning (D-F09-33, D-F09-39): whoever asked
/// without looking — a script — must not take what was printed for what was asked for. A pick
/// that was refused is said first, because it is the most particular thing that was asked: the
/// plan beside it is the one from before the pick, whether it is complete or not.
pub(crate) const fn exit_for(outcome: ReviewOutcome, pick_refused: bool) -> ExitCode {
    match (pick_refused, outcome) {
        (true, _) => ExitCode::PickRefused,
        (false, ReviewOutcome::PlanIncomplete) => ExitCode::PlanIncomplete,
        (false, ReviewOutcome::Planned) => ExitCode::Ok,
    }
}

/// The brain the plan is made with: the one named on the command line, or the chosen one.
pub(crate) fn open_brain(
    dir: &StateDir,
    kind: Option<BrainKindArg>,
) -> Result<Box<dyn Brain>, CliError> {
    let selection = if let Some(kind) = kind {
        BrainSelection::of(BrainKind::from(kind))
    } else {
        let config: Config = dir
            .read_json(&RelPath::new(layout::files::CONFIG)?)?
            .unwrap_or_default();
        crate::live::selection(&config)
    };
    if crate::live::enabled() && selection.kind == BrainKind::Local {
        return Ok(
            crate::live::open(dir.root(), &selection, false).unwrap_or_else(|message| {
                crate::output::print_note(&format!("fire live {message}, using KB defaults"));
                Box::new(fire_brain::NoBrain::new())
            }),
        );
    }
    // Opening a brain starts nothing: a local brain with no server running is simply not there.
    Ok(match fire_brain::open(&selection, OpenContext::new()) {
        Ok(brain) => brain,
        Err(error) => Box::new(Unopened {
            kind: selection.kind,
            reason: error.to_string(),
        }),
    })
}

/// `machine/calibration.json`: what a setup measured on a machine (spec F06, D-F06-40). The
/// planner reads it only when it is this machine's (`Site::calibrated`). A document that is
/// not there, or that this build cannot read, is no calibration: the plan is the prior's.
pub(crate) fn calibration(dir: &StateDir) -> Option<fire_types::calibration::Calibration> {
    let place = RelPath::new(layout::files::CALIBRATION).ok()?;
    dir.read_json(&place).ok().flatten()
}

pub(crate) fn read_profile(path: &Path) -> Result<MachineProfile, CliError> {
    let text = std::fs::read_to_string(path)
        .map_err(|error| CliError::usage(format!("{} cannot be read: {error}", path.display())))?;
    serde_json::from_str(&text).map_err(|error| {
        CliError::usage(format!(
            "{} is not a machine profile `fire probe` wrote: {error}",
            path.display()
        ))
    })
}

/// No release is synced, on a build for `channel`.
///
/// The usual advice is "run `fire kb sync`". On a build that trusts no key for its channel that
/// advice leads nowhere: it can verify no release there. The answer then says both things, and
/// carries the knowledge base's own reason code for the second, so that a script can tell "sync
/// first" from "this build cannot sync". The exit code stays the one for nothing synced, because
/// that is what stands between this machine and a plan.
pub(crate) fn not_synced(error: KbError, channel: Channel) -> CliError {
    not_synced_with(error, channel, &TrustedKeys::compiled_in(channel))
}

/// [`not_synced`], over the keys the build holds for `channel`.
fn not_synced_with(error: KbError, channel: Channel, keys: &TrustedKeys) -> CliError {
    if !matches!(error, KbError::NotSynced) || !keys.is_empty() {
        return CliError::from(error);
    }
    let no_keys = KbError::NoTrustedKeys {
        channel: channel.as_str().to_owned(),
    };
    CliError {
        code: ExitCode::KbNotSynced,
        message: format!(
            "no knowledge base has been synced yet, and `fire kb sync` cannot fetch one with \
             this build: {no_keys}. A plan needs a synced release"
        ),
        holder_pid: None,
        reason: no_keys.reason_code(),
    }
}

pub(crate) fn agent_error(error: fire_agent::AgentError) -> CliError {
    match error {
        fire_agent::AgentError::State(state) => CliError::from(state),
        fire_agent::AgentError::UnknownCandidate { .. }
        | fire_agent::AgentError::UnknownSlot { .. }
        | fire_agent::AgentError::NoSlots => CliError::usage(error.to_string()),
        other => CliError {
            code: ExitCode::Failed,
            message: format!("{other} ({})", other.code()),
            holder_pid: None,
            reason: None,
        },
    }
}

/// A byte count in gibibytes, with the bytes beside it where it is small enough to matter.
pub(crate) fn gib(bytes: u64) -> String {
    // A size is far below the point where a 64-bit integer stops fitting a double exactly.
    #[allow(clippy::cast_precision_loss)]
    let gib = bytes as f64 / (1024.0 * 1024.0 * 1024.0);
    format!("{gib:.2} GiB")
}

pub(crate) fn word<T: Serialize>(value: &T) -> String {
    serde_json::to_value(value)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or_default()
}

/// The speed with its two ends, its evidence level and, in words, what it rests on.
///
/// A range whose two ends are one figure is shown as that figure and says that no range is
/// known, rather than dressing one number up as two.
///
/// What a figure rests on is said for the level it is at. A prior that was calibrated on this
/// machine is no longer "not yet measured on any machine like this one": the words say what
/// the prior was and that this machine's own measurement corrected it, and the plan's note
/// says by how much.
fn speed_line(speed: &SpeedEstimate) -> String {
    #[allow(clippy::float_cmp)]
    let one_figure = speed.tg_tps.low == speed.tg_tps.high;
    let mut line = if one_figure {
        format!(
            "about {:.1} tokens/s, with no range known, evidence: {}",
            speed.tg_tps.mid,
            word(&speed.level)
        )
    } else {
        format!(
            "{:.1} to {:.1} tokens/s (middle {:.1}), evidence: {}",
            speed.tg_tps.low,
            speed.tg_tps.high,
            speed.tg_tps.mid,
            word(&speed.level)
        )
    };
    let measured_here = speed.level != fire_types::EvidenceLevel::Prior;
    for basis in &speed.basis {
        let mut rests_on = match basis.basis {
            fire_types::kb::PriorBasis::Proposal if measured_here => {
                "an estimate from a first proposal".to_owned()
            }
            fire_types::kb::PriorBasis::Proposal => {
                "an estimate from a first proposal, not yet measured on any machine like this \
                 one"
                .to_owned()
            }
            // A prior derived from open community measurements says so, with its count of
            // rows, and never where they are (spec F06, D-F06-93; F13, D-F13-98).
            fire_types::kb::PriorBasis::Derived if community(basis, &basis.prior) => {
                format!(
                    "derived from open community measurements, {}",
                    rows(basis.prior_rows)
                )
            }
            fire_types::kb::PriorBasis::Derived => format!(
                "worked out from {} published measurement{} of machines like this one",
                basis.prior_rows,
                if basis.prior_rows == 1 { "" } else { "s" }
            ),
            // Shared and measured rows pooled by the knowledge base (spec F18, D-F18-20).
            fire_types::kb::PriorBasis::Measured => format!(
                "measured on {} machine{} like this one",
                basis.prior_rows,
                if basis.prior_rows == 1 { "" } else { "s" }
            ),
        };
        if measured_here {
            rests_on.push_str(", corrected by what was measured on this machine");
        }
        let mut cited = format!("`{}`", basis.prior);
        // A fraction says of what: the card's rated bandwidth from the card table, say.
        if let (Some(of), Some(gbps)) = (&basis.of, basis.bandwidth_gbps) {
            let _ = write!(cited, ", a share of {} GB/s, `{of}`", short(gbps));
        }
        let _ = write!(line, "; on {}: {rests_on} ({cited})", basis.device);
        // The other rows the figure rests on that say what they rest on.
        // Beside a `derived` row the words above already name them; beside any other basis
        // they are named here, as the other rows' are.
        for source in basis.rests_on.iter().filter(|source| {
            source.kind == fire_types::PriorSource::OPEN_COMMUNITY_DATA
                && (source.prior != basis.prior
                    || basis.basis != fire_types::kb::PriorBasis::Derived)
        }) {
            let _ = write!(
                line,
                "; `{}` derived from open community measurements, {}",
                source.prior,
                rows(source.rows)
            );
        }
        // The fixed cost per token (spec F06, D-F06-92).
        if let Some(overhead) = &basis.overhead {
            let _ = write!(
                line,
                "; a fixed cost of {} ms a token{} (`{}`)",
                short(overhead.ms),
                if overhead.capped {
                    ", capped at a share of this device's own time"
                } else {
                    ""
                },
                overhead.prior
            );
        }
    }
    line
}

/// Whether the row `prior` of a basis rests on open community measurements.
fn community(basis: &fire_types::SpeedBasis, prior: &str) -> bool {
    basis.rests_on.iter().any(|source| {
        source.prior == prior && source.kind == fire_types::PriorSource::OPEN_COMMUNITY_DATA
    })
}

/// A count of rows, in words.
fn rows(count: u64) -> String {
    format!("{count} row{}", if count == 1 { "" } else { "s" })
}

/// A slot's own figure (spec F06, D-F06-64), in its unit, with what it rests on: the line
/// [`speed_line`] is for text.
fn estimate_line(estimate: &fire_types::SlotEstimate) -> String {
    let unit = estimate.metric.unit();
    let figure = estimate.figure;
    #[allow(clippy::float_cmp)]
    let one_figure = figure.low == figure.high;
    let mut line = if one_figure {
        format!(
            "about {} {unit} ({}), with no range known, evidence: {}",
            short(figure.mid),
            estimate.metric.as_str(),
            word(&estimate.level)
        )
    } else {
        format!(
            "{} to {} {unit} (middle {}, {}), evidence: {}",
            short(figure.low),
            short(figure.high),
            short(figure.mid),
            estimate.metric.as_str(),
            word(&estimate.level)
        )
    };
    if let Some(first) = estimate.first_audio_ms {
        let _ = write!(
            line,
            "; first audio after {} to {} milliseconds",
            short(first.low),
            short(first.high)
        );
    }
    for basis in &estimate.basis {
        let rests_on = match basis.basis {
            fire_types::kb::PriorBasis::Proposal => "an estimate from a first proposal".to_owned(),
            fire_types::kb::PriorBasis::Derived => format!(
                "worked out from {} published measurement{}",
                basis.prior_rows,
                if basis.prior_rows == 1 { "" } else { "s" }
            ),
            fire_types::kb::PriorBasis::Measured => format!(
                "measured on {} machine{}",
                basis.prior_rows,
                if basis.prior_rows == 1 { "" } else { "s" }
            ),
        };
        let _ = write!(
            line,
            "; on {}: {rests_on} (`{}`)",
            basis.device, basis.prior
        );
    }
    line
}

/// A figure of any unit with three significant digits: a share of real time of a few
/// hundredths and a rate of thousands both keep theirs.
fn short(value: f64) -> String {
    if value.abs() >= 100.0 {
        format!("{value:.0}")
    } else if value.abs() >= 1.0 {
        format!("{value:.2}")
    } else {
        format!("{value:.3}")
    }
}

/// The figure line of a candidate: text's speed, or the slot's own figure.
fn figure_line(
    speed: Option<&SpeedEstimate>,
    estimate: Option<&fire_types::SlotEstimate>,
) -> String {
    match (speed, estimate) {
        (Some(speed), _) => speed_line(speed),
        (None, Some(estimate)) => estimate_line(estimate),
        (None, None) => "not estimated".to_owned(),
    }
}

fn memory_lines(text: &mut String, indent: &str, memory: &MemoryPlan) {
    match (memory.context, memory.context_native) {
        (Some(context), Some(native)) => {
            let _ = writeln!(
                text,
                "{indent}context:      {context} tokens (the model's own limit is {native}), {} \
                 placement",
                word(&memory.placement).replace('_', " ")
            );
        }
        (Some(context), None) => {
            let _ = writeln!(
                text,
                "{indent}context:      {context} tokens, {} placement",
                word(&memory.placement).replace('_', " ")
            );
        }
        // A model served without a context (spec F06, D-F06-67).
        (None, _) => {
            let _ = writeln!(
                text,
                "{indent}placement:    {}, served without a context",
                word(&memory.placement).replace('_', " ")
            );
        }
    }
    for device in &memory.devices {
        let _ = writeln!(text, "{indent}memory:       {}", memory_line(device));
        let _ = writeln!(text, "{indent}  allocation: {}", allocation_line(device));
    }
}

/// Keep small, positive allocations distinct from an actual zero at GiB precision.
fn memory_size(bytes: u64) -> String {
    // Half of the last place in a two-decimal GiB display.
    if bytes == 1 {
        return "1 byte".to_owned();
    }
    if bytes > 0 && bytes <= (1 << 30) / 200 {
        return format!("{bytes} bytes");
    }
    gib(bytes)
}

/// Read each pool's planned terms directly. Splits, shared memory and fixed state have
/// already been accounted for by the estimator (D-F15-64).
fn allocation_line(device: &fire_types::DeviceMemory) -> String {
    let mut parts = vec![format!("weights {}", memory_size(device.weights_bytes))];
    for (name, bytes) in [
        ("context cache", device.kv_bytes),
        ("fixed state", device.state_bytes),
    ] {
        if bytes > 0 {
            parts.push(format!("{name} {}", memory_size(bytes)));
        }
    }
    if let Some(bytes) = device.buffers_bytes {
        parts.push(format!("buffers {}", memory_size(bytes)));
    }
    if let Some(bytes) = device.working_set_bytes {
        parts.push(format!("working set {}", memory_size(bytes)));
    }
    let mut line = parts.join(", ");
    let other = device.held_bytes().saturating_sub(device.planned_bytes);
    if other > 0 {
        let _ = write!(line, " · other slots hold {}", memory_size(other));
    }
    line
}

/// One device's memory, with what is left over — and what that leftover has to pay for.
///
/// A plan may fill its budget to within a few megabytes, and the line must not read as
/// comfortable when it does. Fire has no figure of its own for "comfortable", so the line states
/// what is spare as a figure every time, and where the knowledge base gives no size for an
/// engine's working buffers it says that they are not planned for and come out of that
/// remainder and the margin.
fn memory_line(device: &fire_types::DeviceMemory) -> String {
    let mut line = format!(
        "{} planned on {} of {} usable, {} kept free, {} to spare",
        memory_size(device.planned_bytes),
        device.device,
        memory_size(device.usable_bytes()),
        memory_size(device.headroom_bytes),
        memory_size(device.spare_bytes)
    );
    if device.buffers_bytes.is_none() {
        line.push_str(
            "; nothing is planned for the engine's working buffers, which this release gives no \
             size for, so they come out of what is spare and kept free",
        );
    }
    // How full the device is (spec F06, D-F06-94): the share, and the terminal's word for the
    // release's label. An id this build has no word for is shown as the share alone.
    if let Some(fill) = &device.fill {
        let _ = write!(line, "; {:.0}% full", fill.share * 100.0);
        if let Some(word) = fill.label.as_deref().and_then(fill_word) {
            let _ = write!(line, ", {word}");
        }
    }
    line
}

/// The terminal's words for the release's fill labels (spec F06, D-F06-94; F13, D-F13-98).
fn fill_word(label: &str) -> Option<&'static str> {
    match label {
        "room" => Some("with room to spare"),
        "snug" => Some("snug"),
        "tight" => Some("tight"),
        _ => None,
    }
}

fn file_line(ranked: &fire_types::Candidate) -> String {
    let mut line = ranked.artifact.to_string();
    let mut parts: Vec<String> = Vec::new();
    if let Some(quant) = &ranked.quant {
        parts.push(format!("quantisation {quant}"));
    }
    if let Some(bpw) = ranked.bpw {
        parts.push(format!("{bpw} bits per weight"));
    }
    if let Some(bytes) = ranked.weights_bytes {
        parts.push(gib(bytes));
    }
    if !parts.is_empty() {
        let _ = write!(line, " ({})", parts.join(", "));
    }
    line
}

/// What the terminal says of a build of a model nobody has run (spec F15, D-F15-61; F13,
/// D-F13-99): that it is not yet tested, first; what is known and what is not; its licence as
/// the tier states it, word for word, with the step its class asks. Nothing about a licence is
/// worded here: the sentences are the release's.
fn untested_lines(text: &mut String, indent: &str, untested: &fire_types::Untested) {
    let _ = writeln!(
        text,
        "{indent}not yet tested: nobody here has run {} — known: the file {} at {}, {} bytes, \
         sha256 {}; not known: that the engine loads it, its chat template, tool calling, its \
         quality",
        untested.repo, untested.file, untested.revision, untested.bytes, untested.sha256
    );
    if let Some(base) = &untested.base {
        let _ = writeln!(text, "{indent}made from:     {base}");
    }
    if let Some(like) = &untested.like {
        let _ = writeln!(text, "{indent}planned like:  {like}");
    }
    let licence = &untested.licence;
    if let Some(claim) = &licence.claim {
        let _ = writeln!(text, "{indent}licence:       {claim}");
    }
    let _ = writeln!(
        text,
        "{indent}licence:       tagged `{}`{} by its uploader; the terms shown are {} ({}, class \
         {}){}",
        licence.tag,
        licence
            .name
            .as_deref()
            .map(|name| format!(" (`{name}`)"))
            .unwrap_or_default(),
        licence.spdx,
        word(&licence.commercial),
        word(&licence.class),
        match (licence.by, &licence.model_licence) {
            (Some(by), Some(model)) =>
                format!(", the model's own licence {model}, by its {}", by.as_str()),
            (None, Some(model)) => format!("; the model's own licence is {model}"),
            _ => String::new(),
        }
    );
    if let Some(says) = &licence.says {
        let _ = writeln!(text, "{indent}it restricts:  {says}");
    }
    match licence.step {
        Some(fire_types::kb::LicenceUi::None) => {}
        Some(step) => {
            let consents: Vec<&str> = licence.consent.iter().map(|flag| flag.as_str()).collect();
            let _ = writeln!(
                text,
                "{indent}it asks:       {}{}",
                word(&step),
                if consents.is_empty() {
                    String::new()
                } else {
                    format!(" — give --consent {}", consents.join(" --consent "))
                }
            );
        }
        None => {
            let _ = writeln!(
                text,
                "{indent}it asks:       not known: this release states no step for the class, \
                 so the model is not offered"
            );
        }
    }
    if let Some(page) = &licence.page {
        let _ = writeln!(text, "{indent}licence text:  {page}");
    }
    let _ = writeln!(
        text,
        "{indent}consent:       untested_model (give --consent untested_model)"
    );
}

fn chosen_lines(text: &mut String, slot: &SlotReview, chosen: &Ranked) {
    let ranked = &chosen.ranked;
    let _ = writeln!(text, "  engine:       {}", ranked.candidate.engine);
    let _ = writeln!(text, "  model:        {}", ranked.candidate.model);
    if let Some(untested) = &chosen.untested {
        untested_lines(text, "  ", untested);
    }
    let _ = writeln!(text, "  file:         {}", file_line(&ranked.candidate));
    memory_lines(text, "  ", &ranked.memory);
    let _ = writeln!(
        text,
        "  speed:        {}",
        figure_line(ranked.speed.as_ref(), ranked.estimate.as_ref())
    );
    let by = match slot.chosen_by {
        Some(fire_types::ChosenBy::Brain) => "the brain",
        Some(fire_types::ChosenBy::User) => "you",
        _ => "the knowledge base's default",
    };
    let _ = writeln!(
        text,
        "  chosen by:    {by}: {}",
        slot.why.as_deref().unwrap_or_default()
    );
    let _ = writeln!(text, "  ranked {}:     {}", ranked.rank, ranked.why);
    for note in &ranked.notes {
        let _ = writeln!(
            text,
            "  note:         {}: {}",
            word(&note.code),
            note.detail
        );
    }
}

fn other_line(other: &Ranked) -> String {
    let line = other_figures(other);
    match &other.untested {
        Some(untested) => format!(
            "{line} · not yet tested ({}, licence tagged `{}` by its uploader)",
            untested.repo, untested.licence.tag
        ),
        None => line,
    }
}

fn other_figures(other: &Ranked) -> String {
    let ranked = &other.ranked;
    let Some(speed) = &ranked.speed else {
        // A slot's own figure, in its unit (spec F06, D-F06-64).
        return format!(
            "{}. {} · {} · {} · {}{}",
            ranked.rank,
            ranked.candidate.model,
            ranked
                .candidate
                .quant
                .as_deref()
                .unwrap_or("no quantisation"),
            ranked.estimate.as_ref().map_or_else(
                || "not estimated".to_owned(),
                |estimate| format!(
                    "{} to {} {} ({})",
                    short(estimate.figure.low),
                    short(estimate.figure.high),
                    estimate.metric.unit(),
                    word(&estimate.level)
                )
            ),
            ranked
                .candidate
                .weights_bytes
                .map_or_else(|| "size unknown".to_owned(), gib),
            ranked
                .memory
                .context
                .map(|context| format!(" · context {context}"))
                .unwrap_or_default(),
        );
    };
    format!(
        "{}. {} · {} · {:.1} to {:.1} tokens/s ({}) · context {} · {}",
        ranked.rank,
        ranked.candidate.model,
        ranked
            .candidate
            .quant
            .as_deref()
            .unwrap_or("no quantisation"),
        speed.tg_tps.low,
        speed.tg_tps.high,
        word(&speed.level),
        ranked.memory.context.unwrap_or_default(),
        ranked
            .candidate
            .weights_bytes
            .map_or_else(|| "size unknown".to_owned(), gib),
    )
}

/// A candidate the ranking kept out: its reasons, and as much of its plan as was worked out.
fn kept_out_lines(text: &mut String, indent: &str, out: &KeptOut) {
    let candidate = &out.filtered.candidate;
    let _ = writeln!(
        text,
        "{indent}{} · {}{}",
        candidate.model,
        candidate.quant.as_deref().unwrap_or("no quantisation"),
        out.untested
            .as_ref()
            .map(|untested| format!(" · not yet tested ({})", untested.repo))
            .unwrap_or_default()
    );
    for reason in &out.filtered.reasons {
        let _ = writeln!(text, "{indent}  {}: {}", word(&reason.code), reason.detail);
    }
    if let Some(memory) = &out.filtered.memory {
        let _ = writeln!(
            text,
            "{indent}  it would plan {}{}",
            gib(memory.total_bytes),
            memory
                .context
                .map(|context| format!(" at a context of {context} tokens"))
                .unwrap_or_default()
        );
    }
    let _ = writeln!(
        text,
        "{indent}  speed: {}",
        figure_line(out.filtered.speed.as_ref(), out.filtered.estimate.as_ref())
    );
}

fn slot_lines(text: &mut String, slot: &SlotReview) {
    // In a plan of several slots, whether it stays loaded (spec F09, D-F09-119).
    match slot.residency {
        Some(fire_agent::plan::SlotResidency::Resident) => {
            let _ = writeln!(text, "{} (stays loaded)", slot.slot);
        }
        Some(fire_agent::plan::SlotResidency::OnDemand) => {
            let _ = writeln!(text, "{} (loaded when asked for)", slot.slot);
        }
        None => {
            let _ = writeln!(text, "{}", slot.slot);
        }
    }
    match (&slot.chosen, &slot.undecided) {
        (Some(chosen), _) => chosen_lines(text, slot, chosen),
        (None, Some(undecided)) => {
            let _ = writeln!(text, "  undecided:    {}", undecided.cause);
            if let Some(reason) = &undecided.reason {
                let _ = writeln!(text, "  reason:       {}: {}", reason.id, reason.text);
            }
        }
        (None, None) => {
            let _ = writeln!(text, "  undecided");
        }
    }
    for problem in &slot.problems {
        let _ = writeln!(
            text,
            "  ranking:      {}: {}",
            word(&problem.code),
            problem.detail
        );
    }
    if let Some(reason) = &slot.abstained {
        let _ = writeln!(
            text,
            "  the brain abstained: {}: {}",
            reason.id, reason.text
        );
    }
    if let Some((first, second)) = &slot.tied {
        let _ = writeln!(
            text,
            "  asked twice, the brain named {first} and {}",
            second.as_deref().unwrap_or("nothing valid")
        );
    }
    for refused in &slot.refused {
        let _ = writeln!(
            text,
            "  refused:      {} ({}){}",
            refused.candidate,
            refused.violation,
            refused
                .detail
                .as_deref()
                .map_or_else(String::new, |detail| format!(": {detail}"))
        );
    }
    if !slot.others.is_empty() {
        let _ = writeln!(
            text,
            "  other candidates ({}; pick one with --model):",
            slot.others.len()
        );
        for other in slot.others.iter().take(SHOWN) {
            let _ = writeln!(text, "    {}", other_line(other));
        }
        if slot.others.len() > SHOWN {
            let _ = writeln!(
                text,
                "    and {} more, listed with --json",
                slot.others.len() - SHOWN
            );
        }
    }
    if !slot.kept_out.is_empty() {
        let _ = writeln!(text, "  kept out ({}):", slot.kept_out.len());
        for out in slot.kept_out.iter().take(SHOWN) {
            kept_out_lines(text, "    ", out);
        }
        if slot.kept_out.len() > SHOWN {
            let _ = writeln!(
                text,
                "    and {} more, listed with --json",
                slot.kept_out.len() - SHOWN
            );
        }
    }
}

/// Why a review lists no action, in one sentence.
pub(crate) fn no_actions(review: &Review) -> &'static str {
    if review.outcome == ReviewOutcome::PlanIncomplete {
        "a slot is undecided, and half a list is not a list."
    } else if review.steps.is_empty() {
        "the knowledge base carries no recipe for the chosen engine, so there is nothing to \
         carry out."
    } else {
        "this plan was made by a build that did not resolve its steps into actions. Make a new \
         plan."
    }
}

/// One action of the plan: its number, its kind, what it is about, the step it comes from, its
/// class, how it is undone, and the consent it needs.
fn action_line(action: &ActionPreview) -> String {
    let mut about: Vec<String> = Vec::new();
    for download in &action.downloads {
        about.push(format!("{} ({})", download.artifact, gib(download.bytes)));
    }
    about.extend(action.writes.iter().cloned());
    if let Some(program) = &action.launches {
        about.push(format!(
            "{} with {} argument{}",
            program.bin,
            program.args.len(),
            if program.args.len() == 1 { "" } else { "s" }
        ));
        // The one card it runs on, and how that card is named to it (spec F04, D-F04-117) —
        // by its bus address where its Vulkan id can be read only once the loader is installed
        // (D-F04-145).
        if let Some(device) = &program.device {
            about.push(match device.key_kind {
                None => format!(
                    "on {} as {} ({}, read again at every start)",
                    device.device,
                    device.env,
                    device.identifier.as_str()
                ),
                Some(fire_types::service::DeviceKeyKind::BusAddress) => format!(
                    "on {} as {} ({}, found by its bus address {} at every start: its Vulkan id \
                     is read only once the Vulkan loader is installed)",
                    device.device,
                    device.env,
                    device.identifier.as_str(),
                    device.key
                ),
            });
        }
        // How it will be confined on this system (spec F10, D-F10-71).
        if let Some(confinement) = &program.confinement {
            about.push(format!("confined {}", confinement.line()));
        }
    }
    if let Some(service) = &action.service {
        about.push(service.to_string());
    }
    // The firewall rule says what it keeps off the network (spec F10, D-F10-69), and the
    // folder of a build which model it is laid out for (spec F04, D-F04-175).
    if [
        fire_types::BuiltinAction::Firewall,
        fire_types::BuiltinAction::StoreModelFolder,
    ]
    .iter()
    .any(|builtin| action.step.recipe.as_str() == builtin.as_str())
        && let Some(note) = &action.note
    {
        about.push(note.clone());
    }
    let step = action.step.id.as_deref().map_or_else(
        || action.step.recipe.to_string(),
        |id| format!("{}#{id}", action.step.recipe),
    );
    let consent: Vec<String> = action.consent.iter().map(word).collect();
    format!(
        "{}. {}{} — {step} · class {} · undo: {}{}{}",
        action.n,
        word(&action.kind),
        if about.is_empty() {
            String::new()
        } else {
            format!(" {}", about.join(", "))
        },
        action.safety.as_str(),
        word(&action.undo),
        if consent.is_empty() {
            String::new()
        } else {
            format!(" · consent: {}", consent.join(", "))
        },
        // What the system will do besides Fire (spec F04, D-F04-78; spec F09, D-F09-79).
        match (action.safety, action.kind) {
            (_, fire_types::StepKind::Reboot) =>
                " · the run then waits for the computer to restart",
            (fire_types::SafetyClass::S3 | fire_types::SafetyClass::S4, _) => {
                " · the system will ask for an administrator"
            }
            _ => "",
        }
    )
}

// One screen of text, top to bottom, in the order a person reads a plan.
#[allow(clippy::too_many_lines)]
pub(crate) fn plan_text(review: &Review, run_folder: &str) -> String {
    let mut text = String::new();
    let _ = writeln!(
        text,
        "plan for:       {} · intent {}",
        review
            .hardware_class
            .as_deref()
            .unwrap_or("a machine no class rule covers"),
        review.intent.as_str()
    );
    // What the plan is for, where the ranking says: the workload, and the task its quality was
    // judged on (spec F15, D-F15-31).
    if let Some(slot) = review.slots.iter().find(|slot| slot.workload.is_some()) {
        let _ = writeln!(
            text,
            "for:            {}{}",
            slot.workload.as_deref().unwrap_or_default(),
            slot.task
                .as_deref()
                .map(|task| format!(" (quality judged on {task})"))
                .unwrap_or_default()
        );
    }
    let _ = writeln!(text, "knowledge base: release {}", review.kb_release);
    let brain = match (&review.brain.replaced, review.brain.kind) {
        (Some(cause), kind) => format!(
            "{} could not be used ({cause}); the knowledge base's defaults were taken",
            kind.as_str()
        ),
        (None, BrainKind::None) => "none: the knowledge base's defaults".to_owned(),
        (None, kind) => format!(
            "{}{}",
            kind.as_str(),
            review
                .brain
                .model
                .as_deref()
                .map_or_else(String::new, |model| format!(" ({model})"))
        ),
    };
    let _ = writeln!(
        text,
        "brain:          {brain}; {} call{}",
        review.brain.calls,
        if review.brain.calls == 1 { "" } else { "s" }
    );
    let _ = writeln!(text);
    for line in &review.explanation {
        let _ = writeln!(text, "{line}");
        let _ = writeln!(text);
    }
    // The review names the nearest intent; how to ask for it is this interface's to say.
    for slot in &review.slots {
        if let Some(nearest) = slot
            .undecided
            .as_ref()
            .and_then(|undecided| undecided.nearest_intent)
        {
            let _ = writeln!(
                text,
                "To plan the {} slot for it: `fire plan --intent {}`.",
                slot.slot,
                nearest.as_str()
            );
            let _ = writeln!(text);
        }
    }

    if let Some(pick) = &review.refused_pick {
        let _ = writeln!(
            text,
            "your pick was not adopted: {} for {} ({})",
            pick.model, pick.slot, pick.violation
        );
        let _ = writeln!(text, "  {}", pick.detail);
        if let Some(ranked) = &pick.ranked {
            let _ = writeln!(text, "  what it would do here: {}", other_line(ranked));
        }
        for out in &pick.kept_out {
            kept_out_lines(&mut text, "  ", out);
        }
        let _ = writeln!(text, "the plan below is unchanged.");
        let _ = writeln!(text);
    }

    for slot in &review.slots {
        slot_lines(&mut text, slot);
    }
    let _ = writeln!(text);

    // A plan of several slots: per device, what the resident slots hold, the largest slot
    // loaded on demand beside them and what is left (spec F09, D-F09-119).
    if !review.devices.is_empty() {
        let _ = writeln!(text, "devices:");
        for device in &review.devices {
            let _ = writeln!(
                text,
                "  {}: {} usable; the slots that stay loaded hold {}, the largest loaded on \
                 demand {}, {} left",
                device.device,
                gib(device.budget_bytes),
                gib(device.resident_bytes),
                gib(device.largest_on_demand_bytes),
                gib(device.left_bytes)
            );
        }
        if let Some(rule) = &review.plan.residency.rule {
            let _ = writeln!(text, "  residency rule: {rule}");
        }
    }

    let _ = writeln!(text, "downloads:");
    if review.downloads.is_empty() {
        let _ = writeln!(text, "  none");
    }
    for download in &review.downloads {
        let mut line = format!("  {} · {}", download.artifact, gib(download.bytes));
        if let Some(licence) = &download.licence {
            let _ = write!(line, " · licence {licence}");
        }
        if !download.hosts.is_empty() {
            let _ = write!(line, " · from {}", download.hosts.join(", "));
        }
        if download.requires_acceptance == Some(true) {
            line.push_str(" · the licence has to be accepted first");
        }
        // Not known is said as not known; it is never left out as if it were "no".
        if download.requires_acceptance.is_none() {
            line.push_str(" · whether its licence has to be accepted first is not known");
        }
        if download.gated.is_none() {
            line.push_str(" · whether its host asks for an account is not known");
        }
        if download.gated == Some(true) {
            line.push_str(" · the host asks for an account that accepted the publisher's terms");
        }
        // A file found on this machine is adopted: nothing is downloaded, and no consent a
        // download asks for its size is asked (spec F05, D-F05-46).
        if let Some(found) = &download.found {
            let how = if found.link { "linked" } else { "copied" };
            let _ = write!(
                line,
                " · found on this machine in {}, {how} into the store: nothing is downloaded",
                found.store
            );
        } else if download.disk.as_ref().and_then(|disk| disk.large_download) == Some(true) {
            line.push_str(" · a large download, which asks for consent");
        }
        let _ = writeln!(text, "{line}");
    }

    let _ = writeln!(text, "steps:");
    if review.steps.is_empty() {
        let _ = writeln!(text, "  none listed");
    }
    for step in &review.steps {
        // A built-in action is no recipe's and has no variant; nothing stands in for one.
        let variant = step
            .variant
            .as_deref()
            .map_or_else(String::new, |variant| format!(" (variant {variant})"));
        let _ = writeln!(
            text,
            "  {}. {}{variant} · class {} · undo: {}{}",
            step.n,
            step.recipe,
            step.safety.as_str(),
            word(&step.undo),
            if step.consent.is_empty() {
                String::new()
            } else {
                format!(" · consent: {}", step.consent.join(", "))
            }
        );
        // Why it needs an administrator, and what a grant would change (D-F09-79).
        if let Some(because) = &step.elevated_because {
            // The review's sentence ends with the recipe's own reason, or with its saying none
            // (spec F04, D-F04-140); a review stored before it did is given the second.
            if because.contains(fire_agent::real::WHY_NO_OTHER_WAY) {
                let _ = writeln!(text, "     needs an administrator: {because}");
            } else {
                let _ = writeln!(
                    text,
                    "     needs an administrator: {because}; {}: {}",
                    fire_agent::real::WHY_NO_OTHER_WAY,
                    fire_agent::real::RECIPE_DOES_NOT_SAY
                );
            }
        }
        if let Some(offer) = &step.with_grant {
            let _ = writeln!(
                text,
                "     with `--max-class {}`, the variant {} would be selected instead",
                offer.class.as_str(),
                offer.variant
            );
        }
    }
    // The action list: what a setup would carry out, in order, and nothing else (D-F15-12).
    let _ = writeln!(text, "actions:");
    if review.actions.is_empty() {
        let _ = writeln!(text, "  none listed: {}", no_actions(review));
    }
    // A variant's own `rollback` steps are in the list, and so in its digest, and are carried
    // out only by an undo (spec F04, D-F04-132): they are shown apart, under what they are.
    let rollback =
        |action: &&ActionPreview| action.step.phase == Some(fire_types::StepPhase::Rollback);
    for action in review.actions.iter().filter(|action| !rollback(action)) {
        let _ = writeln!(text, "  {}", action_line(action));
    }
    if review.actions.iter().any(|action| rollback(&action)) {
        let _ = writeln!(
            text,
            "how this is undone (carried out by `fire undo`, never by the run):"
        );
        for action in review.actions.iter().filter(rollback) {
            let _ = writeln!(text, "  {}", action_line(action));
        }
    }
    if let Some(digest) = &review.plan.actions_sha256 {
        let _ = writeln!(text, "actions digest: sha256 {digest}");
    }
    // What a failed step may switch to without a new review, with every action it would carry
    // out instead (spec F04, D-F04-133). Numbered from 1: a switch numbers them after the list.
    for alternate in &review.plan.alternates {
        let _ = writeln!(
            text,
            "if {}#{} fails: variant {} (alternative {})",
            alternate.recipe, alternate.step, alternate.variant, alternate.alt
        );
        for action in &alternate.actions {
            let _ = writeln!(text, "  {}", action_line(action));
        }
    }
    if let Some(digest) = &review.plan.alternates_sha256 {
        let _ = writeln!(text, "alternates digest: sha256 {digest}");
    }
    let _ = writeln!(
        text,
        "totals:         {} estimated download before cache checks · {} action{} that need administrator rights{}",
        gib(review.totals.download_bytes),
        review.totals.elevations,
        if review.totals.elevations == 1 {
            ""
        } else {
            "s"
        },
        match review.totals.reboots {
            Some(0) | None => String::new(),
            Some(1) => " · 1 restart".to_owned(),
            Some(count) => format!(" · {count} restarts"),
        }
    );
    if !review.notes.is_empty() {
        let _ = writeln!(text, "notes:");
        for note in &review.notes {
            let _ = writeln!(text, "  {}: {}", note.code, note.detail);
        }
    }
    let _ = write!(
        text,
        "run:            {run_folder} (run.json, plan.json, review.json, journal.jsonl).\
         {NOTHING_DONE}"
    );
    text
}

/// What a plan ends with when it is all the command did. `fire setup` shows the same plan
/// without it, because there the plan is what is about to be done.
pub(crate) const NOTHING_DONE: &str =
    " Nothing was downloaded, installed or started, and nothing else was written.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_the_vocabularys_words_each_once_in_order_and_text_without_any() {
        // D-F09-121, F15's AR-F15-M6-3.
        let words = |list: &[&str]| {
            list.iter()
                .map(|word| (*word).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(slots_asked(&[]).unwrap(), vec![Slot::Text]);
        assert_eq!(
            slots_asked(&words(&["embeddings", "text", "stt"])).unwrap(),
            vec![Slot::Embeddings, Slot::Text, Slot::Stt]
        );
        for (refused, named) in [
            (words(&["text", "speech"]), "speech"),
            (words(&["text", "stt", "text"]), "text"),
        ] {
            let error = slots_asked(&refused).unwrap_err();
            assert_eq!(error.code, crate::exit::ExitCode::Usage);
            assert!(error.message.contains(named), "{}", error.message);
        }
    }

    fn proposal_speed(level: fire_types::EvidenceLevel) -> SpeedEstimate {
        SpeedEstimate {
            level,
            tg_tps: fire_types::SpeedRange {
                low: 8.0,
                mid: 9.6,
                high: 11.0,
            },
            depth: 0,
            basis: vec![fire_types::SpeedBasis {
                device: fire_types::RAM_DEVICE.to_owned(),
                pool: fire_types::kb::MemoryPool::Ram,
                prior: "prior.example".to_owned(),
                prior_rows: 0,
                basis: fire_types::kb::PriorBasis::Proposal,
                spread: None,
                of: Some("memory.measured_bandwidth_gbps".to_owned()),
                bandwidth_gbps: Some(15.0),
                bytes_per_token: 1_000_000_000,
                moe_prior: None,
                pp_prior: None,
                pp_reference_params_b: None,
                rests_on: Vec::new(),
                overhead: None,
            }],
        }
    }

    /// The first real run showed a calibrated figure beside "not yet measured on any machine
    /// like this one". A figure is described at the level it is at.
    #[test]
    fn a_calibrated_speed_does_not_say_it_was_never_measured() {
        let prior = speed_line(&proposal_speed(fire_types::EvidenceLevel::Prior));
        assert!(prior.contains("evidence: prior"), "{prior}");
        assert!(prior.contains("not yet measured on any machine"), "{prior}");
        assert!(!prior.contains("measured on this machine"), "{prior}");

        let calibrated = speed_line(&proposal_speed(fire_types::EvidenceLevel::Calibrated));
        assert!(calibrated.contains("evidence: calibrated"), "{calibrated}");
        assert!(!calibrated.contains("not yet measured"), "{calibrated}");
        assert!(
            calibrated.contains("a first proposal, corrected by what was measured on this machine"),
            "{calibrated}"
        );
    }

    /// Every channel of this build has its keys, so the build that holds none is made here: the
    /// answer is proved on the function that gives it (spec F09, A-F09-25).
    #[test]
    fn nothing_synced_on_a_build_with_no_key_says_that_a_sync_cannot_help() {
        for channel in [Channel::Beta, Channel::Stable] {
            let error = not_synced_with(KbError::NotSynced, channel, &TrustedKeys::none());
            assert_eq!(error.code, ExitCode::KbNotSynced);
            assert_eq!(error.reason, Some("NO_TRUSTED_KEYS"));
            assert!(
                error
                    .message
                    .contains("no knowledge base has been synced yet")
                    && error.message.contains(channel.as_str())
                    && error.message.contains("trusts no key"),
                "{}",
                error.message
            );
            // It does not send the reader to a command that cannot work.
            assert!(
                !error.message.contains("run `fire kb sync`"),
                "{}",
                error.message
            );
        }
    }

    /// A review written by an M2 build, exactly as it was served then: it has no `actions`, its
    /// plan has no digest and its download rows say nothing of consent. It still reads, every
    /// one of those is absent and not "none", and the text says why it lists no action. It is
    /// the view's recording of that build (`edge-planned/run-1.review.json` as it was before
    /// the sets were recorded again, spec F02 D-F02-65), kept here byte for byte.
    #[test]
    fn an_earlier_builds_review_still_reads() {
        let recorded = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures/m2-review.json");
        let text = std::fs::read_to_string(recorded).unwrap();
        assert!(
            !text.contains("\"actions\""),
            "the recording is of an earlier build"
        );
        let review: Review = serde_json::from_str(&text).unwrap();
        assert_eq!(review.outcome, ReviewOutcome::Planned);
        assert_eq!(review.actions, Vec::new());
        assert_eq!(review.plan.actions_sha256, None);
        assert_ne!(review.downloads.len(), 0);
        for download in &review.downloads {
            assert_eq!(download.consent, Vec::new());
            assert_eq!(download.not_known, Vec::new());
            assert_eq!(download.restricted, None);
        }
        let shown = plan_text(&review, "runs/earlier");
        assert!(shown.contains("actions:\n  none listed: "), "{shown}");
        assert!(!shown.contains("actions digest"), "{shown}");
        // Written again, it gains no field it did not have: absent stays absent.
        let again = serde_json::to_string(&review).unwrap();
        assert!(!again.contains("\"actions\""), "{again}");
        assert!(!again.contains("\"actions_sha256\""), "{again}");
        assert!(!again.contains("\"not_known\""), "{again}");
    }

    #[test]
    fn a_plan_that_fills_its_budget_does_not_read_as_comfortable() {
        let device = |spare_bytes: u64, buffers_bytes: Option<u64>| fire_types::DeviceMemory {
            device: fire_types::RAM_DEVICE.to_owned(),
            pool: fire_types::kb::MemoryPool::Ram,
            budget_bytes: 12 << 30,
            headroom_bytes: 4 << 30,
            weights_bytes: 7 << 30,
            kv_bytes: (1 << 30) - spare_bytes,
            state_bytes: 0,
            buffers_bytes,
            planned_bytes: (8 << 30) - spare_bytes,
            spare_bytes,
            working_set_bytes: None,
            fill: None,
            floor: None,
        };
        // Ten mebibytes spare and no figure for the buffers: both are on the line.
        let tight = memory_line(&device(10 << 20, None));
        assert!(tight.contains("0.01 GiB to spare"), "{tight}");
        assert!(
            tight.contains("nothing is planned for the engine's working buffers"),
            "{tight}"
        );
        // With a figure for the buffers they are part of what is planned, and the line says no
        // more than the figures.
        let stated = memory_line(&device(10 << 20, Some(256 << 20)));
        assert!(stated.ends_with("0.01 GiB to spare"), "{stated}");

        // How full it is (spec F06, D-F06-94): the share, and the terminal's word for the
        // release's label; an id it has no word for gives the share alone.
        let mut labelled = device(10 << 20, Some(256 << 20));
        labelled.fill = Some(fire_types::DeviceFill {
            share: 0.999,
            label: Some("tight".to_owned()),
        });
        assert!(memory_line(&labelled).ends_with("; 100% full, tight"));
        labelled.fill = Some(fire_types::DeviceFill {
            share: 0.65,
            label: Some("roomy-in-a-later-release".to_owned()),
        });
        assert!(memory_line(&labelled).ends_with("; 65% full"));
    }

    #[test]
    fn a_device_budget_separates_the_reserve_other_slots_and_fixed_state() {
        let mut device = fire_types::DeviceMemory {
            device: fire_types::RAM_DEVICE.to_owned(),
            pool: fire_types::kb::MemoryPool::Ram,
            budget_bytes: 12 << 30,
            headroom_bytes: 2 << 30,
            weights_bytes: 6 << 30,
            kv_bytes: 0,
            state_bytes: 1 << 29,
            buffers_bytes: Some(0),
            working_set_bytes: Some(1 << 29),
            planned_bytes: 7 << 30,
            spare_bytes: 1 << 30,
            fill: None,
            floor: None,
        };
        let line = memory_line(&device);
        assert!(
            line.contains("of 10.00 GiB usable, 2.00 GiB kept free"),
            "{line}"
        );
        assert_eq!(
            allocation_line(&device),
            "weights 6.00 GiB, fixed state 0.50 GiB, buffers 0.00 GiB, working set 0.50 GiB · other slots hold 2.00 GiB"
        );
        device.buffers_bytes = None;
        device.working_set_bytes = None;
        device.state_bytes = 0;
        device.kv_bytes = 4 << 30;
        device.planned_bytes = 10 << 30;
        device.spare_bytes = 0;
        assert_eq!(
            allocation_line(&device),
            "weights 6.00 GiB, context cache 4.00 GiB"
        );
        assert!(
            memory_line(&device).contains("nothing is planned for the engine's working buffers")
        );
        assert!(memory_line(&device).contains("0.00 GiB to spare"));
        device.headroom_bytes = u64::MAX;
        assert!(memory_line(&device).contains("of 0.00 GiB usable"));
        assert!(!allocation_line(&device).contains("other slots"));
    }

    #[test]
    fn small_positive_memory_is_visible_at_the_rounding_boundary() {
        let half_unit = (1 << 30) / 200;
        assert_eq!(memory_size(0), "0.00 GiB");
        assert_eq!(memory_size(1), "1 byte");
        assert_eq!(memory_size(4096), "4096 bytes");
        assert_eq!(memory_size(half_unit), format!("{half_unit} bytes"));
        assert_eq!(memory_size(half_unit + 1), "0.01 GiB");
    }

    /// D-F06-93 and D-F06-92 in the terminal: open community measurements are named as that,
    /// with their rows, and never by an address; a fraction says of what; the fixed cost is said.
    #[test]
    fn a_speed_says_what_it_rests_on_without_an_address() {
        let mut speed = proposal_speed(fire_types::EvidenceLevel::Prior);
        let basis = &mut speed.basis[0];
        basis.prior = "prior.card.rated.fraction".to_owned();
        basis.basis = fire_types::kb::PriorBasis::Derived;
        basis.prior_rows = 12;
        basis.of = Some("summary.best_device_rated_bandwidth_gbps".to_owned());
        basis.bandwidth_gbps = Some(448.0);
        basis.rests_on = vec![
            fire_types::PriorSource {
                prior: "prior.card.rated.fraction".to_owned(),
                kind: "open-community-data".to_owned(),
                rows: 12,
            },
            fire_types::PriorSource {
                prior: "prior.token-overhead".to_owned(),
                kind: "open-community-data".to_owned(),
                rows: 7,
            },
        ];
        basis.overhead = Some(fire_types::TokenOverhead {
            prior: "prior.token-overhead".to_owned(),
            ms: 2.2,
            capped: true,
            reference_gb: 3.82,
        });
        let line = speed_line(&speed);
        assert!(
            line.contains("derived from open community measurements, 12 rows"),
            "{line}"
        );
        assert!(line.contains("a share of 448 GB/s"), "{line}");
        assert!(
            line.contains(
                "`prior.token-overhead` derived from open community measurements, 7 rows"
            ),
            "{line}"
        );
        assert!(
            line.contains("a fixed cost of 2.20 ms a token, capped"),
            "{line}"
        );
        assert!(!line.contains("://"), "{line}");

        // A measured row that also names them: the basis's own words, and the source beside them.
        let mut measured = speed.clone();
        measured.basis[0].basis = fire_types::kb::PriorBasis::Measured;
        let line = speed_line(&measured);
        assert!(
            line.contains("measured on 12 machines like this one"),
            "{line}"
        );
        assert!(
            line.contains(
                "`prior.card.rated.fraction` derived from open community measurements, 12 rows"
            ),
            "{line}"
        );

        // A kind this build has no sentence for gives none.
        speed.basis[0].rests_on[0].kind = "a-later-kind".to_owned();
        let line = speed_line(&speed);
        assert!(
            line.contains("worked out from 12 published measurements"),
            "{line}"
        );
    }

    #[test]
    fn a_refused_pick_is_not_a_success_and_is_said_before_an_incomplete_plan() {
        assert_eq!(exit_for(ReviewOutcome::Planned, false), ExitCode::Ok);
        assert_eq!(
            exit_for(ReviewOutcome::PlanIncomplete, false),
            ExitCode::PlanIncomplete
        );
        // The plan printed beside a refused pick is complete, and is still not what was asked.
        assert_eq!(
            exit_for(ReviewOutcome::Planned, true),
            ExitCode::PickRefused
        );
        assert_eq!(
            exit_for(ReviewOutcome::PlanIncomplete, true),
            ExitCode::PickRefused
        );
    }

    #[test]
    fn nothing_synced_on_a_build_with_a_key_is_the_plain_answer() {
        for channel in [Channel::Edge, Channel::Beta, Channel::Stable] {
            let error = not_synced(KbError::NotSynced, channel);
            assert_eq!(error.code, ExitCode::KbNotSynced);
            assert_eq!(error.reason, None);
            assert_eq!(error.message, CliError::from(KbError::NotSynced).message);
        }
    }

    #[test]
    fn any_other_failure_keeps_its_own_answer_whatever_the_channel() {
        let error = not_synced(KbError::Usage("no".to_owned()), Channel::Beta);
        assert_eq!(error.code, ExitCode::Usage);
        assert_eq!(error.reason, None);
    }
}
