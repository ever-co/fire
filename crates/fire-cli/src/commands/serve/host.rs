// SPDX-License-Identifier: Apache-2.0
//! The `Host` of `fire serve`: the command that owns the run, as the setup page reaches it
//! (spec F12, D-F12-57 … D-F12-66, D-F12-78).
//!
//! It decides nothing a command does not: each [`Command`] is carried over the function the
//! matching command line calls (D-F12-58) — `fire kb sync`, `fire probe --save`, `fire brain
//! set`, `fire auth login|logout`, the planner of `fire plan`, `fire setup --resume`, `fire undo`,
//! `fire keys` — with the server's development flags where the command takes them (D-F12-59).
//! What is here is the putting together:
//!
//! - **The lock** is taken at the first command that writes, with the purpose `serve` and the
//!   port the server listens on, and kept until the server ends (D-F12-60). Every command
//!   function is handed that lock through [`crate::writer`].
//! - **A long operation** — a sync, a measurement, a sign-in, an undo, the planning or carrying of
//!   a run — is accepted and carried on a thread of its own, one at a time (D-F12-62).
//! - **Idempotency** (D-F12-61): a run's key and the digest of its request are in its `run.json`,
//!   so a request sent again finds the run after a restart too; a key's are in this process's
//!   memory, and a retry never gets a key's text again.
//! - **What the page may do** (D-F12-65) is worked out from the state root after every change
//!   and published on the stream.
//! - **The engines** are stopped before a run is carried and read again when it, or an undo,
//!   ends (D-F12-68).
//! - **A cancel** sets the carried run's own flag, which the executor reads as it reads the
//!   process's interrupt (D-F12-81, D-F12-85); an interrupt of the process cancels the run too,
//!   and `fire serve` waits for it to end before it ends (D-F12-84).
//! - **Whether the machine changed** since the run that set it up was planned is worked out from
//!   the fingerprint of the machine now (D-F12-66, D-F12-82).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};
use std::time::Duration;

use fire_brain::{BrainKind, BrainSelection};
use fire_kb::Kb;
use fire_server::writers::{BrainId, ModelName};
use fire_server::{
    Accepted, ApiError, Command, ErrorBody, ErrorClass, Events, Host, Offer, Operation,
    OperationKind, OperationState, Reason, Reboot, Refusal, Rerun, RerunReason, RunPlan,
    SetupState, SignedOut, UndoList, UndoableRun, Waiting, Writer as Holder,
};
use fire_state::{LockStatus, RelPath, RunStore, StateDir, StateLock, layout};
use fire_types::endpoint::ActiveConfig;
use fire_types::kb::{ConsentFlag, Sha256Hex, Slot};
use fire_types::service::ServiceState;
use fire_types::{
    Act, Approval, ApprovedBy, Config, KeyId, KeyShown, OperationId, ProbeDepth, RunId, RunKind,
    RunRecord, RunState, SafetyClass, ServiceId, Timestamp, UndoReport,
};

use super::slot::EngineSlot;
use crate::build_info;
use crate::cli::{self, GlobalArgs};
use crate::commands::{attach, plan, setup};
use crate::exit::{CliError, ExitCode};

/// What a write refused because another process holds the root says (D-F12-60).
const ANOTHER_WRITER: &str = "another Fire command is changing this machine; the page goes on \
                              when it ends";

/// The development flags of `fire serve` (D-F12-59), handed to the commands that take them.
#[derive(Debug, Clone, Default)]
pub(crate) struct Development {
    /// `--kb-source`: every sync the page asks for reads this folder.
    pub(crate) kb_source: Option<PathBuf>,
    /// `--kb-keys`: and trusts it for development.
    pub(crate) kb_keys: Option<PathBuf>,
    /// `--artifact-source`, for a run the page carries.
    pub(crate) artifact_source: Option<PathBuf>,
    /// `--os-standin`, for a run and an undo the page carries.
    pub(crate) os_standin: Option<PathBuf>,
    /// `--download-rate`, for a run the page carries.
    pub(crate) download_rate: Option<u64>,
    /// `--profile`: the recorded machine the page's runs plan for, saved instead of measured
    /// (D-F12-79).
    pub(crate) profile: Option<PathBuf>,
    /// `--telemetry-replay`: recorded card readings the sampler plays back in place of the
    /// machine's cards (spec F18, D-F18-48; F15, D-F15-57).
    pub(crate) telemetry_replay: Option<PathBuf>,
    /// `--update-source`: Fire's own update is checked and applied from this folder, as
    /// `fire update --from` (spec F17, D-F17-76).
    pub(crate) update_source: Option<PathBuf>,
    /// `--update-keys`: the keys a release of that folder is checked against.
    pub(crate) update_keys: Option<PathBuf>,
}

/// The `Host` of `fire serve`.
pub(crate) struct ServeHost {
    inner: Arc<Inner>,
}

struct Inner {
    root: PathBuf,
    port: u16,
    events: Events,
    development: Development,
    engines: Arc<EngineSlot>,
    state: Mutex<State>,
    /// Told whenever the carrying of a run ends (D-F12-84).
    carried: Condvar,
}

#[derive(Default)]
struct State {
    /// The operation in hand, or the last that ended.
    operation: Option<Operation>,
    /// The run being carried, when one is.
    carrying: Option<RunId>,
    /// The carried run's own cancel, while it is carried from `EXECUTE` on (D-F12-81).
    cancel: Option<Arc<AtomicBool>>,
    /// Whether a run the page asked for is being planned.
    planning: bool,
    /// The keys this server made, by the idempotency key that asked for each.
    keys: BTreeMap<String, KeyId>,
    /// The idempotency keys of the attaches and rotations this server made (spec F19, D-F19-7):
    /// a retry is refused and never shows a token again.
    attachment_keys: std::collections::BTreeSet<String>,
    /// The hardware fingerprint of this machine now, once a fast probe or a saved profile gave it
    /// (D-F12-82). Not used with `--profile`, whose file is read instead.
    fingerprint: Option<String>,
    /// Fire's own update, as the server carries it (spec F17, D-F17-46).
    update: crate::commands::update_served::Carried,
}

impl ServeHost {
    /// The `Host` of the server of `root` on `port`. The fingerprint of the machine is taken on a
    /// thread of its own, so that the server's first line waits for nothing (D-F12-82).
    pub(crate) fn new(
        root: &Path,
        port: u16,
        events: Events,
        development: Development,
        engines: Arc<EngineSlot>,
    ) -> Self {
        let inner = Arc::new(Inner {
            root: root.to_path_buf(),
            port,
            events,
            development,
            engines,
            state: Mutex::default(),
            carried: Condvar::new(),
        });
        if inner.development.profile.is_none() {
            let probing = Arc::clone(&inner);
            let _ = std::thread::Builder::new()
                .name("fire-serve-fingerprint".to_owned())
                .spawn(move || {
                    let Some(hash) = fast_fingerprint(&probing.root) else {
                        return;
                    };
                    probing.state().fingerprint.get_or_insert(hash);
                    // Said once it is known, and only when it says something: the machine changed.
                    if setup_of(&probing).rerun.is_some() {
                        probing.told();
                    }
                });
        }
        schedule_checks(&inner);
        Self { inner }
    }

    /// Waits until no run is being carried (D-F12-84): a run carried when the process is asked to
    /// end is cancelled by the same flag, and ends after its supervisor stopped what it started.
    pub(crate) fn until_carried(&self) {
        let inner = &self.inner;
        let mut state = inner.state();
        while state.carrying.is_some() {
            state = inner
                .carried
                .wait(state)
                .unwrap_or_else(PoisonError::into_inner);
        }
    }
}

/// The hardware fingerprint of a fast probe of this machine: what a run records as the machine it
/// plans for (D-F02-11). `None` when the probe fails.
fn fast_fingerprint(root: &Path) -> Option<String> {
    fire_probe::probe(
        &fire_probe::ProbeOptions::new(build_info::VERSION)
            .with_depth(ProbeDepth::Fast)
            .with_folders(Some(root.to_path_buf()), None),
    )
    .ok()
    .map(|profile| profile.profile_hash)
}

/// The events of Fire's own update on `/fire/v1/events` (spec F17, D-F17-46).
const UPDATE_AVAILABLE: &str = "update.available";
const UPDATE_APPLYING: &str = "update.applying";
const UPDATE_APPLIED: &str = "update.applied";
const UPDATE_FAILED: &str = "update.failed";

/// The server's own checks for a release of Fire (spec F17, D-F17-36): five minutes after it
/// starts, then every 24 hours at a minute of the following hour, while `updates.check` is on and
/// updates are not managed. A check finds a run in progress and waits for the next one.
fn schedule_checks(inner: &Arc<Inner>) {
    const FIRST: std::time::Duration = std::time::Duration::from_mins(5);
    const DAY: std::time::Duration = std::time::Duration::from_hours(24);
    let checking = Arc::clone(inner);
    let _ = std::thread::Builder::new()
        .name("fire-serve-update-check".to_owned())
        .spawn(move || {
            let mut wait = FIRST;
            loop {
                checking.state().update.next_check = later(wait);
                std::thread::sleep(wait);
                let dir = fire_state::StateDir::new(&checking.root);
                // Under an attachment that holds updates the updater stands still (D-F19-18).
                let config = attach::config_in_force(&dir).unwrap_or_default();
                if config.updates.check && config.updates.mode != fire_types::UpdateMode::Managed {
                    let _ = checking.writer().and_then(|_| {
                        checking.start(OperationKind::UpdateCheck, None, |inner| {
                            inner.update_check().map(|()| None)
                        })
                    });
                }
                // A minute of the hour after: machines that started together do not all ask
                // at once.
                let minute = u64::from(
                    std::time::SystemTime::now()
                        .duration_since(std::time::UNIX_EPOCH)
                        .map_or(0, |since| since.subsec_nanos())
                        % 60,
                );
                wait = DAY + std::time::Duration::from_mins(minute);
            }
        });
}

/// The time `wait` from now.
fn later(wait: std::time::Duration) -> Option<fire_types::Timestamp> {
    let now = fire_types::Timestamp::now();
    let millis = i64::try_from(now.unix_millis()).ok()?;
    fire_types::Timestamp::from_unix_millis(millis + i64::try_from(wait.as_millis()).ok()?)
}

/// `UPDATES_MANAGED` (409): a controller applies releases here.
fn refuse_managed(root: &Path) -> Result<(), Refusal> {
    if crate::commands::update_served::managed(root) {
        return Err(refusal(crate::commands::update::refused(
            fire_update::UpdateError::refused(
                fire_update::Reason::UpdatesManaged,
                "updates are applied by a controller on this machine",
            ),
        )));
    }
    Ok(())
}

