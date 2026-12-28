// SPDX-License-Identifier: Apache-2.0
//! The executor: everything that carries an action out (spec F04, D-F04-17 … D-F04-30).
//!
//! This is the first code of Fire that changes a person's disk on purpose, so it is written
//! around one rule: **every effect is written down, with its inverse, before it happens.**
//! For one action the order is fixed — the journal line `step`, the undo record, the
//! ownership line, the effect, the journal line `result` — and a stop between any two leaves
//! files from which the next run knows what to do (D-F04-21).
//!
//! In this build the executor carries out every kind but `benchmark`: `fetch` and the
//! built-in `store/model` (through the store), `unpack`, `write_file` under the state root,
//! `run` (through the launcher), `service` and `http_check` (through the supervisor and the
//! loopback client), `probe` and `wait`. Everything it writes is under the state root. A
//! list that holds a `benchmark` is refused before its first record.
//!
//! A call that carries a list out owns the supervisor of its engines: it is opened by the
//! first action that needs one and shut down when the call ends, however it ends, so that a
//! run stops every instance it started (spec F09, D-F09-54). The supervisor is opened, used
//! and shut down on the thread that made the call.
//!
//! What links the store, and with it the network, and what links the launcher and the
//! supervisor, lives under this module and nowhere else.

mod container;
mod elevated;
mod inverse;
mod kept;
pub mod link;
mod pyenv;
mod recorder;
mod run;
mod service;
mod streams;
mod unpack;
mod write;
mod zip;

use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use fire_kb::verify::sha256_hex;
use fire_kb::{Context, Release, evaluate};
use fire_state::atomic::{AtomicOptions, write_atomic};
use fire_state::{RelPath, StateDir, StateLock, UndoEffects};
use fire_store::{Consent, FetchOptions, Store, Via, Watch, path_of, place_of};
use fire_types::action::{
    Action, ActionBody, ActionOutcome, Binding, Grants, ParamValue, WriteTarget,
};
use fire_types::kb::{ArtifactPin, Predicate, Sha256Hex};
use fire_types::recipe::{OsSetting, ServiceOp};
use fire_types::service::{JoinedValue, ResolvedValue, Whole};
use fire_types::{
    ActionCode, BeforeState, JournalKind, KbRef, Object, OwnedKind, OwnershipChange, PathKind,
    RestartBy, ResumeHook, RunId, StepResult, UndoAction, UndoKind, UndoRecord,
};
use serde_json::json;

use crate::class::download_facts;
use crate::effects::{
    Cancel, Containers, Effects, Elevation, FactsNow, Limits, Personal, Progress, Recorder,
    Stopped, Waiting,
};
use crate::finding::{Finding, word};
use crate::resolve::digest;
use crate::subst::path_refusal;

pub use elevated::restart;

/// Unpack a verified live sidecar archive inside its caller's private, disposable
/// scratch directory. Apply the same format, size, path and link checks as an install.
pub fn unpack_sidecar(
    archive: &std::path::Path,
    pin: &ArtifactPin,
    scratch: &std::path::Path,
) -> Result<(PathBuf, fire_types::action::UnpackManifest), ActionCode> {
    let dest = scratch.join("runtime");
    let manifest = unpack::unpack_laid(
        &[(archive.to_path_buf(), pin)],
        &unpack::Layout::default(),
        &dest,
        &scratch.join("unpacking"),
        &Limits::default(),
        &Cancel::new(),
        &mut |_| {},
    )
    .map_err(|error| error.code)?;
    Ok((dest, manifest))
}
pub use inverse::{Inverse, Models, undo_order, undoable};
pub use recorder::{History, NO_RECIPE, Stages, StateRecorder};
pub use service::{
    Asked, Engaged, EngineAsk, InstanceContainers, Loader, RunEndpoint, Through,
    unregister_unaccounted, while_serving,
};
pub use unpack::write_folder_manifest;

/// The run's own work in a state that carries no action of its list (spec F09, D-F09-68,
/// D-F09-69): the benchmark and the calibration in `BENCH`, the tuning in `TUNE`. The
/// executor calls it, with the engines it owns, once in a call, when the list is about to
/// carry an action of a later state.
pub trait InState {
    /// The states it has work in, in their order.
    fn states(&self) -> &[fire_types::RunState];
    /// The work of `state`. The run has entered it. `cancel` is the run's: work that waits
    /// reads it. `Err`: the run's memory could not be written, and the run stops.
    fn entered(
        &self,
        state: fire_types::RunState,
        engines: &mut dyn Engaged,
        recorder: &mut dyn Recorder,
        cancel: &Cancel,
    ) -> Result<(), String>;

    /// What follows an action of the list that ended well, before the next is carried (spec
    /// F09, D-F09-127): the run unloads a slot loaded on demand once its own actions are done.
    /// `Err`: the run's memory could not be written, and the run stops.
    fn after(
        &self,
        _action: &Action,
        _engines: &mut dyn Engaged,
        _recorder: &mut dyn Recorder,
    ) -> Result<(), String> {
        Ok(())
    }
}

use inverse::backup_of;
use recorder::{ACTION, REOPENED, SKIPPED_BY};
use service::{Engines, ReleaseOf};
use unpack::{Standing as Unpacked, temp_of};

/// What the executor works with.
pub struct Setup<'a> {
    /// The state root.
    pub dir: &'a StateDir,
    /// Its single-writer lock, lent for the length of the run.
    pub lock: &'a StateLock,
    /// The verified release the actions were resolved from.
    pub release: &'a Release,
    /// The run, whose folder holds what a `write_file` replaced.
    pub run: RunId,
    /// Where a fetch's bytes come from: the network, or a development source.
    pub via: Via<'a>,
    /// How a fetch is carried out: the free space as the probe reads it, the rate cap.
    pub fetch: FetchOptions,
    /// The bounds of the mechanism.
    pub limits: Limits,
}

/// What a person approved: the list, the digest the plan recorded of it, and what was
/// granted.
#[derive(Debug, Clone, Copy)]
pub struct Approved<'p> {
    /// The action list, resolved again now.
    pub actions: &'p [Action],
    /// The digest of the list as the plan recorded it when its review was written. Absent:
    /// the plan records none, and a list nobody was shown is not carried out.
    pub digest: Option<&'p Sha256Hex>,
    /// What was agreed for the plan.
    pub grants: &'p Grants,
}

/// How a call to [`Executor::run`] ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunEnd {
    /// Every action of the list is done: by this call, or by an earlier one.
    Done,
    /// Nothing was started: the list is not the approved one, it needs more than was
    /// granted, or it holds a kind this build does not carry out. Not a record was written.
    Refused {
        /// Why.
        code: ActionCode,
        /// The action it is about. Absent: it is about the list as a whole.
        n: Option<u32>,
        /// What was found, in a sentence.
        detail: String,
    },
    /// An action failed. It removed its own partial effect; the actions before it stand.
    Failed {
        /// The action.
        n: u32,
        /// Why it failed.
        code: ActionCode,
    },
    /// The cancel flag was set. Absent `n`: between two actions.
    Cancelled {
        /// The action that was in hand.
        n: Option<u32>,
    },
    /// The run's memory could not be written, and nothing was done after that.
    Stopped {
        /// What the recorder said.
        reason: String,
    },
    /// The run waits for the machine to restart (D-F04-84): action `n` recorded the boot and
    /// set the resume hook. The same call made again on the same boot answers this again and
    /// does nothing; on another boot the hook is cleared and the run goes on.
    WaitingRestart {
        /// The action that waits.
        n: u32,
    },
}

/// Where an action of the list stands in the run's journal (D-F04-27).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Standing {
    /// The journal does not mention it.
    Fresh,
    /// Its last `result` says it worked, or that its effect was already in place.
    Done,
    /// It has a `step` line and no `result`: the line's `seq`.
    InDoubt(u64),
    /// Its last `result` says it failed or was cancelled.
    Again,
}

/// What is left of a list to carry out, with where each action stands.
///
/// A finished action is never run twice — with one exception that is not one: the effect of
/// a `start` is a process, and a process ends with the call that started it. A finished
/// `start` is therefore run again when something after it is still to be carried out and no
/// finished `stop` or `unregister` of the same instance stands between: the state it asked
/// for is not the state the instance is in (D-F04-17).
///
/// An action of phase `rollback` is no part of what a run carries out: it is a variant's own
/// way back, which an undo carries out when it reaches the variant's `rollback` record
/// (D-F04-132). It is neither open nor done.
fn left_of<'p>(actions: &'p [Action], history: &History) -> Vec<(&'p Action, Standing)> {
    let mut all: Vec<(&Action, Standing)> = actions
        .iter()
        .filter(|action| !of_rollback(action))
        .map(|action| (action, standing_of(history, action.n())))
        .collect();
    let last_left = all
        .iter()
        .rposition(|(_, standing)| *standing != Standing::Done);
    let instance = |action: &Action, ops: &[ServiceOp]| match action.body() {
        ActionBody::Service {
            op,
            definition,
            slot,
            ..
        } if ops.contains(op) => Some((definition.clone(), slot.clone())),
        _ => None,
    };
    if let Some(last_left) = last_left {
        for at in 0..last_left {
            let (action, standing) = all[at];
            let Some(started) = instance(action, &[ServiceOp::Start, ServiceOp::Restart]) else {
                continue;
            };
            let stopped_since = all[at + 1..last_left].iter().any(|(later, standing)| {
                *standing == Standing::Done
                    && instance(later, &[ServiceOp::Stop, ServiceOp::Unregister]).as_ref()
                        == Some(&started)
            });
            if standing == Standing::Done && !stopped_since {
                all[at].1 = Standing::Again;
            }
        }
    }
    all.retain(|(_, standing)| *standing != Standing::Done);
    all
}

/// Whether an action is one of a variant's own `rollback` steps (D-F04-132).
fn of_rollback(action: &Action) -> bool {
    action.step().phase == Some(fire_types::StepPhase::Rollback)
}

/// The recipe and the variant a `rollback` record names.
fn rollback_of(record: &UndoRecord) -> Option<(KbRef, String)> {
    match &record.action {
        UndoAction::Rollback { recipe, variant } => Some((recipe.clone(), variant.clone())),
        _ => None,
    }
}

fn standing_of(history: &History, n: u32) -> Standing {
    let mut standing = Standing::Fresh;
    for line in &history.journal {
        if line.outputs.get(ACTION).and_then(serde_json::Value::as_u64) != Some(u64::from(n)) {
            continue;
        }
        match (line.kind, line.result) {
            (JournalKind::Step, _) => standing = Standing::InDoubt(line.seq),
            (JournalKind::Result, Some(StepResult::Ok | StepResult::Skipped)) => {
                standing = Standing::Done;
            }
            (JournalKind::Result, _) => standing = Standing::Again,
            // A finished action a retry changed is open again (D-F04-67).
            (JournalKind::Note, _)
                if line.outputs.get(REOPENED) == Some(&serde_json::Value::Bool(true)) =>
            {
                standing = Standing::Again;
            }
            _ => {}
        }
    }
    standing
}

/// Opens a finished action again, because a declared `retry` changed what it is (D-F04-67).
///
/// Its effect is taken back first: every undo record of it that no line reports as undone is
/// applied, last first, through the same inverses an undo uses, and journalled. Then one line
/// says the action is open, and the executor's fold carries it out again with the run's next
/// call. Nothing else of the run is touched.
pub fn reopen(
    dir: &StateDir,
    lock: &StateLock,
    history: &History,
    action: &Action,
    recorder: &mut StateRecorder<'_>,
) -> Result<(), String> {
    let n = u64::from(action.n());
    let steps: Vec<u64> = history
        .journal
        .iter()
        .filter(|line| {
            line.kind == JournalKind::Step
                && line.outputs.get(ACTION).and_then(serde_json::Value::as_u64) == Some(n)
        })
        .map(|line| line.seq)
        .collect();
    let closed: Vec<u64> = history
        .journal
        .iter()
        .filter(|line| line.kind == JournalKind::Undo)
        .filter_map(|line| line.undo_ref)
        .collect();
    let mut inverse = Inverse::new(dir, lock, Models::Keep);
    // A variant's `rollback` record is the variant's, not this action's: it stays open for the
    // undo of the run (D-F04-132).
    for record in history.undo.iter().rev().filter(|record| {
        steps.contains(&record.journal_seq)
            && !closed.contains(&record.seq)
            && rollback_of(record).is_none()
    }) {
        if fire_state::UndoEffects::apply(&mut inverse, record)? == fire_state::Applied::Undone {
            recorder.reverted(record)?;
        }
    }
    recorder.reopened(action).map_err(|error| error.to_string())
}

/// Records that an action of a `verify` list was skipped after it failed: the alternative the
/// recipe declared for it says the run goes on without it (D-F04-29). It is written as the
/// action's `step` and `result` lines, the result `skipped`, so that the fold counts it done.
pub fn skip(action: &Action, alternative: &str, recorder: &mut dyn Recorder) -> Result<(), String> {
    let mut outputs = object(&[(ACTION, json!(action.n()))]);
    recorder.started(action, outputs.clone())?;
    outputs.insert(SKIPPED_BY.to_owned(), json!(alternative));
    recorder.finished(
        action,
        &ActionOutcome {
            result: StepResult::Skipped,
            code: None,
            duration_ms: 0,
            outputs,
            undo_ref: None,
        },
    )
}