/// A refusal of the server's, as a command's error.
// Taken by value so that it reads as `map_err(cli_error)`.
#[allow(clippy::needless_pass_by_value)]
fn cli_error(refusal: Refusal) -> CliError {
    CliError {
        code: crate::exit::ExitCode::Failed,
        message: refusal.message().to_owned(),
        holder_pid: refusal.holder_pid(),
        reason: refusal.reason(),
    }
}

impl Inner {
    fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// What every command function is called with: this root, and a document rather than text.
    fn global(&self) -> GlobalArgs {
        GlobalArgs {
            state_dir: Some(self.root.clone()),
            scope: None,
            json: true,
        }
    }

    /// The lock, taken at the first write and kept (D-F12-60); refused with the command's own
    /// `state_locked` and the holder's process when another process holds it.
    fn writer(&self) -> Result<Arc<StateLock>, Refusal> {
        if let Some(lock) = crate::writer::held() {
            return Ok(lock);
        }
        let lock =
            StateLock::acquire_listening(&self.root, "serve", build_info::VERSION, self.port)
                .map_err(|error| refusal(CliError::from(error).when_locked(ANOTHER_WRITER)))?;
        let lock = Arc::new(lock);
        crate::writer::hold(Arc::clone(&lock));
        Ok(lock)
    }

    /// Refused while a long operation or a run is being carried (D-F12-62).
    fn idle(&self) -> Result<(), Refusal> {
        Self::idle_in(&self.state())
    }

    fn idle_in(state: &State) -> Result<(), Refusal> {
        if state.planning {
            return Err(ApiError::refused(Reason::OperationInProgress));
        }
        if let Some(run_id) = state.carrying {
            return Err(ApiError::refused(Reason::OperationInProgress).with_holder(run_id));
        }
        if let Some(operation) = state.operation.as_ref().filter(|op| op.running()) {
            return Err(ApiError::refused(Reason::OperationInProgress).with_holder(operation.op_id));
        }
        Ok(())
    }

    /// Saves the machine's profile as `fire probe --save` does: measured, or — with `--profile`, for
    /// a release trusted for development — the recorded one (D-F12-79).
    fn save_profile(&self) -> Result<(), CliError> {
        if let Some(recorded) = &self.development.profile {
            let profile = plan::read_profile(recorded)?;
            return crate::commands::probe::store(&self.root, &profile);
        }
        crate::commands::probe::run(&self.global(), true, None, true, None)?;
        // The profile just saved is the machine now (D-F12-82).
        if let Some(saved) = saved_profile(&self.root) {
            self.state().fingerprint = Some(saved.profile_hash);
        }
        Ok(())
    }

    /// The hardware fingerprint of the machine now (D-F12-82): the recorded file's, with
    /// `--profile`, as it reads at this moment; otherwise the last fast probe's or saved profile's.
    fn fingerprint(&self) -> Option<String> {
        match &self.development.profile {
            Some(recorded) => plan::read_profile(recorded)
                .ok()
                .map(|profile| profile.profile_hash),
            None => self.state().fingerprint.clone(),
        }
    }

    /// The update document, with what this server carries (D-F17-46).
    fn update_document(&self) -> Result<fire_types::UpdateStatus, Refusal> {
        let carried = self.state().update.clone();
        crate::commands::update_served::document(&self.root, &carried).map_err(refusal)
    }

    /// A check, as `fire update --check` does; a release that applies by itself (`auto_patch`)
    /// is then applied, unless a run is carried (D-F17-38).
    fn update_check(&self) -> Result<(), CliError> {
        crate::commands::update::run(
            &self.global(),
            &crate::commands::update::UpdateArgs {
                check: true,
                channel: None,
                from: self.development.update_source.as_deref(),
                update_keys: self.development.update_keys.as_deref(),
                unsigned: false,
                downgrade: false,
                allow_layout: false,
                yes: false,
                controller_token_file: None,
                // The server asks nobody on a terminal: it has none.
                headless: true,
            },
        )?;
        let document = self.update_document().map_err(cli_error)?;
        if let Some(available) = &document.available
            && matches!(
                available.applies,
                fire_types::UpdateApplies::Ask | fire_types::UpdateApplies::Auto
            )
        {
            self.events.publish(UPDATE_AVAILABLE, available);
        }
        Ok(())
    }

    /// An apply (D-F17-38 … D-F17-41). With a service, the release goes on probation: the
    /// watchdog was started outside the service, and this server ends so it can restart it.
    /// Without one, the server says it must be started again (`restart_needed`).
    fn update_apply(
        &self,
        sequence: u64,
        allow_layout: bool,
        downgrade: bool,
    ) -> Result<(), CliError> {
        let lock = self.writer().map_err(cli_error)?;
        self.set_phase(sequence, fire_types::UpdatePhase::Swapping, None);
        self.events.publish(
            UPDATE_APPLYING,
            &serde_json::json!({ "sequence": sequence }),
        );
        // The services ready now must be ready again before the watchdog commits (D-F17-41, D-F17-81).
        let ready: Vec<fire_types::ServiceId> =
            fire_server::Engines::services(self.engines.as_ref())
                .into_iter()
                .filter(|service| service.state == fire_types::ServiceState::Ready)
                .map(|service| service.service_id)
                .collect();
        let applied = crate::commands::update_served::apply_served(
            &self.root,
            &lock,
            (sequence, allow_layout, downgrade),
            self.development.update_source.as_deref(),
            self.development.update_keys.as_deref(),
            &ready,
        );
        match applied {
            Ok(fire_update::apply::Applied::Probation(watch)) => {
                self.set_phase(
                    sequence,
                    fire_types::UpdatePhase::Probation,
                    Some(watch.deadline),
                );
                // This server ends in order; the watchdog restarts the service with the new
                // release.
                fire_engines::interrupt::request();
                Ok(())
            }
            Ok(fire_update::apply::Applied::Committed { .. }) => {
                self.set_phase(sequence, fire_types::UpdatePhase::RestartNeeded, None);
                let document = self.update_document().map_err(cli_error)?;
                self.events.publish(UPDATE_APPLIED, &document);
                Ok(())
            }
            Ok(fire_update::apply::Applied::UpToDate) => {
                self.state().update.in_progress = None;
                Ok(())
            }
            Err(error) => {
                self.state().update.in_progress = None;
                self.events.publish(UPDATE_FAILED, &body_of(&error));
                Err(error)
            }
        }
    }

    fn set_phase(
        &self,
        sequence: u64,
        phase: fire_types::UpdatePhase,
        deadline: Option<fire_types::Timestamp>,
    ) {
        self.state().update.in_progress = Some(fire_types::UpdateProgress {
            phase,
            sequence,
            deadline,
        });
    }

    /// Puts the device code of the sign-in in hand on its operation, for the page to show
    /// (spec F12, the operation's `progress`; F08's device grant).
    fn signing_in(&self, flow: &fire_auth::device::DeviceFlow) {
        let left_ms = flow.expires_at.unix_millis() - Timestamp::now().unix_millis();
        let progress = fire_server::host::SignInProgress {
            user_code: flow.user_code.clone(),
            verification_uri: flow
                .verification_uri_complete
                .clone()
                .unwrap_or_else(|| flow.verification_uri.clone()),
            expires_in_s: u64::try_from(left_ms / 1000).unwrap_or(0),
        };
        let updated = {
            let mut state = self.state();
            let Some(operation) = state
                .operation
                .as_mut()
                .filter(|op| op.kind == OperationKind::SignIn)
            else {
                return;
            };
            operation.progress = Some(progress);
            operation.clone()
        };
        self.events.operation(&updated);
    }

    /// Publishes what the page may do now.
    fn told(&self) {
        self.events.setup(&setup_of(self));
    }

    /// Starts a long operation: recorded as running, published, and carried by `work` on a
    /// thread of its own.
    fn start(
        self: &Arc<Self>,
        kind: OperationKind,
        run_id: Option<RunId>,
        work: impl FnOnce(&Self) -> Result<Option<UndoReport>, CliError> + Send + 'static,
    ) -> Result<Accepted, Refusal> {
        let mut state = self.state();
        Self::idle_in(&state)?;
        let operation = Operation {
            op_id: OperationId::generate(),
            kind,
            state: OperationState::Running,
            run_id,
            started: Timestamp::now(),
            finished: None,
            progress: None,
            error: None,
            result: None,
        };
        state.operation = Some(operation.clone());
        drop(state);
        self.events.operation(&operation);
        let inner = Arc::clone(self);
        let op_id = operation.op_id;
        let spawned = std::thread::Builder::new()
            .name("fire-serve-operation".to_owned())
            .spawn(move || {
                let outcome = work(&inner);
                let ended = {
                    let mut state = inner.state();
                    let Some(operation) = state.operation.as_mut().filter(|op| op.op_id == op_id)
                    else {
                        return;
                    };
                    operation.finished = Some(Timestamp::now());
                    match outcome {
                        Ok(result) => {
                            operation.state = OperationState::Succeeded;
                            operation.result = result;
                        }
                        Err(error) => {
                            operation.state = OperationState::Failed;
                            operation.error = Some(body_of(&error));
                        }
                    }
                    operation.clone()
                };
                inner.events.operation(&ended);
                inner.told();
            });
        if spawned.is_err() {
            self.state().operation = None;
            return Err(ApiError::failed());
        }
        Ok(Accepted::Operation(operation))
    }

    /// Carries a run on a thread of its own: `work` is the command's function. The run is the
    /// one in hand until it returns; the engines are read again then (D-F12-68).
    ///
    /// `cancel`, for a run carried from `EXECUTE` on, is the run's own flag, which a cancel sets
    /// (D-F12-81).
    fn carry(
        self: &Arc<Self>,
        run_id: RunId,
        (stop_engines, cancel): (bool, Option<Arc<AtomicBool>>),
        work: impl FnOnce(&Self) -> Result<(), CliError> + Send + 'static,
    ) -> Result<(), Refusal> {
        {
            let mut state = self.state();
            Self::idle_in(&state)?;
            state.carrying = Some(run_id);
            state.cancel = cancel;
        }
        let inner = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("fire-serve-run".to_owned())
            .spawn(move || {
                if stop_engines {
                    inner.engines.stop();
                }
                // What went wrong is in the run's files and on the stream: the run is the
                // record, as it is for `fire setup` (D-F12-70).
                let _ = work(&inner);
                if stop_engines {
                    inner.engines.reload();
                }
                {
                    let mut state = inner.state();
                    state.carrying = None;
                    state.cancel = None;
                }
                inner.carried.notify_all();
                inner.told();
            });
        if spawned.is_err() {
            {
                let mut state = self.state();
                state.carrying = None;
                state.cancel = None;
            }
            self.carried.notify_all();
            return Err(ApiError::failed());
        }
        Ok(())
    }
}