/// How one action ended, before it is timed and written down.
struct End {
    result: StepResult,
    code: Option<ActionCode>,
    outputs: Object,
    undo_ref: Option<u64>,
}

impl End {
    fn ok(outputs: Object, undo_ref: Option<u64>) -> Self {
        Self {
            result: StepResult::Ok,
            code: None,
            outputs,
            undo_ref,
        }
    }

    /// The effect was already in place: nothing was done, and nothing is to undo (D-F04-23).
    fn already(mut outputs: Object) -> Self {
        outputs.insert("already".to_owned(), json!(true));
        Self {
            result: StepResult::Skipped,
            code: None,
            outputs,
            undo_ref: None,
        }
    }

    fn failed(code: ActionCode, detail: impl Into<String>) -> Self {
        let mut outputs = Object::new();
        outputs.insert("detail".to_owned(), json!(detail.into()));
        Self {
            result: if code == ActionCode::Cancelled {
                StepResult::Cancelled
            } else {
                StepResult::Failed
            },
            code: Some(code),
            outputs,
            undo_ref: None,
        }
    }
}

/// An effect that is about to be made: its inverse, what was there before, and what the
/// ownership manifest is told.
struct Planned {
    inverse: UndoAction,
    before: Option<BeforeState>,
    owned: (OwnedKind, String, OwnershipChange),
}

/// Why an effect was not made.
struct Failure {
    code: ActionCode,
    detail: String,
    /// Whether what it left is kept on purpose: a partial download, which the next attempt
    /// resumes (D-F04-28).
    keep: bool,
    /// Whether nothing of the effect began — the helper refused it, or nobody could be asked
    /// — so that its record is taken back without applying anything (D-F04-74).
    untouched: bool,
}

/// What an action is handed while it works.
struct Hands<'h> {
    recorder: &'h mut dyn Recorder,
    cancel: &'h Cancel,
    progress: &'h mut dyn Progress,
}

/// The output of a `reboot` action's `result` that says the run waits for a restart.
const WAITING: &str = "waiting";
/// The output that names the boot the run waits on.
const BOOT: &str = "boot";
/// The output of an action that waits after its own effect, naming the hook's undo record
/// (D-F04-111).
const HOOK_REF: &str = "hook_ref";
/// What the helper's ledger says of an installer whose exit code asked for a restart
/// (`fire_helper::RESTART_NEEDED`, which this crate does not link).
const RESTART_NEEDED: &str = "restart_needed";

/// Writes down how the person is asked for an administrator for action `n`: the
/// `elevation_requested` note, just before the launcher starts the program that asks (spec F04,
/// D-F04-148; spec F09, D-F09-111).
fn asked(
    journal: &mut dyn Recorder,
    n: u32,
    prompt: fire_types::ElevationPrompt,
) -> Result<(), String> {
    journal.note(
        object(&[
            (recorder::CODE, json!(fire_types::ELEVATION_REQUESTED)),
            (ACTION, json!(n)),
            ("prompt", json!(prompt.as_str())),
        ]),
        "The person is asked for an administrator for this action.",
    )
}

fn stopped(reason: String) -> Stopped {
    Stopped { reason }
}

/// Whether a run's wait is carried on by Fire's service or the controller rather than by a hook
/// in a person's profile (spec F19, D-F19-16, `AR-F04-F19-1`): the controller restarts the
/// machine, and no entry is made in any profile. The undo record of the wait still names the
/// hook, and removing it removes nothing.
fn by_service(waiting: &dyn Waiting) -> bool {
    waiting.restart_by() == Some(RestartBy::Controller)
}

fn object(pairs: &[(&str, serde_json::Value)]) -> Object {
    pairs
        .iter()
        .map(|(name, value)| ((*name).to_owned(), value.clone()))
        .collect()
}

/// Where the verified file of an artifact is, relative to the state root. A file the store
/// does not hold is a refusal: nothing stands in its place.
fn stored_in(dir: &StateDir, release: &Release, artifact: &KbRef) -> Result<String, Finding> {
    release
        .artifact(artifact.as_str())
        .and_then(|entry| path_of(dir, &entry.pin))
        .ok_or_else(|| {
            Finding::new(
                ActionCode::ParamUnresolved,
                "stored",
                format!("the store does not hold the verified file of `{artifact}`"),
            )
        })
}

/// Where the folder of the build whose main pin is `artifact` is, relative to the state root:
/// the folder the store laid out of the files the release states for it (D-F04-175), whichever
/// build of that pin it is. A folder the store does not hold whole is a refusal: nothing stands
/// in its place. So is more than one folder of builds of that pin: which one is meant is not
/// known, and another model's files are never handed over in its place.
fn folder_in(dir: &StateDir, release: &Release, artifact: &KbRef) -> Result<String, Finding> {
    let catalog = fire_store::catalog(release.models(), release.artifacts());
    let mut folders = fire_store::folders_of_build(dir, &catalog, artifact);
    match folders.len() {
        1 => Ok(folders.remove(0)),
        0 => Err(Finding::new(
            ActionCode::ParamUnresolved,
            "stored_folder",
            format!("the store does not hold the folder of the build `{artifact}`"),
        )),
        more => Err(Finding::new(
            ActionCode::ParamUnresolved,
            "stored_folder",
            format!(
                "the store holds {more} folders of builds whose main file is `{artifact}` ({}), \
                 and the main file alone does not say which one is meant",
                folders.join(", ")
            ),
        )),
    }
}

/// Every `stored` value as the `path` the store answers (D-F04-45), and every `stored_folder`
/// as the `path` of the folder it laid out (D-F04-175).
fn stored_paths(
    dir: &StateDir,
    release: &Release,
    values: &[ResolvedValue],
) -> Result<Vec<ResolvedValue>, Finding> {
    values
        .iter()
        .map(|value| match value {
            ResolvedValue::Stored { stored } => {
                stored_in(dir, release, stored).map(|path| ResolvedValue::Path { path })
            }
            ResolvedValue::StoredFolder { stored_folder } => {
                folder_in(dir, release, stored_folder).map(|path| ResolvedValue::Path { path })
            }
            // After its literal as much as whole (D-F04-172).
            ResolvedValue::Prefixed {
                prefix,
                then: JoinedValue::Stored { stored },
            } => stored_in(dir, release, stored).map(|path| ResolvedValue::Prefixed {
                prefix: prefix.clone(),
                then: JoinedValue::Path { path },
            }),
            ResolvedValue::Prefixed {
                prefix,
                then: JoinedValue::StoredFolder { stored_folder },
            } => folder_in(dir, release, stored_folder).map(|path| ResolvedValue::Prefixed {
                prefix: prefix.clone(),
                then: JoinedValue::Path { path },
            }),
            other => Ok(other.clone()),
        })
        .collect()
}

/// A service's specification as an instance is started from it: every stored file of its
/// arguments and its environment turned into the path the store answers, now that the file is
/// there (D-F04-45). It is what `register` writes into an instance's record, and what a trial
/// of a tuning starts the instance from (spec F06, D-F06-41). One the store does not hold is
/// a refusal: nothing stands in its place.
pub fn placed(
    dir: &StateDir,
    release: &Release,
    spec: &fire_types::service::ServiceSpec,
) -> Result<fire_types::service::ServiceSpec, Finding> {
    let mut spec = spec.clone();
    spec.exec.args = stored_paths(dir, release, &spec.exec.args)?;
    let (names, values): (Vec<String>, Vec<_>) = spec.exec.env.clone().into_iter().unzip();
    let values = stored_paths(dir, release, &values)?;
    spec.exec.env = names.into_iter().zip(values).collect();
    Ok(spec)
}

/// The executor of one run.
pub struct Executor<'a> {
    setup: Setup<'a>,
    store: Store<'a>,
    now: &'a mut dyn FactsNow,
    /// The bounds of the supervisor a call opens.
    engines: fire_engines::Limits,
    /// The run's own model endpoint, when the run has one.
    endpoint: Option<&'a dyn RunEndpoint>,
    /// Which state carries which action, and the run's own work in the states between.
    staging: Option<(Stages, &'a dyn InState)>,
    /// The way to `fire-helper`, when this build was given one (spec F04, D-F04-74).
    elevation: Option<Elevating<'a>>,
    /// The boot's identity and the resume hook, when this run may wait for a restart
    /// (D-F04-84).
    waiting: Option<&'a dyn Waiting>,
    /// The way to the person's own settings (D-F04-110).
    personal: Option<&'a dyn Personal>,
    /// Whether the actions carried now are a variant's own `rollback` steps, which an undo
    /// carries out (D-F04-132): every effect is made with no undo record and no ownership line
    /// of its own, and nothing waits for a restart.
    rolling_back: bool,
    /// The variants of the list that declare their own `rollback` steps, by recipe and id.
    rollbacks: Vec<(KbRef, String)>,
    /// The variants whose `rollback` record the run has written.
    rolled: Vec<(KbRef, String)>,
    /// The way to a container runtime, when this run was given one (D-F04-131).
    containers: Option<&'a dyn Containers>,
    /// The files found on this machine, and whether the root is the system's (D-F05-46).
    found: Option<(&'a [fire_store::Candidate], bool)>,
    /// The readings of free memory the supervisor checks a claim against, when this run was
    /// given them (spec F10, D-F10-140). `None`: the probe's.
    memory: Option<&'a dyn crate::FreeMemory>,
}

/// What the executor needs to hand an elevated action to the helper.
#[derive(Clone, Copy)]
struct Elevating<'a> {
    /// The way to the helper.
    through: &'a dyn Elevation,
    /// The release the list was resolved from, by its number under `kb/releases/`.
    release: u64,
    /// The values each recipe's parameters were resolved to, by the recipe's id: the helper
    /// makes the action again from them (D-F04-75, check 7).
    bindings: &'a BTreeMap<KbRef, Vec<Binding>>,
}

impl std::fmt::Debug for Executor<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Executor")
            .field("run", &self.setup.run)
            .finish_non_exhaustive()
    }
}

impl<'a> Executor<'a> {
    /// An executor over `setup`, reading the facts as they are now through `now`.
    pub fn new(setup: Setup<'a>, now: &'a mut dyn FactsNow) -> Self {
        Self {
            store: Store::new(setup.dir, setup.lock),
            setup,
            now,
            engines: fire_engines::Limits::default(),
            endpoint: None,
            staging: None,
            elevation: None,
            waiting: None,
            personal: None,
            rolling_back: false,
            rollbacks: Vec::new(),
            rolled: Vec::new(),
            containers: None,
            found: None,
            memory: None,
        }
    }

    /// The same executor, adopting a model from a file found on this machine where an action
    /// says so (spec F05, D-F05-46): `candidates` are the files the probe found, made whole, and
    /// `system_scope` whether the state root is the system's, where a found file is copied and
    /// never linked (D-F05-45). Without it such an action fails with `FOUND_FILE_CHANGED`, and
    /// nothing is downloaded in its place.
    #[must_use]
    pub fn with_found(
        mut self,
        candidates: &'a [fire_store::Candidate],
        system_scope: bool,
    ) -> Self {
        self.found = Some((candidates, system_scope));
        self
    }

    /// The same executor, pulling an image and running a container through `containers`,
    /// the runtime's own program (spec F04, D-F04-131). Without it a list holding either is not
    /// started.
    #[must_use]
    pub fn with_containers(mut self, containers: &'a dyn Containers) -> Self {
        self.containers = Some(containers);
        self
    }

    /// The same executor, whose supervisor reads free memory through `memory` before a start
    /// instead of the probe (spec F10, D-F10-140): the development stand-in of the operating
    /// system's readings, in a test.
    #[must_use]
    pub fn with_memory(mut self, memory: &'a dyn crate::FreeMemory) -> Self {
        self.memory = Some(memory);
        self
    }

    /// The same executor, setting what is in the person's own profile — class S2 — through
    /// `personal`, as the person (spec F04, D-F04-110). Without it a list holding one is not
    /// started.
    #[must_use]
    pub fn with_personal(mut self, personal: &'a dyn Personal) -> Self {
        self.personal = Some(personal);
        self
    }

    /// The same executor, able to wait for a restart: a `reboot` action records the boot and
    /// sets the resume hook through `waiting`, and a later call goes on once the boot is
    /// another (spec F04, D-F04-84). Without it a list holding one is not started.
    #[must_use]
    pub fn with_waiting(mut self, waiting: &'a dyn Waiting) -> Self {
        self.waiting = Some(waiting);
        self
    }

    /// The same executor, carrying the actions that need an administrator out through
    /// `through` — the helper — for the list resolved from release `release` with
    /// `bindings` (spec F04, D-F04-74). Without it, a list that holds one is not started.
    #[must_use]
    pub fn with_elevation(
        mut self,
        through: &'a dyn Elevation,
        release: u64,
        bindings: &'a BTreeMap<KbRef, Vec<Binding>>,
    ) -> Self {
        self.elevation = Some(Elevating {
            through,
            release,
            bindings,
        });
        self
    }

    /// The same executor, doing the run's own work of a state — the benchmark — when the
    /// list is about to leave the states before it (D-F09-68). `stages` is the run machine's
    /// rule of which state carries which action.
    #[must_use]
    pub fn with_states(mut self, stages: Stages, work: &'a dyn InState) -> Self {
        self.staging = Some((stages, work));
        self
    }