impl Host for ServeHost {
    // One arm per command: a table, which reads best whole.
    #[allow(clippy::too_many_lines)]
    fn command(&self, command: Command) -> Result<Accepted, Refusal> {
        let inner = &self.inner;
        let answer = match command {
            Command::KbSync => {
                inner.writer()?;
                let development = inner.development.clone();
                inner.start(OperationKind::KbSync, None, move |inner| {
                    crate::commands::kb::sync(
                        &inner.global(),
                        None,
                        (
                            development.kb_source.as_deref(),
                            development.kb_keys.as_deref(),
                        ),
                        None,
                    )
                    .map(|_| None)
                })
            }
            // The model candidates of the release in use, and nothing else: no release is
            // synced under a plan waiting in review (spec F12, D-F12-145; F03, D-F03-57). A
            // release with no tier is a failure.
            Command::KbCandidates => {
                inner.writer()?;
                let development = inner.development.clone();
                inner.start(OperationKind::KbCandidates, None, move |inner| {
                    crate::commands::kb::fetch_candidates(
                        &inner.global(),
                        development.kb_source.as_deref(),
                    )
                    .map(|_| None)
                })
            }
            Command::SaveProfile => {
                inner.writer()?;
                inner.start(OperationKind::ProfileSave, None, |inner| {
                    inner.save_profile().map(|()| None)
                })
            }
            Command::UpdateCheck => {
                refuse_managed(&inner.root)?;
                inner.writer()?;
                inner.start(OperationKind::UpdateCheck, None, |inner| {
                    inner.update_check().map(|()| None)
                })
            }
            Command::UpdateApply {
                sequence,
                allow_layout,
                downgrade,
            } => {
                refuse_managed(&inner.root)?;
                inner.writer()?;
                inner.start(OperationKind::Update, None, move |inner| {
                    inner
                        .update_apply(sequence, allow_layout, downgrade)
                        .map(|()| None)
                })
            }
            Command::UpdateChannel { channel } => {
                let lock = inner.writer()?;
                crate::commands::update::set_channel(
                    &fire_state::StateDir::new(&inner.root),
                    &lock,
                    channel,
                )
                .map_err(refusal)?;
                Ok(Accepted::Update(Box::new(inner.update_document()?)))
            }
            Command::UpdateCommit { sequence } => {
                let lock = inner.writer()?;
                crate::commands::update_served::commit(&inner.root, &lock, sequence)
                    .map_err(refusal)?;
                inner.state().update.in_progress = None;
                let document = inner.update_document()?;
                inner.events.publish(UPDATE_APPLIED, &document);
                Ok(Accepted::Update(Box::new(document)))
            }
            Command::SignIn => {
                // The session is written under the lock the server holds (D-F12-60).
                inner.writer()?;
                inner.start(OperationKind::SignIn, None, |inner| {
                    crate::commands::auth::login_with(&inner.global(), false, &mut |flow| {
                        inner.signing_in(flow);
                    })
                    .map(|_| None)
                })
            }
            Command::SignOut => {
                inner.writer()?;
                let report = crate::commands::auth::logout(&inner.global()).map_err(refusal)?;
                let signed_out: SignedOut =
                    serde_json::from_value(report.json).map_err(|_| ApiError::failed())?;
                Ok(Accepted::SignedOut(signed_out))
            }
            Command::SelectBrain { kind, id } => {
                // A brain the machine cannot use is refused before the settings change (D-F12-83).
                if let Some(stored) = brain_ready(inner, kind, id.as_ref())? {
                    return Ok(Accepted::Brain(stored));
                }
                inner.writer()?;
                let report = crate::commands::brain::set(
                    &inner.global(),
                    &cli::BrainSetArgs {
                        kind: brain_kind(kind),
                        brain_id: id.map(|id| id.to_string()),
                        provider: None,
                        model: None,
                        base_url: None,
                        key_file: None,
                    },
                )
                .map_err(refusal)?;
                let selection = serde_json::from_value(report.json["brain"].clone())
                    .map_err(|_| ApiError::failed())?;
                Ok(Accepted::Brain(selection))
            }
            Command::Undo { run_id, models } => {
                known(&inner.root, run_id)?;
                inner.writer()?;
                let standin = inner.development.os_standin.clone();
                inner.start(OperationKind::Undo, Some(run_id), move |inner| {
                    inner.engines.stop();
                    let undone = crate::commands::undo::dispatch(
                        &inner.global(),
                        &cli::Command::Undo {
                            run: Some(run_id.to_string()),
                            models,
                            all: false,
                            os_standin: standin,
                            profile: None,
                            headless: true,
                        },
                    );
                    inner.engines.reload();
                    Ok(serde_json::from_value(undone?.json).ok())
                })
            }
            Command::CreateKey {
                name,
                idempotency_key,
                by,
            } => {
                let lock = inner.writer()?;
                let mut state = inner.state();
                if state.keys.contains_key(&idempotency_key) {
                    return Err(ApiError::refused(Reason::IdempotencyKeyReused));
                }
                let dir = StateDir::new(&inner.root);
                // A key the controller makes is its, and ends when it detaches (spec F19,
                // D-F19-26, `AR-F11-F19-1`).
                let made_by = match by {
                    Some(fire_types::ActedBy::Controller) => Some((
                        fire_types::ActedBy::Controller,
                        attach::current(&dir)
                            .map_err(refusal)?
                            .map(|attachment| attachment.attachment_id),
                    )),
                    _ => None,
                };
                let made = fire_router::keys::create_made_by(&dir, &lock, name.as_str(), made_by)
                    .map_err(|error| refusal(CliError::from(error)))?;
                state.keys.insert(idempotency_key, made.key_id);
                Ok(Accepted::Key(made))
            }
            Command::RevokeKey { key_id } => {
                let lock = inner.writer()?;
                let dir = StateDir::new(&inner.root);
                let unknown = fire_router::keys::list(&dir)
                    .map_err(|error| refusal(CliError::from(error)))?
                    .iter()
                    .all(|record| record.key_id != key_id);
                if unknown {
                    return Err(ApiError::not_found());
                }
                fire_router::keys::revoke(&dir, &lock, key_id)
                    .map_err(|error| refusal(CliError::from(error)))?;
                let shown = fire_router::keys::list(&dir)
                    .map_err(|error| refusal(CliError::from(error)))?
                    .into_iter()
                    .find(|record| record.key_id == key_id)
                    .map(KeyShown::from)
                    .ok_or_else(ApiError::not_found)?;
                Ok(Accepted::KeyRow(shown))
            }
            Command::CreateRun {
                request,
                idempotency_key,
                request_sha256,
            } => create_run(inner, &request, idempotency_key, request_sha256),
            Command::Answer {
                run_id,
                question,
                option,
            } => answer(inner, run_id, question.as_str(), option.as_str()),
            Command::Approve {
                run_id,
                actions_sha256,
                consent,
                reboot,
            } => approve(inner, run_id, &actions_sha256, (consent, None), reboot),
            Command::Resume { run_id } => resume(inner, run_id),
            Command::Pick {
                run_id,
                slot,
                model,
            } => pick(inner, run_id, slot, &model),
            Command::Cancel { run_id } => cancel(inner, run_id),
            Command::Restart { run_id } => restart(inner, run_id),
            Command::LoadModel { model } => residency(inner, &model, true),
            Command::UnloadModel { model } => residency(inner, &model, false),
            Command::ChangeSettings(change) => {
                // Each setting by its owner's rule (spec F14, `AR-F12-F14-8`): the endpoint's is
                // read by the data plane at each request; the update mode by F17's updater.
                let dir = StateDir::new(&inner.root);
                // The update mode the attachment holds is changed through its policy (spec F19,
                // D-F19-19), for every token.
                if change.updates_mode.is_some()
                    && let Some(attachment) = attach::holding_updates(&dir).map_err(refusal)?
                {
                    return Err(refusal(attach::setting_managed(
                        "updates.mode",
                        &attachment,
                    )));
                }
                let lock = inner.writer()?;
                let path =
                    RelPath::new(layout::files::CONFIG).map_err(|error| refusal(error.into()))?;
                let mut config: Config = dir
                    .read_json(&path)
                    .map_err(|error| refusal(error.into()))?
                    .unwrap_or_default();
                if let Some(keyless) = change.keyless_loopback {
                    config.endpoint.keyless_loopback = keyless;
                }
                if let Some(mode) = change.updates_mode {
                    config.updates.mode = mode;
                }
                dir.write_json(&lock, &path, &config, fire_state::Scrub::Secrets)
                    .map_err(|error| refusal(error.into()))?;
                Ok(Accepted::Settings)
            }
            Command::Attach {
                request,
                idempotency_key,
                by,
            } => {
                let lock = inner.writer()?;
                if !inner.state().attachment_keys.insert(idempotency_key) {
                    return Err(ApiError::refused(Reason::IdempotencyKeyReused));
                }
                let dir = StateDir::new(&inner.root);
                let (attachment, token) =
                    attach::attach(&dir, &lock, &request, by).map_err(refusal)?;
                let view = attachment_view(inner, Some(&attachment));
                inner.events.publish(fire_server::events::ATTACHMENT, &view);
                Ok(Accepted::Attached(Box::new(fire_types::Attached {
                    attachment: view,
                    controller_token: Some(token.expose().to_owned()),
                })))
            }
            Command::ChangeAttachment { change, by } => {
                let lock = inner.writer()?;
                let dir = StateDir::new(&inner.root);
                let attachment = attach::change(&dir, &lock, &change, by).map_err(refusal)?;
                let view = attachment_view(inner, Some(&attachment));
                inner.events.publish(fire_server::events::ATTACHMENT, &view);
                Ok(Accepted::Attachment(Box::new(view)))
            }
            Command::RotateControllerToken {
                idempotency_key,
                by,
            } => {
                let lock = inner.writer()?;
                if !inner.state().attachment_keys.insert(idempotency_key) {
                    return Err(ApiError::refused(Reason::IdempotencyKeyReused));
                }
                let dir = StateDir::new(&inner.root);
                let (attachment, token) = attach::rotate(&dir, &lock, by).map_err(refusal)?;
                let view = attachment_view(inner, Some(&attachment));
                inner.events.publish(fire_server::events::ATTACHMENT, &view);
                Ok(Accepted::ControllerToken(fire_types::ControllerToken {
                    controller_token: token.expose().to_owned(),
                }))
            }
            Command::Detach { by } => {
                let lock = inner.writer()?;
                let dir = StateDir::new(&inner.root);
                attach::detach(&dir, &lock, by).map_err(refusal)?;
                let view = attachment_view(inner, None);
                inner.events.publish(fire_server::events::ATTACHMENT, &view);
                Ok(Accepted::Attachment(Box::new(view)))
            }
            Command::StartService { service_id } => service_act(inner, service_id, Act::Start),
            Command::StopService { service_id } => service_act(inner, service_id, Act::Stop),
            Command::RestartService { service_id } => service_act(inner, service_id, Act::Restart),
            // The switch, from the page or the dashboard: `decided_by: setup` (spec F18,
            // D-F18-16).
            Command::SetSharing { results } => {
                let dir = StateDir::new(&inner.root);
                if let Some(attachment) = attach::holding_sharing(&dir).map_err(refusal)? {
                    return Err(refusal(attach::setting_managed("sharing", &attachment)));
                }
                let lock = inner.writer()?;
                fire_telemetry::share::document::set(
                    &dir,
                    &lock,
                    results,
                    fire_types::telemetry::DecidedBy::Setup,
                    fire_types::Timestamp::now(),
                )
                .map_err(|error| refusal(CliError::from(error)))?;
                let status = crate::commands::share::status_of(&inner.root).map_err(refusal)?;
                Ok(Accepted::Sharing(Box::new(status)))
            }
            Command::SendShares => {
                inner.writer()?;
                inner.start(OperationKind::Share, None, |inner| {
                    // What was sent is in the receipts; the operation carries no result.
                    crate::commands::share::run(&inner.global(), Some(&cli::ShareCommand::Send))
                        .map(|_| None)
                })
            }
        };
        if answer.is_ok() {
            inner.told();
        }
        answer
    }

    fn update_status(&self) -> Result<fire_types::UpdateStatus, Refusal> {
        self.inner.update_document()
    }

    fn updating(&self) -> bool {
        self.inner
            .state()
            .update
            .in_progress
            .as_ref()
            .is_some_and(|progress| {
                matches!(
                    progress.phase,
                    fire_types::UpdatePhase::Swapping
                        | fire_types::UpdatePhase::Probation
                        | fire_types::UpdatePhase::RollingBack
                )
            })
    }

    fn operation(&self) -> Option<Operation> {
        self.inner.state().operation.clone()
    }

    fn setup(&self) -> SetupState {
        setup_of(&self.inner)
    }

    fn undoable(&self) -> Result<UndoList, Refusal> {
        undo_list(&self.inner.root).map_err(refusal)
    }

    fn carried(&self) -> Option<RunId> {
        self.inner.state().carrying
    }

    fn ends(&self) -> bool {
        true
    }

    /// `POST /fire/v1/shutdown` (spec F12, `AR-F12-F16-1`): the same flag an interrupt sets, so
    /// the server ends in the order D-F12-50 lays down, cancelling the run in hand first.
    fn end(&self) {
        fire_engines::interrupt::request();
    }
}

/// The administrator's load or unload of a model (spec F12, D-F12-102; F11, D-F11-74). Refused
/// while a run is carried, whose engines are stopped (D-F12-68), and for a model that is not set
/// up. A load is given a thread of its own for the fit, the room and the ticket; the answer is
/// the residency view once the load or the unload has been asked.
fn residency(inner: &Inner, model: &ModelName, load: bool) -> Result<Accepted, Refusal> {
    if let Some(run_id) = inner.state().carrying {
        return Err(ApiError::refused(Reason::OperationInProgress).with_holder(run_id));
    }
    let not_set_up = || ApiError::refused(Reason::ModelNotConfigured);
    let router = inner.engines.router().ok_or_else(not_set_up)?;
    router.serves(model.as_str()).map_err(|_| not_set_up())?;
    if load {
        router
            .begin_load(model.as_str())
            .map_err(|_| not_set_up())?;
        let (loading, model) = (Arc::clone(&router), model.as_str().to_owned());
        std::thread::Builder::new()
            .name("fire-serve-load".to_owned())
            .spawn(move || {
                // Its end — loaded, refused or failed — is in the view (D-F11-74).
                let _ = loading.load(&model);
            })
            .map_err(|_| ApiError::failed())?;
    } else {
        router.unload(model.as_str()).map_err(|_| not_set_up())?;
    }
    Ok(Accepted::Residency(Box::new(router.residency())))
}