    /// The same executor, with the run's own model endpoint: it is told of every instance a
    /// start makes ready and every one that stops, and a check that a client of Fire would
    /// make is asked of it and not of the instance (spec F09, D-F09-56).
    #[must_use]
    pub fn with_endpoint(mut self, endpoint: &'a dyn RunEndpoint) -> Self {
        self.endpoint = Some(endpoint);
        self
    }

    /// The same executor, with other bounds for the supervisor it opens: how often a
    /// readiness probe is asked, how long a process is given to end.
    #[must_use]
    pub fn with_engine_limits(mut self, limits: fire_engines::Limits) -> Self {
        self.engines = limits;
        self
    }

    /// The inverses of this executor's effects, for F01's replay. `models` says what is done
    /// with a verified model: kept by default, removed when the undo was asked to.
    pub fn inverse(&self, models: Models) -> Inverse<'a> {
        let mut inverse = Inverse::new(self.setup.dir, self.setup.lock, models);
        if let Some(elevating) = self.elevation {
            inverse = inverse.with_elevation(elevating.through);
        }
        if let Some(waiting) = self.waiting {
            inverse = inverse.with_waiting(waiting);
        }
        if let Some(personal) = self.personal {
            inverse = inverse.with_personal(personal);
        }
        if let Some(containers) = self.containers {
            inverse = inverse.with_containers(containers);
        }
        inverse
    }

    /// Why `action` is not carried out against `grants`, before any record of it is written
    /// (D-F04-18, D-F04-19).
    fn refusal(&self, action: &Action, grants: &Grants) -> Option<(ActionCode, String)> {
        if grants.approval.is_none() {
            return Some((
                ActionCode::ConsentMissing,
                "the plan is not approved".to_owned(),
            ));
        }
        if action.safety() > grants.max_class {
            return Some((
                ActionCode::ClassNotAllowed,
                format!(
                    "the action is of class {}, above the {} that was approved",
                    action.safety().as_str(),
                    grants.max_class.as_str()
                ),
            ));
        }
        if let Some(flag) = action
            .consent()
            .iter()
            .find(|flag| !grants.consent.contains(flag))
        {
            return Some((
                ActionCode::ConsentMissing,
                format!("the action needs `{}`, which was not given", flag.as_str()),
            ));
        }
        let not_built = |what: &str| {
            Some((
                ActionCode::StepKindNotBuilt,
                format!("{what} is not carried out by this build"),
            ))
        };
        match action.body() {
            ActionBody::Benchmark { .. } => {
                not_built("a `benchmark` step: it needs a supervised service")
            }
            // Lingering is set as the person first, and through the helper only where the
            // system's policy refuses that (D-F04-142): either way will do.
            ActionBody::OsSetting {
                setting: OsSetting::Lingering,
                ..
            } => (self.personal.is_none() && self.elevation.is_none()).then(|| {
                (
                    ActionCode::ElevationUnavailable,
                    "lingering: this run was given no way to the person's own settings and none \
                     to `fire-helper`"
                        .to_owned(),
                )
            }),
            ActionBody::WriteFile {
                dest: WriteTarget::Config { .. },
                ..
            } => not_built("a file outside the state root"),
            ActionBody::Pkg { .. }
            | ActionBody::Installer { .. }
            | ActionBody::OsSetting { .. }
            | ActionBody::Firewall { .. }
                if self.elevation.is_none() =>
            {
                Some((
                    ActionCode::ElevationUnavailable,
                    "the action needs an administrator, and this run was given no way to \
                     `fire-helper`"
                        .to_owned(),
                ))
            }
            ActionBody::PullImage { .. } | ActionBody::Container { .. }
                if self.containers.is_none() =>
            {
                not_built("an image or a container: this run was given no way to a runtime")
            }
            body if crate::may_restart(body) && self.waiting.is_none() => {
                not_built("waiting for a restart: this run was given no way to set a resume hook")
            }
            // A setting in the person's own profile is theirs to change, not an
            // administrator's (D-F04-71): Fire makes it as the person (D-F04-110).
            ActionBody::OsSetting { .. }
                if action.safety() < fire_types::SafetyClass::S3 && self.personal.is_none() =>
            {
                not_built("a setting in the person's own profile: this run was given no way to it")
            }
            _ => None,
        }
    }

    /// Carries the approved list out, or carries on with it.
    ///
    /// Before the first action, and so on every resume: the list is compared with the digest
    /// the plan recorded (`ACTIONS_CHANGED`: nothing runs), and every action that is not done
    /// is checked against the grants and against what this build carries out — a run never
    /// starts a list it knows it cannot finish. Then the journal is folded (D-F04-27): an
    /// action whose last `result` says it worked is never run twice; one with a `step` line
    /// and no `result` is in doubt, its own undo record is applied and journalled, and it is
    /// run; a download in doubt is not reverted, because its partial is what a resume is for.
    /// The cancel flag is read between actions and inside every wait an action can sit in.
    pub fn run(
        &mut self,
        plan: &Approved<'_>,
        history: &History,
        recorder: &mut dyn Recorder,
        cancel: &Cancel,
        progress: &mut dyn Progress,
    ) -> RunEnd {
        if plan.digest != Some(&digest(plan.actions)) {
            return RunEnd::Refused {
                code: ActionCode::ActionsChanged,
                n: None,
                detail: "the action list is not the one the plan recorded".to_owned(),
            };
        }
        // A run that goes on from its files compares every digest of every folder it
        // unpacked (D-F04-33): an install that was damaged in between is found before
        // anything is started on it.
        if !history.journal.is_empty() {
            for action in plan.actions {
                if standing_of(history, action.n()) == Standing::Done
                    && self.unpacked_folder_changed(action)
                {
                    return RunEnd::Refused {
                        code: ActionCode::ManifestMismatch,
                        n: Some(action.n()),
                        detail: "the folder this run unpacked is not what was unpacked".to_owned(),
                    };
                }
            }
        }
        // A run that waits for a restart goes on only on another boot (D-F04-84).
        match self.waited(plan.actions, history, recorder) {
            Ok(Some(n)) => return RunEnd::WaitingRestart { n },
            Ok(None) => {}
            Err(reason) => return RunEnd::Stopped { reason },
        }
        // The variants that declare their own way back, and those whose record is written: one
        // `rollback` record per variant per run (D-F04-132).
        self.rollbacks = plan
            .actions
            .iter()
            .filter(|action| of_rollback(action))
            .filter_map(|action| {
                let variant = action.step().variant.clone()?;
                Some((action.step().recipe.clone(), variant))
            })
            .collect();
        self.rollbacks.dedup();
        self.rolled = history
            .undo
            .iter()
            .filter(|record| {
                !history.journal.iter().any(|line| {
                    line.kind == JournalKind::Undo
                        && line.undo_ref == Some(record.seq)
                        && line.result == Some(StepResult::Ok)
                })
            })
            .filter_map(rollback_of)
            .collect();
        let mut left = left_of(plan.actions, history);
        // The list is carried in the order of the run's states: an action of an earlier state
        // before any of a later one, in the list's own order within a state. A plan of several
        // slots lists each slot's checks of `VERIFY` right after its own steps (spec F09,
        // D-F09-98), and a run never goes back from `VERIFY` to `EXECUTE` (D-F09-131).
        if let Some((stages, _)) = self.staging {
            let at = |action: &Action| {
                let state = (stages.of)(action);
                stages
                    .order
                    .iter()
                    .position(|held| *held == state)
                    .unwrap_or(usize::MAX)
            };
            left.sort_by_key(|(action, _)| at(action));
        }
        for (action, _) in &left {
            if let Some((code, detail)) = self.refusal(action, plan.grants) {
                return RunEnd::Refused {
                    code,
                    n: Some(action.n()),
                    detail,
                };
            }
        }
        // The engines of this call. Nothing is opened until an action needs it, and whatever
        // was started is stopped before the call answers, whichever way it ends.
        let files = ReleaseOf(self.setup.release);
        let mut engines = Engines::new(
            self.setup.dir,
            self.setup.lock,
            &files,
            self.engines.clone(),
            history,
        )
        .telling(self.endpoint)
        .reaching(self.containers)
        .measuring(self.memory);
        let hands = Hands {
            recorder,
            cancel,
            progress,
        };
        let end = self.carry_out(plan, left, history, hands, &mut engines);
        engines.shutdown();
        end
    }

    /// Carries out what is left of the list, in order.
    fn carry_out(
        &mut self,
        plan: &Approved<'_>,
        left: Vec<(&Action, Standing)>,
        history: &History,
        mut hands: Hands<'_>,
        engines: &mut Engines<'_>,
    ) -> RunEnd {
        let mut worked: Vec<fire_types::RunState> = Vec::new();
        for (action, standing) in left {
            if hands.cancel.is_set() {
                return RunEnd::Cancelled { n: None };
            }
            // The run's own work of a state the list passes on its way to this action, or enters
            // with it: the work of a state comes before the state's own actions (spec F09,
            // D-F09-129).
            if let Some((stages, work)) = self.staging {
                let at = |state: fire_types::RunState| {
                    stages.order.iter().position(|held| *held == state)
                };
                let to = at((stages.of)(action));
                for state in work.states() {
                    if worked.contains(state) || at(*state).is_none() || at(*state) > to {
                        continue;
                    }
                    worked.push(*state);
                    let done = hands
                        .recorder
                        .enter(*state)
                        .and_then(|()| work.entered(*state, engines, hands.recorder, hands.cancel));
                    if let Err(reason) = done {
                        return RunEnd::Stopped { reason };
                    }
                    // The work of a state can be long — a tuning is — and a cancel during it
                    // ends the run before the next action, as one between two actions does.
                    if hands.cancel.is_set() {
                        return RunEnd::Cancelled { n: None };
                    }
                }
            }
            if let Standing::InDoubt(step) = standing
                && let Err(reason) = self.settle(action, step, history, hands.recorder, engines)
            {
                return RunEnd::Stopped { reason };
            }
            match self.carry(action, plan.grants, &mut hands, engines) {
                Err(stopped) => {
                    return RunEnd::Stopped {
                        reason: stopped.reason,
                    };
                }
                Ok(outcome) => match (outcome.result, outcome.code) {
                    (StepResult::Ok, _) if outcome.outputs.get(WAITING) == Some(&json!(true)) => {
                        return RunEnd::WaitingRestart { n: action.n() };
                    }
                    (StepResult::Ok | StepResult::Skipped, _) => {
                        if let Some((_, work)) = self.staging
                            && let Err(reason) = work.after(action, engines, hands.recorder)
                        {
                            return RunEnd::Stopped { reason };
                        }
                    }
                    (StepResult::Cancelled, _) => {
                        return RunEnd::Cancelled {
                            n: Some(action.n()),
                        };
                    }
                    (StepResult::Failed, code) => {
                        return RunEnd::Failed {
                            n: action.n(),
                            code: code.unwrap_or(ActionCode::WriteFailed),
                        };
                    }
                },
            }
        }
        RunEnd::Done
    }

    /// Reverts an action that was found in doubt: its own undo record, when it has one that
    /// no line reports as undone, is applied and journalled.
    fn settle(
        &mut self,
        action: &Action,
        step: u64,
        history: &History,
        recorder: &mut dyn Recorder,
        engines: &mut Engines<'_>,
    ) -> Result<(), String> {
        // What arrived of a download is kept across a kill: the action is run again and
        // asks only for the rest (D-F04-28). Its record stays open, and an undo applies it.
        if matches!(
            action.body(),
            ActionBody::Fetch { .. } | ActionBody::StoreModel { .. }
        ) {
            return Ok(());
        }
        // A variant's `rollback` record is written under the step of its first irreversible
        // action, and is the variant's: it is not this action's to take back (D-F04-132).
        let Some(record) = history
            .undo
            .iter()
            .find(|record| record.journal_seq == step && rollback_of(record).is_none())
        else {
            // A register makes its instance before its undo record can name it (D-F04-59):
            // one that stopped in between left an instance only its own record accounts for.
            if matches!(
                action.body(),
                ActionBody::Service {
                    op: ServiceOp::Register,
                    ..
                }
            ) {
                engines.sweep(self.setup.run, &history.undo)?;
            }
            return Ok(());
        };
        let undone = history.journal.iter().any(|line| {
            line.kind == JournalKind::Undo
                && line.undo_ref == Some(record.seq)
                && line.result == Some(StepResult::Ok)
        });
        if undone {
            return Ok(());
        }
        // The inverse of a service action goes through the supervisor of this call, which is
        // the one that would hold the instance's process.
        if let UndoAction::Service { operation, service } = &record.action {
            engines.inverse(*operation, *service)?;
        } else {
            self.inverse(Models::Remove).apply(record)?;
        }
        recorder.reverted(record)
    }

    /// Makes one effect in the order of D-F04-21: the undo record, the ownership line, then
    /// the effect. A failed effect is removed through its own inverse, and that is journalled
    /// (D-F04-28).
    fn effect(
        &mut self,
        action: &Action,
        step: u64,
        planned: Planned,
        hands: &mut Hands<'_>,
        make: &mut dyn FnMut(&mut Self, &mut Hands<'_>) -> Result<Object, Failure>,
    ) -> Result<End, Stopped> {
        // A variant's own `rollback` step has no undo of its own (D-F04-88): it is the way back,
        // and what it leaves when it fails is the undo's to report.
        if self.rolling_back {
            return Ok(match make(self, hands) {
                Ok(outputs) => End::ok(outputs, None),
                Err(failure) => End::failed(failure.code, failure.detail),
            });
        }
        // The variant's own way back is written before the first effect it would take back
        // (D-F04-132): an effect that is already in place never reaches here.
        let way_back = self.rollback_record(action, step, hands)?;
        let record = hands
            .recorder
            .undo(action, step, planned.inverse, planned.before)
            .map_err(stopped)?;
        let (kind, target, change) = planned.owned;
        hands
            .recorder
            .owned(kind, &target, change)
            .map_err(stopped)?;
        let failure = match make(self, hands) {
            Ok(outputs) => return Ok(End::ok(outputs, Some(record.seq))),
            Err(failure) => failure,
        };
        let mut end = End::failed(failure.code, failure.detail);
        if failure.keep {
            end.undo_ref = Some(record.seq);
            return Ok(end);
        }
        if failure.untouched {
            hands.recorder.reverted(&record).map_err(stopped)?;
            // Nothing of the effect began, so there is nothing the way back would take back
            // yet: its record is closed too, and the next attempt writes it again.
            if let Some(way_back) = way_back {
                hands.recorder.reverted(&way_back).map_err(stopped)?;
                self.rolled
                    .retain(|key| Some(key) != rollback_of(&way_back).as_ref());
            }
            return Ok(end);
        }
        match self.inverse(Models::Remove).apply(&record) {
            Ok(_) => hands.recorder.reverted(&record).map_err(stopped)?,
            Err(reason) => {
                // What could not be removed is still accounted for by its record.
                end.outputs.insert("left".to_owned(), json!(reason));
                end.undo_ref = Some(record.seq);
            }
        }
        Ok(end)
    }

    /// One action that needs an administrator, through the helper (D-F04-74): what it would
    /// change is read now as the user and written into its undo record; the request is
    /// written; the helper is asked, behind the system's prompt; its ledger says how it ended.
    fn elevated(
        &mut self,
        action: &Action,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let Some(elevating) = self.elevation else {
            return Ok(End::failed(
                ActionCode::ElevationUnavailable,
                "this run was given no way to `fire-helper`",
            ));
        };
        let body = action.body();
        let before = match elevating.through.before(body) {
            Ok(before) => before,
            Err(why) => return Ok(End::failed(ActionCode::CheckFailed, why)),
        };
        if elevated::in_place(body, before.as_ref()) {
            return Ok(End::already(object(&[("through", json!("helper"))])));
        }
        let mut artifacts = BTreeMap::new();
        for pin in elevated::pins_of(body) {
            let Some(pin) = self
                .setup
                .release
                .artifact(pin.as_str())
                .map(|entry| &entry.pin)
            else {
                return Ok(End::failed(
                    ActionCode::RecipeInvalid,
                    "the installer is not a pin of the release",
                ));
            };
            match self.store.verify(pin, hands.cancel.flag()) {
                Ok(Some(stored)) => {
                    artifacts.insert(pin.id.clone(), stored.path.clone());
                }
                _ => {
                    return Ok(End::failed(
                        ActionCode::ParamUnresolved,
                        "the installer is not in the store, verified",
                    ));
                }
            }
        }
        let bindings = elevating
            .bindings
            .get(&action.step().recipe)
            .map_or(&[][..], Vec::as_slice);
        let request = elevated::request(
            self.setup.dir.root(),
            self.setup.run,
            step,
            action,
            elevating.release,
            bindings,
            artifacts,
            before.clone(),
        );
        let (inverse, owned) = elevated::planned(body);
        let planned = Planned {
            inverse,
            before,
            owned,
        };
        let (dir, lock, run) = (self.setup.dir, self.setup.lock, self.setup.run);
        let n = action.n();
        // The run's memory could not say how the person is asked: nobody was asked, and the run
        // stops as for any write that failed (D-F04-148).
        let mut lost: Option<String> = None;
        let end = self.effect(action, step, planned, hands, &mut |_, hands| {
            let written = elevated::write_request(
                dir,
                lock,
                &elevated::request_path(run, step, false),
                &request,
            )
            .map_err(|why| Failure {
                code: ActionCode::WriteFailed,
                detail: why,
                keep: false,
                untouched: true,
            })?;
            // Said just before the launcher starts the program that asks (D-F04-148; spec F09,
            // D-F09-111): the `elevation_requested` note, after the four writes before it.
            let mut asking = |prompt: fire_types::ElevationPrompt| {
                asked(hands.recorder, n, prompt).inspect_err(|why| lost = Some(why.clone()))
            };
            elevated::outcome(elevating.through.ask(&written, run, step, &mut asking)).map_err(
                |(code, detail, began)| Failure {
                    code,
                    detail,
                    keep: false,
                    untouched: !began,
                },
            )
        })?;
        match lost {
            Some(reason) => Err(stopped(reason)),
            None => Ok(end),
        }
    }

    /// A setting in the person's own profile, made by Fire as the person (D-F04-110): the five
    /// writes of D-F04-21 around `Personal::set`, with `before` read now and `restore_setting`
    /// of class S2 as the inverse. A setting already at its value is in place.
    fn personally(
        &mut self,
        action: &Action,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let Some(personal) = self.personal else {
            return Ok(End::failed(
                ActionCode::StepKindNotBuilt,
                "this run was given no way to the person's own settings",
            ));
        };
        let body = action.body();
        let before = match personal.before(body) {
            Ok(before) => before,
            Err(why) => return Ok(End::failed(ActionCode::CheckFailed, why)),
        };
        if elevated::in_place(body, before.as_ref()) {
            return Ok(End::already(object(&[("through", json!("person"))])));
        }
        let (inverse, owned) = elevated::planned(body);
        let planned = Planned {
            inverse,
            before,
            owned,
        };
        self.effect(action, step, planned, hands, &mut |_, _| {
            personal
                .set(body)
                .map(|()| object(&[("through", json!("person"))]))
                .map_err(|why| Failure {
                    code: ActionCode::WriteFailed,
                    detail: why,
                    keep: false,
                    untouched: false,
                })
        })
    }

    /// A package, an installer or a setting (D-F04-80): lingering as the person first
    /// (D-F04-142), a setting of the person's own profile as the person (D-F04-110), everything
    /// else through the helper, and then the wait for a restart it may need (D-F04-111).
    fn system_wide(
        &mut self,
        action: &Action,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        match action.body() {
            ActionBody::OsSetting {
                setting: OsSetting::Lingering,
                ..
            } => self.linger(action, step, hands),
            ActionBody::OsSetting { .. } if action.safety() < fire_types::SafetyClass::S3 => {
                self.personally(action, step, hands)
            }
            _ => {
                let end = self.elevated(action, step, hands)?;
                self.restart_after(action, step, end, hands)
            }
        }
    }

    /// Lingering (D-F04-142): as the person first — `loginctl --no-ask-password enable-linger`,
    /// which asks nobody — with the undo record `restore_setting { linger }` whose `before` says
    /// `through: person`; only where that fails, as a system's policy that lets only an
    /// administrator change it does, through the helper behind the system's prompt, which reads
    /// the before-state again. On already is in place; a system that does not say whether the
    /// account lingers is `CHECK_FAILED`, and nothing is changed.
    fn linger(
        &mut self,
        action: &Action,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let body = action.body();
        if let Some(personal) = self.personal {
            let before = match personal.before(body) {
                Ok(before) => before,
                Err(why) => return Ok(End::failed(ActionCode::CheckFailed, why)),
            };
            if before.as_ref().and_then(|before| before.existed) == Some(true) {
                return Ok(End::already(object(&[("through", json!("person"))])));
            }
            let (inverse, owned) = elevated::planned(body);
            let planned = Planned {
                inverse,
                before: Some(BeforeState {
                    existed: Some(false),
                    value: Some(json!({ "through": "person" })),
                    ..BeforeState::default()
                }),
                owned,
            };
            let end = self.effect(action, step, planned, hands, &mut |_, _| {
                personal
                    .set(body)
                    .map(|()| object(&[("through", json!("person"))]))
                    .map_err(|why| Failure {
                        code: ActionCode::WriteFailed,
                        detail: why,
                        keep: false,
                        untouched: true,
                    })
            })?;
            if end.result == StepResult::Ok || self.elevation.is_none() {
                return Ok(end);
            }
        }
        self.elevated(action, step, hands)
    }

    /// After an elevated action that needs the machine to start again before it takes effect —
    /// an installer whose exit code asked for it, a kernel module's option — or a new sign-in —
    /// a group's member — the run waits (D-F04-111): the hook is set as an effect of the same
    /// action, with its own undo record `remove_hook`, and the action's `result` line says
    /// `waiting`, the boot, `until` and the hook's record (`hook_ref`).
    fn restart_after(
        &mut self,
        action: &Action,
        step: u64,
        mut end: End,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        // An undo does not wait for a restart: a rollback step that asks for one says so in
        // its result, and nothing is set (D-F04-132).
        if self.rolling_back {
            return Ok(end);
        }
        let until = match action.body() {
            ActionBody::OsSetting {
                setting: OsSetting::GroupMember,
                ..
            } => "sign_in",
            ActionBody::OsSetting {
                setting: OsSetting::KernelModuleOption | OsSetting::BootParam,
                ..
            } => "boot",
            ActionBody::Installer { .. }
                if end
                    .outputs
                    .get("helper")
                    .and_then(serde_json::Value::as_str)
                    == Some(RESTART_NEEDED) =>
            {
                "boot"
            }
            _ => return Ok(end),
        };
        if end.result != StepResult::Ok || end.outputs.get("already").is_some() {
            return Ok(end);
        }
        let Some(waiting) = self.waiting else {
            return Ok(end);
        };
        let boot = match waiting.boot() {
            Ok(boot) => boot,
            Err(why) => {
                end.outputs.insert("restart_needed".to_owned(), json!(true));
                end.outputs.insert("boot_unread".to_owned(), json!(why));
                return Ok(end);
            }
        };
        let run = self.setup.run;
        let record = hands
            .recorder
            .undo(action, step, UndoAction::RemoveHook { run_id: run }, None)
            .map_err(stopped)?;
        hands
            .recorder
            .owned(
                OwnedKind::Hook,
                &format!("resume/{run}"),
                OwnershipChange::Created,
            )
            .map_err(stopped)?;
        let hook = if by_service(waiting) {
            ResumeHook::Service
        } else {
            match waiting.set_hook(run) {
                Ok(true) => ResumeHook::Set,
                Ok(false) => ResumeHook::NotSet,
                Err(why) => {
                    // The hook is a convenience: the run waits all the same, and `fire setup`
                    // carries it on (D-F04-84).
                    end.outputs.insert("hook_error".to_owned(), json!(why));
                    ResumeHook::NotSet
                }
            }
        };
        for (name, value) in [
            ("restart_needed", json!(true)),
            (WAITING, json!(true)),
            (BOOT, json!(boot)),
            ("until", json!(until)),
            ("hook", json!(hook.as_str())),
            (HOOK_REF, json!(record.seq)),
        ] {
            end.outputs.insert(name.to_owned(), value);
        }
        if let Some(by) = waiting.restart_by() {
            end.outputs
                .insert("restart_by".to_owned(), json!(by.as_str()));
        }
        Ok(end)
    }

    /// A `reboot` action (D-F04-84): the boot it was carried out on is recorded, and the resume
    /// hook is set as its effect, with `remove_hook` as its inverse. The call then ends, and the
    /// run waits.
    fn reboot(
        &mut self,
        action: &Action,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let Some(waiting) = self.waiting else {
            return Ok(End::failed(
                ActionCode::StepKindNotBuilt,
                "this run was given no way to set a resume hook",
            ));
        };
        let boot = match waiting.boot() {
            Ok(boot) => boot,
            Err(why) => return Ok(End::failed(ActionCode::CheckFailed, why)),
        };
        let run = self.setup.run;
        // A new sign-in, where the recipe says so; the boot is what is compared either way
        // (D-F04-111, D-F04-140).
        let until = match action.body() {
            ActionBody::Reboot {
                until: Some(fire_types::recipe::RebootUntil::SignIn),
                ..
            } => "sign_in",
            _ => "boot",
        };
        let planned = Planned {
            inverse: UndoAction::RemoveHook { run_id: run },
            before: None,
            owned: (
                OwnedKind::Hook,
                format!("resume/{run}"),
                OwnershipChange::Created,
            ),
        };
        self.effect(action, step, planned, hands, &mut |_, _| {
            let hook = if by_service(waiting) {
                ResumeHook::Service
            } else if waiting.set_hook(run).map_err(|why| Failure {
                code: ActionCode::WriteFailed,
                detail: why,
                keep: false,
                untouched: true,
            })? {
                ResumeHook::Set
            } else {
                ResumeHook::NotSet
            };
            let mut outputs = object(&[
                (WAITING, json!(true)),
                (BOOT, json!(boot)),
                ("until", json!(until)),
                ("hook", json!(hook.as_str())),
            ]);
            if let Some(by) = waiting.restart_by() {
                outputs.insert("restart_by".to_owned(), json!(by.as_str()));
            }
            Ok(outputs)
        })
    }

    /// Whether the run still waits for a restart: the last `reboot` action that finished, and
    /// whose resume hook is not yet cleared. On the boot it recorded, the action's number; on
    /// another, the hook is cleared through its undo record, journalled, and the run goes on.
    fn waited(
        &self,
        actions: &[Action],
        history: &History,
        recorder: &mut dyn Recorder,
    ) -> Result<Option<u32>, String> {
        let Some(waiting) = self.waiting else {
            return Ok(None);
        };
        for action in actions.iter().rev() {
            if !crate::may_restart(action.body())
                || standing_of(history, action.n()) != Standing::Done
            {
                continue;
            }
            let ended = history.journal.iter().rev().find(|line| {
                line.kind == JournalKind::Result
                    && line.outputs.get(ACTION).and_then(serde_json::Value::as_u64)
                        == Some(u64::from(action.n()))
            });
            let Some(ended) = ended else { continue };
            if ended.outputs.get(WAITING) != Some(&json!(true)) {
                continue;
            }
            // A `reboot` action's hook is its own record; an action that waits after its
            // effect names the hook's (D-F04-111).
            let hook = ended
                .outputs
                .get(HOOK_REF)
                .and_then(serde_json::Value::as_u64)
                .or(ended.undo_ref);
            let Some(record) =
                hook.and_then(|seq| history.undo.iter().find(|record| record.seq == seq))
            else {
                continue;
            };
            let cleared = history.journal.iter().any(|line| {
                line.kind == JournalKind::Undo
                    && line.undo_ref == Some(record.seq)
                    && line.result == Some(StepResult::Ok)
            });
            if cleared {
                return Ok(None);
            }
            let waited_on = ended.outputs.get(BOOT).and_then(serde_json::Value::as_str);
            let now = waiting.boot()?;
            if waited_on.is_some_and(|waited_on| fire_types::facts::same_boot(waited_on, &now)) {
                return Ok(Some(action.n()));
            }
            // Restarted: the hook has done its work, and is cleared through its record.
            self.inverse(Models::Keep)
                .apply(record)
                .map_err(|why| format!("the resume hook could not be cleared: {why}"))?;
            recorder.reverted(record)?;
            return Ok(None);
        }
        Ok(None)
    }

    /// The place under the state root a recipe's path names.
    fn under(&self, relative: &str) -> Result<PathBuf, End> {
        let refused = || {
            End::failed(
                ActionCode::PathRefused,
                "the path is not one under Fire's roots",
            )
        };
        if path_refusal(relative).is_some() {
            return Err(refused());
        }
        RelPath::new(relative)
            .map(|path| path.under(self.setup.dir.root()))
            .map_err(|_| refused())
    }

    fn fetch(
        &mut self,
        action: &Action,
        pin: &ArtifactPin,
        step: u64,
        grants: &Grants,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let artifact = KbRef::from(pin.id.as_str());
        match self.store.verify(pin, hands.cancel.flag()) {
            Ok(Some(stored)) => {
                return Ok(End::already(object(&[
                    ("artifact", json!(artifact)),
                    ("path", json!(stored.path)),
                ])));
            }
            Err(error) if error.code == ActionCode::Cancelled => {
                return Ok(End::failed(ActionCode::Cancelled, error.detail));
            }
            // Not held, or held and no longer the pin's: it is fetched.
            Ok(None) | Err(_) => {}
        }
        let Some(place) = place_of(pin) else {
            return Ok(End::failed(
                ActionCode::RecipeInvalid,
                "the pin states no SHA-256",
            ));
        };
        let planned = Planned {
            inverse: UndoAction::RemoveArtifact {
                artifact: artifact.clone(),
            },
            before: None,
            owned: (OwnedKind::File, place, OwnershipChange::Created),
        };
        let n = action.n();
        self.effect(action, step, planned, hands, &mut |this, hands| {
            // What the download needs agreed is read once more, by the one function that
            // reads a pin for that, and handed to the store beside what was granted.
            let facts = download_facts(pin, this.setup.release, &*this.now.read());
            let mut report = |progress: fire_store::Progress<'_>| {
                hands.progress.bytes(n, progress.done, progress.total);
            };
            let fetched = this.store.fetch(
                &artifact,
                this.setup.release,
                &Consent {
                    facts: &facts,
                    grants,
                },
                &this.setup.via,
                &this.setup.fetch,
                &mut Watch {
                    progress: &mut report,
                    cancel: hands.cancel.flag(),
                },
            );
            match fetched {
                Ok(stored) => Ok(object(&[
                    ("artifact", json!(stored.artifact)),
                    ("path", json!(stored.path)),
                    ("bytes", json!(stored.bytes)),
                    ("sha256", json!(stored.sha256.as_str())),
                    ("fetched", json!(stored.fetched)),
                    ("source", json!(stored.source)),
                ])),
                Err(error) => Err(Failure {
                    code: error.code,
                    detail: error.detail,
                    keep: error.partial_bytes.is_some(),
                    untouched: false,
                }),
            }
        })
    }

    /// A model adopted from a file found on this machine in place of its download (spec F05,
    /// D-F05-45, D-F05-46). A pin the store already holds is answered as a fetch answers it.
    /// Otherwise the file is found again among the candidates by what the store remembers of it,
    /// in the store the plan named — and then read whole as it is brought in, whatever was
    /// remembered. Not found, or no longer the pin's: `FOUND_FILE_CHANGED`, and nothing is
    /// downloaded, since no consent was asked for a download.
    fn adopt(
        &mut self,
        action: &Action,
        pin: &ArtifactPin,
        found: &fire_types::FoundSource,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let artifact = KbRef::from(pin.id.as_str());
        match self.store.verify(pin, hands.cancel.flag()) {
            Ok(Some(stored)) => {
                return Ok(End::already(object(&[
                    ("artifact", json!(artifact)),
                    ("path", json!(stored.path)),
                ])));
            }
            Err(error) if error.code == ActionCode::Cancelled => {
                return Ok(End::failed(ActionCode::Cancelled, error.detail));
            }
            Ok(None) | Err(_) => {}
        }
        let Some(place) = place_of(pin) else {
            return Ok(End::failed(
                ActionCode::RecipeInvalid,
                "the pin states no SHA-256",
            ));
        };
        let changed = |why: &str| {
            End::failed(
                ActionCode::FoundFileChanged,
                format!("{why}; nothing was downloaded in its place"),
            )
        };
        let Some((candidates, system_scope)) = self.found else {
            return Ok(changed(
                "no file found on this machine was handed to this run",
            ));
        };
        let in_its_store: Vec<fire_store::Candidate> = candidates
            .iter()
            .filter(|candidate| candidate.store == found.store)
            .cloned()
            .collect();
        let Some(candidate) = fire_store::adoptable(self.setup.dir, pin, &in_its_store).cloned()
        else {
            return Ok(changed(
                "the file the plan adopts is no longer what was read of it",
            ));
        };
        let bring = if found.link {
            fire_store::Bring::for_found(system_scope, candidate.digest_named)
        } else {
            fire_store::Bring::Copy
        };
        let planned = Planned {
            inverse: UndoAction::RemoveArtifact {
                artifact: artifact.clone(),
            },
            before: None,
            owned: (OwnedKind::File, place, OwnershipChange::Created),
        };
        self.effect(action, step, planned, hands, &mut |this, hands| {
            match this
                .store
                .adopt(pin, &candidate.path, bring, hands.cancel.flag())
            {
                Ok(stored) => Ok(object(&[
                    ("artifact", json!(stored.artifact)),
                    ("path", json!(stored.path)),
                    ("bytes", json!(stored.bytes)),
                    ("sha256", json!(stored.sha256.as_str())),
                    ("fetched", json!(stored.fetched)),
                    ("source", json!(stored.source)),
                ])),
                // Read as it was brought in, it is not the pin's (D-F05-46). A file whose size,
                // times or identity are no longer what the plan saw changed since: the plan
                // adopted another file. One that is still as it was read, and whose bytes do not
                // hash to the remembered digest, kept its metadata and lost its bytes: the
                // remembered digest is stale, and the store's own refusal says so.
                Err(error)
                    if matches!(
                        error.code,
                        ActionCode::SizeMismatch | ActionCode::DigestMismatch
                    ) =>
                {
                    let still_as_read = fire_store::adoptable(
                        this.setup.dir,
                        pin,
                        std::slice::from_ref(&candidate),
                    )
                    .is_some();
                    Err(Failure {
                        code: if still_as_read {
                            error.code
                        } else {
                            ActionCode::FoundFileChanged
                        },
                        detail: format!("{}; nothing was downloaded in its place", error.detail),
                        keep: false,
                        untouched: false,
                    })
                }
                Err(error) => Err(Failure {
                    code: error.code,
                    detail: error.detail,
                    keep: false,
                    untouched: false,
                }),
            }
        })
    }

    /// Whether `action` is an unpack whose folder is no longer what it unpacked: its manifest
    /// names other archives, or lays them out another way, or a file it lists is not as it was
    /// (D-F04-33). An action of another kind, and a destination that cannot be placed, are not.
    fn unpacked_folder_changed(&self, action: &Action) -> bool {
        let ActionBody::Unpack {
            pin,
            also,
            also_into,
            over,
            drop_top_folder,
            dest,
        } = action.body()
        else {
            return false;
        };
        let Ok(place) = self.under(dest) else {
            return false;
        };
        !matches!(
            unpack::standing_laid(
                &place,
                &archives_of(pin, also, over),
                &layout_of(also_into.as_deref(), over, *drop_top_folder)
            ),
            Unpacked::InPlace { .. }
        )
    }

    fn unpack(
        &mut self,
        action: &Action,
        archives: (&[&ArtifactPin], unpack::Layout<'_>),
        dest: &str,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let (pins, layout) = archives;
        let (target, temp) = match (self.under(dest), self.under(&temp_of(dest))) {
            (Ok(target), Ok(temp)) => (target, temp),
            (Err(end), _) | (_, Err(end)) => return Ok(end),
        };
        match unpack::standing_laid(&target, pins, &layout) {
            Unpacked::InPlace { files } => {
                return Ok(End::already(object(&[
                    ("dest", json!(dest)),
                    ("files", json!(files)),
                ])));
            }
            // This unpack's folder with an entry changed: refused, naming it, and nothing is
            // written over it (D-F04-185).
            Unpacked::Changed { detail } => {
                return Ok(End::failed(
                    ActionCode::ManifestMismatch,
                    format!("the destination holds this archive's unpack, and {detail}"),
                ));
            }
            // Nothing is written down as ours to remove: it is not ours.
            Unpacked::Foreign => {
                return Ok(End::failed(
                    ActionCode::DestExists,
                    "the destination exists and no manifest proves it holds this archive",
                ));
            }
            Unpacked::Absent => {}
        }
        // Every archive from the store, in the order they are unpacked (D-F04-106).
        let mut archives = Vec::with_capacity(pins.len());
        for pin in pins {
            let Some(archive) = path_of(self.setup.dir, pin) else {
                return Ok(End::failed(
                    ActionCode::ParamUnresolved,
                    format!("the archive `{}` is not in the store", pin.id),
                ));
            };
            archives.push((self.setup.dir.root().join(archive), *pin));
        }
        let planned = Planned {
            inverse: UndoAction::RemovePath {
                path: dest.to_owned(),
                kind: PathKind::Dir,
            },
            before: None,
            owned: (OwnedKind::Dir, dest.to_owned(), OwnershipChange::Created),
        };
        let n = action.n();
        self.effect(action, step, planned, hands, &mut |this, hands| {
            let unpacked = unpack::unpack_laid(
                &archives,
                &layout,
                &target,
                &temp,
                &this.setup.limits,
                hands.cancel,
                &mut |done| hands.progress.entries(n, done),
            );
            match unpacked {
                Ok(manifest) => Ok(object(&[
                    ("dest", json!(dest)),
                    ("files", json!(manifest.files.len())),
                    (
                        "bytes",
                        json!(manifest.files.iter().map(|file| file.bytes).sum::<u64>()),
                    ),
                ])),
                Err(refusal) => Err(Failure {
                    code: refusal.code,
                    detail: refusal.detail,
                    keep: false,
                    untouched: false,
                }),
            }
        })
    }

    /// What a value is as text in a file: a path is the place on this machine, with forward
    /// slashes; a stored file is where the store verified it.
    fn place(&self, value: &ParamValue) -> Result<String, Finding> {
        let root = self.setup.dir.root().to_string_lossy().replace('\\', "/");
        match value {
            ParamValue::Enum(text) => Ok(text.clone()),
            ParamValue::Int(number) => Ok(number.to_string()),
            ParamValue::Bool(flag) => Ok(flag.to_string()),
            ParamValue::ModelId(id) | ParamValue::Artifact(id) => Ok(id.as_str().to_owned()),
            ParamValue::FirePath(relative) => match path_refusal(relative) {
                None => Ok(format!("{root}/{relative}")),
                Some(_) => Err(Finding::new(
                    ActionCode::PathRefused,
                    "values",
                    "a path is not one under Fire's roots",
                )),
            },
            ParamValue::ModelFile(artifact) => self
                .stored(artifact)
                .map(|relative| format!("{root}/{relative}")),
            ParamValue::ModelFolder(artifact) => self
                .stored_folder(artifact)
                .map(|relative| format!("{root}/{relative}")),
            ParamValue::Port | ParamValue::Service(_) => Err(Finding::invalid(
                "values",
                "a value only a start has cannot be written to a file",
            )),
        }
    }

    /// Where the verified file of an artifact is, relative to the state root. A file the
    /// store does not hold is a refusal: nothing stands in its place.
    fn stored(&self, artifact: &KbRef) -> Result<String, Finding> {
        stored_in(self.setup.dir, self.setup.release, artifact)
    }

    /// Where the folder of a build is, relative to the state root, by the build's main pin
    /// (D-F04-175). A folder the store does not hold whole is a refusal.
    fn stored_folder(&self, artifact: &KbRef) -> Result<String, Finding> {
        folder_in(self.setup.dir, self.setup.release, artifact)
    }

    /// The built-in `store/model_folder` (D-F04-175): in place when the store holds the folder
    /// whole, and then nothing is recorded; refused before any record when a file of a folder
    /// in place is no longer what its pin states — it is not laid out over, and not removed as
    /// if this action had made it; otherwise the five writes around the lay-out, with
    /// `remove_model_folder` as the inverse. It fetches nothing: a file of the build the store
    /// does not hold is `PARAM_UNRESOLVED`, and nothing stands in the folder's place.
    fn model_folder(
        &mut self,
        action: &Action,
        (model, artifact, files): (&KbRef, &KbRef, &[fire_types::CatalogFolderFile]),
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let Some(id) = fire_store::folder_id(files) else {
            return Ok(End::failed(
                ActionCode::RecipeInvalid,
                "the build states no folder",
            ));
        };
        match fire_store::folder_standing(self.setup.dir, files) {
            Ok(Some(path)) => {
                return Ok(End::already(object(&[
                    ("artifact", json!(artifact)),
                    ("path", json!(path)),
                    ("files", json!(files.len())),
                ])));
            }
            Ok(None) => {}
            Err(error) => return Ok(End::failed(error.code, error.detail)),
        }
        let planned = Planned {
            inverse: UndoAction::RemoveModelFolder {
                artifact: artifact.clone(),
                folder: id.clone(),
            },
            before: None,
            owned: (
                OwnedKind::Dir,
                fire_store::folder_place(&id),
                OwnershipChange::Created,
            ),
        };
        self.effect(action, step, planned, hands, &mut |this, hands| {
            let failed = |code, detail: String| Failure {
                code,
                detail,
                keep: false,
                untouched: false,
            };
            match this
                .store
                .lay_out_files(model, artifact, files, hands.cancel.flag())
            {
                Ok(Some(laid)) => Ok(object(&[
                    ("artifact", json!(artifact)),
                    ("path", json!(laid.path)),
                    ("files", json!(laid.files)),
                    ("copied", json!(laid.copied)),
                ])),
                Ok(None) => Err(failed(
                    ActionCode::ParamUnresolved,
                    format!("a file of the build `{artifact}` is not in the store"),
                )),
                Err(error) => Err(failed(error.code, error.detail)),
            }
        })
    }

    /// A value of a program's arguments or environment as the text the program is given: a
    /// path is the place on this machine, with this system's separators (D-F04-13); the
    /// stored file of an artifact is where the store verified it (D-F04-45).
    fn text(&self, value: &ResolvedValue) -> Result<String, Finding> {
        let here = |relative: &str| {
            RelPath::new(relative)
                .map(|path| {
                    path.under(self.setup.dir.root())
                        .to_string_lossy()
                        .into_owned()
                })
                .map_err(|_| {
                    Finding::new(
                        ActionCode::PathRefused,
                        "args",
                        "a path is not one under the state root",
                    )
                })
        };
        // A value after a literal is the literal and then the value, as one text (D-F04-172).
        let (prefix, whole) = value.split();
        let text = match whole {
            Whole::Text(text) => text.to_owned(),
            Whole::Path(path) => here(path)?,
            Whole::Stored(stored) => here(&self.stored(stored)?)?,
            Whole::StoredFolder(build) => here(&self.stored_folder(build)?)?,
            Whole::Late(_) => {
                return Err(Finding::invalid(
                    "args",
                    "a value only a service's start has cannot be given to a program a step runs",
                ));
            }
        };
        Ok(format!("{prefix}{text}"))
    }

    /// Starts the program of a `run` action, waits for it and ends it with the step
    /// (D-F04-33). `step` is the number of the action's `step` line.
    fn program(&self, body: &ActionBody, step: u64, cancel: &Cancel) -> End {
        let ActionBody::Run {
            bin,
            args,
            env,
            timeout_s,
            expect,
            ..
        } = body
        else {
            return End::failed(ActionCode::StepKindNotBuilt, "not a `run` action");
        };
        if path_refusal(bin).is_some() {
            return End::failed(
                ActionCode::PathRefused,
                "the program's path is not one under Fire's roots",
            );
        }
        let texts = args
            .iter()
            .map(|value| self.text(value))
            .collect::<Result<Vec<_>, _>>()
            .and_then(|args| {
                env.iter()
                    .map(|(name, value)| self.text(value).map(|text| (name.clone(), text)))
                    .collect::<Result<BTreeMap<_, _>, _>>()
                    .map(|env| (args, env))
            });
        // What the values name under the state root, as the paths the program is handed (spec
        // F19, D-F19-80). A value that is not one was refused above.
        let handed = if texts.is_ok() {
            self.handed(args, env)
        } else {
            Vec::new()
        };
        let (args, env) = match texts {
            Ok(texts) => texts,
            Err(finding) => return End::failed(finding.code, finding.detail),
        };
        // A step that states no time gets the bound of the mechanism, never "no bound".
        let seconds = timeout_s.unwrap_or(self.setup.limits.run_timeout_default_s);
        let ended = run::run(
            &run::Place {
                dir: self.setup.dir,
                lock: self.setup.lock,
                run: self.setup.run,
                step,
            },
            &run::Program {
                bin,
                args,
                env,
                timeout: Duration::from_secs(u64::from(seconds)),
                expect: expect.as_ref(),
                confine: run::Confine::Step,
                keep_folder: false,
                reads: Vec::new(),
                handed,
            },
            &self.setup.limits,
            cancel,
        );
        let mut end = match ended.code {
            None => End::ok(Object::new(), None),
            Some(code) => End::failed(code, ended.detail),
        };
        end.outputs.extend(ended.outputs);
        end
    }

    /// What a program's values name under the state root, each once: the paths it is handed
    /// (spec F19, D-F19-80), a stored file and a stored folder as the paths the store answers.
    fn handed(
        &self,
        args: &[ResolvedValue],
        env: &BTreeMap<String, ResolvedValue>,
    ) -> Vec<RelPath> {
        let mut handed: Vec<RelPath> = Vec::new();
        for value in args.iter().chain(env.values()) {
            let named = match value.split().1 {
                Whole::Path(path) => Some(path.to_owned()),
                Whole::Stored(stored) => self.stored(stored).ok(),
                // A stored folder is handed as a path under the root, as a stored file is.
                Whole::StoredFolder(build) => self.stored_folder(build).ok(),
                Whole::Text(_) | Whole::Late(_) => None,
            };
            if let Some(path) = named.and_then(|path| RelPath::new(&path).ok())
                && !handed.contains(&path)
            {
                handed.push(path);
            }
        }
        handed
    }

    /// Replaces every `stored` value with the `path` the store answers, just before the
    /// action that needs it (D-F04-45). A `stored` the store does not hold is
    /// `PARAM_UNRESOLVED`: the action is not carried out with something else in its place.
    pub fn stored_paths(&self, values: &[ResolvedValue]) -> Result<Vec<ResolvedValue>, Finding> {
        stored_paths(self.setup.dir, self.setup.release, values)
    }

    /// A link to a model's stored file (D-F04-130): refused before any record when the store
    /// does not hold the file or, on Windows, when the two are on different volumes; in place
    /// when it is already there and names the same file; otherwise the five writes, with the
    /// undo record `remove_link`.
    fn link(
        &mut self,
        action: &Action,
        model: &KbRef,
        into: &str,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let stored = match self.stored(model) {
            Ok(stored) => stored,
            Err(finding) => return Ok(End::failed(finding.code, finding.detail)),
        };
        let target = match self.under(into) {
            Ok(target) => target,
            Err(end) => return Ok(end),
        };
        let source = self.setup.dir.root().join(&stored);
        if !link::one_volume(&source, &target) {
            let mut end = End::failed(
                ActionCode::WriteFailed,
                "the link and the model's file are on different volumes, and Windows links a file \
                 only within one",
            );
            end.outputs.insert("why".to_owned(), json!("cross_volume"));
            return Ok(end);
        }
        match link::standing(&source, &target) {
            link::Standing::Same => {
                return Ok(End::already(object(&[("into", json!(into))])));
            }
            link::Standing::Other => {
                return Ok(End::failed(
                    ActionCode::DestExists,
                    "something other than this link is already where it goes",
                ));
            }
            link::Standing::Absent => {}
        }
        let planned = Planned {
            inverse: UndoAction::RemoveLink {
                path: into.to_owned(),
                artifact: Some(model.clone()),
            },
            before: None,
            owned: (OwnedKind::Link, into.to_owned(), OwnershipChange::Created),
        };
        let outputs = object(&[("into", json!(into)), ("kind", json!(link::KIND))]);
        self.effect(action, step, planned, hands, &mut |_, _| {
            link::make(&source, &target)
                .map(|()| outputs.clone())
                .map_err(|error| Failure {
                    code: ActionCode::WriteFailed,
                    detail: error.kind().to_string(),
                    keep: false,
                    untouched: false,
                })
        })
    }

    /// The `fetch` of an image (D-F04-131): in place when the runtime holds the pin's digest;
    /// otherwise the five writes around a pull by digest, with `remove_image` as the inverse and
    /// the runtime and the reference in `before`. The digest the runtime holds after the pull
    /// must be the pin's: another is `DIGEST_MISMATCH`, and the image is removed again through
    /// its record.
    fn pull_image(
        &mut self,
        action: &Action,
        (runtime, pin): (fire_types::ContainerRuntime, &ArtifactPin),
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let Some(containers) = self.containers else {
            return Ok(End::failed(
                ActionCode::StepKindNotBuilt,
                "this run was given no way to a container runtime",
            ));
        };
        let (reference, digest) = match container::reference(pin) {
            Ok(found) => found,
            Err(why) => return Ok(End::failed(ActionCode::RecipeInvalid, why)),
        };
        let word = container::word_of(runtime);
        let outputs = object(&[("artifact", json!(pin.id)), ("runtime", json!(word))]);
        match containers.holds(runtime, &reference) {
            Ok(Some(held)) if held == digest => return Ok(End::already(outputs)),
            Ok(_) => {}
            Err(why) => return Ok(End::failed(ActionCode::CheckFailed, why)),
        }
        let planned = Planned {
            inverse: UndoAction::RemoveImage {
                image: KbRef::from(pin.id.as_str()),
            },
            before: Some(BeforeState {
                existed: Some(false),
                value: Some(json!({ "runtime": word, "reference": reference })),
                ..BeforeState::default()
            }),
            owned: (
                OwnedKind::Image,
                reference.clone(),
                OwnershipChange::Created,
            ),
        };
        self.effect(action, step, planned, hands, &mut |_, _| {
            let failure = |code, detail: String| Failure {
                code,
                detail,
                keep: false,
                untouched: false,
            };
            containers.pull(runtime, &reference).map_err(|why| {
                failure(
                    ActionCode::ExitUnexpected,
                    format!("the runtime did not pull the image: {why}"),
                )
            })?;
            match containers.holds(runtime, &reference) {
                Ok(Some(held)) if held == digest => Ok(outputs.clone()),
                Ok(_) => Err(failure(
                    ActionCode::DigestMismatch,
                    "the runtime holds another image than the one the pin's digest names"
                        .to_owned(),
                )),
                Err(why) => Err(failure(ActionCode::CheckFailed, why)),
            }
        })
    }

    /// A `container` (D-F04-131): the image must be in the runtime's store by the pin's digest
    /// (its `fetch` comes first); the argument array of D-F04-87, every value as text as a `run`
    /// step's are; the run watched until it ends, its time is up or the run is cancelled; what it
    /// wrote judged as a `run` step's output is. One that is removed when it ends records nothing;
    /// one that is kept is the effect, with `remove_container` as its inverse, and is in place
    /// when a container of that name was made from that image.
    fn container(
        &mut self,
        action: &Action,
        body: &ActionBody,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let ActionBody::Container {
            runtime,
            image,
            remove,
            expect,
            ..
        } = body
        else {
            return Ok(End::failed(
                ActionCode::StepKindNotBuilt,
                "not a `container` action",
            ));
        };
        let Some(containers) = self.containers else {
            return Ok(End::failed(
                ActionCode::StepKindNotBuilt,
                "this run was given no way to a container runtime",
            ));
        };
        let runtime = *runtime;
        let (reference, digest) = match container::reference(image) {
            Ok(found) => found,
            Err(why) => return Ok(End::failed(ActionCode::RecipeInvalid, why)),
        };
        let name = container::name_of(self.setup.run, action.n());
        if let Some(end) =
            container::standing(containers, runtime, (&reference, &digest), &name, *remove)
        {
            return Ok(end);
        }
        // At a system root the container runs as the engines' account, once its folders are
        // shared or the account's own (spec F19, D-F19-75).
        let account = match self.container_account(body) {
            Ok(account) => account,
            Err(end) => return Ok(end),
        };
        let arguments = match self.container_arguments(body, &name, &reference, account.as_ref()) {
            Ok(arguments) => arguments,
            Err(finding) => {
                // Nothing is started: what the account was given is given back at once.
                let _ = account.as_ref().map(mounts_given_back);
                return Ok(End::failed(finding.code, finding.detail));
            }
        };
        // Whether the container was watched to its end, and its folders given back with it.
        let watched = std::cell::Cell::new(false);
        let ended = |watch: &container::Watch<'_>, cancel: &Cancel| {
            watched.set(true);
            container_ended(watch, cancel, account.as_ref())
        };
        let place = run::Place {
            dir: self.setup.dir,
            lock: self.setup.lock,
            run: self.setup.run,
            step,
        };
        let watch = container::Watch {
            containers,
            runtime,
            name: &name,
            arguments: &arguments,
            seconds: self.setup.limits.run_timeout_default_s,
            place: &place,
            expect: expect.as_ref(),
            limits: self.setup.limits,
        };
        if *remove {
            // Nothing is kept, so nothing is recorded: the container is removed once it ended,
            // however it ended, and a container that could not be is said.
            let mut end = ended(&watch, hands.cancel);
            if let Err(why) = containers.remove(runtime, &name) {
                end.outputs.insert("left".to_owned(), json!(why));
            }
            return Ok(end);
        }
        let planned = Planned {
            inverse: UndoAction::RemoveContainer { name: name.clone() },
            before: Some(BeforeState {
                existed: Some(false),
                value: Some(json!({ "runtime": container::word_of(runtime) })),
                ..BeforeState::default()
            }),
            owned: (OwnedKind::Container, name.clone(), OwnershipChange::Created),
        };
        let outcome = self.effect(action, step, planned, hands, &mut |_, hands| {
            let end = ended(&watch, hands.cancel);
            match end.code {
                None => Ok(end.outputs),
                Some(code) => Err(Failure {
                    code,
                    detail: end
                        .outputs
                        .get("detail")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_else(|| code.sentence())
                        .to_owned(),
                    keep: false,
                    untouched: false,
                }),
            }
        });
        // An effect that was stopped before its container was started gives the folders back
        // all the same (spec F19, D-F19-75).
        if !watched.get() {
            let _ = account.as_ref().map(mounts_given_back);
        }
        outcome
    }

    /// The engines' account for a `container` step at a system root (spec F19, D-F19-75): the
    /// folders the step only reads shared, the ones it may write made and the account's own.
    /// `None`: user scope, no account, or one that gives a child no other user. `Err`: the
    /// step's end — the account could not be read, or a folder could not be given.
    fn container_account(
        &self,
        body: &ActionBody,
    ) -> Result<Option<fire_engines::StepAccount<'static>>, End> {
        let ActionBody::Container { volumes, .. } = body else {
            return Ok(None);
        };
        let mut writable = Vec::new();
        let mut reads = Vec::new();
        for mount in volumes {
            let Ok(folder) = fire_state::RelPath::new(&mount.source) else {
                return Err(End::failed(
                    ActionCode::PathRefused,
                    "a folder of the step is not one under the state root",
                ));
            };
            if mount.read_only {
                reads.push(folder);
            } else {
                writable.push(folder);
            }
        }
        fire_engines::StepAccount::for_mounts(self.setup.dir, self.setup.lock, &writable, &reads)
            .map_err(|error| {
                End::failed(
                    ActionCode::SpawnRefused,
                    format!("the engines' account could not be given the step's folders: {error}"),
                )
            })
    }

    /// The argument array a container is started with: every value of the action as the text a
    /// `run` step's program is given, every folder at its place on this machine (D-F04-131); as
    /// `account`, its user and its device groups (spec F19, D-F19-75).
    fn container_arguments(
        &self,
        body: &ActionBody,
        name: &str,
        reference: &str,
        account: Option<&fire_engines::StepAccount<'_>>,
    ) -> Result<Vec<String>, Finding> {
        let ActionBody::Container {
            runtime,
            args,
            env,
            ports,
            volumes,
            devices,
            gpus,
            ..
        } = body
        else {
            return Err(Finding::new(
                ActionCode::StepKindNotBuilt,
                "body",
                "not a `container` action",
            ));
        };
        let args = args
            .iter()
            .map(|value| self.text(value))
            .collect::<Result<Vec<_>, _>>()?;
        let env = env
            .iter()
            .map(|(name, value)| self.text(value).map(|text| (name.clone(), text)))
            .collect::<Result<BTreeMap<_, _>, _>>()?;
        let volumes = volumes
            .iter()
            .map(|mount| {
                self.text(&ResolvedValue::Path {
                    path: mount.source.clone(),
                })
                .map(|source| container::Volume {
                    source,
                    target: mount.target.clone(),
                    read_only: mount.read_only,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        let user = account.and_then(fire_engines::StepAccount::user);
        let groups = account
            .map(fire_engines::StepAccount::group_ids)
            .unwrap_or_default();
        Ok(container::arguments(&container::Spec {
            runtime: *runtime,
            name,
            labels: vec![(container::RUN_LABEL.to_owned(), self.setup.run.to_string())],
            reference,
            ports,
            volumes,
            devices,
            gpus: *gpus,
            // A `container` step states no shared memory: only a service's definition does
            // (spec F10, D-F10-124).
            shm_mib: None,
            env,
            // Nor has it a secret: only a start of a service makes one (spec F10, D-F10-13).
            secrets: Vec::new(),
            args,
            user: user.as_deref(),
            groups: &groups,
        }))
    }

    fn write_file(
        &mut self,
        action: &Action,
        (template, values): (&str, &BTreeMap<String, ParamValue>),
        relative: &str,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<End, Stopped> {
        let refused = |error: &std::io::Error| {
            let full = matches!(
                error.kind(),
                std::io::ErrorKind::StorageFull | std::io::ErrorKind::QuotaExceeded
            );
            let code = if full {
                ActionCode::DiskFull
            } else {
                ActionCode::WriteFailed
            };
            End::failed(code, error.kind().to_string())
        };
        let target = match self.under(relative) {
            Ok(target) => target,
            Err(end) => return Ok(end),
        };
        let Some(text) = self.setup.release.file(template) else {
            return Ok(End::failed(
                ActionCode::RecipeInvalid,
                "the template is not a file of the release",
            ));
        };
        let rendered = match write::render(text, values, &|value| self.place(value)) {
            Ok(rendered) => rendered,
            Err(finding) => return Ok(End::failed(finding.code, finding.detail)),
        };
        let was = match fs::read(&target) {
            Ok(bytes) => Some(bytes),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Ok(refused(&error)),
        };
        if was.as_deref() == Some(rendered.as_slice()) {
            return Ok(End::already(object(&[("dest", json!(relative))])));
        }
        // What was there is copied before the record that names the copy is written.
        let mut before = BeforeState {
            existed: Some(was.is_some()),
            ..BeforeState::default()
        };
        if let Some(bytes) = &was {
            let copy = backup_of(self.setup.run, hands.recorder.next_undo());
            let place = self.setup.dir.root().join(&copy);
            let copied = place
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| {
                    write_atomic(&place, bytes, AtomicOptions::default())
                        .map_err(std::io::Error::other)
                });
            if let Err(error) = copied {
                return Ok(refused(&error));
            }
            before.sha256 = Some(sha256_hex(bytes));
            before.backup_path = Some(copy);
        }
        let change = if was.is_some() {
            OwnershipChange::Changed
        } else {
            OwnershipChange::Created
        };
        let planned = Planned {
            inverse: UndoAction::RestoreFile {
                path: relative.to_owned(),
            },
            before: Some(before),
            owned: (OwnedKind::File, relative.to_owned(), change),
        };
        self.effect(action, step, planned, hands, &mut |_, _| {
            let written = target
                .parent()
                .map_or(Ok(()), fs::create_dir_all)
                .and_then(|()| {
                    write_atomic(&target, &rendered, AtomicOptions::default())
                        .map_err(std::io::Error::other)
                });
            match written {
                Ok(()) => Ok(object(&[
                    ("dest", json!(relative)),
                    ("bytes", json!(rendered.len())),
                    ("sha256", json!(sha256_hex(&rendered))),
                ])),
                Err(_) => Err(Failure {
                    code: ActionCode::WriteFailed,
                    detail: "the file could not be replaced".to_owned(),
                    keep: false,
                    untouched: false,
                }),
            }
        })
    }

    /// A condition over the facts as they are now (D-F04-36).
    fn probe(&mut self, expect: &Predicate) -> End {
        let outcome = evaluate(expect, &*self.now.read(), &Context::default());
        if outcome.holds() {
            return End::ok(Object::new(), None);
        }
        let mut end = End::failed(ActionCode::CheckFailed, "the condition does not hold now");
        if !outcome.unknown.is_empty() {
            // A fact that is not reported is said, not taken for a "no".
            end.outputs
                .insert("unknown".to_owned(), json!(outcome.unknown));
        }
        end
    }

    /// Reads a condition until it holds, the time is up, or the run is cancelled.
    fn wait(&mut self, until: &Predicate, timeout_s: u32, cancel: &Cancel) -> End {
        let started = Instant::now();
        let limit = Duration::from_secs(u64::from(timeout_s));
        loop {
            if cancel.is_set() {
                return End::failed(ActionCode::Cancelled, "stopped while waiting");
            }
            if evaluate(until, &*self.now.read(), &Context::default()).holds() {
                return End::ok(Object::new(), None);
            }
            let Some(left) = limit
                .checked_sub(started.elapsed())
                .filter(|left| !left.is_zero())
            else {
                return End::failed(
                    ActionCode::WaitTimeout,
                    "the condition did not hold within the time the recipe gives it",
                );
            };
            std::thread::sleep(left.min(self.setup.limits.wait_poll));
        }
    }
}

/// The archives an unpack takes into its folder, in order: the first, the further ones
/// (D-F04-106), then the ones laid over them (D-F04-170).
fn archives_of<'a>(
    pin: &'a ArtifactPin,
    also: &'a [ArtifactPin],
    over: &'a [ArtifactPin],
) -> Vec<&'a ArtifactPin> {
    std::iter::once(pin).chain(also).chain(over).collect()
}

/// How an unpack's archives are laid into its folder, as its action states it: where the
/// further ones land, how many are laid over the others, and whether the first's top folder is
/// dropped (D-F04-120, D-F04-170, D-F04-171).
fn layout_of<'a>(
    also_into: Option<&'a str>,
    over: &[ArtifactPin],
    drop_top_folder: bool,
) -> unpack::Layout<'a> {
    unpack::Layout {
        also_into,
        over: over.len(),
        drop_top_folder,
    }
}

/// What an action is about to do, as identifiers: the `outputs` of its `step` line.
// One arm per kind of action, so that what a `step` line says of each is read in one table.
#[allow(clippy::too_many_lines)]
fn about(action: &Action) -> Object {
    let mut outputs = object(&[(ACTION, json!(action.n()))]);
    let mut say = |name: &str, value: serde_json::Value| {
        outputs.insert(name.to_owned(), value);
    };
    match action.body() {
        ActionBody::Fetch { pin } | ActionBody::StoreModel { pin, .. } => {
            say("artifact", json!(pin.id));
            // A build of a model nobody has run also names its file on the hub (spec F18,
            // D-F18-54): only a candidate's pin carries `hub`.
            if let Some(hub) = pin.extra.get("hub") {
                say("hub", hub.clone());
            }
        }
        ActionBody::Unpack {
            pin,
            also,
            also_into,
            over,
            drop_top_folder,
            dest,
        } => {
            say("artifact", json!(pin.id));
            if let Some(into) = also_into {
                say("also_into", json!(into));
            }
            if !over.is_empty() {
                say(
                    "over",
                    json!(over.iter().map(|pin| pin.id.as_str()).collect::<Vec<_>>()),
                );
            }
            if *drop_top_folder {
                say("drop_top_folder", json!(true));
            }
            if !also.is_empty() {
                say(
                    "also",
                    json!(also.iter().map(|pin| pin.id.as_str()).collect::<Vec<_>>()),
                );
            }
            say("dest", json!(dest));
        }
        ActionBody::WriteFile { template, dest, .. } => {
            say("template", json!(template));
            if let WriteTarget::StateRoot(path) = dest {
                say("dest", json!(path));
            }
        }
        // The program, and how many arguments: never their text, which a run's log may not
        // hold either.
        ActionBody::Run { bin, args, .. } => {
            say("bin", json!(bin));
            say("args", json!(args.len()));
        }
        // The definition and the slot: which instance that is, the result of its register
        // says. Never an argument, a port or a credential.
        ActionBody::Service {
            op,
            definition,
            slot,
            ..
        } => {
            say("op", json!(op));
            say("definition", json!(definition));
            say("slot", json!(slot));
        }
        ActionBody::HttpCheck {
            definition,
            slot,
            request,
            ..
        } => {
            say("definition", json!(definition));
            say("slot", json!(slot));
            say("method", json!(request.method));
            say("path", json!(request.path));
        }
        ActionBody::Link { model, into } => {
            say("model", json!(model));
            say("into", json!(into));
        }
        // The build and how many files: the folder's place is the store's to say, when it is
        // there.
        ActionBody::StoreModelFolder {
            model,
            artifact,
            files,
            ..
        } => {
            say("model", json!(model));
            say("artifact", json!(artifact));
            say("files", json!(files.len()));
        }
        ActionBody::PullImage { runtime, pin } => {
            say("artifact", json!(pin.id));
            say("runtime", json!(runtime));
        }
        // The image and how many arguments: never their text.
        ActionBody::Container {
            runtime,
            image,
            args,
            remove,
            ..
        } => {
            say("image", json!(image.id));
            say("runtime", json!(runtime));
            say("args", json!(args.len()));
            say("remove", json!(remove));
        }
        _ => {}
    }
    outputs
}