/// An engine instance started, stopped or restarted from the dashboard (spec F14,
/// `AR-F12-F14-4`): its model loaded or unloaded through the residency manager, as `fire models
/// load|unload` asks it (D-F12-102), so a stop holds until a start or a new server (D-F12-43).
/// A restart asks the unload, and loads once the instance is down, on a thread of its own.
fn service_act(inner: &Inner, service: ServiceId, act: Act) -> Result<Accepted, Refusal> {
    if let Some(run_id) = inner.state().carrying {
        return Err(ApiError::refused(Reason::OperationInProgress).with_holder(run_id));
    }
    let router = inner
        .engines
        .router()
        .ok_or_else(|| ApiError::refused(Reason::ModelNotConfigured))?;
    let model = router
        .residency()
        .instances
        .into_iter()
        .find(|instance| instance.service_id == service)
        .map(|instance| instance.model.to_string())
        .ok_or_else(ApiError::not_found)?;
    let name = ModelName::new(&model).ok_or_else(ApiError::not_found)?;
    match act {
        Act::Start => residency(inner, &name, true),
        Act::Stop => residency(inner, &name, false),
        _ => {
            let unloaded = residency(inner, &name, false)?;
            let loading = Arc::clone(&router);
            std::thread::Builder::new()
                .name("fire-serve-restart".to_owned())
                .spawn(move || {
                    // Down first, then up again: a bounded wait for the unload the stop asked.
                    for _ in 0..RESTART_LOOKS {
                        let down = loading.residency().instances.iter().any(|instance| {
                            instance.service_id == service
                                && !matches!(
                                    instance.state,
                                    ServiceState::Ready
                                        | ServiceState::Starting
                                        | ServiceState::Stopping
                                )
                        });
                        if down {
                            break;
                        }
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    if loading.begin_load(&model).is_ok() {
                        let _ = loading.load(&model);
                    }
                })
                .map_err(|_| ApiError::failed())?;
            Ok(unloaded)
        }
    }
}

/// How many times a restart looks whether the instance is down before it loads it anyway.
const RESTART_LOOKS: u32 = 300;

/// The run, when it is one of this root's; `404` otherwise.
fn known(root: &Path, run_id: RunId) -> Result<RunRecord, Refusal> {
    let dir = StateDir::new(root);
    let runs = RunStore::new(&dir);
    if !runs
        .list()
        .map_err(|error| refusal(error.into()))?
        .contains(&run_id)
    {
        return Err(ApiError::not_found());
    }
    runs.open(run_id)
        .and_then(|handle| handle.load())
        .map_err(|error| refusal(error.into()))
}

/// The run some request of this root made with `key`, when one did (D-F12-61).
fn keyed(root: &Path, key: &str) -> Option<RunRecord> {
    let dir = StateDir::new(root);
    let runs = RunStore::new(&dir);
    runs.list()
        .ok()?
        .into_iter()
        .rev()
        .filter_map(|id| runs.open(id).ok()?.load().ok())
        .find(|run| run.idempotency_key.as_deref() == Some(key))
}

// The checks a command makes before a run exists, then the thread that plans it: one story.
#[allow(clippy::too_many_lines)]
/// `POST /fire/v1/runs` (D-F12-61, D-F12-63, D-F12-66, D-F12-78): an attended setup run, planned
/// for the saved profile — measured and saved first when there is none — as far as it goes
/// without a person.
fn create_run(
    inner: &Arc<Inner>,
    request: &RunPlan,
    key: String,
    digest: Sha256Hex,
) -> Result<Accepted, Refusal> {
    if let Some(run) = keyed(&inner.root, &key) {
        return if run.request_sha256.as_ref() == Some(&digest) {
            Ok(Accepted::Run {
                run_id: run.run_id,
                started: false,
            })
        } else {
            Err(ApiError::refused(Reason::IdempotencyKeyReused))
        };
    }
    inner.idle()?;
    let lock = inner.writer()?;
    // A model named by its hub repository is looked up, and a candidate of the tier taken under
    // the lock the server holds, before the release is opened for the run (spec F12, D-F12-144;
    // F09, D-F09-142). A name in neither tier is the model the release does not hold.
    // And each other slot's model, held to its slot (spec F09, D-F09-146; F12, D-F12-146).
    let values: Vec<String> = request
        .model
        .iter()
        .map(|model| model.as_str().to_owned())
        .chain(
            request
                .models
                .iter()
                .map(|(slot, model)| format!("{}={}", slot.as_str(), model.as_str())),
        )
        .collect();
    let planned_slots = request
        .slots
        .clone()
        .unwrap_or_else(|| vec![fire_types::kb::Slot::Text]);
    let (named, others) =
        crate::commands::untested::named_models(&inner.root, &values, &planned_slots).map_err(
            |error| {
                if error.code == crate::exit::ExitCode::Usage {
                    ApiError::refused(Reason::ModelNotInCatalog).with_message(error.message)
                } else {
                    refusal(error)
                }
            },
        )?;
    let kb = Kb::open(&inner.root).map_err(|error| refusal(error.into()))?;
    let release = kb
        .release()
        .map_err(|error| refusal(plan::not_synced(error, build_info::channel())))?;
    // The licence classes switched on for this run, held to the release before the run exists
    // (spec F05, D-F05-43): a word that is no such class is the body's mistake.
    let licence_words: Vec<String> = request
        .licence_use
        .iter()
        .map(|word| word.as_str().to_owned())
        .collect();
    let licence_use = plan::licence_use_of(release, &licence_words, false)
        .map_err(|error| ApiError::refused(Reason::BodyInvalid).with_message(error.message))?;
    let development = kb
        .current()
        .is_some_and(|current| current.trust == fire_types::kb::TrustLevel::Development);
    // The saved profile; when there is none, the run waits for it to be measured and saved —
    // the answer is the run's record, which can only exist once the machine it is planned for
    // is known (D-F12-78). When the machine changed since the configuration was planned, the
    // saved profile is the old machine's, and it is measured again first (D-F12-66).
    let changed = rerun_of(inner).is_some();
    let profile = match saved_profile(&inner.root) {
        Some(profile) if !changed => profile,
        _ => {
            inner.save_profile().map_err(refusal)?;
            saved_profile(&inner.root).ok_or_else(ApiError::failed)?
        }
    };
    // Under `risky_steps: auto` a run is planned at the policy's grant unless the request names
    // one (spec F19, D-F19-11).
    let granted = request
        .max_class
        .or_else(|| {
            fire_agent::policy::policy_grant(&plan::run_policy(&StateDir::new(&inner.root)).0)
        })
        .unwrap_or(SafetyClass::S2);
    let dir = StateDir::new(&inner.root);
    let site = fire_agent::Site::new(release, &profile)
        .calibrated(plan::calibration(&dir))
        .granting(granted, crate::system::helper_for_planning(development))
        .on_device(
            request
                .device
                .as_ref()
                .map(fire_server::writers::DeviceRef::as_str),
        )
        .map_err(|refused| {
            ApiError::refused(Reason::DeviceRefused).with_message(refused.to_string())
        })?;
    let workload = request
        .workload
        .as_ref()
        .map(fire_server::writers::WorkloadSlug::as_str);
    if let Some(workload) = workload
        && !site.workloads().iter().any(|defined| defined == workload)
    {
        return Err(ApiError::refused(Reason::WorkloadNotDefined));
    }
    if let Some(model) = &named
        && site.catalog().entry(model).is_none()
        && site.untested().entry(model).is_none()
        && !site
            .catalog()
            .entries
            .iter()
            .any(|entry| entry.artifact(model).is_some())
    {
        return Err(
            ApiError::refused(Reason::ModelNotInCatalog).with_message(format!(
                "the release of the knowledge base in use holds no model `{model}`"
            )),
        );
    }
    drop(site);
    drop(kb);

    // The run is made, with the request's key and digest in its record, on a thread of its own;
    // this request waits only for it to exist.
    let machine_id = fire_state::layout::check_writable(&inner.root)
        .map_err(|error| refusal(error.into()))?
        .machine_id;
    {
        let mut state = inner.state();
        Inner::idle_in(&state)?;
        state.planning = true;
    }
    let (made, exists) = mpsc::sync_channel::<RunId>(1);
    let request = request.clone();
    let worker = Arc::clone(inner);
    let superseding = Arc::clone(&lock);
    let spawned = std::thread::Builder::new()
        .name("fire-serve-plan".to_owned())
        .spawn(move || {
            let dir = StateDir::new(&worker.root);
            let Ok(kb) = Kb::open(&worker.root) else {
                return;
            };
            let Ok(release) = kb.release() else {
                return;
            };
            let Some(profile) = saved_profile(&worker.root) else {
                return;
            };
            // What is found on this machine, as far as it is remembered (spec F05, D-F05-46).
            let found = crate::found::candidates(&profile.model_stores);
            let lookup = remembered(&dir, &found, &worker.root);
            let Ok(site) = fire_agent::Site::new(release, &profile)
                .finding(&lookup)
                .calibrated(plan::calibration(&dir))
                .granting(granted, crate::system::helper_for_planning(development))
                .on_device(
                    request
                        .device
                        .as_ref()
                        .map(fire_server::writers::DeviceRef::as_str),
                )
            else {
                return;
            };
            let Ok(brain) = plan::open_brain(&dir, None) else {
                return;
            };
            let listener = Box::new(FirstEvent(Some(made)));
            let model = named;
            let planned = plan::begin(
                &dir,
                &lock,
                machine_id,
                &site,
                brain.as_ref(),
                plan::Asked {
                    others: &others,
                    untested: request.untested,
                    licence_use: &licence_use,
                    intent: request.intent,
                    model: model.as_deref(),
                    workload: request
                        .workload
                        .as_ref()
                        .map(fire_server::writers::WorkloadSlug::as_str),
                    // The slots the request named, `text` when it named none (D-F09-94).
                    slots: request
                        .slots
                        .as_deref()
                        .unwrap_or(&[fire_types::kb::Slot::Text]),
                    attendance: fire_agent::Attendance::Attended,
                    keyed: Some((&key, &digest)),
                },
                Some(listener),
            );
            // What stopped the planning is said where `fire serve` says what goes wrong: its
            // standard error, with the command's own sentence. The run's files say where it
            // stands.
            if let Err(error) = &planned {
                use std::io::Write as _;
                let mut stderr = std::io::stderr().lock();
                let _ = writeln!(
                    stderr,
                    "fire: a run the page asked for stopped: {}",
                    error.message
                );
            }
            // Under a policy that says `auto`, the run is approved by it and carried out: what
            // a controller asks for needs no click (spec F19, D-F19-11). What the policy refuses
            // is laid into the run's review before the page is told that the planning ended, so
            // the review the page reads then says why (D-F19-85).
            let approved = match &planned {
                Ok(planned) => match &planned.stop {
                    plan::Stop::Review(made) => by_policy(&worker, &lock, made),
                    _ => None,
                },
                Err(_) => None,
            };
            worker.state().planning = false;
            worker.told();
            if let Some(approved) = approved {
                approved.carry(&worker);
            }
        });
    if spawned.is_err() {
        inner.state().planning = false;
        return Err(ApiError::failed());
    }
    let run_id = made_run(&exists)?;
    // The new plan takes the place of every older one nobody approved (D-F12-92).
    supersede(inner, &superseding, run_id);
    Ok(Accepted::Run {
        run_id,
        started: true,
    })
}

/// Closes every older setup run that waits for a person before its approval — in `PLAN`,
/// `REVIEW` or `PAUSED_BRAIN`, with no approval in its plan — because the plan just made took its
/// place (D-F12-92): a `superseded` line naming `newer`, then `CANCELLED`. A run an approval
/// names has effects, and `resume` and `undo` stay its own: it is left alone. A run that cannot
/// be closed is said on the server's standard error and left as it is; the new run stands.
fn supersede(inner: &Inner, lock: &StateLock, newer: RunId) {
    let dir = StateDir::new(&inner.root);
    let runs = RunStore::new(&dir);
    let Ok(ids) = runs.list() else {
        return;
    };
    for id in ids.into_iter().filter(|id| *id != newer) {
        let waits = runs.open(id).ok().and_then(|handle| {
            let run = handle.load().ok()?;
            let approved = handle
                .plan()
                .ok()?
                .is_some_and(|plan| plan.approval.is_some());
            Some(
                run.kind == RunKind::Setup
                    && !approved
                    && matches!(
                        run.state,
                        RunState::Plan | RunState::Review | RunState::PausedBrain
                    ),
            )
        });
        if waits != Some(true) {
            continue;
        }
        let closed = fire_agent::RunFiles::open(&dir, lock, id)
            .and_then(|(mut files, _)| files.supersede(newer));
        if let Err(error) = closed {
            use std::io::Write as _;
            let _ = writeln!(
                std::io::stderr().lock(),
                "fire: runs/{id}, which runs/{newer} takes the place of, could not be closed: {error}"
            );
        }
    }
}

/// The run a planner made, once its first line is written; `500 failed` when the planner ended
/// without one, having dropped its sender. Waited for as an event and not for a length of time:
/// before its first line a planner reads files and checks the request, and a crowded machine
/// can take longer over that than any bound would allow (D-F12-141).
fn made_run(exists: &mpsc::Receiver<RunId>) -> Result<RunId, Refusal> {
    exists.recv().map_err(|_| ApiError::failed())
}

/// Hands on the run's id with its first event: the run exists once its first line is written.
struct FirstEvent(Option<mpsc::SyncSender<RunId>>);

impl fire_agent::events::Publish for FirstEvent {
    fn publish(&mut self, event: &fire_types::RunEvent) {
        if let Some(sender) = self.0.take() {
            let _ = sender.try_send(event.run_id);
        }
    }
}

/// The profile `fire probe --save` wrote, when there is one.
fn saved_profile(root: &Path) -> Option<fire_types::MachineProfile> {
    let place = fire_state::RelPath::new("machine/profile.json").ok()?;
    StateDir::new(root).read_json(&place).ok().flatten()
}

/// `POST /fire/v1/runs/{run_id}/answers` (`AR-F09-24`): the answer is written, and the run is
/// carried on to its review on a thread of its own.
fn answer(
    inner: &Arc<Inner>,
    run_id: RunId,
    question: &str,
    option: &str,
) -> Result<Accepted, Refusal> {
    known(&inner.root, run_id)?;
    inner.idle()?;
    let lock = inner.writer()?;
    let dir = StateDir::new(&inner.root);
    plan::answer(&dir, &lock, run_id, question, option).map_err(|refused| match refused {
        plan::Unanswered::NotInState(sentence) => {
            ApiError::refused(Reason::RunNotInState).with_message(sentence)
        }
        plan::Unanswered::Failed(error) => refusal(error),
    })?;
    carry_on(inner, run_id)?;
    Ok(Accepted::Run {
        run_id,
        started: false,
    })
}

/// Carries a run that stopped before its review on, as far as it goes (`AR-F09-24`).
fn carry_on(inner: &Arc<Inner>, run_id: RunId) -> Result<(), Refusal> {
    inner.carry(run_id, (false, None), move |inner| {
        planned_on(inner, run_id, |dir, lock, site, brain| {
            plan::carry_on(dir, lock, site, brain, run_id, None).map(|_| ())
        })
    })
}

/// Calls `work` with what a run is planned on: the root, the lock, the site its record's
/// constraints make of the saved profile, and the chosen brain.
fn planned_on(
    inner: &Inner,
    run_id: RunId,
    work: impl FnOnce(
        &StateDir,
        &StateLock,
        &fire_agent::Site<'_>,
        &dyn fire_brain::Brain,
    ) -> Result<(), CliError>,
) -> Result<(), CliError> {
    let dir = StateDir::new(&inner.root);
    let lock = inner
        .writer()
        .map_err(|_| plan_failed("the lock was not held"))?;
    let kb = Kb::open(&inner.root)?;
    let release = kb
        .release()
        .map_err(|error| plan::not_synced(error, build_info::channel()))?;
    let development = kb
        .current()
        .is_some_and(|current| current.trust == fire_types::kb::TrustLevel::Development);
    let profile =
        saved_profile(&inner.root).ok_or_else(|| plan_failed("no machine profile is saved"))?;
    let constraints = plan::constraints_of(&dir, run_id)?;
    let found = crate::found::candidates(&profile.model_stores);
    let lookup = remembered(&dir, &found, &inner.root);
    let site = plan::site_of(release, &profile, &dir, &constraints, development)?.finding(&lookup);
    let brain = plan::open_brain(&dir, None)?;
    work(&dir, &lock, &site, brain.as_ref())
}

/// Which found file a pin is, by what `store/found.json` remembers (spec F05, D-F05-46): the
/// lookup every plan this server makes passes, as `fire setup`'s does. It reads no file —
/// reading a model file can take minutes, and a plan the page asks for is made while it
/// waits — so a file first seen is offered once a setup run has read it. Whether a found file
/// would be linked or copied follows the root's scope, read as `fire setup` reads it; a scope that
/// cannot be read is taken as the system's, where a found file is copied and never linked.
fn remembered<'a>(
    dir: &'a StateDir,
    found: &'a [fire_store::Candidate],
    root: &Path,
) -> impl Fn(&fire_types::kb::ArtifactPin) -> Option<fire_types::FoundSource> + 'a {
    let scope = fire_state::resolve(
        Some(root),
        None,
        fire_state::Os::current(),
        &fire_state::ProcessEnv,
    )
    .map(|resolved| resolved.scope);
    crate::found::lookup(
        dir,
        found,
        !matches!(scope, Ok(fire_types::InstallScope::User)),
    )
}