impl Effects for Executor<'_> {
    /// One action alone. Its engines are opened for it and shut down after it: an instance
    /// it starts is stopped when the call ends, as a run stops what it started, and an action
    /// that names an instance finds only one this same call registered.
    fn apply(
        &mut self,
        action: &Action,
        grants: &Grants,
        recorder: &mut dyn Recorder,
        cancel: &Cancel,
        progress: &mut dyn Progress,
    ) -> Result<ActionOutcome, Stopped> {
        let files = ReleaseOf(self.setup.release);
        let mut engines = Engines::new(
            self.setup.dir,
            self.setup.lock,
            &files,
            self.engines.clone(),
            &History::default(),
        )
        .telling(self.endpoint)
        .reaching(self.containers)
        .measuring(self.memory);
        let mut hands = Hands {
            recorder,
            cancel,
            progress,
        };
        let outcome = self.carry(action, grants, &mut hands, &mut engines);
        engines.shutdown();
        outcome
    }
}

impl Executor<'_> {
    /// Before the first effect of a variant that cannot be undone — an action whose undo is
    /// `irreversible` — the variant's own way back is written down: the undo record
    /// `rollback { recipe, variant }`, under the action's `step` line, once per variant per run,
    /// and only for a variant whose `rollback` steps the approved list holds (D-F04-132). When an
    /// undo reaches it, after every later record, it carries those steps out.
    fn rollback_record(
        &mut self,
        action: &Action,
        step: u64,
        hands: &mut Hands<'_>,
    ) -> Result<Option<UndoRecord>, Stopped> {
        if self.rolling_back || action.undo() != UndoKind::Irreversible {
            return Ok(None);
        }
        let Some(variant) = action.step().variant.clone() else {
            return Ok(None);
        };
        let key = (action.step().recipe.clone(), variant);
        if !self.rollbacks.contains(&key) || self.rolled.contains(&key) {
            return Ok(None);
        }
        let record = hands
            .recorder
            .undo(
                action,
                step,
                UndoAction::Rollback {
                    recipe: key.0.clone(),
                    variant: key.1.clone(),
                },
                None,
            )
            .map_err(stopped)?;
        self.rolled.push(key);
        Ok(Some(record))
    }

    /// Carries out a variant's own `rollback` steps, because an undo reached their record
    /// (D-F04-132). `record` names the recipe and the variant.
    ///
    /// The list is compared with the digest the plan recorded first: a list that changed is
    /// refused, and no other set of steps is ever carried out in its place. Then every action of
    /// phase `rollback` of that variant is checked against the grants — before the first is
    /// carried out — and carried out in order through the paths a run uses, an S3 one through
    /// the helper, with its `step` and `result` lines and no undo record. One an earlier undo
    /// finished is not carried out again. `Err`: why not every one was, and the record stays
    /// open, so a later undo tries again.
    pub fn roll_back(
        &mut self,
        plan: &Approved<'_>,
        record: &UndoRecord,
        history: &History,
        recorder: &mut dyn Recorder,
        cancel: &Cancel,
    ) -> Result<(), String> {
        let Some((recipe, variant)) = rollback_of(record) else {
            return Err("the record names no variant's rollback steps".to_owned());
        };
        if plan.digest != Some(&digest(plan.actions)) {
            return Err(
                "the approved list changed: it is not the one the plan recorded, so none of its \
                 rollback steps is carried out"
                    .to_owned(),
            );
        }
        let steps: Vec<&Action> = plan
            .actions
            .iter()
            .filter(|action| {
                of_rollback(action)
                    && action.step().recipe == recipe
                    && action.step().variant.as_deref() == Some(variant.as_str())
            })
            .collect();
        if steps.is_empty() {
            return Err(format!(
                "the approved list holds no rollback step of `{recipe}`, variant `{variant}`"
            ));
        }
        for action in &steps {
            if matches!(action.body(), ActionBody::Reboot { .. }) {
                return Err(format!(
                    "rollback step {} is a restart, which an undo does not carry out",
                    action.n()
                ));
            }
            if let Some((code, detail)) = self.refusal(action, plan.grants) {
                return Err(format!(
                    "rollback step {} is not carried out ({}): {detail}",
                    action.n(),
                    code.as_str()
                ));
            }
        }
        let files = ReleaseOf(self.setup.release);
        let mut engines = Engines::new(
            self.setup.dir,
            self.setup.lock,
            &files,
            self.engines.clone(),
            history,
        )
        .telling(self.endpoint)
        .reaching(self.containers)
        .measuring(self.memory);
        let mut quiet = crate::effects::Silent;
        let mut hands = Hands {
            recorder,
            cancel,
            progress: &mut quiet,
        };
        self.rolling_back = true;
        let mut ended = Ok(());
        for action in steps {
            if standing_of(history, action.n()) == Standing::Done {
                continue;
            }
            match self.carry(action, plan.grants, &mut hands, &mut engines) {
                Err(stopped) => {
                    ended = Err(stopped.reason);
                    break;
                }
                Ok(outcome) if matches!(outcome.result, StepResult::Ok | StepResult::Skipped) => {}
                Ok(outcome) => {
                    let code = outcome.code.unwrap_or(ActionCode::WriteFailed);
                    let detail = outcome
                        .outputs
                        .get("detail")
                        .and_then(serde_json::Value::as_str)
                        .unwrap_or_else(|| code.sentence())
                        .to_owned();
                    ended = Err(format!(
                        "rollback step {} failed ({}): {detail}",
                        action.n(),
                        code.as_str()
                    ));
                    break;
                }
            }
        }
        self.rolling_back = false;
        engines.shutdown();
        ended
    }

    /// Takes back what the variant `variant` of `recipe` finished in this run, because a step of
    /// it failed and the run switches to another variant of the same recipe (D-F04-133): every
    /// undo record of one of its actions that no line reports as undone, newest first, through
    /// the inverses an undo uses, each journalled as undone — the variant's own `rollback` record
    /// by carrying its rollback steps out (D-F04-132). `plan` is the list the run carried, with
    /// its digest. Nothing else of the run is touched. `Err`: the record it stopped at, and why.
    pub fn switch_back(
        &mut self,
        plan: &Approved<'_>,
        (recipe, variant): (&KbRef, &str),
        history: &History,
        recorder: &mut dyn Recorder,
        cancel: &Cancel,
    ) -> Result<(), String> {
        let ours: Vec<u64> = plan
            .actions
            .iter()
            .filter(|action| {
                &action.step().recipe == recipe && action.step().variant.as_deref() == Some(variant)
            })
            .map(|action| u64::from(action.n()))
            .collect();
        let steps: Vec<u64> = history
            .journal
            .iter()
            .filter(|line| {
                line.kind == JournalKind::Step
                    && line
                        .outputs
                        .get(ACTION)
                        .and_then(serde_json::Value::as_u64)
                        .is_some_and(|n| ours.contains(&n))
            })
            .map(|line| line.seq)
            .collect();
        let closed: Vec<u64> = history
            .journal
            .iter()
            .filter(|line| line.kind == JournalKind::Undo && line.result == Some(StepResult::Ok))
            .filter_map(|line| line.undo_ref)
            .collect();
        for record in
            history.undo.iter().rev().filter(|record| {
                steps.contains(&record.journal_seq) && !closed.contains(&record.seq)
            })
        {
            if record.action.is_irreversible() {
                continue;
            }
            if rollback_of(record).is_some() {
                self.roll_back(plan, record, history, recorder, cancel)?;
            } else {
                let mut inverse = self.inverse(Models::Keep);
                if fire_state::UndoEffects::apply(&mut inverse, record)?
                    != fire_state::Applied::Undone
                {
                    continue;
                }
            }
            recorder.reverted(record)?;
        }
        Ok(())
    }

    /// Carries one action through its writes, with the engines of the call it is part of.
    // The refusals before any record, then one arm per kind of action: the order an action is
    // carried in is read from one function.
    #[allow(clippy::too_many_lines)]
    fn carry(
        &mut self,
        action: &Action,
        grants: &Grants,
        hands: &mut Hands<'_>,
        engines: &mut Engines<'_>,
    ) -> Result<ActionOutcome, Stopped> {
        let cancel = hands.cancel;
        let began = Instant::now();
        let timed = |mut end: End| {
            end.outputs.insert(ACTION.to_owned(), json!(action.n()));
            ActionOutcome {
                result: end.result,
                code: end.code,
                duration_ms: u64::try_from(began.elapsed().as_millis()).unwrap_or(u64::MAX),
                outputs: end.outputs,
                undo_ref: end.undo_ref,
            }
        };
        // Before its first record: nothing is written and nothing is fetched.
        if let Some((code, detail)) = self.refusal(action, grants) {
            return Ok(timed(End::failed(code, detail)));
        }
        let step = hands
            .recorder
            .started(action, about(action))
            .map_err(stopped)?;
        let end = match action.body() {
            ActionBody::StoreModel {
                pin,
                found: Some(found),
                ..
            } => self.adopt(action, pin, found, step, hands)?,
            ActionBody::Fetch { pin } | ActionBody::StoreModel { pin, .. } => {
                self.fetch(action, pin, step, grants, hands)?
            }
            ActionBody::Unpack {
                pin,
                also,
                also_into,
                over,
                drop_top_folder,
                dest,
            } => self.unpack(
                action,
                (
                    &archives_of(pin, also, over),
                    layout_of(also_into.as_deref(), over, *drop_top_folder),
                ),
                dest,
                step,
                hands,
            )?,
            ActionBody::WriteFile {
                template,
                values,
                dest: WriteTarget::StateRoot(relative),
                ..
            } => self.write_file(action, (template, values), relative, step, hands)?,
            ActionBody::Probe { expect, .. } => self.probe(expect),
            ActionBody::Wait { until, timeout_s } => self.wait(until, *timeout_s, cancel),
            // A program's effect is whatever it does, with no record of its own: a variant's
            // way back is written down before it starts (D-F04-132).
            ActionBody::Run {
                keep_as: Some(_), ..
            } => self.kept_run(action, step, hands)?,
            body @ ActionBody::Run { .. } => {
                let _ = self.rollback_record(action, step, hands)?;
                self.program(body, step, cancel)
            }
            ActionBody::Service {
                op,
                definition,
                slot,
                spec,
            } => service::service(
                self,
                engines,
                action,
                (*op, definition, slot, spec.as_deref()),
                step,
                hands,
            )?,
            ActionBody::HttpCheck {
                definition,
                slot,
                request,
                expect,
            } => service::http_check(
                self,
                engines,
                (definition, slot),
                request,
                expect,
                hands.cancel.flag(),
            ),
            // Owed: a benchmark needs F06's entry; a file outside the state root has no
            // inverse this crate may apply.
            ActionBody::Pkg { .. }
            | ActionBody::Installer { .. }
            | ActionBody::OsSetting { .. }
            | ActionBody::Firewall { .. } => self.system_wide(action, step, hands)?,
            ActionBody::Reboot { .. } => self.reboot(action, step, hands)?,
            ActionBody::Link { model, into } => self.link(action, model, into, step, hands)?,
            ActionBody::StoreModelFolder {
                model,
                artifact,
                files,
                ..
            } => self.model_folder(action, (model, artifact, files), step, hands)?,
            ActionBody::PullImage { runtime, pin } => {
                self.pull_image(action, (*runtime, pin), step, hands)?
            }
            body @ ActionBody::Container { .. } => self.container(action, body, step, hands)?,
            body @ ActionBody::PyEnv { .. } => self.py_env(action, body, step, hands)?,
            ActionBody::Benchmark { .. } | ActionBody::WriteFile { .. } => End::failed(
                ActionCode::StepKindNotBuilt,
                format!(
                    "a `{}` action of this shape is not carried out by this build",
                    word(&action.body().kind())
                ),
            ),
        };
        let outcome = timed(end);
        hands.recorder.finished(action, &outcome).map_err(stopped)?;
        Ok(outcome)
    }
}