/// `POST /fire/v1/runs/{run_id}/picks` (D-F12-81): a model for one slot of a run in its review,
/// picked through the run machine as `fire plan --model` picks it, on a thread of its own.
fn pick(
    inner: &Arc<Inner>,
    run_id: RunId,
    slot: Slot,
    model: &ModelName,
) -> Result<Accepted, Refusal> {
    let run = known(&inner.root, run_id)?;
    let dir = StateDir::new(&inner.root);
    let approved = RunStore::new(&dir)
        .open(run_id)
        .and_then(|handle| handle.plan())
        .map_err(|error| refusal(error.into()))?
        .is_some_and(|plan| plan.approval.is_some());
    if run.kind != RunKind::Setup || run.state != RunState::Review || approved {
        return Err(
            ApiError::refused(Reason::RunNotInState).with_message(format!(
                "runs/{run_id} is not a plan in review that waits for its approval"
            )),
        );
    }
    if !run.slots.iter().any(|planned| planned == slot.as_str()) {
        return Err(ApiError::refused(Reason::BodyInvalid)
            .with_message(format!("runs/{run_id} plans no slot `{}`", slot.as_str())));
    }
    let model = model.to_string();
    // The catalogue's word on the model, before anything is written.
    let held = {
        let kb = Kb::open(&inner.root).map_err(|error| refusal(error.into()))?;
        let release = kb
            .release()
            .map_err(|error| refusal(plan::not_synced(error, build_info::channel())))?;
        let profile = saved_profile(&inner.root).ok_or_else(ApiError::failed)?;
        fire_agent::Site::new(release, &profile)
            .catalog()
            .entry(&model)
            .is_some()
    };
    if !held {
        return Err(ApiError::refused(Reason::BodyInvalid).with_message(format!(
            "the release of the knowledge base in use holds no model `{model}`"
        )));
    }
    inner.idle()?;
    inner.writer()?;
    inner.carry(run_id, (false, None), move |inner| {
        planned_on(inner, run_id, |dir, lock, site, brain| {
            plan::pick(dir, lock, site, brain, run_id, (slot, &model))
        })
    })?;
    Ok(Accepted::Run {
        run_id,
        started: true,
    })
}

/// `POST /fire/v1/runs/{run_id}/cancel` (D-F12-81): the run this server carries from `EXECUTE` on
/// has its own cancel set, and ends `CANCELLED`; a run that ended is as it is.
fn cancel(inner: &Arc<Inner>, run_id: RunId) -> Result<Accepted, Refusal> {
    let run = known(&inner.root, run_id)?;
    {
        let state = inner.state();
        if state.carrying == Some(run_id)
            && let Some(flag) = &state.cancel
        {
            flag.store(true, Ordering::SeqCst);
            return Ok(Accepted::Run {
                run_id,
                started: true,
            });
        }
    }
    if matches!(
        run.state,
        RunState::Done | RunState::Failed | RunState::Cancelled
    ) {
        return Ok(Accepted::Run {
            run_id,
            started: false,
        });
    }
    Err(
        ApiError::refused(Reason::RunNotInState).with_message(format!(
            "runs/{run_id} is not being carried out by this server, so there is nothing to stop; a \
         plan in review is set aside by planning again"
        )),
    )
}

/// `POST /fire/v1/runs/{run_id}/restart` (D-F12-81, D-F12-69): a run that waits for a restart and
/// whose approval granted S4 is carried as `fire setup --resume <run> --reboot now` carries it,
/// which asks the helper to restart the machine.
fn restart(inner: &Arc<Inner>, run_id: RunId) -> Result<Accepted, Refusal> {
    let run = known(&inner.root, run_id)?;
    if run.state != RunState::WaitingReboot {
        return Err(ApiError::refused(Reason::RunNotInState)
            .with_message(format!("runs/{run_id} does not wait for a restart")));
    }
    let approval = RunStore::new(&StateDir::new(&inner.root))
        .open(run_id)
        .and_then(|handle| handle.plan())
        .map_err(|error| refusal(error.into()))?
        .and_then(|plan| plan.approval)
        .filter(|approval| approval.granted() >= SafetyClass::S4)
        .ok_or_else(|| {
            ApiError::refused(Reason::RunNotInState).with_message(format!(
                "the approval of runs/{run_id} did not grant S4, which a restart asked of Fire \
                 needs: restart the computer yourself"
            ))
        })?;
    inner.idle()?;
    inner.writer()?;
    carry_setup(inner, run_id, approval.consent, Reboot::Now)?;
    Ok(Accepted::Run {
        run_id,
        started: true,
    })
}

/// Whether the brain asked for can be used here (D-F12-83). `Some`: the selection stored already
/// is the answer, unchanged. A refusal says what is missing, and the terminal command that gives it.
fn brain_ready(
    inner: &Inner,
    kind: BrainKind,
    id: Option<&BrainId>,
) -> Result<Option<fire_brain::BrainSelection>, Refusal> {
    let not_ready =
        |sentence: String| ApiError::refused(Reason::BrainNotReady).with_message(sentence);
    // The row of the id, when one is named: of the kind asked for (D-F12-86).
    let row = match id {
        None => None,
        Some(id) => {
            let report = crate::commands::brain::list(&inner.global(), None).map_err(refusal)?;
            let list: fire_server::documents::brain::BrainList =
                serde_json::from_value(report.json).map_err(|_| ApiError::failed())?;
            let Some(row) = list.brains.into_iter().find(|row| row.id == id.as_str()) else {
                return Err(ApiError::refused(Reason::BodyInvalid).with_message(format!(
                    "the release of the knowledge base in use offers no brain `{}`",
                    id.as_str()
                )));
            };
            if row.choice != Some(kind) {
                return Err(ApiError::refused(Reason::BodyInvalid).with_message(format!(
                    "the brain `{}` is not one a choice of the kind `{}` makes",
                    row.id,
                    kind.as_str()
                )));
            }
            Some(row)
        }
    };
    match kind {
        BrainKind::None => Ok(None),
        BrainKind::Local => {
            let Some(row) = row else {
                return Ok(None);
            };
            if row.meets_minimum == Some(false) {
                return Err(not_ready(format!(
                    "this machine is below the minimum of the brain `{}`{}",
                    row.id,
                    row.minimum
                        .as_ref()
                        .map(|minimum| format!(": {minimum}"))
                        .unwrap_or_default()
                )));
            }
            Ok(None)
        }
        BrainKind::Ever => {
            if crate::commands::auth::signed_in(&inner.global()).map_err(refusal)? {
                Ok(None)
            } else {
                Err(not_ready(
                    "the hosted brain needs this machine signed in: sign in first (`fire auth \
                     login`)"
                        .to_owned(),
                ))
            }
        }
        BrainKind::Byok => {
            let config: Config = StateDir::new(&inner.root)
                .read_json(&RelPath::new(layout::files::CONFIG).map_err(|_| ApiError::failed())?)
                .map_err(|error| refusal(error.into()))?
                .unwrap_or_default();
            let stored = BrainSelection::read_or_none(&config).0;
            if stored.kind == BrainKind::Byok {
                Ok(Some(stored))
            } else {
                Err(not_ready(
                    "a brain with a key of your own is chosen in a terminal, with `fire brain set \
                     byok`: this page never takes a key"
                        .to_owned(),
                ))
            }
        }
    }
}

fn plan_failed(sentence: &str) -> CliError {
    CliError {
        code: ExitCode::Failed,
        message: sentence.to_owned(),
        holder_pid: None,
        reason: None,
    }
}

/// An approval the policy in force gave a run the local API planned (spec F19, D-F19-11), to be
/// written once the planning is over: [`approve`] refuses while a run is being planned.
struct ByPolicy {
    run_id: RunId,
    digest: Sha256Hex,
    approval: Approval,
    reboot: Reboot,
}

impl ByPolicy {
    /// Writes the approval and carries the run, as a person's approval through the page would.
    fn carry(self, inner: &Arc<Inner>) {
        let consent = sorted(self.approval.consent.clone());
        if let Err(refused) = approve(
            inner,
            self.run_id,
            &self.digest,
            (consent, Some(self.approval)),
            self.reboot,
        ) {
            not_by_policy(self.run_id, &refused.to_string());
        }
    }
}

/// Says on standard error that the policy in force does not approve `run_id`.
fn not_by_policy(run_id: RunId, detail: &str) {
    use std::io::Write as _;
    let mut stderr = std::io::stderr().lock();
    let _ = writeln!(
        stderr,
        "fire: the policy in force does not approve runs/{run_id}, which waits at its review: {detail}"
    );
}

/// What the policy in force says of a run the local API planned, `made` (spec F19, D-F19-11):
/// when it says `auto`, the approval of what the review shows, within the policy's grant and
/// with the consents it gives. A refusal leaves the run at its review: its reason is said on
/// standard error and laid into the review as `policy_refusal`, with each step the policy left to
/// a person (D-F19-85). Nothing at all under a policy that approves nothing by itself.
///
/// The policy is asked of the plan's steps, so its sentences count steps
/// (`policy::Numbered::Steps`).
fn by_policy(inner: &Arc<Inner>, lock: &StateLock, made: &plan::Made) -> Option<ByPolicy> {
    use fire_agent::policy::{self, Numbered};

    let run_id = made.run_id;
    let dir = StateDir::new(&inner.root);
    let (in_force, attachment) = plan::run_policy(&dir);
    policy::policy_grant(&in_force)?;
    let handle = RunStore::new(&dir).open(run_id).ok()?;
    let stored = handle.plan().ok()??;
    let digest = stored.actions_sha256.clone()?;
    let needed: Vec<ConsentFlag> = made
        .review
        .consents
        .as_ref()
        .map(|needs| needs.iter().map(|need| need.flag).collect())
        .unwrap_or_default();
    let classes: Vec<(u32, SafetyClass)> = stored
        .steps
        .iter()
        .map(|step| (step.n, step.safety))
        .collect();
    // The refusal is kept where the page reads it, from the document the planning handed back:
    // never one read back from the file (D-F19-85).
    let left = |refused: &fire_agent::execute::Refused, unverified: &[policy::Unverified]| {
        not_by_policy(run_id, &refused.detail);
        let refusal = policy::refusal_of(refused, &classes, unverified);
        let kept = fire_agent::RunFiles::open(&dir, lock, run_id)
            .and_then(|(files, _)| files.write_policy_refusal(&made.document, &refusal));
        if let Err(error) = kept {
            not_by_policy(
                run_id,
                &format!("and its review could not keep the reason: {error}"),
            );
        }
    };
    // A system change nobody has verified is a person's to approve (spec F19, D-F19-78), as the
    // signed release the plan was made with states each variant (D-F19-83). A release that cannot
    // be read, or that is not the plan's, approves nothing by policy.
    let release = Kb::open(&inner.root)
        .ok()
        .and_then(|kb| kb.release().ok().cloned());
    let Some(release) = release else {
        not_by_policy(
            run_id,
            "the knowledge base's release cannot be read, so nothing can say what was verified",
        );
        return None;
    };
    let unverified = match policy::unverified_as_planned(
        &release,
        stored.kb_release,
        stored
            .steps
            .iter()
            .map(|step| (step.n, &step.recipe, step.variant.as_deref())),
    ) {
        Ok(unverified) => unverified,
        Err(refused) => {
            left(&refused, &[]);
            return None;
        }
    };
    match policy::approve_by_policy(
        Numbered::Steps,
        &classes,
        &needed,
        &unverified,
        &in_force,
        policy::origin_of(attachment.as_ref()),
        Timestamp::now(),
    ) {
        Ok(approval) => {
            // A restart the policy makes Fire's is asked for once the wait is written (D-F19-17);
            // one it leaves to the controller is the controller's (D-F19-16).
            let reboot = if in_force.reboot.value == fire_types::RebootPolicy::Immediate
                && approval.granted() >= SafetyClass::S4
            {
                Reboot::Now
            } else if in_force.reboot.value == fire_types::RebootPolicy::Delegate {
                Reboot::Delegate
            } else {
                Reboot::Later
            };
            Some(ByPolicy {
                run_id,
                digest,
                approval,
                reboot,
            })
        }
        Err(refused) => {
            left(&refused, &unverified);
            None
        }
    }
}