/// Gives the folders a `container` step could write back to Fire (spec F19, D-F19-75). They
/// must hold only what was in them before and what the account made: an entry of another
/// account's is a link to a file the container did not make, taken out of the folder in the
/// give-back's own walk and before the share that follows (D-F19-76), and the step's outputs
/// are refused as a build's are (D-F19-69). `Some`: why the step fails.
fn mounts_given_back(account: &fire_engines::StepAccount<'_>) -> Option<(ActionCode, String)> {
    match account.give_back_checked() {
        Ok(true) => None,
        Ok(false) => Some((
            ActionCode::PathRefused,
            "a folder the container could write holds a file another account owns: a link to a \
             file the container did not make"
                .to_owned(),
        )),
        Err(error) => Some((
            ActionCode::WriteFailed,
            format!("what the container wrote could not be given back to Fire: {error}"),
        )),
    }
}

/// A container watched to its end, then — as the engines' account — what it could write checked
/// and Fire's again before the step's result is written, and the account in its outputs (spec
/// F19, D-F19-75).
fn container_ended(
    watch: &container::Watch<'_>,
    cancel: &Cancel,
    account: Option<&fire_engines::StepAccount<'_>>,
) -> End {
    let mut end = watch.watched(cancel);
    let Some(account) = account else {
        return end;
    };
    end.outputs
        .insert("account".to_owned(), json!(account.name()));
    if let Some((code, detail)) = mounts_given_back(account) {
        // The refusal's own words stay; what the container's end said is beside them.
        let mut failed = End::failed(code, detail);
        for (name, value) in end.outputs {
            failed.outputs.entry(name).or_insert(value);
        }
        return failed;
    }
    end
}