/// `POST /fire/v1/runs/{run_id}/approval` (D-F12-58, D-F12-61, D-F12-69): the approval is the
/// digest of the list the page was shown, at the grant the plan was made at, with the consents
/// its review asks for; then the run is carried as `fire setup --resume` carries it.
fn approve(
    inner: &Arc<Inner>,
    run_id: RunId,
    digest: &Sha256Hex,
    (consent, by_policy): (Vec<ConsentFlag>, Option<Approval>),
    reboot: Reboot,
) -> Result<Accepted, Refusal> {
    let run = known(&inner.root, run_id)?;
    let dir = StateDir::new(&inner.root);
    let handle = RunStore::new(&dir)
        .open(run_id)
        .map_err(|error| refusal(error.into()))?;
    let stored = handle.plan().map_err(|error| refusal(error.into()))?;
    let review = setup::stored_review(&dir, &handle).ok();
    let grant = review
        .as_ref()
        .and_then(|review| review.grant)
        .unwrap_or(SafetyClass::S2);
    if let Some(approved) = stored.as_ref().and_then(|plan| plan.approval.as_ref()) {
        let same = stored
            .as_ref()
            .and_then(|plan| plan.actions_sha256.as_ref())
            == Some(digest)
            && approved.granted() == grant
            && sorted(approved.consent.clone()) == consent;
        return if same {
            Ok(Accepted::Run {
                run_id,
                started: false,
            })
        } else {
            Err(ApiError::refused(Reason::AlreadyApproved))
        };
    }
    if run.state != RunState::Review {
        return Err(ApiError::refused(Reason::RunNotInState));
    }
    let plan = stored.ok_or_else(|| ApiError::refused(Reason::RunNotInState))?;
    if plan.actions_sha256.as_ref() != Some(digest) {
        return Err(ApiError::of(
            ErrorClass::ApprovalNeeded,
            "the list this approval names is not the plan's list: read the review again",
        )
        .with_reason(Some(fire_types::ActionCode::ActionsChanged.as_str())));
    }
    let needed: Vec<ConsentFlag> = review
        .as_ref()
        .and_then(|review| review.consents.as_ref())
        .map(|needs| needs.iter().map(|need| need.flag).collect())
        .unwrap_or_default();
    if let Some(flag) = consent.iter().find(|flag| !needed.contains(flag)) {
        return Err(ApiError::refused(Reason::BodyInvalid).with_message(format!(
            "the plan does not need the consent `{}`",
            flag.as_str()
        )));
    }
    if let Some(flag) = needed.iter().find(|flag| !consent.contains(flag)) {
        return Err(ApiError::of(
            ErrorClass::ApprovalNeeded,
            format!(
                "nothing was done: the plan needs the consent `{}`, which was not given",
                flag.as_str()
            ),
        )
        .with_reason(Some(fire_types::ActionCode::ConsentMissing.as_str())));
    }
    if reboot == Reboot::Now && grant < SafetyClass::S4 {
        return Err(ApiError::refused(Reason::RunNotInState)
            .with_message("a restart is asked for only by a plan made at S4"));
    }
    inner.idle()?;
    let lock = inner.writer()?;
    // Through the run, which writes the `approved` line the stream reads as the event (spec
    // F09, D-F09-111).
    let (mut files, _) = fire_agent::RunFiles::open(&dir, &lock, run_id)
        .map_err(|error| refusal(plan::agent_error(error)))?;
    let approval = by_policy.unwrap_or_else(|| Approval {
        by: ApprovedBy::User,
        at: Timestamp::now(),
        max_class: (grant > SafetyClass::S2).then_some(grant),
        consent: consent.clone(),
        policy: None,
    });
    files
        .approve(&approval)
        .map_err(|error| refusal(plan::agent_error(error)))?;
    drop(files);
    carry_setup(inner, run_id, consent, reboot)?;
    Ok(Accepted::Run {
        run_id,
        started: true,
    })
}

fn sorted(mut flags: Vec<ConsentFlag>) -> Vec<ConsentFlag> {
    flags.sort_unstable_by_key(|flag| flag.as_str());
    flags.dedup();
    flags
}

/// `POST /fire/v1/runs/{run_id}/resume` (D-F09-60, D-F09-78, D-F12-63): a run that waits for its
/// brain is planned on; an approved run that was interrupted, or waits for a restart, is carried
/// on as `fire setup --resume` carries it.
fn resume(inner: &Arc<Inner>, run_id: RunId) -> Result<Accepted, Refusal> {
    let run = known(&inner.root, run_id)?;
    if matches!(run.state, RunState::Plan | RunState::PausedBrain) {
        inner.idle()?;
        inner.writer()?;
        carry_on(inner, run_id)?;
        return Ok(Accepted::Run {
            run_id,
            started: true,
        });
    }
    let dir = StateDir::new(&inner.root);
    let interrupted = setup::interrupted(&RunStore::new(&dir)).map_err(refusal)?;
    if interrupted != Some(run_id) {
        return Err(ApiError::refused(Reason::RunNotInState));
    }
    let approval = RunStore::new(&dir)
        .open(run_id)
        .and_then(|handle| handle.plan())
        .map_err(|error| refusal(error.into()))?
        .and_then(|plan| plan.approval)
        .ok_or_else(|| ApiError::refused(Reason::RunNotInState))?;
    inner.idle()?;
    inner.writer()?;
    carry_setup(inner, run_id, approval.consent, carried_reboot(&inner.root))?;
    Ok(Accepted::Run {
        run_id,
        started: true,
    })
}

/// The restart a run carried on asks for: the controller's under a policy that leaves restarts to
/// it (spec F19, D-F19-16), so that a later wait sets no hook in a profile either; `later`
/// otherwise — a restart is never the server's own choice on a resume (D-F12-69).
fn carried_reboot(root: &Path) -> Reboot {
    let dir = StateDir::new(root);
    let config = attach::config(&dir).unwrap_or_default();
    let attachment = attach::current(&dir).ok().flatten();
    if fire_types::effective_policy(&config, attachment.as_ref())
        .reboot
        .value
        == fire_types::RebootPolicy::Delegate
    {
        Reboot::Delegate
    } else {
        Reboot::Later
    }
}

impl ServeHost {
    /// At the server's start: carries on the setup that waits for a restart the controller makes
    /// (`hook: service`) when the machine has restarted since (spec F19, D-F19-16,
    /// `AR-F12-F19-4`) — the hook of a delegated restart is Fire's service, which starts `fire
    /// serve` at boot. On the boot the run waited on nothing is done: it still waits. Whoever
    /// asks to carry it on next is told it is carried (`OPERATION_IN_PROGRESS`), or that it has
    /// ended (`RUN_NOT_IN_STATE`).
    pub(crate) fn carry_waiting_on(&self) {
        let inner = &self.inner;
        let standin = inner.development.os_standin.as_deref();
        let Some((run_id, consent)) = setup::restarted_for_service(&inner.root, standin) else {
            return;
        };
        let carried = inner
            .idle()
            .and_then(|()| inner.writer().map(|_| ()))
            .and_then(|()| carry_setup(inner, run_id, consent, carried_reboot(&inner.root)));
        if let Err(refused) = carried {
            use std::io::Write as _;
            let _ = writeln!(
                std::io::stderr().lock(),
                "fire: runs/{run_id}, which waits for a restart the controller makes, could not be \
                 carried on at start: {}",
                refused.message()
            );
        }
    }
}

/// Carries an approved run as `fire setup --resume <run> --yes` does, with the server's
/// development flags, the engines stopped first and read again after (D-F12-68).
fn carry_setup(
    inner: &Arc<Inner>,
    run_id: RunId,
    consent: Vec<ConsentFlag>,
    reboot: Reboot,
) -> Result<(), Refusal> {
    let development = inner.development.clone();
    let stop = Arc::new(AtomicBool::new(false));
    let flag = Arc::clone(&stop);
    inner.carry(run_id, (true, Some(flag)), move |inner| {
        let flags = cli::SetupArgs {
            intent: None,
            model: Vec::new(),
            workload: None,
            device: None,
            // A run carried on keeps the slots it recorded.
            slots: Vec::new(),
            // And the models nobody has run that it was asked to list (spec F09, D-F09-142).
            untested: false,
            // And the licence classes it switched on: they are in its recorded constraints.
            licence_use: Vec::new(),
            brain: None,
            // The machine the run was planned for: the recorded one, for a release trusted for
            // development; this one, probed again, otherwise (D-F12-79).
            profile: development.profile,
            fast: false,
            yes: true,
            // The server's run asks nobody on a terminal: it has none.
            headless: true,
            consent: consent
                .iter()
                .map(|flag| flag.as_str().to_owned())
                .collect(),
            new: false,
            idempotency_key: None,
            events: None,
            artifact_source: development.artifact_source,
            download_rate: development.download_rate,
            max_class: None,
            reboot: Some(match reboot {
                Reboot::Later => cli::RebootArg::Later,
                Reboot::Now => cli::RebootArg::Now,
                Reboot::Delegate => cli::RebootArg::Delegate,
            }),
            resume: Some(run_id.to_string()),
            os_standin: development.os_standin,
        };
        // A download's progress reads no journal line: it is put on the stream here, after the
        // lines it follows (D-F12-64).
        let events = inner.events.clone();
        let told = move |event: &fire_types::RunEvent| {
            events.run_event(event);
        };
        setup::run_carried(
            &inner.global(),
            &flags,
            setup::Carrier {
                stop: &stop,
                told: Some(&told),
            },
        )
        .map(|_| ())
    })
}

/// `fire_brain`'s kind, as the command line's argument.
const fn brain_kind(kind: fire_brain::BrainKind) -> cli::BrainKindArg {
    match kind {
        fire_brain::BrainKind::Local => cli::BrainKindArg::Local,
        fire_brain::BrainKind::Ever => cli::BrainKindArg::Ever,
        fire_brain::BrainKind::Byok => cli::BrainKindArg::Byok,
        fire_brain::BrainKind::None => cli::BrainKindArg::None,
    }
}

/// The error document a command's failure is, as `fire --json` prints it.
fn body_of(error: &CliError) -> ErrorBody {
    ErrorBody {
        code: error.code.name().to_owned(),
        exit_code: error.code.number(),
        message: error.message.clone(),
        holder_pid: error.holder_pid,
        holder: None,
        reason: error.reason.map(str::to_owned),
    }
}

/// A command's refusal, as the answer to the request that asked for it: the command's class and
/// number where the server has them (D-F12-70), at that class's HTTP status.
pub(crate) fn refusal(error: CliError) -> ApiError {
    let class = match error.code {
        ExitCode::Usage => ErrorClass::Usage,
        ExitCode::StateNotInitialised => ErrorClass::StateNotInitialised,
        ExitCode::StateLocked => ErrorClass::StateLocked,
        ExitCode::StateUnsupported => ErrorClass::StateUnsupported,
        ExitCode::PermissionDenied => ErrorClass::PermissionDenied,
        ExitCode::UnsupportedPlatform => ErrorClass::UnsupportedPlatform,
        ExitCode::ApprovalNeeded => ErrorClass::ApprovalNeeded,
        ExitCode::KbNotSynced => ErrorClass::KbNotSynced,
        ExitCode::KbIntegrity => ErrorClass::KbIntegrity,
        ExitCode::KbUnavailable => ErrorClass::KbUnavailable,
        // A refusal about the state of things (spec F12, D-F12-70): `UPDATES_MANAGED`,
        // `UPDATE_NOT_ON_PROBATION`, `LAYOUT_NOT_ALLOWED`.
        ExitCode::Conflict => ErrorClass::Conflict,
        _ => ErrorClass::Failed,
    };
    ApiError::of(class, error.message)
        .with_reason(error.reason)
        .with_holder_pid(error.holder_pid)
}

/// The attachment's public view as this server knows it (spec F19, D-F19-8).
fn attachment_view(
    inner: &Inner,
    attachment: Option<&fire_types::Attachment>,
) -> fire_types::AttachmentView {
    let config = attach::config(&StateDir::new(&inner.root)).unwrap_or_default();
    fire_types::AttachmentView::of(&config, attachment, None)
}

/// The runs that still have effects, newest first (D-F12-63, D-F12-74).
fn undo_list(root: &Path) -> Result<UndoList, CliError> {
    let dir = StateDir::new(root);
    let runs = RunStore::new(&dir);
    let mut ids = runs.list()?;
    ids.reverse();
    let mut listed = Vec::new();
    for run_id in ids {
        let handle = runs.open(run_id)?;
        let standing = fire_state::undo::standing(&handle)?;
        if standing.open.is_empty() && standing.kept.is_empty() {
            continue;
        }
        let records = handle.read_undo()?.0;
        let kept_bytes = standing
            .kept
            .iter()
            .filter_map(|seq| records.iter().find(|record| record.seq == *seq))
            .filter_map(|record| match &record.action {
                fire_types::UndoAction::RemoveArtifact { artifact } => Some(artifact),
                _ => None,
            })
            .flat_map(|artifact| fire_store::files_of(&dir, artifact))
            .filter_map(|file| std::fs::metadata(root.join(file)).ok())
            .map(|metadata| metadata.len())
            .sum();
        listed.push(UndoableRun {
            run_id,
            open: u64::try_from(standing.open.len()).unwrap_or(u64::MAX),
            kept: u64::try_from(standing.kept.len()).unwrap_or(u64::MAX),
            kept_bytes,
            may_undo: fire_recipe::exec::undo_order(&dir, run_id).is_ok(),
        });
    }
    Ok(UndoList { runs: listed })
}

/// What the page may do now (D-F12-65): the setup run it is about, what that run waits for,
/// the commands this `Host` would accept, and who holds the lock.
fn setup_of(inner: &Inner) -> SetupState {
    let (carrying, busy, cancellable, planning) = {
        let state = inner.state();
        (
            state.carrying,
            Inner::idle_in(&state).is_err(),
            state.cancel.is_some(),
            state.planning,
        )
    };
    let dir = StateDir::new(&inner.root);
    let runs = RunStore::new(&dir);
    let records: Vec<RunRecord> = runs
        .list()
        .unwrap_or_default()
        .into_iter()
        .rev()
        .filter_map(|id| runs.open(id).ok()?.load().ok())
        .filter(|run| run.kind == RunKind::Setup)
        .collect();
    let interrupted = setup::interrupted(&runs).ok().flatten();
    // The run carried, else the newest: the one the person acted on last. An older run is never
    // named over a newer one, whatever it waits for (D-F12-93).
    let run = carrying
        .and_then(|id| records.iter().find(|run| run.run_id == id))
        .or_else(|| records.first());
    let question = run
        .filter(|run| run.state == RunState::Plan)
        .and_then(|run| plan::waiting(&dir, run.run_id).ok().flatten())
        .is_some_and(|stop| matches!(stop, plan::Stop::Question { .. }));
    // A run waits for a person only once nothing plans or carries it, and for its approval only
    // once its review can be read: its state moves to `REVIEW` a moment before the review is
    // written (D-F12-87).
    let quiet = !planning && carrying.is_none();
    let reviewed = run.is_some_and(|run| {
        runs.open(run.run_id)
            .is_ok_and(|handle| setup::stored_review(&dir, &handle).is_ok())
    });
    let approval = run.and_then(|run| {
        runs.open(run.run_id)
            .ok()
            .and_then(|handle| handle.plan().ok().flatten())
            .and_then(|plan| plan.approval)
    });
    let approved = approval.is_some();
    let waiting = run.and_then(|run| match run.state {
        RunState::Review if !approved && quiet && reviewed => Some(Waiting::Approval),
        RunState::Plan if question && quiet => Some(Waiting::Question),
        RunState::WaitingReboot => Some(Waiting::Reboot),
        RunState::PausedBrain if quiet => Some(Waiting::Brain),
        _ => None,
    });
    let (writer, holder_pid) = writer_of(&inner.root);
    let free = !busy && writer != Some(Holder::Other);
    let synced = Kb::open(&inner.root).is_ok_and(|kb| kb.release().is_ok());
    let mut offers = Vec::new();
    if free && synced {
        offers.push(Offer::Plan);
    }
    if cancellable && run.is_some_and(|run| carrying == Some(run.run_id)) {
        offers.push(Offer::Cancel);
    }
    if free {
        match waiting {
            Some(Waiting::Approval) => offers.extend([Offer::Pick, Offer::Approve]),
            Some(Waiting::Question) => offers.push(Offer::Answer),
            Some(Waiting::Brain) => offers.push(Offer::Resume),
            _ => {}
        }
        if run.is_some_and(|run| interrupted == Some(run.run_id)) {
            offers.push(Offer::Resume);
        }
        if waiting == Some(Waiting::Reboot)
            && approval.is_some_and(|approval| approval.granted() >= SafetyClass::S4)
        {
            offers.push(Offer::Restart);
        }
        let undoable = run.is_some_and(|run| {
            undo_list(&inner.root).is_ok_and(|list| {
                list.runs
                    .iter()
                    .any(|listed| listed.run_id == run.run_id && listed.may_undo)
            })
        });
        if undoable {
            offers.push(Offer::Undo);
        }
    }
    SetupState {
        run_id: run.map(|run| run.run_id),
        waiting,
        offers,
        rerun: rerun_of(inner),
        writer,
        holder_pid,
    }
    .in_order()
}

/// Who holds the lock of `root`: this server, another process (with its pid), or nobody.
fn writer_of(root: &Path) -> (Option<Holder>, Option<u32>) {
    match StateLock::status(root) {
        Ok(LockStatus::Held(holder)) => {
            let pid = holder.map(|holder| holder.pid);
            if pid == Some(std::process::id()) {
                (Some(Holder::This), None)
            } else {
                (Some(Holder::Other), pid)
            }
        }
        _ => (None, None),
    }
}

/// Whether the machine changed since the run that published `active.json` was planned
/// (D-F12-66, D-F12-82): the fingerprint its `PROBE` line records, and the machine's now.
fn rerun_of(inner: &Inner) -> Option<Rerun> {
    let dir = StateDir::new(&inner.root);
    let active: ActiveConfig = dir
        .read_json(&RelPath::new(layout::files::ACTIVE).ok()?)
        .ok()
        .flatten()?;
    let (records, _) = RunStore::new(&dir)
        .open(active.run_id)
        .ok()?
        .read_journal()
        .ok()?;
    // The planner's own notes: `PROBE`, and the change of machine a run carried on records.
    // The journal holds lines of execution after them, which the planner's fold does not read.
    let planned_for = records
        .iter()
        .rev()
        .filter(|record| record.kind == fire_types::JournalKind::Note)
        .find_map(
            |record| match fire_agent::Event::from_outputs(&record.outputs) {
                Ok(
                    fire_agent::Event::ProfileRecorded { profile_hash, .. }
                    | fire_agent::Event::InputsChanged { profile_hash, .. },
                ) => Some(profile_hash),
                _ => None,
            },
        )?;
    let now = inner.fingerprint()?;
    (planned_for != now).then_some(Rerun {
        reason: RerunReason::ProfileChanged,
        planned_for,
        now,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The planner's first line is the answer whenever it comes: the request thread is asked for
    /// the run before the planner has written it, and gets it once it is written.
    #[test]
    fn a_run_asked_for_is_the_planners_first_line_whenever_it_comes() {
        let (made, exists) = mpsc::sync_channel::<RunId>(1);
        let (asking, asked) = mpsc::channel::<()>();
        let run = RunId::generate();
        let planner = std::thread::spawn(move || {
            // The event: the request thread is about to wait.
            asked.recv().unwrap();
            made.send(run).unwrap();
        });
        asking.send(()).unwrap();
        assert_eq!(made_run(&exists).unwrap(), run);
        planner.join().unwrap();
    }

    #[test]
    fn a_planner_that_ends_without_a_run_is_a_failure() {
        let (made, exists) = mpsc::sync_channel::<RunId>(1);
        std::thread::spawn(move || drop(made)).join().unwrap();
        let refusal = made_run(&exists).unwrap_err();
        assert_eq!(refusal.status(), 500);
    }
}
